#![forbid(unsafe_code)]

#[cfg(not(feature = "enabled"))]
compile_error!("desk-gpui tests need `--features desk-gpui/test-support`");
