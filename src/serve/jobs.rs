//! The in-process job store behind the async path.
//!
//! A bounded map of task id to job, with a time-to-live, a size cap and a
//! stored-results budget (all settings) and a running-jobs cap. The budget is
//! counted on the bytes actually stored: when a finished result would push the
//! store past `max_stored_result_bytes`, the oldest finished results are
//! evicted first (the same rule the count cap uses), and a result that cannot
//! fit even alone is stored as the named failure `store_budget_exhausted`
//! instead. Redis is docling's scaling shape and is deliberately not in this
//! slice: `/capabilities` says the store is in-process, and one process's map
//! is the whole store.

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::serve::convert::Conversion;
use crate::serve::error::ApiError;

/// A finished (or failed) job's value.
pub type JobResult = Result<Conversion, ApiError>;

/// The state of one job.
#[derive(Debug)]
enum JobState {
    Running,
    Done(JobResult),
}

#[derive(Debug)]
struct Job {
    created: Instant,
    state: JobState,
    /// The bytes this job's stored result holds (0 while running or failed).
    bytes: usize,
}

#[derive(Debug, Default)]
struct Inner {
    jobs: HashMap<String, Job>,
    order: VecDeque<String>,
    running: usize,
    stored_bytes: usize,
}

/// What a poll reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobStatus {
    /// The task id.
    pub id: String,
    /// `pending`, `success` or `failure`.
    pub state: &'static str,
    /// The error code when the state is `failure`.
    pub error_code: Option<&'static str>,
    /// The error message when the state is `failure`.
    pub error_message: Option<String>,
}

/// A TTL-, size- and budget-bounded map of jobs.
#[derive(Debug)]
pub struct JobStore {
    inner: Mutex<Inner>,
    ttl: Duration,
    max_stored: usize,
    max_running: usize,
    /// The stored-results budget in bytes (`max_stored_result_bytes`).
    max_stored_bytes: usize,
}

/// Remove one job and its stored bytes. Runs the removal side of every exit
/// (TTL expiry, count-cap eviction, budget eviction, single-use serving).
fn remove_job(inner: &mut Inner, id: &str) {
    if let Some(job) = inner.jobs.remove(id) {
        inner.stored_bytes = inner.stored_bytes.saturating_sub(job.bytes);
        inner.order.retain(|queued| queued != id);
        if matches!(job.state, JobState::Running) {
            inner.running = inner.running.saturating_sub(1);
        }
    }
}

/// Evict the oldest finished jobs until the store (plus `needed`, the bytes
/// a result about to be stored) fits the budget. Stops when nothing evictable
/// remains (the running jobs hold no bytes).
fn evict_for_room(inner: &mut Inner, max_stored_bytes: usize, needed: usize) {
    while inner.stored_bytes.saturating_add(needed) > max_stored_bytes {
        let oldest = inner
            .order
            .iter()
            .find(|id| {
                matches!(
                    inner.jobs.get(*id),
                    Some(Job {
                        state: JobState::Done(_),
                        ..
                    })
                )
            })
            .cloned();
        match oldest {
            Some(old) => remove_job(inner, &old),
            None => break,
        }
    }
}

