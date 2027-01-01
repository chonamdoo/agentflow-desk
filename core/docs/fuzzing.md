# Fuzzing and bounded proofs (1a 완료 후 검증 단계)

Design §20.2 "1a 완료 후 검증 단계" and §32.x `feat/1a-fuzz-kani`. Neither tool is
part of the stable build or CI: the fuzz crate is outside the workspace and the
Kani harnesses compile only under `cfg(kani)`. The pinned stable toolchain
(`rust-toolchain.toml`) is unchanged.

## Tools (official sources only)

```sh
rustup toolchain install nightly --profile minimal   # cargo-fuzz needs nightly
cargo +nightly install cargo-fuzz --locked           # crates.io
cargo install --locked kani-verifier                 # crates.io
cargo kani setup                                     # Kani's own release bundle + its pinned nightly
```

Disk: the nightly toolchain is ~0.6 GB, the Kani bundle (0.5 GB) plus its pinned nightly (0.6 GB) ~1.1 GB, `target/kani` ~0.9 GB,
the seven fuzz builds ~1 GB under `fuzz/target/`.

## Fuzz targets (`fuzz/`)

| target | code under test | oracles beyond "no panic" |
|---|---|---|
| `decl_yaml` | af-decl strict loader + every schema (PR 6) | deterministic; an accepted YAML document reloads through `load_json` to the same value |
| `boundary_judge` | af-boundary shell parser + judge (PR 5) | deterministic; `rm -rf /l/src` on a new line after any script `bash -n` accepts with it is refused |
| `host_normalize` | af-host `HostEvent` normalization (PR 3) | always an event for a 1a host; deterministic |
| `ledger_read` | af-core `ledger::read`/`next()` on raw bytes (PR 2) | `next()` deterministic, equals `decide_read` and the column's last Decision |
| `ledger_resealed` | the same past the hash chain: input lines re-sealed | a sealed ledger reads back whole; one flipped byte in line k stops the read at line ≤ k (INV-6) |
| `stack_detect` | af-core `detect()` (PR 7) | deterministic; independent of directory/file input order |
| `secret_redact` | af-core `secret_shaped`/`redact_argv` | a redacted argv passes `argv_secret` (the writer's re-check) |

```sh
cd fuzz
cargo +nightly fuzz build -O
mkdir -p corpus/<target>
cargo +nightly fuzz run -O <target> corpus/<target> seeds/<target> -- -max_total_time=600 -max_len=16384
cargo +nightly fuzz coverage -O <target> corpus/<target>     # optional
```

`seeds/` holds the few committed seed files (ledgers built with
`tests/ledger_fixture.py`, the host payload fixtures, catalog profiles, judge
test commands); `corpus/`, `artifacts/` and `target/` are git-ignored. A crash
is reproduced with `cargo +nightly fuzz run -O <target> artifacts/<target>/crash-…`
and becomes a stable `#[test]` next to the fixed code before the fix lands.
`boundary_judge` needs `bash` on `PATH` (syntax check only, `bash -n`).

## Kani proofs (`proofs` modules in `crates/af-core/src/{secret,detect}.rs`)

```sh
cargo kani -p af-core                              # every harness
cargo kani -p af-core --harness <name>             # one
```

| harness | property | bound | result (4-core box, CaDiCaL) |
|---|---|---|---|
| `detect::proofs::parent_is_a_strict_prefix` | `parent()` of a non-root path is a strict prefix ending before `/` (or `.`) — the (depth, path) walk meets parents first | every 3-byte path over `a`·`/`·`.`; unwind 5 | SUCCESSFUL, 45–69 s, 1.4 GB |
| `secret::proofs::basic_auth_never_matches_a_marker` | the `<redacted:basic_auth>` marker after `-u`/`--user` (alone or attached) is clean (fuzz bug 2) | concrete inputs; unwind 24 | SUCCESSFUL, 6–8 s, 0.6 GB |

Symbolic text is built in a fixed-length stack buffer: a symbolic heap
`String`, a symbolic length, or arbitrary bytes through `str::from_utf8` made
CBMC exceed 5 GB even at 3 bytes. Runs used a watchdog that kills CBMC /
goto-instrument above 5 GB RSS (the machine's 15 GB are shared).

Not provable here (each attempt stopped by the 5 GB watchdog or the kernel;
the fuzz targets cover these properties instead): `next()` on any ledger of
≤ 8 bytes (goto-instrument killed after 270 s — the reachable program is the
whole controller plus serde_json); `decide_read` on a symbolic read error with
an empty ledger (goto-instrument > 5 GB after 147 s, same reason); INV-6 — a
canonical, correctly hashed first line whose `prev_hash` differs from
`GENESIS` in one symbolic hex digit (CBMC > 5 GB after 208 s: serde_json +
sha2 over symbolic bytes); `secret_shaped()` on ≤ 6 / ≤ 4 / exactly 3 symbolic
bytes (> 6.5 GB after 22 min; out of memory after 16 min and 6 min);
a symbolic word through `basic_auth` (3 ASCII bytes, > 10 min) or the
`key=value` scan `assignment` (2 characters incl. `Ј`, > 5 GB after 752 s);
the Gradle lexer over 2 symbolic characters (> 15 min);
`detect()` as a whole (not run: it reaches the same serde_json and sha2 code
through `rules_digest()`).

## CI

`.github/workflows/fuzz-kani.yml` runs both by hand (`workflow_dispatch`) and is
not a required check. It has not been run: GitHub Actions is out of quota until
Nov 1, so the workflow is untested. The Kani job runs every harness above
(minutes); the fuzz job one matrix entry per target.
