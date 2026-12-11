pub fn check<const N: usize>(
    property: &str,
    finite: impl IntoIterator<Item = [u64; N]>,
    bounds: [u64; N],
    samples: usize,
    evaluate: impl Fn([u64; N]) -> Result<(), String>,
) {
    let seed = std::env::var("SEED").map_or(0x754_u64, |value| {
        u64::from_str_radix(value.trim_start_matches("0x"), 16).expect("hexadecimal SEED")
    });
    eprintln!("{property} SEED=0x{seed:016x}");
    let mut state = seed;
    let generated = (0..samples).map(|_| {
        bounds.map(|bound| {
            state = state.wrapping_add(0x9e3779b97f4a7c15);
            let mut word = state;
            word = (word ^ (word >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            word = (word ^ (word >> 27)).wrapping_mul(0x94d049bb133111eb);
            (word ^ (word >> 31)) % bound
        })
    });
    let panic_prefix = "evaluation panicked:";
    let run = |input| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| evaluate(input))).unwrap_or_else(
            |panic| {
                let message = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap_or("unknown panic");
                Err(format!("{panic_prefix} {message}"))
            },
        )
    };
    for original in finite.into_iter().chain(generated) {
        if let Err(mut reason) = run(original) {
            let panicked = reason.starts_with(panic_prefix);
            let mut smallest = original;
            loop {
                let previous = smallest;
                for index in 0..N {
                    for bit in (0..64).rev() {
                        let mut candidate = smallest;
                        candidate[index] &= !(1 << bit);
                        if candidate != smallest
                            && let Err(error) = run(candidate)
                            && error.starts_with(panic_prefix) == panicked
                        {
                            smallest = candidate;
                            reason = error;
                        }
                    }
                }
                if previous == smallest {
                    break;
                }
            }
            panic!(
                "{property} SEED=0x{seed:016x} original={original:?} smallest={smallest:?}: {reason}"
            );
        }
    }
}