impl JobStore {
    /// Build a store. `max_stored == 0` or `max_running == 0` refuses every
    /// job; `max_stored_bytes == 0` stores nothing (every job is refused).
    pub fn new(
        ttl: Duration,
        max_stored: usize,
        max_running: usize,
        max_stored_bytes: usize,
    ) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            ttl,
            max_stored,
            max_running,
            max_stored_bytes,
        }
    }

    /// Reserve a slot for a new running job, returning nothing: the caller
    /// generated the id and will call [`JobStore::finish`] when it has a result.
    pub fn admit(&self, id: &str) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().expect("job store lock");
        self.purge(&mut inner);
        if self.max_stored_bytes == 0 {
            return Err(ApiError::store_budget_exhausted(self.max_stored_bytes));
        }
        if inner.running >= self.max_running {
            return Err(ApiError::too_many_jobs(self.max_running));
        }
        if inner.jobs.len() >= self.max_stored {
            // Evict the oldest finished job; refuse when every slot is running.
            let finished = inner
                .order
                .iter()
                .find(|id| {
                    matches!(
                        inner.jobs.get(*id),
                        Some(Job {
                            state: JobState::Done(_),
                            ..
                        })
                    )
                })
                .cloned();
            match finished {
                Some(old) => remove_job(&mut inner, &old),
                None => return Err(ApiError::too_many_jobs(self.max_stored)),
            }
        }
        // Free budget first: the same evict-oldest-finished rule, then refuse
        // only when nothing evictable remains.
        evict_for_room(&mut inner, self.max_stored_bytes, 0);
        if inner.stored_bytes >= self.max_stored_bytes {
            return Err(ApiError::store_budget_exhausted(self.max_stored_bytes));
        }
        inner.jobs.insert(
            id.to_string(),
            Job {
                created: Instant::now(),
                state: JobState::Running,
                bytes: 0,
            },
        );
        inner.order.push_back(id.to_string());
        inner.running += 1;
        Ok(())
    }

    /// Record a job's result, counting the bytes it actually stores. When the
    /// result would push the store past the budget, the oldest finished
    /// results are evicted first; a result that cannot fit even alone (the
    /// budget is smaller than the result - the per-result cap should prevent
    /// that misconfiguration) is stored as the named failure
    /// `store_budget_exhausted` instead, never as a silent overflow.
    pub fn finish(&self, id: &str, result: JobResult) {
        let mut inner = self.inner.lock().expect("job store lock");
        let was_running = matches!(
            inner.jobs.get(id),
            Some(Job {
                state: JobState::Running,
                ..
            })
        );
        if was_running {
            inner.running = inner.running.saturating_sub(1);
        }
        let stored = match &result {
            Ok(conversion) => conversion.body.len(),
            Err(_) => 0,
        };
        if stored > 0 {
            evict_for_room(&mut inner, self.max_stored_bytes, stored);
        }
        if inner.stored_bytes + stored > self.max_stored_bytes {
            if let Some(job) = inner.jobs.get_mut(id) {
                job.state =
                    JobState::Done(Err(ApiError::store_budget_exhausted(self.max_stored_bytes)));
                job.bytes = 0;
            }
            return;
        }
        if let Some(job) = inner.jobs.get_mut(id) {
            job.state = JobState::Done(result);
            job.bytes = stored;
            inner.stored_bytes += stored;
        }
    }

    /// A job's state, if it is stored.
    pub fn status(&self, id: &str) -> Option<JobStatus> {
        let mut inner = self.inner.lock().expect("job store lock");
        self.purge(&mut inner);
        let job = inner.jobs.get(id)?;
        Some(match &job.state {
            JobState::Running => JobStatus {
                id: id.to_string(),
                state: "pending",
                error_code: None,
                error_message: None,
            },
            JobState::Done(Ok(_)) => JobStatus {
                id: id.to_string(),
                state: "success",
                error_code: None,
                error_message: None,
            },
            JobState::Done(Err(error)) => JobStatus {
                id: id.to_string(),
                state: "failure",
                error_code: Some(error.code),
                error_message: Some(error.message.clone()),
            },
        })
    }

    /// Take a finished job's result. With `single_use` the job is removed as
    /// it is served, so a second read is a 404 and its stored bytes are freed.
    pub fn take_result(&self, id: &str, single_use: bool) -> Option<JobResult> {
        let mut inner = self.inner.lock().expect("job store lock");
        self.purge(&mut inner);
        let job = inner.jobs.get(id)?;
        let JobState::Done(result) = &job.state else {
            return None;
        };
        let result = result.clone();
        if single_use {
            remove_job(&mut inner, id);
        }
        Some(result)
    }

    /// How many jobs are running.
    pub fn running(&self) -> usize {
        self.inner.lock().expect("job store lock").running
    }

    /// How many jobs are stored.
    pub fn len(&self) -> usize {
        self.inner.lock().expect("job store lock").jobs.len()
    }

    /// How many result bytes the store holds.
    pub fn stored_bytes(&self) -> usize {
        self.inner.lock().expect("job store lock").stored_bytes
    }

    /// Whether no job is stored.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn purge(&self, inner: &mut Inner) {
        let ttl = self.ttl;
        let now = Instant::now();
        let expired: Vec<String> = inner
            .order
            .iter()
            .filter(|id| {
                inner
                    .jobs
                    .get(*id)
                    .map(|job| now.duration_since(job.created) > ttl)
                    .unwrap_or(true)
            })
            .cloned()
            .collect();
        for id in expired {
            remove_job(inner, &id);
        }
    }
}

