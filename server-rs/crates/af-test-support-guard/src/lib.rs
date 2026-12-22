#[cfg(not(feature = "enabled-by-af-desk-server"))]
compile_error!(
    "af-desk-server tests must be built with test-support: add `--features test-support` (with `--workspace`: `--features af-desk-server/test-support`)"
);
