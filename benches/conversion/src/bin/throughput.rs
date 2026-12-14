//! Sustained conversion throughput under concurrent load: superdocuments against anydoc.
//!
//! N worker threads start together at a barrier and each converts `--docs-per-worker` documents
//! drawn from a pool of csv, xlsx and docx fixtures (`--cache-docs-multiplier` times as many for the
//! two cache configurations, which would otherwise finish in milliseconds); throughput is the total documents divided by
//! the wall time from barrier release to the last worker finishing. A monitor thread polls
//! `/proc/self/statm` every 4 ms for peak RSS and `/proc/self/io` for bytes read and written.
//!
//! Configurations:
//!   `superdocuments_nofold`        `document::convert_bytes` per call, no cache.
//!   `superdocuments_fold_byhash`   `DocumentCache::convert` with a BLAKE3-derived identity the
//!                                  caller computes once per fixture, outside the timed region.
//!   `superdocuments_fold_identity` the same with `document::fingerprint_bytes` as the identity.
//!   `superdocuments_streaming`     `document::convert_streaming` per call.
//!   `anydoc`                       `anydoc::to_markdown_bytes` per call.
//!
//! Workload shapes: `high_repeat` walks the pool in order, so the cache configs hit on almost every
//! call once the pool is warm; `low_repeat` draws from the same pool through a deterministic
//! pseudo-random sequence (the bytes are still the pool's, so the fold's hit rate is unchanged; the
//! shape is kept for parity with the original harness and is not quoted).
//!
//! ```text
//! throughput --fixtures <anydoc>/tests/fixtures --out throughput.json
//!            [--workers 1,4,16,64] [--docs-per-worker 4000] [--cache-docs-multiplier 50] [--configs a,b,c]
//! ```
//! Linux only (`/proc`, `CLOCK_THREAD_CPUTIME_ID`).

use serde_json::json;
use std::env;
use std::fs;
use std::hint::black_box;
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant};

const FIXTURE_DIRS: &[&str] = &["csv", "xlsx", "docx"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Config {
    Nofold,
    FoldByHash,
    FoldIdentity,
    Streaming,
    Anydoc,
}

impl Config {
    fn name(self) -> &'static str {
        match self {
            Self::Nofold => "superdocuments_nofold",
            Self::FoldByHash => "superdocuments_fold_byhash",
            Self::FoldIdentity => "superdocuments_fold_identity",
            Self::Streaming => "superdocuments_streaming",
            Self::Anydoc => "anydoc",
        }
    }

    fn all() -> [Self; 5] {
        [Self::Nofold, Self::FoldByHash, Self::FoldIdentity, Self::Streaming, Self::Anydoc]
    }

    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "superdocuments_nofold" => Ok(Self::Nofold),
            "superdocuments_fold_byhash" => Ok(Self::FoldByHash),
            "superdocuments_fold_identity" => Ok(Self::FoldIdentity),
            "superdocuments_streaming" => Ok(Self::Streaming),
            "anydoc" => Ok(Self::Anydoc),
            other => Err(format!("unknown configuration: {other}")),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Nofold => "document::convert_bytes per call; no cache",
            Self::FoldByHash => {
                "DocumentCache::convert with a BLAKE3-derived identity computed by the caller once per fixture, outside the timed region"
            }
            Self::FoldIdentity => {
                "DocumentCache::convert with document::fingerprint_bytes as the identity, computed by the caller outside the timed region"
            }
            Self::Streaming => "document::convert_streaming per call; no cache",
            Self::Anydoc => "anydoc::to_markdown_bytes per call",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Workload {
    HighRepeat,
    LowRepeat,
}

impl Workload {
    fn name(self) -> &'static str {
        match self {
            Self::HighRepeat => "high_repeat",
            Self::LowRepeat => "low_repeat",
        }
    }

    fn all() -> [Self; 2] {
        [Self::HighRepeat, Self::LowRepeat]
    }
}

/// One fixture: extension plus bytes.
#[derive(Clone)]
struct Fixture {
    ext: String,
    bytes: Vec<u8>,
}