/// A task id: 128 bits of per-process CSPRNG-seeded randomness, hex. Two
/// independent `RandomState` keys (each drawn from the process CSPRNG) over a
/// fixed input; no timestamp in the clear, no counter, so the id does not leak
/// the time or the process's job count and cannot be guessed from another id.
pub fn new_task_id() -> String {
    let mut first = std::collections::hash_map::RandomState::new().build_hasher();
    let mut second = std::collections::hash_map::RandomState::new().build_hasher();
    first.write_u128(0x5d17_08a3_9c2f_41be_8c6d_2a54_f0b7_1936);
    second.write_u128(0x9e04_2b7c_16f8_a5d3_4c90_7be1_d26a_83f5);
    format!("{:016x}{:016x}", first.finish(), second.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert_options::Output;

    fn conversion(body: &str) -> Conversion {
        Conversion {
            body: body.to_string(),
            content_type: "text/markdown; charset=utf-8",
            output: Output::Markdown,
            filename: "a.md".to_string(),
            source_kind: "upload",
            elapsed_ms: 1,
        }
    }

    fn body_of_len(len: usize) -> Conversion {
        conversion(&"x".repeat(len))
    }

    #[test]
    fn a_job_runs_from_pending_to_success() {
        let store = JobStore::new(Duration::from_secs(60), 8, 2, 1 << 30);
        store.admit("a").expect("admit");
        assert_eq!(store.status("a").unwrap().state, "pending");
        assert_eq!(store.running(), 1);
        store.finish("a", Ok(conversion("hello")));
        assert_eq!(store.status("a").unwrap().state, "success");
        assert_eq!(store.running(), 0);
        let result = store.take_result("a", false).expect("result");
        assert_eq!(result.unwrap().body, "hello");
        assert_eq!(store.status("a").unwrap().state, "success");
    }

    #[test]
    fn a_failure_keeps_its_named_code() {
        let store = JobStore::new(Duration::from_secs(60), 8, 2, 1 << 30);
        store.admit("bad").expect("admit");
        store.finish("bad", Err(ApiError::invalid("nope")));
        let status = store.status("bad").unwrap();
        assert_eq!(status.state, "failure");
        assert_eq!(status.error_code, Some("invalid_request"));
        assert_eq!(store.stored_bytes(), 0, "a failure stores no bytes");
    }

    #[test]
    fn single_use_results_are_served_once() {
        let store = JobStore::new(Duration::from_secs(60), 8, 2, 1 << 30);
        store.admit("once").expect("admit");
        store.finish("once", Ok(conversion("body")));
        assert!(store.take_result("once", true).is_some());
        assert!(store.take_result("once", true).is_none());
        assert!(store.status("once").is_none());
        assert_eq!(store.stored_bytes(), 0, "the served bytes are freed");
    }

    #[test]
    fn the_running_cap_refuses_the_next_job() {
        let store = JobStore::new(Duration::from_secs(60), 8, 1, 1 << 30);
        store.admit("one").expect("admit");
        let error = store.admit("two").expect_err("cap");
        assert_eq!(error.code, "too_many_jobs");
        assert_eq!(error.status.as_u16(), 429);
        store.finish("one", Ok(conversion("done")));
        store.admit("two").expect("a slot is free again");
    }

    #[test]
    fn the_size_cap_evicts_the_oldest_finished_job() {
        let store = JobStore::new(Duration::from_secs(60), 2, 8, 1 << 30);
        store.admit("one").expect("admit");
        store.finish("one", Ok(conversion("1")));
        store.admit("two").expect("admit");
        store.finish("two", Ok(conversion("2")));
        store.admit("three").expect("evicts one");
        assert_eq!(store.len(), 2);
        assert!(store.status("one").is_none());
        assert!(store.status("three").is_some());
    }

    #[test]
    fn the_budget_evicts_the_oldest_finished_result() {
        let store = JobStore::new(Duration::from_secs(60), 8, 8, 100);
        store.admit("a").expect("admit");
        store.finish("a", Ok(body_of_len(40)));
        store.admit("b").expect("admit");
        store.finish("b", Ok(body_of_len(40)));
        assert_eq!(store.stored_bytes(), 80);
        store.admit("c").expect("admit");
        store.finish("c", Ok(body_of_len(40)));
        // 80 + 40 is past the 100-byte budget: the oldest result (a) is
        // evicted and the new one is stored.
        assert_eq!(store.stored_bytes(), 80);
        assert!(store.status("a").is_none(), "the oldest result is evicted");
        assert_eq!(store.status("b").unwrap().state, "success");
        assert_eq!(store.status("c").unwrap().state, "success");
    }

    #[test]
    fn the_budget_is_enforced_across_several_results() {
        let store = JobStore::new(Duration::from_secs(60), 16, 16, 50);
        for (index, len) in [10, 10, 10, 10].into_iter().enumerate() {
            let id = format!("job-{index}");
            store.admit(&id).expect("admit");
            store.finish(&id, Ok(body_of_len(len)));
        }
        assert_eq!(store.stored_bytes(), 40);
        assert_eq!(store.len(), 4);
        // A result that does not fit evicts until it does.
        store.admit("big").expect("admit");
        store.finish("big", Ok(body_of_len(30)));
        assert_eq!(store.stored_bytes(), 50);
        assert!(store.status("job-0").is_none(), "evicted for the big one");
        assert!(store.status("job-1").is_none(), "evicted for the big one");
        assert_eq!(store.status("job-2").unwrap().state, "success");
        assert_eq!(store.status("big").unwrap().state, "success");
    }

    #[test]
    fn a_result_that_cannot_fit_even_alone_fails_with_the_named_code() {
        let store = JobStore::new(Duration::from_secs(60), 8, 8, 40);
        store.admit("small").expect("admit");
        store.finish("small", Ok(body_of_len(30)));
        store.admit("huge").expect("admit");
        store.finish("huge", Ok(body_of_len(60)));
        // The eviction emptied everything it could; the result alone is still
        // past the budget, so it is stored as the named failure.
        assert_eq!(store.stored_bytes(), 0, "nothing fits, nothing is stored");
        assert!(store.status("small").is_none(), "evicted first");
        let status = store.status("huge").unwrap();
        assert_eq!(status.state, "failure");
        assert_eq!(status.error_code, Some("store_budget_exhausted"));
    }

    #[test]
    fn a_zero_budget_refuses_every_job_at_admit() {
        let store = JobStore::new(Duration::from_secs(60), 8, 8, 0);
        let error = store.admit("a").expect_err("zero budget");
        assert_eq!(error.code, "store_budget_exhausted");
        assert_eq!(error.status.as_u16(), 507);
        assert_eq!(store.len(), 0);
    }

    #[test]
    fn single_use_serving_frees_the_budget() {
        let store = JobStore::new(Duration::from_secs(60), 8, 8, 100);
        store.admit("a").expect("admit");
        store.finish("a", Ok(body_of_len(60)));
        store.admit("b").expect("admit");
        store.finish("b", Ok(body_of_len(40)));
        assert_eq!(store.stored_bytes(), 100);
        // Serving a single-use frees its bytes; the next result now fits
        // without evicting b.
        assert!(store.take_result("a", true).is_some());
        assert_eq!(store.stored_bytes(), 40);
        store.admit("c").expect("admit");
        store.finish("c", Ok(body_of_len(50)));
        assert_eq!(store.stored_bytes(), 90);
        assert!(store.status("a").is_none(), "served once");
        assert_eq!(store.status("b").unwrap().state, "success", "not evicted");
        assert_eq!(store.status("c").unwrap().state, "success");
    }

    #[test]
    fn an_expired_job_frees_its_bytes() {
        let store = JobStore::new(Duration::from_millis(20), 8, 8, 1 << 30);
        store.admit("short").expect("admit");
        store.finish("short", Ok(body_of_len(100)));
        assert_eq!(store.stored_bytes(), 100);
        std::thread::sleep(Duration::from_millis(40));
        assert!(store.status("short").is_none());
        assert_eq!(store.running(), 0);
        assert_eq!(store.stored_bytes(), 0);
    }

    #[test]
    fn task_ids_differ() {
        assert_ne!(new_task_id(), new_task_id());
    }

    #[test]
    fn a_task_id_is_128_random_bits() {
        let id = new_task_id();
        assert_eq!(id.len(), 32, "a task id is 128 bits of hex: {id}");
        assert!(id.chars().all(|ch| ch.is_ascii_hexdigit()), "{id}");
    }
}
