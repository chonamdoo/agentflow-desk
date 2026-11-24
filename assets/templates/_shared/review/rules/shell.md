# Shell Script Review Rules

Focus on POSIX portability, quoting/injection safety, error handling, and safe path/process cleanup.

- **Quoting & command injection**: Flag unquoted `$var` expansions (word-splitting/globbing), `eval` on untrusted input, and `rm -rf` on possibly empty or unvalidated variables (always quote and guard `"${var:?}"`).
- **Error propagation**: Check missing `set -eu` / `set -euo pipefail`, unchecked command failures inside pipelines or subshells, and `cd` without `|| exit 1`.
- **Flag injection & symlinks**: Use `--` before variable path arguments (`cp -- "$src" "$dst"`, `rm -f -- "$path"`) and avoid predictable `/tmp` filenames without `mktemp`.
- **Process cleanup**: Flag `pkill -f` patterns that can match the running script itself and background jobs left orphaned on signal exit without `trap`.
