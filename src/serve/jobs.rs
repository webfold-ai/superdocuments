//! The in-process job store behind the async path.
//!
//! A bounded map of task id to job, with a time-to-live and a size cap (both
//! settings) and a running-jobs cap. Redis is docling's scaling shape and is
//! deliberately not in this slice: `/capabilities` says the store is
//! in-process, and one process's map is the whole store.

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
}

#[derive(Debug, Default)]
struct Inner {
    jobs: HashMap<String, Job>,
    order: VecDeque<String>,
    running: usize,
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

/// A TTL- and size-bounded map of jobs.
#[derive(Debug)]
pub struct JobStore {
    inner: Mutex<Inner>,
    ttl: Duration,
    max_stored: usize,
    max_running: usize,
}

impl JobStore {
    /// Build a store. `max_stored == 0` or `max_running == 0` refuses every
    /// job.
    pub fn new(ttl: Duration, max_stored: usize, max_running: usize) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            ttl,
            max_stored,
            max_running,
        }
    }

    /// Reserve a slot for a new running job, returning nothing: the caller
    /// generated the id and will call [`JobStore::finish`] when it has a result.
    pub fn admit(&self, id: &str) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().expect("job store lock");
        self.purge(&mut inner);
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
                Some(old) => {
                    inner.jobs.remove(&old);
                    inner.order.retain(|queued| queued != &old);
                }
                None => return Err(ApiError::too_many_jobs(self.max_stored)),
            }
        }
        inner.jobs.insert(
            id.to_string(),
            Job {
                created: Instant::now(),
                state: JobState::Running,
            },
        );
        inner.order.push_back(id.to_string());
        inner.running += 1;
        Ok(())
    }

    /// Record a job's result.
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
        if let Some(job) = inner.jobs.get_mut(id) {
            job.state = JobState::Done(result);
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
    /// it is served, so a second read is a 404.
    pub fn take_result(&self, id: &str, single_use: bool) -> Option<JobResult> {
        let mut inner = self.inner.lock().expect("job store lock");
        self.purge(&mut inner);
        let job = inner.jobs.get(id)?;
        let JobState::Done(result) = &job.state else {
            return None;
        };
        let result = result.clone();
        if single_use {
            inner.jobs.remove(id);
            inner.order.retain(|queued| queued != id);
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
            if let Some(job) = inner.jobs.remove(&id) {
                if matches!(job.state, JobState::Running) {
                    inner.running = inner.running.saturating_sub(1);
                }
            }
            inner.order.retain(|queued| queued != &id);
        }
    }
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// A task id: time, a process counter and a per-process random seed, so it is
/// not guessable from another id.
pub fn new_task_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(nanos);
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{nanos:x}-{:x}", hasher.finish())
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

    #[test]
    fn a_job_runs_from_pending_to_success() {
        let store = JobStore::new(Duration::from_secs(60), 8, 2);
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
        let store = JobStore::new(Duration::from_secs(60), 8, 2);
        store.admit("bad").expect("admit");
        store.finish("bad", Err(ApiError::invalid("nope")));
        let status = store.status("bad").unwrap();
        assert_eq!(status.state, "failure");
        assert_eq!(status.error_code, Some("invalid_request"));
    }

    #[test]
    fn single_use_results_are_served_once() {
        let store = JobStore::new(Duration::from_secs(60), 8, 2);
        store.admit("once").expect("admit");
        store.finish("once", Ok(conversion("body")));
        assert!(store.take_result("once", true).is_some());
        assert!(store.take_result("once", true).is_none());
        assert!(store.status("once").is_none());
    }

    #[test]
    fn the_running_cap_refuses_the_next_job() {
        let store = JobStore::new(Duration::from_secs(60), 8, 1);
        store.admit("one").expect("admit");
        let error = store.admit("two").expect_err("cap");
        assert_eq!(error.code, "too_many_jobs");
        assert_eq!(error.status.as_u16(), 429);
        store.finish("one", Ok(conversion("done")));
        store.admit("two").expect("a slot is free again");
    }

    #[test]
    fn the_size_cap_evicts_the_oldest_finished_job() {
        let store = JobStore::new(Duration::from_secs(60), 2, 8);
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
    fn an_expired_job_is_gone() {
        let store = JobStore::new(Duration::from_millis(20), 8, 8);
        store.admit("short").expect("admit");
        std::thread::sleep(Duration::from_millis(40));
        assert!(store.status("short").is_none());
        assert_eq!(store.running(), 0);
    }

    #[test]
    fn task_ids_differ() {
        assert_ne!(new_task_id(), new_task_id());
    }
}
