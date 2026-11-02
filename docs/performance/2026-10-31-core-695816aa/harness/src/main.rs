use std::{fs, hint::black_box, sync::{Arc, Barrier}, thread, time::Instant};
use af_core::{Decision, ledger::{self, Record}, next};
use serde_json::{Value, json};

#[derive(Clone)]
struct Input { bytes: Vec<u8>, records: Vec<Record>, run: String, expected: Decision }
#[derive(Clone, Copy)]
enum Target { Next, Fold }
impl Target {
    fn name(self) -> &'static str { match self { Self::Next => "next", Self::Fold => "fold_decide" } }
    #[inline(never)]
    fn call(self, input: &Input) -> Decision {
        match self {
            Self::Next => next::next(black_box(&input.bytes), black_box(&input.run)),
            Self::Fold => next::fold(black_box(&input.records)).decide(),
        }
    }
}
fn usage() -> (f64, i64) {
    let mut r = std::mem::MaybeUninit::<libc::rusage>::uninit();
    assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, r.as_mut_ptr()) }, 0);
    let r = unsafe { r.assume_init() };
    ((r.ru_utime.tv_sec + r.ru_stime.tv_sec) as f64 + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) as f64 / 1e6, r.ru_maxrss)
}
fn load() -> Vec<(Value, Arc<Input>)> {
    let manifest: Vec<Value> = serde_json::from_slice(&fs::read("inputs/manifest.json").unwrap()).unwrap();
    manifest.into_iter().map(|m| {
        let bytes = fs::read(m["path"].as_str().unwrap()).unwrap();
        assert_eq!(ledger::sha256_hex(&bytes), m["sha256"].as_str().unwrap());
        let run = m["run"].as_str().unwrap().to_owned();
        let read = ledger::read(&bytes, &run);
        assert_eq!(read.error, None, "{}", m["name"]);
        assert_eq!(read.ledger.records.len(), m["records"].as_u64().unwrap() as usize);
        let expected: Decision = serde_json::from_value(m["expected"].clone()).unwrap();
        let input = Arc::new(Input { bytes, records: read.ledger.records, run, expected });
        (m, input)
    }).collect()
}
fn check(inputs: &[(Value, Arc<Input>)]) {
    let mut checks = 0;
    for (m, input) in inputs {
        for _ in 0..10 {
            assert_eq!(Target::Next.call(input), input.expected, "{}", m["name"]);
            assert_eq!(Target::Fold.call(input), input.expected, "{}", m["name"]);
            checks += 2;
        }
        let read = ledger::read(&input.bytes, &input.run);
        assert_eq!(next::decide_read(&read), input.expected);
        assert_eq!(next::column(&input.records).last(), Some(&input.expected));
        checks += 2;
        for shared in [false, true] {
            thread::scope(|s| {
                let handles: Vec<_> = (0..4).map(|_| {
                    let x = if shared { Arc::clone(input) } else { Arc::new((**input).clone()) };
                    s.spawn(move || {
                        for _ in 0..8 {
                            assert_eq!(Target::Next.call(&x), x.expected);
                            assert_eq!(Target::Fold.call(&x), x.expected);
                        }
                    })
                }).collect();
                for h in handles { h.join().unwrap(); }
            });
            checks += 4 * 8 * 2;
        }
        println!("{}", json!({"name":m["name"],"status":"pass","expected":m["expected"],"sha256":m["sha256"],"records":input.records.len()}));
    }
    // Negative controls are correctness-only, never timing workloads.
    let base = &inputs[0].1;
    for bytes in [Vec::new(), base.bytes[..base.bytes.len()-1].to_vec(), b"not json\n".to_vec()] {
        let r = ledger::read(&bytes, &base.run);
        assert!(r.error.is_some());
        let expected = Decision::Blocked(af_core::Blocked::LedgerCorrupt);
        assert_eq!(next::next(&bytes, &base.run), expected);
        assert_eq!(next::decide_read(&r), expected);
        checks += 3;
    }
    println!("{}", json!({"summary":"correctness passed","workloads":inputs.len(),"assertions":checks,"negative_controls":3}));
}
fn main() {
    let inputs = load();
    if std::env::args().any(|a| a == "--check") { check(&inputs); return; }
    // Correctness is mandatory before every measurement execution too.
    check(&inputs);
    let mut raw = fs::File::create("results/raw.jsonl").unwrap();
    use std::io::Write;
    for (m, input) in &inputs {
        for target in [Target::Next, Target::Fold] {
            // Calibrate once per workload/target; same TOTAL calls in all thread modes.
            let t = Instant::now();
            for _ in 0..8 { black_box(target.call(input)); }
            let ns = t.elapsed().as_nanos() as f64 / 8.0;
            let total = ((100_000_000.0 / ns).ceil() as usize).clamp(64, 8192).div_ceil(4) * 4;
            for round in 0..3 {
                let modes: Vec<_> = if round % 2 == 0 { vec![(1,false),(2,false),(2,true),(4,false),(4,true)] } else { vec![(4,true),(4,false),(2,true),(2,false),(1,false)] };
                for (threads, shared) in modes {
                    let ready = Arc::new(Barrier::new(threads + 1));
                    let barrier = Arc::new(Barrier::new(threads + 1));
                    let done = Arc::new(Barrier::new(threads + 1));
                    let mut handles = vec![];
                    for _ in 0..threads {
                        // Allocation, input copies and Arc clone are outside measured region.
                        let x = if shared { Arc::clone(input) } else { Arc::new((**input).clone()) };
                        let r = ready.clone(); let b = barrier.clone(); let d = done.clone();
                        handles.push(thread::spawn(move || {
                            let mut samples = Vec::with_capacity(total/threads);
                            for _ in 0..4 { black_box(target.call(&x)); }
                            r.wait();
                            b.wait();
                            for _ in 0..total/threads {
                                let start = Instant::now();
                                let result = target.call(&x);
                                let elapsed = start.elapsed().as_nanos() as u64;
                                // Request latency includes call and its temporary parse/fold state destruction.
                                // Output equality assertion, sample storage and Decision drop are outside
                                // request latency, but included in aggregate throughput wall time.
                                samples.push(elapsed);
                                assert_eq!(black_box(&result), &x.expected);
                            }
                            d.wait();
                            samples
                        }));
                    }
                    ready.wait();
                    let (cpu0, _) = usage();
                    let wall_start = Instant::now();
                    barrier.wait();
                    done.wait();
                    let wall_ns = wall_start.elapsed().as_nanos() as u64;
                    let (cpu1, peak_rss_kib) = usage();
                    let samples: Vec<u64> = handles.into_iter().flat_map(|h|h.join().unwrap()).collect();
                    let row = json!({"name":m["name"],"state":m["state"],"records":m["records"],"input_bytes":m["bytes"],"sha256":m["sha256"],"target":target.name(),"threads":threads,"mode":if threads==1 {"single_owned"} else if shared {"shared_immutable_arc"} else {"independent_owned"},"round":round,"calls":total,"wall_ns":wall_ns,"cpu_seconds":cpu1-cpu0,"process_peak_rss_kib":peak_rss_kib,"latency_ns":samples});
                    writeln!(raw,"{row}").unwrap(); raw.flush().unwrap();
                    eprintln!("{} {} {} threads shared={} round={} {:.1} calls/s",m["name"],target.name(),threads,shared,round,total as f64/(wall_ns as f64/1e9));
                }
            }
        }
    }
}
