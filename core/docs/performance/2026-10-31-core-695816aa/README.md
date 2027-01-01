# Rust core 성능 기준 측정 — 2026-10-31

측정 대상 SHA: `695816aa1a5cb53537fc7bac7c18b5e83a8e769d`.

## 정확성 검증

- Unmodified original `af-core` unit tests: **62 passed, 0 failed**; doc tests: 0.
- External release harness: **18 valid workloads passed**, 2,709 explicitly counted checks including repeat/parallel/column comparisons and three corruption negative controls. Additionally every workload load verifies SHA-256, absence of read errors, and full record count.
- Expected Decisions are specified independently in the Python fixture generator before calling Rust. The Rust checker compares `next`, `fold(...).decide()`, `decide_read`, and the final `column` entry. Repeats run 10 times; independently owned and Arc-shared correctness checks run 4 threads × 8 repeats per target. Three invalid controls are not timed. This is bounded regression evidence, not proof over all inputs.

## 측정 환경

- No per-thread CPU affinity pinning; the OS schedules workers inside effective cpuset 0–4.
- Intel Xeon Platinum 8573C VM; 5 visible vCPUs, cgroup quota **4 CPUs** (`400000 100000`), cpuset 0–4; cgroup memory limit **16 GiB**. No tested thread count exceeds quota.
- Rust/cargo **1.97.0**, native `x86_64-unknown-linux-gnu`, release LTO=true, codegen-units=1, panic=abort, strip=true. Native build measured; production musl binary is not measured.
- Same original af-core path dependency and serde_json no-default-feature alloc/float_roundtrip configuration. No external LLM/API or credentials used. Environment snapshot: [environment.json](evidence/environment.json).

## 입력 구성

18 synthetic valid ledgers: six states × exact record counts 16, 256, 2,048. Existing `tests/ledger_fixture.py` builders are imported read-only with bytecode writes disabled. Additional records are completed observed `cost.call` host audit history inserted after the three pins and before active state records. This stresses full ledger parsing/hash validation and fold copying, not large task graphs or high-cardinality open attempts. History remains valid and every record is read.

| State | Expected |
|---|---|
| advance_spec | Advance spec.baselined → plan |
| render_plan | Render |
| spawn_work | Spawn |
| verify | Verify fixed SHA, default stack |
| blocked_provider | Blocked overloaded, retry_after=30, exhausted=false |
| aborted | Wait run_aborted |

Fixed digests, byte counts, expected outputs and fixture paths: [inputs-manifest.json](evidence/inputs-manifest.json).

## 측정 방법

- Targets: `next(bytes, run)` includes canonical JSON parsing, envelope/schema/hash-chain validation, projection/fold and decision, including internal temporary destruction; `fold(records).decide()` uses pre-parsed validated records and includes a fresh fold plus state destruction on every call. It is **not** decide-only or a cached-state optimization.
- Modes: 1 thread with owned input; 2 and 4 threads with separately cloned but identical owned inputs; 2 and 4 threads sharing one immutable input via Arc. No mutable shared store, locks, filesystem, Git, CLI startup or LLM work is timed.
- Each target/workload has 8 calibration calls; total batch calls target ~100 ms, bounded 64–8,192 and divisible by 4. Fixed total calls across modes. Three batches per condition, alternating forward/reverse mode order. 4 warmup calls per worker per batch. Thread creation, copies, file IO, calibration, warmup, input hashing and initial parsing for fold are outside timed batches. Barriers synchronize readiness and start/end.
- Per-request latency uses `Instant::now()` followed by `start.elapsed()` around one target call, in each worker. Timer overhead is neither separately calibrated nor subtracted; the same instrumentation is used in every mode. `black_box` prevents removal of the input/output work. Output equality assertion, sample storage and output Decision destruction occur after the request timer but within aggregate batch wall time. P50/p95 are nearest-rank percentiles of the pooled request samples from 3 batches. These are execution/sojourn times of calls already running, **not** queueing/HTTP/batch latency.
- Throughput = total completed calls / summed batch wall time (includes start/end barriers and per-call sample/validation bookkeeping). CPU = process getrusage delta during each batch, all threads. RSS is cumulative process high-water mark including preloaded fixtures/setup and earlier conditions; it cannot be attributed to one call or mode.
- No invented pass/fail speed threshold. Repeat CV is sample standard deviation / mean of three batch throughputs. Results characterize this shared cloud VM only.

## 주요 속도표: verify 상태, 기록 2,048개

| Threads / input | next p50 / p95 (ms) | next calls/s | fold+decide p50 / p95 (ms) | fold+decide calls/s |
|---|---:|---:|---:|---:|
| 1 / owned | 24.472 / 26.592 | 40.5 | 0.905 / 1.025 | 1093.7 |
| 2 / independent | 38.974 / 40.854 | 51.3 | 0.932 / 1.442 | 1852.9 |
| 2 / shared immutable Arc | 37.754 / 40.197 | 58.8 | 0.895 / 1.087 | 2146.7 |
| 4 / independent | 38.679 / 40.487 | 102.5 | 1.356 / 1.479 | 2876.0 |
| 4 / shared immutable Arc | 38.394 / 40.490 | 102.4 | 1.382 / 1.486 | 2825.3 |

## 단일 스레드 입력 크기 비교: verify 상태

| Records | Bytes | next p50 / p95 (ms) | next calls/s | fold+decide p50 / p95 (ms) | fold+decide calls/s |
|---:|---:|---:|---:|---:|---:|
| 16 | 10127 | 0.313 / 0.367 | 3097.7 | 0.073 / 0.099 | 13173.6 |
| 256 | 173484 | 3.356 / 3.925 | 292.8 | 0.159 / 0.207 | 6087.1 |
| 2048 | 1394885 | 24.472 / 26.592 | 40.5 | 0.905 / 1.025 | 1093.7 |

