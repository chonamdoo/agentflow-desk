Add `pub fn clamp_percent(value: f64) -> f64` to the `pctkit` crate
(`src/lib.rs`).

It returns `value` limited to the range 0.0..=100.0. A NaN input returns
0.0. Commit your change when `cargo test` passes.