fn load_fixtures(root: &Path) -> Result<Vec<Fixture>, String> {
    let mut out = Vec::new();
    for dir_name in FIXTURE_DIRS {
        let dir = root.join(dir_name);
        if !dir.exists() {
            continue;
        }
        for item in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let path = item.map_err(|e| e.to_string())?.path();
            let ext = match path.extension().and_then(|e| e.to_str()) {
                Some(e) => e.to_string(),
                None => continue,
            };
            if FIXTURE_DIRS.iter().any(|d| *d == ext) {
                let bytes = fs::read(&path).map_err(|e| e.to_string())?;
                out.push(Fixture { ext, bytes });
            }
        }
    }
    out.sort_by(|a, b| a.ext.cmp(&b.ext).then(a.bytes.len().cmp(&b.bytes.len())));
    if out.is_empty() {
        return Err(format!("no fixtures found under {}", root.display()));
    }
    Ok(out)
}

/// Peak resident-set size in KiB: `/proc/self/statm` reports pages of 4 KiB.
fn read_rss_kib() -> u64 {
    let Ok(mut s) = fs::File::open("/proc/self/statm") else {
        return 0;
    };
    let mut buf = String::new();
    if s.read_to_string(&mut buf).is_err() {
        return 0;
    }
    let mut it = buf.split_whitespace();
    let _size = it.next();
    let resident = it.next().unwrap_or("0");
    resident.parse::<u64>().unwrap_or(0) * 4
}

/// `/proc/self/io` read and write byte counters, in KiB.
fn read_io_kib() -> (u64, u64) {
    let Ok(s) = fs::File::open("/proc/self/io") else {
        return (0, 0);
    };
    let mut buf = String::new();
    let mut f = s;
    if f.read_to_string(&mut buf).is_err() {
        return (0, 0);
    }
    let mut r = 0u64;
    let mut w = 0u64;
    for line in buf.lines() {
        if let Some(rest) = line.strip_prefix("read_bytes:") {
            r = rest.trim().parse().unwrap_or(0) / 1024;
        } else if let Some(rest) = line.strip_prefix("write_bytes:") {
            w = rest.trim().parse().unwrap_or(0) / 1024;
        }
    }
    (r, w)
}

fn option(args: &[String], name: &str, fallback: &str) -> String {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map_or_else(|| fallback.to_owned(), |pair| pair[1].clone())
}

/// One worker's contribution: documents, input bytes and its own elapsed time. The cache is built
/// inside the worker, so the first (cold) lift of each fixture is inside the timed region.
fn worker(
    cfg: Config,
    workload: Workload,
    fixtures: &[Fixture],
    barrier: Arc<Barrier>,
    n_workers: usize,
    docs_to_convert: usize,
) -> Result<(u64, u64, Duration), String> {
    let pool_size = fixtures.len();
    if pool_size == 0 {
        return Err("empty fixture pool".into());
    }
    let mut cache = if matches!(cfg, Config::FoldByHash | Config::FoldIdentity) {
        Some(superdocuments::document::DocumentCache::new())
    } else {
        None
    };
    // Identities are computed once per fixture before the timed region: the library never hashes on
    // this path, and the two strategies are what a caller would choose between.
    let pre_hashes: Vec<u64> = fixtures
        .iter()
        .map(|f| {
            let h = apeiron::map::hashtrinity::crypto::blake3::blake3(&f.bytes);
            u64::from_le_bytes(h[..8].try_into().unwrap())
        })
        .collect();
    let pre_fingerprints: Vec<u64> = fixtures
        .iter()
        .map(|f| superdocuments::document::fingerprint_bytes(&f.bytes))
        .collect();

    barrier.wait();
    let start = Instant::now();
    let mut total_bytes: u64 = 0;
    let mut docs: u64 = 0;
    for i in 0..docs_to_convert {
        let pick = match workload {
            Workload::HighRepeat => i % pool_size,
            Workload::LowRepeat => pseudo_rand(i, n_workers) % pool_size,
        };
        let f = &fixtures[pick];
        total_bytes += f.bytes.len() as u64;
        match cfg {
            Config::Nofold => {
                let s = superdocuments::document::convert_bytes(&f.ext, black_box(&f.bytes))?;
                black_box(s);
            }
            Config::FoldByHash => {
                let cache_ref = cache.as_mut().unwrap();
                let mut sink = BufWriter::new(Vec::with_capacity(64 * 1024));
                cache_ref.convert(pre_hashes[pick], &f.ext, black_box(&f.bytes), &mut sink)?;
                black_box(sink);
            }
            Config::FoldIdentity => {
                let cache_ref = cache.as_mut().unwrap();
                let mut sink = BufWriter::new(Vec::with_capacity(64 * 1024));
                cache_ref.convert(pre_fingerprints[pick], &f.ext, black_box(&f.bytes), &mut sink)?;
                black_box(sink);
            }
            Config::Streaming => {
                let mut sink = BufWriter::new(Vec::with_capacity(64 * 1024));
                superdocuments::document::convert_streaming(&f.ext, black_box(&f.bytes), &mut sink)?;
                black_box(sink);
            }
            Config::Anydoc => {
                let format = anydoc::Format::from_extension(&f.ext)
                    .ok_or_else(|| format!("anydoc unsupported extension: {}", f.ext))?;
                let s = anydoc::to_markdown_bytes(black_box(&f.bytes), format)
                    .map_err(|e| e.to_string())?;
                black_box(s);
            }
        }
        docs += 1;
    }
    Ok((docs, total_bytes, start.elapsed()))
}