## 전체 조건 결과

Latency columns are microseconds. Batch range and CV expose repeat variability.

| State / records | Target | Threads / mode | Calls | p50 µs | p95 µs | calls/s | Batch min–max calls/s | CV % | Avg CPU cores | Wall s |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| advance_spec-16 | next | 1 single_owned | 864 | 330.75 | 398.52 | 2944.7 | 2895.4–3018.3 | 2.2 | 0.99 | 0.293 |
| advance_spec-16 | next | 2 independent_owned | 864 | 343.24 | 590.40 | 4857.5 | 3533.1–6081.9 | 27.4 | 1.97 | 0.178 |
| advance_spec-16 | next | 2 shared_immutable_arc | 864 | 338.88 | 446.47 | 5503.8 | 5379.4–5736.3 | 3.6 | 1.95 | 0.157 |
| advance_spec-16 | next | 4 independent_owned | 864 | 495.57 | 619.17 | 7077.9 | 6876.2–7261.1 | 2.7 | 3.21 | 0.122 |
| advance_spec-16 | next | 4 shared_immutable_arc | 864 | 471.70 | 590.04 | 7298.9 | 7200.4–7430.0 | 1.6 | 3.22 | 0.118 |
| advance_spec-16 | fold_decide | 1 single_owned | 3396 | 68.39 | 90.50 | 13928.0 | 13583.1–14146.1 | 2.2 | 0.97 | 0.244 |
| advance_spec-16 | fold_decide | 2 independent_owned | 3396 | 72.86 | 118.47 | 23269.9 | 18751.4–27670.6 | 19.3 | 1.93 | 0.146 |
| advance_spec-16 | fold_decide | 2 shared_immutable_arc | 3396 | 71.38 | 115.37 | 23369.0 | 17861.2–27990.8 | 23.2 | 1.97 | 0.145 |
| advance_spec-16 | fold_decide | 4 independent_owned | 3396 | 96.24 | 128.65 | 36148.3 | 35720.7–36480.5 | 1.1 | 3.28 | 0.094 |
| advance_spec-16 | fold_decide | 4 shared_immutable_arc | 3396 | 99.53 | 130.56 | 35207.9 | 34229.9–36295.9 | 2.9 | 3.24 | 0.096 |
| render_plan-16 | next | 1 single_owned | 852 | 328.95 | 412.61 | 2872.8 | 2762.3–2958.1 | 3.5 | 0.97 | 0.297 |
| render_plan-16 | next | 2 independent_owned | 852 | 516.00 | 595.63 | 4173.4 | 3469.6–5844.7 | 29.0 | 1.98 | 0.204 |
| render_plan-16 | next | 2 shared_immutable_arc | 852 | 336.03 | 427.75 | 5696.8 | 5497.5–5847.3 | 3.2 | 1.94 | 0.150 |
| render_plan-16 | next | 4 independent_owned | 852 | 465.91 | 574.74 | 7508.5 | 7293.4–7750.4 | 3.0 | 3.24 | 0.113 |
| render_plan-16 | next | 4 shared_immutable_arc | 852 | 464.20 | 580.81 | 7488.4 | 7140.9–7944.5 | 5.4 | 3.20 | 0.114 |
| render_plan-16 | fold_decide | 1 single_owned | 3624 | 69.73 | 90.44 | 13740.6 | 13481.0–13925.1 | 1.7 | 0.99 | 0.264 |
| render_plan-16 | fold_decide | 2 independent_owned | 3624 | 70.11 | 128.40 | 22667.5 | 17053.4–27729.5 | 24.6 | 1.95 | 0.160 |
| render_plan-16 | fold_decide | 2 shared_immutable_arc | 3624 | 69.89 | 97.27 | 26492.2 | 25843.8–27022.6 | 2.3 | 1.95 | 0.137 |
| render_plan-16 | fold_decide | 4 independent_owned | 3624 | 74.51 | 128.29 | 36262.3 | 34782.2–38839.6 | 6.0 | 3.16 | 0.100 |
| render_plan-16 | fold_decide | 4 shared_immutable_arc | 3624 | 104.33 | 135.46 | 34522.7 | 33777.7–35422.2 | 2.4 | 3.25 | 0.105 |
| spawn_work-16 | next | 1 single_owned | 948 | 324.46 | 381.81 | 3022.4 | 2961.4–3089.4 | 2.1 | 0.97 | 0.314 |
| spawn_work-16 | next | 2 independent_owned | 948 | 353.00 | 561.30 | 4856.1 | 3775.5–5692.8 | 21.7 | 1.95 | 0.195 |
| spawn_work-16 | next | 2 shared_immutable_arc | 948 | 331.07 | 426.31 | 5683.9 | 5463.6–5923.3 | 4.0 | 1.95 | 0.167 |
| spawn_work-16 | next | 4 independent_owned | 948 | 459.05 | 587.21 | 7497.8 | 7390.1–7693.5 | 2.2 | 3.22 | 0.126 |
| spawn_work-16 | next | 4 shared_immutable_arc | 948 | 464.76 | 589.62 | 7345.3 | 7201.4–7463.2 | 1.8 | 3.20 | 0.129 |
| spawn_work-16 | fold_decide | 1 single_owned | 3252 | 72.17 | 96.33 | 13261.4 | 12948.0–13889.7 | 4.0 | 0.96 | 0.245 |
| spawn_work-16 | fold_decide | 2 independent_owned | 3252 | 72.65 | 121.69 | 22866.9 | 17765.8–27236.6 | 21.9 | 1.95 | 0.142 |
| spawn_work-16 | fold_decide | 2 shared_immutable_arc | 3252 | 69.81 | 98.39 | 25957.9 | 24642.8–27166.5 | 4.9 | 1.89 | 0.125 |
| spawn_work-16 | fold_decide | 4 independent_owned | 3252 | 72.07 | 127.75 | 33917.0 | 32858.1–35374.4 | 3.8 | 2.87 | 0.096 |
| spawn_work-16 | fold_decide | 4 shared_immutable_arc | 3252 | 74.68 | 129.23 | 34966.2 | 33980.6–35783.2 | 2.6 | 3.13 | 0.093 |
| verify-16 | next | 1 single_owned | 828 | 312.77 | 367.05 | 3097.7 | 3009.9–3144.7 | 2.5 | 0.98 | 0.267 |
| verify-16 | next | 2 independent_owned | 828 | 331.49 | 546.56 | 5013.2 | 3876.1–5978.0 | 22.3 | 1.91 | 0.165 |
| verify-16 | next | 2 shared_immutable_arc | 828 | 328.41 | 548.48 | 4963.4 | 3773.0–6017.1 | 23.7 | 1.79 | 0.167 |
| verify-16 | next | 4 independent_owned | 828 | 472.63 | 560.70 | 7670.6 | 7510.1–7776.9 | 1.9 | 3.23 | 0.108 |
| verify-16 | next | 4 shared_immutable_arc | 828 | 466.90 | 584.95 | 7408.1 | 7158.4–7550.3 | 3.0 | 3.24 | 0.112 |
| verify-16 | fold_decide | 1 single_owned | 3240 | 72.75 | 98.95 | 13173.6 | 12792.2–13676.9 | 3.4 | 0.96 | 0.246 |
| verify-16 | fold_decide | 2 independent_owned | 3240 | 71.07 | 102.51 | 26036.0 | 24580.2–27273.4 | 5.3 | 1.95 | 0.124 |
| verify-16 | fold_decide | 2 shared_immutable_arc | 3240 | 72.17 | 123.98 | 22986.4 | 17317.5–28090.5 | 24.5 | 1.94 | 0.141 |
| verify-16 | fold_decide | 4 independent_owned | 3240 | 97.81 | 132.03 | 35210.3 | 35087.6–35348.9 | 0.4 | 3.20 | 0.092 |
| verify-16 | fold_decide | 4 shared_immutable_arc | 3240 | 98.93 | 134.49 | 34740.3 | 34449.7–34946.1 | 0.7 | 3.27 | 0.093 |
| blocked_provider-16 | next | 1 single_owned | 828 | 311.63 | 411.49 | 3007.7 | 2823.3–3136.6 | 5.6 | 0.96 | 0.275 |
| blocked_provider-16 | next | 2 independent_owned | 828 | 331.36 | 539.07 | 5169.7 | 3971.9–6092.2 | 22.7 | 1.93 | 0.160 |
| blocked_provider-16 | next | 2 shared_immutable_arc | 828 | 309.55 | 398.88 | 6032.6 | 5669.7–6242.6 | 5.4 | 1.92 | 0.137 |
| blocked_provider-16 | next | 4 independent_owned | 828 | 421.94 | 571.09 | 7738.4 | 7533.6–8150.1 | 4.5 | 3.14 | 0.107 |
| blocked_provider-16 | next | 4 shared_immutable_arc | 828 | 437.92 | 565.76 | 7759.8 | 7473.2–8117.5 | 4.2 | 3.19 | 0.107 |
| blocked_provider-16 | fold_decide | 1 single_owned | 3672 | 68.68 | 92.33 | 13919.2 | 13452.4–14409.0 | 3.4 | 0.98 | 0.264 |
| blocked_provider-16 | fold_decide | 2 independent_owned | 3672 | 70.80 | 119.84 | 23497.8 | 17765.1–28098.1 | 24.1 | 1.97 | 0.156 |
| blocked_provider-16 | fold_decide | 2 shared_immutable_arc | 3672 | 73.24 | 124.91 | 22842.8 | 17870.2–27550.5 | 21.6 | 1.96 | 0.161 |
| blocked_provider-16 | fold_decide | 4 independent_owned | 3672 | 96.79 | 132.34 | 34652.1 | 34212.7–35131.5 | 1.3 | 3.21 | 0.106 |
| blocked_provider-16 | fold_decide | 4 shared_immutable_arc | 3672 | 96.77 | 135.39 | 35067.1 | 34687.3–35788.9 | 1.8 | 3.23 | 0.105 |
| aborted-16 | next | 1 single_owned | 1056 | 232.60 | 315.35 | 4050.4 | 3894.5–4180.1 | 3.6 | 0.98 | 0.261 |
| aborted-16 | next | 2 independent_owned | 1056 | 232.01 | 304.50 | 8235.5 | 7920.5–8493.7 | 3.6 | 1.94 | 0.128 |
| aborted-16 | next | 2 shared_immutable_arc | 1056 | 372.66 | 469.87 | 5796.1 | 4925.3–8639.6 | 34.1 | 1.96 | 0.182 |
| aborted-16 | next | 4 independent_owned | 1056 | 325.16 | 444.44 | 10340.4 | 10080.8–10548.8 | 2.3 | 3.12 | 0.102 |
| aborted-16 | next | 4 shared_immutable_arc | 1056 | 323.67 | 440.13 | 9995.9 | 9789.0–10213.0 | 2.1 | 3.17 | 0.106 |
| aborted-16 | fold_decide | 1 single_owned | 24576 | 8.87 | 9.62 | 106216.5 | 103827.3–111096.2 | 3.9 | 0.98 | 0.231 |
| aborted-16 | fold_decide | 2 independent_owned | 24576 | 8.87 | 9.59 | 211336.0 | 209102.2–215236.6 | 1.6 | 1.95 | 0.116 |
| aborted-16 | fold_decide | 2 shared_immutable_arc | 24576 | 9.22 | 15.30 | 171544.5 | 127920.8–211841.8 | 25.4 | 1.91 | 0.143 |
| aborted-16 | fold_decide | 4 independent_owned | 24576 | 9.20 | 15.76 | 256437.1 | 235393.6–271062.5 | 7.5 | 2.93 | 0.096 |
| aborted-16 | fold_decide | 4 shared_immutable_arc | 24576 | 12.18 | 15.73 | 255966.0 | 252446.5–262232.9 | 2.1 | 3.19 | 0.096 |
| advance_spec-256 | next | 1 single_owned | 192 | 3255.73 | 3655.07 | 305.1 | 302.4–310.2 | 1.4 | 0.99 | 0.629 |
| advance_spec-256 | next | 2 independent_owned | 192 | 3408.68 | 5484.33 | 502.0 | 384.8–601.0 | 23.0 | 1.97 | 0.382 |
| advance_spec-256 | next | 2 shared_immutable_arc | 192 | 3414.16 | 5796.51 | 490.7 | 362.6–607.5 | 26.1 | 1.98 | 0.391 |
| advance_spec-256 | next | 4 independent_owned | 192 | 4510.24 | 5683.21 | 767.0 | 749.6–793.8 | 3.0 | 3.21 | 0.250 |
| advance_spec-256 | next | 4 shared_immutable_arc | 192 | 4011.37 | 5501.68 | 768.6 | 743.9–782.6 | 2.8 | 3.21 | 0.250 |
| advance_spec-256 | fold_decide | 1 single_owned | 1716 | 155.48 | 195.19 | 6194.1 | 6058.1–6353.4 | 2.4 | 0.99 | 0.277 |
| advance_spec-256 | fold_decide | 2 independent_owned | 1716 | 166.83 | 283.42 | 10018.2 | 7986.7–11608.8 | 19.6 | 1.97 | 0.171 |
| advance_spec-256 | fold_decide | 2 shared_immutable_arc | 1716 | 155.92 | 221.22 | 11974.1 | 11922.9–12044.0 | 0.5 | 1.96 | 0.143 |
| advance_spec-256 | fold_decide | 4 independent_owned | 1716 | 203.02 | 277.79 | 16349.7 | 15647.6–17725.9 | 7.0 | 3.26 | 0.105 |
| advance_spec-256 | fold_decide | 4 shared_immutable_arc | 1716 | 208.81 | 306.80 | 15807.0 | 15281.6–16748.4 | 5.0 | 3.29 | 0.109 |
| render_plan-256 | next | 1 single_owned | 192 | 3309.69 | 3749.79 | 299.0 | 293.7–305.6 | 2.0 | 0.99 | 0.642 |
| render_plan-256 | next | 2 independent_owned | 192 | 5142.67 | 5667.33 | 428.7 | 372.5–596.0 | 28.3 | 1.98 | 0.448 |
| render_plan-256 | next | 2 shared_immutable_arc | 192 | 3233.59 | 3682.65 | 612.0 | 604.0–627.7 | 2.2 | 1.98 | 0.314 |
| render_plan-256 | next | 4 independent_owned | 192 | 4544.80 | 5867.31 | 752.6 | 745.4–764.2 | 1.3 | 3.18 | 0.255 |
| render_plan-256 | next | 4 shared_immutable_arc | 192 | 4583.66 | 5794.50 | 746.9 | 731.0–769.1 | 2.6 | 3.22 | 0.257 |
| render_plan-256 | fold_decide | 1 single_owned | 1608 | 157.38 | 215.64 | 6016.2 | 5897.0–6161.1 | 2.2 | 0.98 | 0.267 |
| render_plan-256 | fold_decide | 2 independent_owned | 1608 | 235.26 | 321.62 | 8703.4 | 7610.8–11555.8 | 24.4 | 1.97 | 0.185 |
| render_plan-256 | fold_decide | 2 shared_immutable_arc | 1608 | 168.11 | 286.79 | 10083.8 | 7895.0–11956.7 | 21.2 | 1.95 | 0.159 |
| render_plan-256 | fold_decide | 4 independent_owned | 1608 | 224.48 | 299.70 | 15405.0 | 14575.0–16523.5 | 6.4 | 3.19 | 0.104 |
| render_plan-256 | fold_decide | 4 shared_immutable_arc | 1608 | 225.59 | 294.93 | 15949.6 | 15909.7–15994.7 | 0.3 | 3.31 | 0.101 |
| spawn_work-256 | next | 1 single_owned | 192 | 3243.00 | 3719.76 | 305.2 | 298.1–312.9 | 2.4 | 0.99 | 0.629 |
| spawn_work-256 | next | 2 independent_owned | 192 | 3370.81 | 5619.05 | 493.4 | 365.3–612.0 | 26.0 | 1.96 | 0.389 |
| spawn_work-256 | next | 2 shared_immutable_arc | 192 | 3338.37 | 5533.35 | 507.5 | 381.5–618.4 | 24.6 | 1.98 | 0.378 |
| spawn_work-256 | next | 4 independent_owned | 192 | 4508.29 | 5503.06 | 769.5 | 753.1–784.7 | 2.1 | 3.22 | 0.250 |
| spawn_work-256 | next | 4 shared_immutable_arc | 192 | 4893.65 | 5720.16 | 749.1 | 725.5–766.7 | 2.9 | 3.22 | 0.256 |
| spawn_work-256 | fold_decide | 1 single_owned | 1740 | 163.47 | 246.02 | 5703.1 | 5584.1–5768.5 | 1.8 | 0.97 | 0.305 |
| spawn_work-256 | fold_decide | 2 independent_owned | 1740 | 168.49 | 291.64 | 9974.3 | 7679.8–12092.8 | 22.8 | 1.95 | 0.174 |
| spawn_work-256 | fold_decide | 2 shared_immutable_arc | 1740 | 163.67 | 212.05 | 11648.8 | 11582.3–11704.2 | 0.5 | 1.93 | 0.149 |
| spawn_work-256 | fold_decide | 4 independent_owned | 1740 | 228.68 | 310.94 | 15362.3 | 14900.0–15903.6 | 3.3 | 3.28 | 0.113 |
| spawn_work-256 | fold_decide | 4 shared_immutable_arc | 1740 | 229.07 | 308.51 | 15819.4 | 15470.0–16086.4 | 2.0 | 3.38 | 0.110 |
| verify-256 | next | 1 single_owned | 192 | 3356.04 | 3924.96 | 292.8 | 289.0–295.1 | 1.1 | 0.98 | 0.656 |
| verify-256 | next | 2 independent_owned | 192 | 3361.99 | 5608.43 | 499.8 | 375.4–606.7 | 24.7 | 1.98 | 0.384 |
| verify-256 | next | 2 shared_immutable_arc | 192 | 3224.04 | 3561.62 | 609.8 | 599.8–630.6 | 2.9 | 1.97 | 0.315 |
| verify-256 | next | 4 independent_owned | 192 | 4224.34 | 5604.88 | 769.0 | 732.6–799.9 | 4.5 | 3.24 | 0.250 |
| verify-256 | next | 4 shared_immutable_arc | 192 | 3893.08 | 5339.49 | 793.0 | 784.1–808.9 | 1.7 | 3.23 | 0.242 |
| verify-256 | fold_decide | 1 single_owned | 1812 | 158.97 | 206.57 | 6087.1 | 6018.8–6127.8 | 1.0 | 0.98 | 0.298 |
| verify-256 | fold_decide | 2 independent_owned | 1812 | 163.84 | 284.65 | 10081.0 | 7738.3–12041.6 | 22.8 | 1.94 | 0.180 |
| verify-256 | fold_decide | 2 shared_immutable_arc | 1812 | 158.71 | 205.05 | 12025.8 | 11768.4–12194.7 | 1.9 | 1.95 | 0.151 |
| verify-256 | fold_decide | 4 independent_owned | 1812 | 212.88 | 289.63 | 15600.3 | 15225.1–15858.4 | 2.1 | 3.26 | 0.116 |
| verify-256 | fold_decide | 4 shared_immutable_arc | 1812 | 207.06 | 274.54 | 16515.8 | 16333.9–16657.2 | 1.0 | 3.28 | 0.110 |
| blocked_provider-256 | next | 1 single_owned | 192 | 3337.95 | 3869.56 | 293.4 | 289.3–301.9 | 2.5 | 0.99 | 0.654 |
| blocked_provider-256 | next | 2 independent_owned | 192 | 5124.38 | 5623.91 | 434.8 | 379.3–611.3 | 29.2 | 1.98 | 0.442 |
| blocked_provider-256 | next | 2 shared_immutable_arc | 192 | 3222.98 | 3648.80 | 605.5 | 596.0–623.6 | 2.6 | 1.95 | 0.317 |
| blocked_provider-256 | next | 4 independent_owned | 192 | 4813.14 | 5791.00 | 748.5 | 725.2–775.4 | 3.4 | 3.25 | 0.257 |
| blocked_provider-256 | next | 4 shared_immutable_arc | 192 | 4533.65 | 5694.73 | 750.4 | 731.5–774.4 | 2.9 | 3.23 | 0.256 |
| blocked_provider-256 | fold_decide | 1 single_owned | 1212 | 165.85 | 219.40 | 5605.7 | 5203.7–5985.6 | 7.0 | 0.97 | 0.216 |
| blocked_provider-256 | fold_decide | 2 independent_owned | 1212 | 231.50 | 302.08 | 9039.9 | 7920.5–12366.3 | 26.9 | 1.97 | 0.134 |
| blocked_provider-256 | fold_decide | 2 shared_immutable_arc | 1212 | 156.99 | 198.58 | 12055.6 | 11687.9–12465.6 | 3.2 | 1.94 | 0.101 |
| blocked_provider-256 | fold_decide | 4 independent_owned | 1212 | 210.96 | 286.17 | 16131.3 | 16015.0–16338.3 | 1.1 | 3.21 | 0.075 |
| blocked_provider-256 | fold_decide | 4 shared_immutable_arc | 1212 | 214.72 | 296.07 | 15832.1 | 15473.4–16355.1 | 2.9 | 3.28 | 0.077 |
| aborted-256 | next | 1 single_owned | 192 | 3236.84 | 3603.12 | 307.8 | 299.7–314.2 | 2.4 | 0.99 | 0.624 |
| aborted-256 | next | 2 independent_owned | 192 | 3347.49 | 5316.67 | 511.9 | 400.7–609.6 | 21.3 | 1.96 | 0.375 |
| aborted-256 | next | 2 shared_immutable_arc | 192 | 3186.84 | 3548.97 | 623.7 | 610.5–649.8 | 3.5 | 1.98 | 0.308 |
| aborted-256 | next | 4 independent_owned | 192 | 4086.81 | 5408.75 | 781.3 | 763.2–797.4 | 2.2 | 3.25 | 0.246 |
| aborted-256 | next | 4 shared_immutable_arc | 192 | 4128.30 | 5612.43 | 764.1 | 728.6–796.6 | 4.5 | 3.20 | 0.251 |
| aborted-256 | fold_decide | 1 single_owned | 2952 | 98.87 | 135.55 | 9759.0 | 9576.7–10033.5 | 2.5 | 0.98 | 0.302 |
| aborted-256 | fold_decide | 2 independent_owned | 2952 | 136.46 | 194.80 | 14772.6 | 13115.2–19312.6 | 23.1 | 1.99 | 0.200 |
| aborted-256 | fold_decide | 2 shared_immutable_arc | 2952 | 97.89 | 163.62 | 17472.3 | 13763.0–20967.6 | 21.0 | 1.96 | 0.169 |
| aborted-256 | fold_decide | 4 independent_owned | 2952 | 125.00 | 168.58 | 27166.2 | 26661.5–27530.8 | 1.7 | 3.31 | 0.109 |
| aborted-256 | fold_decide | 4 shared_immutable_arc | 2952 | 123.73 | 161.79 | 28223.9 | 27648.2–28881.5 | 2.2 | 3.32 | 0.105 |
| advance_spec-2048 | next | 1 single_owned | 192 | 23972.24 | 26033.36 | 41.6 | 40.9–41.9 | 1.4 | 1.00 | 4.620 |
| advance_spec-2048 | next | 2 independent_owned | 192 | 23439.88 | 25770.59 | 84.4 | 84.0–84.8 | 0.5 | 1.99 | 2.275 |
| advance_spec-2048 | next | 2 shared_immutable_arc | 192 | 23041.44 | 25130.03 | 85.0 | 83.4–85.9 | 1.7 | 1.97 | 2.258 |
| advance_spec-2048 | next | 4 independent_owned | 192 | 34681.62 | 40097.63 | 104.9 | 103.2–106.6 | 1.6 | 3.23 | 1.829 |
| advance_spec-2048 | next | 4 shared_immutable_arc | 192 | 28509.67 | 39408.21 | 104.8 | 104.2–105.7 | 0.7 | 3.24 | 1.831 |
| advance_spec-2048 | fold_decide | 1 single_owned | 240 | 890.19 | 1055.90 | 1081.7 | 1048.2–1133.9 | 4.2 | 0.96 | 0.222 |
| advance_spec-2048 | fold_decide | 2 independent_owned | 240 | 889.94 | 1352.49 | 1971.2 | 1537.0–2371.9 | 21.8 | 1.93 | 0.122 |
| advance_spec-2048 | fold_decide | 2 shared_immutable_arc | 240 | 882.51 | 980.72 | 2192.6 | 2153.2–2217.4 | 1.6 | 1.92 | 0.109 |
| advance_spec-2048 | fold_decide | 4 independent_owned | 240 | 1132.85 | 1354.08 | 3131.8 | 3033.9–3339.4 | 5.6 | 3.30 | 0.077 |
| advance_spec-2048 | fold_decide | 4 shared_immutable_arc | 240 | 1170.80 | 1473.90 | 2990.0 | 2877.4–3136.5 | 4.4 | 3.31 | 0.080 |
| render_plan-2048 | next | 1 single_owned | 192 | 24201.08 | 26108.21 | 41.1 | 40.4–41.7 | 1.5 | 1.00 | 4.670 |
| render_plan-2048 | next | 2 independent_owned | 192 | 24082.22 | 25616.53 | 82.5 | 80.7–83.8 | 1.9 | 1.98 | 2.328 |
| render_plan-2048 | next | 2 shared_immutable_arc | 192 | 24031.57 | 25463.72 | 82.7 | 81.3–83.7 | 1.5 | 1.98 | 2.320 |
| render_plan-2048 | next | 4 independent_owned | 192 | 37781.46 | 40579.64 | 103.2 | 100.8–105.9 | 2.5 | 3.48 | 1.860 |
| render_plan-2048 | next | 4 shared_immutable_arc | 192 | 37485.97 | 40146.63 | 103.5 | 102.7–104.5 | 0.9 | 3.48 | 1.855 |
| render_plan-2048 | fold_decide | 1 single_owned | 228 | 894.22 | 1031.32 | 1099.8 | 1064.5–1125.4 | 2.9 | 0.98 | 0.207 |
| render_plan-2048 | fold_decide | 2 independent_owned | 228 | 1382.51 | 1533.82 | 1431.1 | 1410.4–1445.7 | 1.3 | 1.96 | 0.159 |
| render_plan-2048 | fold_decide | 2 shared_immutable_arc | 228 | 1377.03 | 1513.71 | 1445.4 | 1415.2–1469.5 | 1.9 | 1.96 | 0.158 |
| render_plan-2048 | fold_decide | 4 independent_owned | 228 | 1338.28 | 1589.83 | 2545.9 | 2080.4–2876.8 | 17.4 | 3.88 | 0.090 |
| render_plan-2048 | fold_decide | 4 shared_immutable_arc | 228 | 1377.41 | 1562.36 | 2860.6 | 2782.4–2906.0 | 2.4 | 3.90 | 0.080 |
| spawn_work-2048 | next | 1 single_owned | 192 | 23883.62 | 25485.30 | 41.7 | 41.4–42.0 | 0.7 | 1.00 | 4.603 |
| spawn_work-2048 | next | 2 independent_owned | 192 | 37716.77 | 40191.24 | 59.3 | 51.4–83.1 | 28.9 | 1.99 | 3.237 |
| spawn_work-2048 | next | 2 shared_immutable_arc | 192 | 24088.87 | 38903.79 | 70.1 | 52.6–85.5 | 24.9 | 1.99 | 2.738 |
| spawn_work-2048 | next | 4 independent_owned | 192 | 37855.90 | 40208.76 | 104.4 | 102.9–107.0 | 2.1 | 3.95 | 1.839 |
| spawn_work-2048 | next | 4 shared_immutable_arc | 192 | 37763.42 | 39297.64 | 105.6 | 104.2–106.5 | 1.1 | 3.96 | 1.819 |
| spawn_work-2048 | fold_decide | 1 single_owned | 264 | 922.82 | 1092.68 | 1067.6 | 1031.7–1107.2 | 3.5 | 0.97 | 0.247 |
| spawn_work-2048 | fold_decide | 2 independent_owned | 264 | 1342.68 | 1566.33 | 1587.4 | 1423.7–2045.4 | 21.8 | 1.98 | 0.166 |
| spawn_work-2048 | fold_decide | 2 shared_immutable_arc | 264 | 1303.15 | 1441.71 | 1628.4 | 1446.5–2067.6 | 20.6 | 1.94 | 0.162 |
| spawn_work-2048 | fold_decide | 4 independent_owned | 264 | 1384.22 | 1557.69 | 2808.4 | 2778.7–2834.6 | 1.0 | 3.87 | 0.094 |
| spawn_work-2048 | fold_decide | 4 shared_immutable_arc | 264 | 1346.44 | 1472.32 | 2881.6 | 2761.3–2953.1 | 3.7 | 3.91 | 0.092 |
| verify-2048 | next | 1 single_owned | 192 | 24472.45 | 26592.45 | 40.5 | 40.0–41.3 | 1.7 | 1.00 | 4.742 |
| verify-2048 | next | 2 independent_owned | 192 | 38973.53 | 40854.39 | 51.3 | 50.9–51.9 | 1.0 | 2.00 | 3.741 |
| verify-2048 | next | 2 shared_immutable_arc | 192 | 37753.96 | 40196.96 | 58.8 | 50.9–81.5 | 28.1 | 1.99 | 3.267 |
| verify-2048 | next | 4 independent_owned | 192 | 38678.62 | 40486.73 | 102.5 | 101.6–103.9 | 1.1 | 3.95 | 1.872 |
| verify-2048 | next | 4 shared_immutable_arc | 192 | 38393.63 | 40490.23 | 102.4 | 100.3–103.9 | 1.8 | 3.94 | 1.876 |
| verify-2048 | fold_decide | 1 single_owned | 192 | 905.24 | 1025.43 | 1093.7 | 1061.2–1122.4 | 2.8 | 0.96 | 0.176 |
| verify-2048 | fold_decide | 2 independent_owned | 192 | 931.75 | 1441.66 | 1852.9 | 1460.2–2149.5 | 20.5 | 1.95 | 0.104 |
| verify-2048 | fold_decide | 2 shared_immutable_arc | 192 | 895.38 | 1087.15 | 2146.7 | 2068.8–2194.5 | 3.2 | 1.90 | 0.089 |
| verify-2048 | fold_decide | 4 independent_owned | 192 | 1355.57 | 1479.28 | 2876.0 | 2825.6–2938.1 | 2.0 | 3.89 | 0.067 |
| verify-2048 | fold_decide | 4 shared_immutable_arc | 192 | 1381.88 | 1485.98 | 2825.3 | 2773.4–2861.7 | 1.6 | 3.86 | 0.068 |
| blocked_provider-2048 | next | 1 single_owned | 192 | 23556.81 | 25480.33 | 42.2 | 41.9–42.6 | 0.9 | 1.00 | 4.554 |
| blocked_provider-2048 | next | 2 independent_owned | 192 | 37511.68 | 39758.56 | 56.4 | 52.2–66.2 | 13.9 | 2.00 | 3.404 |
| blocked_provider-2048 | next | 2 shared_immutable_arc | 192 | 24637.64 | 38816.99 | 68.9 | 52.6–82.7 | 23.2 | 1.98 | 2.787 |
| blocked_provider-2048 | next | 4 independent_owned | 192 | 38318.18 | 39971.42 | 103.6 | 102.6–104.4 | 0.9 | 3.96 | 1.854 |
| blocked_provider-2048 | next | 4 shared_immutable_arc | 192 | 38439.49 | 41972.94 | 102.3 | 100.7–103.6 | 1.5 | 3.95 | 1.877 |
| blocked_provider-2048 | fold_decide | 1 single_owned | 228 | 908.65 | 1342.87 | 1027.4 | 954.1–1104.8 | 7.3 | 0.98 | 0.222 |
| blocked_provider-2048 | fold_decide | 2 independent_owned | 228 | 895.37 | 1263.83 | 2068.0 | 1843.8–2202.4 | 9.9 | 1.88 | 0.110 |
| blocked_provider-2048 | fold_decide | 2 shared_immutable_arc | 228 | 895.61 | 1201.01 | 2089.9 | 1962.9–2188.2 | 5.6 | 1.89 | 0.109 |
| blocked_provider-2048 | fold_decide | 4 independent_owned | 228 | 1315.15 | 1471.50 | 2981.8 | 2936.7–3047.5 | 1.9 | 3.90 | 0.076 |
| blocked_provider-2048 | fold_decide | 4 shared_immutable_arc | 228 | 1342.86 | 1784.20 | 2615.5 | 2476.3–2816.8 | 6.7 | 3.60 | 0.087 |
| aborted-2048 | next | 1 single_owned | 192 | 24058.42 | 27068.72 | 41.1 | 40.1–42.0 | 2.3 | 1.00 | 4.672 |
| aborted-2048 | next | 2 independent_owned | 192 | 38125.76 | 40495.66 | 52.1 | 50.4–53.5 | 3.0 | 2.00 | 3.688 |
| aborted-2048 | next | 2 shared_immutable_arc | 192 | 37070.28 | 40174.67 | 57.4 | 48.0–80.2 | 28.8 | 1.99 | 3.344 |
| aborted-2048 | next | 4 independent_owned | 192 | 37789.56 | 40040.44 | 104.2 | 103.0–106.0 | 1.5 | 3.94 | 1.843 |
| aborted-2048 | next | 4 shared_immutable_arc | 192 | 37584.90 | 39718.73 | 105.0 | 103.4–106.7 | 1.6 | 3.94 | 1.829 |
| aborted-2048 | fold_decide | 1 single_owned | 288 | 796.96 | 880.04 | 1244.3 | 1222.8–1272.0 | 2.0 | 0.98 | 0.231 |
| aborted-2048 | fold_decide | 2 independent_owned | 288 | 850.63 | 1242.47 | 2061.1 | 1696.7–2378.9 | 17.1 | 1.89 | 0.140 |
| aborted-2048 | fold_decide | 2 shared_immutable_arc | 288 | 786.86 | 881.65 | 2482.8 | 2365.0–2562.5 | 4.3 | 1.92 | 0.116 |
| aborted-2048 | fold_decide | 4 independent_owned | 288 | 1184.20 | 1585.77 | 3090.4 | 2960.8–3244.2 | 4.6 | 3.64 | 0.093 |
| aborted-2048 | fold_decide | 4 shared_immutable_arc | 288 | 1207.58 | 1376.20 | 3160.4 | 3079.1–3235.0 | 2.5 | 3.79 | 0.091 |

