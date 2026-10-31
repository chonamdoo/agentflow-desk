#!/usr/bin/env bash
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "usage: bash run.sh MEASURED_CHECKOUT NEW_EXTERNAL_DIRECTORY [--check|--bench]" >&2
  exit 2
fi
mode="${3:---check}"
if [[ "$mode" != --check && "$mode" != --bench ]]; then
  echo "mode must be --check or --bench" >&2
  exit 2
fi
harness_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
measured_repo="$(git -C "$1" rev-parse --show-toplevel)"
expected_sha=695816aa1a5cb53537fc7bac7c18b5e83a8e769d
if [[ "$(git -C "$measured_repo" rev-parse HEAD)" != "$expected_sha" ]]; then
  echo "measured checkout must be at $expected_sha" >&2
  exit 2
fi
if [[ -n "$(git -C "$measured_repo" status --porcelain=v1 --untracked-files=no)" ]]; then
  echo "measured checkout must have no tracked changes" >&2
  exit 2
fi

# Refuse an existing output, or a location inside either source checkout.
python3 - "$harness_dir" "$measured_repo" "$2" <<'PY'
import json, pathlib, shutil, subprocess, sys
harness, repo, output = (pathlib.Path(x).resolve() for x in sys.argv[1:])
docs_repo = pathlib.Path(subprocess.check_output(
    ['git', '-C', str(harness), 'rev-parse', '--show-toplevel'], text=True).strip()).resolve()
if output.exists() or output.is_relative_to(repo) or output.is_relative_to(docs_repo):
    raise SystemExit('output must be a new directory outside both checkouts')
output.mkdir(parents=True)
(output / 'src').mkdir()
(output / 'results').mkdir()
for name in ['Cargo.lock', 'make_inputs.py', 'analyze.py', 'src/main.rs']:
    shutil.copyfile(harness / name, output / name)
manifest = (harness / 'Cargo.toml').read_text()
manifest = manifest.replace('path = "../../../../crates/af-core"',
                            'path = ' + json.dumps(str(repo / 'crates/af-core')))
(output / 'Cargo.toml').write_text(manifest)
PY
output_dir="$(cd -- "$2" && pwd)"
cd -- "$output_dir"
export CARGO_TARGET_DIR="$output_dir/target"
python3 make_inputs.py --repo "$measured_repo"
cargo +1.97.0 build --release --locked
./target/release/af-core-bench --check > results/correctness.jsonl
if [[ "$mode" == --bench ]]; then
  ./target/release/af-core-bench > results/bench-correctness.jsonl 2> results/progress.log
  python3 analyze.py
fi
echo "output: $output_dir"