/// Deterministic pseudo-random pick. Not cryptographic.
fn pseudo_rand(i: usize, salt: usize) -> usize {
    let mut x = (i ^ (salt.rotate_left(7))).wrapping_mul(0x9E3779B97F4A7C15);
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51AFD7ED558CCD);
    x ^= x >> 33;
    x
}

/// This thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`). Returns zero off Linux.
#[cfg(target_os = "linux")]
fn cpu_time() -> Duration {
    use std::os::raw::c_int;
    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }
    extern "C" {
        fn clock_gettime(clk_id: c_int, tp: *mut Timespec) -> c_int;
    }
    const CLOCK_THREAD_CPUTIME_ID: c_int = 3;
    let mut ts = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec for the duration of the call.
    if unsafe { clock_gettime(CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0 {
        Duration::from_secs(ts.tv_sec as u64) + Duration::from_nanos(ts.tv_nsec as u64)
    } else {
        Duration::ZERO
    }
}

#[cfg(not(target_os = "linux"))]
fn cpu_time() -> Duration {
    Duration::ZERO
}

fn parse_list<T>(raw: &str, parse: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let part = part.trim();
        if !part.is_empty() {
            out.push(parse(part)?);
        }
    }
    if out.is_empty() {
        return Err(format!("empty list: {raw}"));
    }
    Ok(out)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().collect();
    let root = PathBuf::from(option(&args, "--fixtures", ""));
    let out = PathBuf::from(option(&args, "--out", "throughput.json"));
    let workers: Vec<usize> = parse_list(&option(&args, "--workers", "1,4,16,64"), |p| {
        p.parse::<usize>().map_err(|e| format!("--workers: {e}"))
    })?;
    let docs_per_worker: usize = option(&args, "--docs-per-worker", "4000")
        .parse()
        .map_err(|e: std::num::ParseIntError| format!("--docs-per-worker: {e}"))?;
    let cache_multiplier: usize = option(&args, "--cache-docs-multiplier", "50")
        .parse()
        .map_err(|e: std::num::ParseIntError| format!("--cache-docs-multiplier: {e}"))?;
    if cache_multiplier == 0 {
        return Err("--cache-docs-multiplier must be positive".into());
    }
    let configs: Vec<Config> = match option(&args, "--configs", "").is_empty() {
        true => Config::all().to_vec(),
        false => parse_list(&option(&args, "--configs", ""), Config::parse)?,
    };
    if workers.iter().any(|w| *w == 0) || docs_per_worker == 0 {
        return Err("workers and docs-per-worker must be positive".into());
    }
    if root.as_os_str().is_empty() {
        return Err("--fixtures is required".into());
    }
    let fixtures = load_fixtures(&root)?;
    eprintln!("loaded {} fixtures from {}", fixtures.len(), root.display());

    let mut rows = Vec::new();
    for cfg in configs.iter().copied() {
        for workload in Workload::all() {
            for n_workers in &workers {
                let barrier = Arc::new(Barrier::new(n_workers + 1));
                let n_workers = *n_workers;
                // The cache configurations finish 4,000 documents in a few milliseconds; give them
                // `cache_multiplier` times the documents so the cell lasts long enough to time.
                let docs_to_convert = if matches!(cfg, Config::FoldByHash | Config::FoldIdentity) {
                    docs_per_worker.saturating_mul(cache_multiplier)
                } else {
                    docs_per_worker
                };

                let (peak_rss, total_read_kib, total_write_kib, total_docs, total_bytes, wall, cpu) = {
                    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let stop_t = stop.clone();
                    let monitor = thread::spawn(move || {
                        let mut peak = read_rss_kib();
                        let mut r_acc = 0u64;
                        let mut w_acc = 0u64;
                        while !stop_t.load(std::sync::atomic::Ordering::Relaxed) {
                            peak = peak.max(read_rss_kib());
                            let (r, w) = read_io_kib();
                            r_acc = r_acc.max(r);
                            w_acc = w_acc.max(w);
                            thread::sleep(Duration::from_millis(4));
                        }
                        (peak, r_acc, w_acc)
                    });

                    let mut handles = Vec::new();
                    for _ in 0..n_workers {
                        let f = fixtures.clone();
                        let b = barrier.clone();
                        handles.push(thread::spawn(move || {
                            let cpu_start = cpu_time();
                            let r = worker(cfg, workload, &f, b, n_workers, docs_to_convert);
                            (r, cpu_time().saturating_sub(cpu_start))
                        }));
                    }
                    barrier.wait();
                    let wall_start = Instant::now();
                    let mut total_docs: u64 = 0;
                    let mut total_bytes: u64 = 0;
                    let mut total_cpu = Duration::ZERO;
                    for h in handles {
                        let join_result =
                            h.join().map_err(|_| "worker thread panicked".to_string())?;
                        let (inner, cpu) = join_result;
                        let (docs, bytes, _elapsed) = inner.map_err(|e| format!("worker error: {e}"))?;
                        total_docs += docs;
                        total_bytes += bytes;
                        total_cpu += cpu;
                    }
                    let wall = wall_start.elapsed();
                    stop.store(true, std::sync::atomic::Ordering::Relaxed);
                    let (peak, r, w) = monitor.join().map_err(|_| "monitor panicked")?;
                    (peak, r, w, total_docs, total_bytes, wall, total_cpu)
                };

                let wall_secs = wall.as_secs_f64();
                let throughput = total_docs as f64 / wall_secs;
                let throughput_per_mib = if peak_rss > 0 {
                    throughput / (peak_rss as f64 / 1024.0)
                } else {
                    0.0
                };
                eprintln!(
                    "{:26} {:12} workers={:>2} docs/s={:>10.0} peak_rss={:>6} KiB wall={:.2?} cpu={:.2?}",
                    cfg.name(),
                    workload.name(),
                    n_workers,
                    throughput,
                    peak_rss,
                    wall,
                    cpu,
                );
                rows.push(json!({
                    "config": cfg.name(),
                    "workload": workload.name(),
                    "n_workers": n_workers,
                    "docs_per_worker": docs_to_convert,
                    "total_docs": total_docs,
                    "total_input_bytes": total_bytes,
                    "wall_secs": wall_secs,
                    "cpu_secs_total": cpu.as_secs_f64(),
                    "throughput_docs_per_sec": throughput,
                    "peak_rss_kib": peak_rss,
                    "io_read_kib": total_read_kib,
                    "io_write_kib": total_write_kib,
                    "throughput_per_mib_sec": throughput_per_mib,
                }));
            }
        }
    }

    let report = json!({
        "schema": 1,
        "bench": "throughput",
        "corpus": root,
        "streaming_formats": FIXTURE_DIRS,
        "pool_size": fixtures.len(),
        "docs_per_worker": docs_per_worker,
        "cache_docs_multiplier": cache_multiplier,
        "workers": workers,
        "configurations": configs.iter().map(|c| json!({"name": c.name(), "path": c.describe()})).collect::<Vec<_>>(),
        "workload_shapes": [
            "high_repeat: each worker walks the pool in order",
            "low_repeat: each worker draws from the pool through a deterministic pseudo-random sequence"
        ],
        "definitions": {
            "throughput_docs_per_sec": "total_docs / wall_secs, wall from barrier release to the last worker finishing",
            "peak_rss_kib": "largest resident set /proc/self/statm reports during the run, sampled every 4 ms",
            "throughput_per_mib_sec": "throughput_docs_per_sec / (peak_rss_kib / 1024)",
            "io_read_kib": "read_bytes from /proc/self/io at the end of the run, KiB",
            "io_write_kib": "write_bytes from /proc/self/io at the end of the run, KiB",
            "cpu_secs_total": "sum of the workers' CLOCK_THREAD_CPUTIME_ID"
        },
        "rows": rows,
    });
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&out, serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    println!("{}", out.display());
    Ok(())
}

fn main() {
    if let Err(err) = run() {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