## 관측 자원 및 재현

Across 540 measured batches: 309,600 calls; measured batch wall sum 114.81 s; process CPU sum 239.48 s; cumulative process peak RSS 70.6 MiB. Warmup, checks, build and analysis are extra.

재현 절차는 [하네스 안내](harness/README.md)를 따른다. 실행 당시 사용자 요청과 실험자가 정한 방법은 [요청 및 실행 프롬프트](PROMPT.md)에 구분해 남겼다.

- [summary.csv](evidence/summary.csv) / [summary.json](evidence/summary.json): 180개 조건, 3회 배치의 pooled p50/p95, 처리량, 반복 변동, CPU·RSS.
- [batches.csv](evidence/batches.csv): 540개 배치의 호출 수·벽시계·CPU·누적 RSS·배치별 백분위. 배치 백분위만으로 pooled p50/p95를 정확히 복원할 수는 없다.
- [core-tests.log](evidence/core-tests.log): 기존 core 단위 테스트 62개 통과 기록. 실행기 절대 경로가 있는 빌드 진행 행만 공개본에서 제외했다.
- [correctness.jsonl](evidence/correctness.jsonl) / [bench-correctness.jsonl](evidence/bench-correctness.jsonl): release 사전 검사와 측정 실행 직전 검사.
- [source-preservation.json](evidence/source-preservation.json): 원본 추적 파일 2,090개 SHA-256·Git 상태 보존 검사 기록.
- [raw-artifact.json](evidence/raw-artifact.json): 개별 표본 원시 파일과 전달한 ZIP의 파일명·크기·SHA-256. 개인 다운로드 주소와 개별 표본은 커밋하지 않았다.

