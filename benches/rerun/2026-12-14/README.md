# Rerun 2026-12-14: superdocuments against anydoc, pdftotext and Tesseract

Orca item 541. One ephemeral container, one script, the three programs of [`benches/conversion/`](../../conversion/README.md) run in order after the test suite and the format and lint checks. The [benchmarks page](../../../docs/BENCHMARKS.md) quotes these files; every row is in them.

## Result

| Measure | superdocuments | Incumbent | Ratio |
|---|---:|---:|---:|
| Documents, hot median per fixture (45 fixtures both converted) | 18.8 µs | anydoc 38.4 µs | 2.0× |
| Documents, cold median per call (a fresh process) | 0.53 ms | anydoc 0.58 ms | 1.1× |
| Throughput, no cache, 64 workers on 4 vCPUs | 85,036 docs/s | anydoc 29,646 docs/s | 2.9× |
| PDF to text, CER over 8 fixtures | 0.000 to 0.698 | pdftotext 0.000 to 0.678 (7 of 8 recovered) | behind on 3, ahead on 4, equal on 1 |
| Test suite, `cargo test --locked` (CI toolchain 1.89.0) | 647 passed, 0 failed, 0 ignored | - | - |

## Machine

An ephemeral unprivileged LXC container (Debian GNU/Linux 13 (trixie)), 4 vCPUs (cpulimit 4; host cpuset 0,7,12,14) of a 12th Gen i7-12700KF, 6,144 MB memory, rustc 1.97.0. Started 2026-12-14T21:34:36Z. `superdocuments` at `dc5779362199a138f1396db4afac2d51411c0c30` (main `cf745fd` plus the harness and documentation; no library change beyond four doc comments); `firecrawl/anydoc` at `6feb6c2aedd69b97fa8af112ffeb187dcf79986e` (v0.2.5); pdftotext version 25.03.0; tesseract 5.5.0. The full line is in [`machine.txt`](machine.txt), with the harness binaries' sha256.

## Commands

```sh
cargo +1.89.0 fmt --all -- --check
cargo +1.89.0 test --locked
cargo +1.89.0 clippy --locked --all-targets -- -D warnings
cargo test --locked                                   # 1.97.0: the same count
cargo clippy --locked --all-targets -- -D warnings    # 1.97.0: the same three lints as main
cargo build --release --locked --manifest-path benches/conversion/Cargo.toml
B=benches/conversion/target/release
taskset -c 0 $B/documents --fixtures <anydoc>/tests/fixtures --out documents.json --manifest documents-fixtures-sha256.txt --warmup 2 --samples 7 --iterations 20
$B/throughput --fixtures <anydoc>/tests/fixtures --out throughput.json --workers 1,4,16,64 --docs-per-worker 4000 --cache-docs-multiplier 50
$B/pdf_text --fixtures tests/fixtures --out pdf-text.json --manifest pdf-text-fixtures-sha256.txt --warmup 1 --samples 5 --iterations 2
cd benches/readme-charts && cargo run
```

`<anydoc>` is a checkout of `firecrawl/anydoc` at `6feb6c2aedd6`. The environment (`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=4`) is in `run.log`.

## Files

| Path | Contents |
|---|---|
| `README.md` | this index |
| `machine.txt` | the machine line: container, cores, CPU model, memory, OS, rustc, the commits measured, tool versions, harness binary sha256 |
| `run.log` | the complete console of the round: environment set-up, every check and run in order, with exit lines |
| `tests.log`, `tests-1.97.log`, `fmt.log`, `clippy.log`, `clippy-1.97-branch-summaries.txt`, `clippy-1.97-main-summaries.txt`, `harness-build.log` | the test runs on both toolchains, the format check, the CI-toolchain clippy, the 1.97.0 clippy summaries on this commit and on main |
| `documents.json`, `documents.log`, `documents-fixtures-sha256.txt` | the latency report, its console, and the sha256 of every fixture read |
| `throughput.json`, `throughput.log` | the throughput report and its console |
| `pdf-text.json`, `pdf-text.md`, `pdf-text.log`, `pdf-text-fixtures-sha256.txt` | the PDF report, its table, its console, and the sha256 of every fixture and ground truth read |

## What moved against the receipts this rerun replaces

The September 2026 tables (27.7 µs against 155.5 µs; 169,282 against 23,948 docs/s at 64 workers) and the 2026-10-14 PDF table were measured on other code and other machines; their receipts are public in webfold's `bench/results/`. This rerun is on `dc5779362199` with anydoc 0.2.5 0.2.5, and the numbers here replace them on the benchmarks page: the latency ratio is 2.0× (was 5.6×), the 64-worker throughput ratio is 2.9× (was 7.1×), the absolute docs/s are those of 4 vCPUs, and the shipped PDF route scores CER 0.000 to 0.698 (the earlier table said 0.000 to 0.119), behind `pdftotext` on 3 fixtures and ahead on 4.

## Limits

- One container, one run per program; the medians are of 7 samples (latency) or 5 samples (PDF), not of repeated whole runs. Two more containers the same day, on the same library code, measured the same three programs: at `d22bd6cb3141` on 2026-12-14T20:52Z with the host cpuset 8,11,14,19 (before the table-order fix; cache cells at 4,000 documents): 67,975 against 28,709 docs/s at 64 workers (2.4×), and 18.6 µs against 38.9 µs for the pinned latency run; at `4e03468cd20e` on 2026-12-14T21:09Z with the host cpuset 6,7,17,19 (before the cache cells were lengthened): 48,327 against 18,884 docs/s at 64 workers (2.6×), and 18.7 µs against 38.7 µs for the pinned latency run. The absolute rate under 4 and more workers therefore moves with the four CPUs the host assigns from this hybrid processor (this run's cpuset is 0,7,12,14), while the ratio at 64 workers held between 2.4× and 2.9× and the PDF table, which is deterministic, was identical.
- The first two containers of the day are not receipted: the harness did not compile in the first, and the latency run was mis-pinned in the second. The two complete runs before this one are summarised above; their raw captures are not committed.
- 4 vCPUs: the 64-worker cells oversubscribe the cores by 16×, as they did on the 32-logical-CPU host (2×); the ratio between the tools at each level is the comparable figure. The cache cells convert 12,800,000 documents and finish in 27.3 ms to 3,010 ms.
- CER is alphanumeric-lowercase only and the eight PDF fixtures are small; reading order and table structure are not scored.
- Subprocess timings (`pdftotext`, `tesseract direct`) include process start-up.
- `OcrMetrics`' `ocr_attempts_total` counter reads 0 on every fixture of this run although Tesseract ran on 3 of them (their recognise-phase seconds are non-zero): the per-page route does not increment it. OCR activity in this receipt is read from the recognise-phase seconds.