원래 실행은 저장소 밖의 별도 하네스와 빌드 출력으로 수행했다. 이 문서 PR은 그 뒤의 게시 작업이다. 측정 SHA를 최신 코드의 측정으로 다시 표시하지 않는다.

## 한계

- Synthetic cost-heavy ledgers with six selected states do not characterize all graph/review/rework/large-payload patterns.
- No old Python implementation comparison, Rust optimization, GIL/PyO3 migration, end-to-end CLI/Git/store contention, production musl performance or user Mac performance claim.
- Only 3 batches per condition; shared VM scheduling and CPU throttling can affect tail latency and scaling. Short batches are a bounded first baseline, not a sustained capacity study.
- CPU and memory figures are process observations, not isolated core resource attribution. Input storage for both targets is present in the same process.
- Correctness equality is checked on every timed output as well as before timing; throughput therefore includes that harness overhead.

## 해석과 게시 범위

이 결과는 기존 구현의 기준 성능이다. Python과 Rust의 동일 알고리즘 비교나 최적화 전후 비교를 수행하지 않았다. `next()`와 `fold().decide()`의 차이는 파싱·검증·할당/해제를 포함하는 범위의 차이이며 알고리즘 변경으로 얻은 배속이 아니다.

예상 판정은 Rust 호출 전에 기존 Python fixture builder를 이용해 명시했다. 다만 builder와 기대값은 저장소의 계약·예제를 바탕으로 했고, `next`·`decide_read`·`column`은 구현을 공유하므로 완전히 독립된 참조 구현이나 형식적 증명은 아니다. fixture의 공통 누락을 검출하지 못할 수 있다. 유효 입력 18개와 손상 음성 대조 3개, 기존 core 단위 테스트의 범위로 읽는다.

설계 연결: §4.3 INV-1·INV-2, §5 ledger 읽기/체인, §6 Decision. 설계·제품 동작·기본값·워크플로를 바꾸지 않는다. 게시 시 로컬 문서/하네스 검증과 자동 CI 상태는 원래 실험 결과와 별개로 기록한다.

## 게시 전 로컬 검증

- 공개용 `run.sh --check`: 새 외부 디렉터리에서 release 빌드 및 18개 입력·2,709개 명시적 검사 통과. 전체 성능 측정은 재실행하지 않았다.
- 공개 generator가 만든 18개 manifest의 이름·기록 수·바이트 수·SHA-256·예상값은 보관한 실험 manifest와 일치했다.
- 공개 분석기를 기존 원시 표본에 적용하여 180개 조건의 통계를 재생성했고, 공개 CSV/JSON과 값이 일치했다.
- Rust 하네스 본문은 측정본과 바이트가 같다. 제품 소스·기존 테스트·워크플로는 측정 SHA와 비교해 변경하지 않았다.
- Python 구문, JSON/JSONL 파싱, 상대 문서 링크, shell 구문, diff 공백 검사 및 공개 경로·비밀 패턴 검사를 수행했다.
- 위의 62개 core 단위 테스트 기록은 원래 측정의 사전 검증이다. 문서 게시를 위해 다시 실행한 테스트로 표시하지 않는다. 자동 GitHub CI 상태는 PR에서 별도로 확인한다.
