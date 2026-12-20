#!/bin/sh
set -eu
unset AF_DESK_DEV_HOOKS AF_VERIFY_PR AF_VERIFY_TASK AF_VERIFY_PROJECT AF_VERIFY_REQUIRED
unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

validate_project_config() {
  target_root="$1"
  node -e '
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const root = fs.realpathSync(path.resolve(process.argv[1]));
const fail = (msg) => {
  console.error("g7-hook-smoke FAIL: " + msg);
  process.exit(1);
};

const gitignore = fs.readFileSync(path.join(root, ".gitignore"), "utf8");
if (!gitignore.split(/\r?\n/).some((l) => l.trim() === ".claude/settings.local.json")) {
  fail(".gitignore must ignore .claude/settings.local.json");
}

const dotIgnore = fs.readFileSync(path.join(root, ".ignore"), "utf8");
if (!dotIgnore.split(/\r?\n/).some((l) => l.trim() === "app/apps/web/src/generated/")) {
  fail(".ignore must ignore app/apps/web/src/generated/");
}

const hookFile = path.join(root, "tools/claude-dev-hook.sh");
if (!fs.existsSync(hookFile)) {
  fail("missing tools/claude-dev-hook.sh");
}
const hookSrc = fs.readFileSync(hookFile, "utf8");
for (const forbidden of ["settings.local", "~/.claude", "run.done", "git add", "git commit", "sed -i", "--write"]) {
  if (hookSrc.includes(forbidden)) {
    fail("tools/claude-dev-hook.sh contains forbidden token: " + forbidden);
  }
}

const settingsRaw = fs.readFileSync(path.join(root, ".claude/settings.json"), "utf8");
let settings;
try {
  settings = JSON.parse(settingsRaw);
} catch (err) {
  fail(".claude/settings.json invalid JSON: " + err.message);
}

const deny = settings?.permissions?.deny;
if (!Array.isArray(deny) || deny.length === 0) {
  fail(".claude/settings.json permissions.deny must be a non-empty array");
}

const readPatterns = [];
const writePatterns = [];
const globToRegex = (glob) => {
  let re = "^";
  let i = 0;
  while (i < glob.length) {
    if (glob.slice(i, i + 3) === "**/") {
      re += "(?:.*/)?";
      i += 3;
    } else if (glob.slice(i, i + 2) === "**") {
      re += ".*";
      i += 2;
    } else if (glob[i] === "*") {
      re += "[^/]*";
      i += 1;
    } else {
      re += glob[i].replace(/[.+?^${}()|[\]\\]/g, "\\$&");
      i += 1;
    }
  }
  return new RegExp(re + "$");
};

for (const rule of deny) {
  const m = /^(Read|Edit|Write)\(\.\/([^)]+)\)$/.exec(String(rule));
  if (!m) {
    fail("deny rule must stay project-scoped with ./ prefix: " + rule);
  }
  if (rule.includes("settings.local") || rule.includes("~") || rule.includes("$HOME") || rule.includes(".ssh") || rule.includes("id_")) {
    fail("deny rule must not reference local overrides, home dir, or user secrets: " + rule);
  }
  const rx = globToRegex(m[2]);
  if (m[1] === "Read") readPatterns.push(rx);
  else writePatterns.push(rx);
}

const stopHooks = settings?.hooks?.Stop;
if (!Array.isArray(stopHooks) || stopHooks.length !== 1) {
  fail(".claude/settings.json hooks.Stop must have 1 group");
}
const hookEntry = stopHooks[0]?.hooks?.[0];
if (hookEntry?.type !== "command") {
  fail("Stop hook must be command type");
}
const cmd = String(hookEntry?.command || "");
if (!cmd.includes("tools/claude-dev-hook.sh") || !cmd.includes("CLAUDE_PROJECT_DIR")) {
  fail("unexpected Stop hook command: " + cmd);
}

const trackedRaw = execFileSync("git", ["-C", root, "ls-files", "-z"], { encoding: "utf8" });
const tracked = trackedRaw.split("\0").filter(Boolean);
if (tracked.length === 0) fail("no tracked files found via git ls-files");

let readBlocked = 0;
let nonGenWriteBlocked = 0;
let hasGenIndex = false;
let genIndexReadBlocked = false;
let genIndexWriteBlocked = false;

for (const rel of tracked) {
  const isReadBlocked = readPatterns.some((rx) => rx.test(rel));
  const isWriteBlocked = writePatterns.some((rx) => rx.test(rel));
  if (isReadBlocked) readBlocked += 1;
  if (isWriteBlocked && !rel.startsWith("app/apps/web/src/generated/")) {
    nonGenWriteBlocked += 1;
  }
  if (rel === "app/apps/web/src/generated/contracts/index.ts") {
    hasGenIndex = true;
    genIndexReadBlocked = isReadBlocked;
    genIndexWriteBlocked = isWriteBlocked;
  }
}

if (readBlocked !== 0) {
  fail("Read permissions.deny matched " + readBlocked + " tracked files");
}
if (nonGenWriteBlocked !== 0) {
  fail("Edit/Write permissions.deny matched " + nonGenWriteBlocked + " non-generated tracked source files");
}
if (hasGenIndex && (genIndexReadBlocked || !genIndexWriteBlocked)) {
  fail("generated contracts index.ts must remain readable and edit/write-denied");
}

console.log(
  "g7-config-scope PASS: hook=opt-in(AF_DESK_DEV_HOOKS=1) deny=project-scoped tracked_files=" +
    tracked.length +
    " read_blocked=0 non_gen_write_blocked=0"
);
' "$target_root"
}

validate_project_config "$REPO_ROOT"

if [ "${1:-}" = "--config-only" ]; then
  exit 0
fi

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-g7-smoke.XXXXXX")
trap 'rm -rf "$TMP_DIR"' EXIT

REPO_TMP="$TMP_DIR/repo"
git -C "$TMP_DIR" init -q "$REPO_TMP"
git -C "$REPO_TMP" config user.email "test@example.com"
git -C "$REPO_TMP" config user.name "Test"
mkdir -p "$REPO_TMP/.claude" "$REPO_TMP/tools" "$REPO_TMP/server-rs/src" "$REPO_TMP/app/apps/web/src/generated/contracts"
cp "$REPO_ROOT/.gitignore" "$REPO_TMP/.gitignore"
cp "$REPO_ROOT/.ignore" "$REPO_TMP/.ignore"
cp "$REPO_ROOT/.claude/settings.json" "$REPO_TMP/.claude/settings.json"
cp "$REPO_ROOT/tools/claude-dev-hook.sh" "$REPO_TMP/tools/claude-dev-hook.sh"
printf 'pub fn sample() {}\n' > "$REPO_TMP/server-rs/src/lib.rs"
printf 'pub fn moved() {}\n' > "$REPO_TMP/outside.rs"
printf '# server-rs\n' > "$REPO_TMP/server-rs/AGENTS.md"
printf 'export const v = 1;\n' > "$REPO_TMP/app/apps/web/src/generated/contracts/index.ts"
git -C "$REPO_TMP" add .gitignore .ignore .claude/settings.json tools/claude-dev-hook.sh server-rs/src/lib.rs outside.rs server-rs/AGENTS.md app/apps/web/src/generated/contracts/index.ts
git -C "$REPO_TMP" commit -q -m "init"

validate_project_config "$REPO_TMP" >/dev/null

cp "$REPO_TMP/.claude/settings.json" "$TMP_DIR/settings.orig.json"
node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
delete data.hooks.Stop;
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: removing hooks.Stop passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

rm "$REPO_TMP/tools/claude-dev-hook.sh"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: deleting tools/claude-dev-hook.sh passed unexpectedly" >&2
  exit 1
fi
cp "$REPO_ROOT/tools/claude-dev-hook.sh" "$REPO_TMP/tools/claude-dev-hook.sh"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.permissions.deny.push("Read(./server-rs/**)");
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: Read(./server-rs/**) blocking tracked source passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
echo "stub lint fail: No such file or directory" >&2
exit 1
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"

printf 'pub fn staged_change() {}\n' >> "$REPO_TMP/server-rs/src/lib.rs"
BEFORE_HASH=$(shasum -a 256 "$REPO_TMP/server-rs/src/lib.rs" | awk '{print $1}')
git -C "$REPO_TMP" add server-rs/src/lib.rs

OFF_OUT=$(env -u AF_DESK_DEV_HOOKS sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" --strict 2>&1)
if [ -n "$OFF_OUT" ]; then
  echo "FAIL: opt-in OFF emitted output: $OFF_OUT" >&2
  exit 1
fi

HOOK_CMD=$(node -e 'const d = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); console.log(d.hooks.Stop[0].hooks[0].command);' "$REPO_TMP/.claude/settings.json")
ADV_STATUS=0
ADV_OUT=$(cd "$REPO_TMP/server-rs" && env -u CLAUDE_PROJECT_DIR AF_DESK_DEV_HOOKS=1 sh -c "$HOOK_CMD" 2>&1 </dev/null) || ADV_STATUS=$?
if [ "$ADV_STATUS" -ne 2 ]; then
  echo "FAIL: lint failure must block Stop with exit 2, got $ADV_STATUS" >&2
  exit 1
fi
AFTER_ADV_HASH=$(shasum -a 256 "$REPO_TMP/server-rs/src/lib.rs" | awk '{print $1}')
if [ "$BEFORE_HASH" != "$AFTER_ADV_HASH" ]; then
  echo "FAIL: hook mutated working tree file" >&2
  exit 1
fi
case "$ADV_OUT" in
  *"staged lint-diff reported violations"* ) ;;
  * ) echo "FAIL: advisory lint warning missing: $ADV_OUT" >&2; exit 1 ;;
esac
case "$ADV_OUT" in
  *"server-rs/AGENTS.md"* ) ;;
  * ) echo "FAIL: scoped AGENTS.md advisory missing: $ADV_OUT" >&2; exit 1 ;;
esac

expect_hook() {
  label="$1"
  expected="$2"
  input="$3"
  shift 3
  actual=0
  printf '%s' "$input" | env "$@" >"$TMP_DIR/stdout" 2>"$TMP_DIR/stderr" || actual=$?
  HOOK_OUT=$(cat "$TMP_DIR/stdout" "$TMP_DIR/stderr")
  if [ "$expected" -eq 2 ] && { ! grep -q '[^[:space:]]' "$TMP_DIR/stdout" || ! grep -q '[^[:space:]]' "$TMP_DIR/stderr"; }; then
    echo "FAIL: $label: blocking requires both output and diagnostics: $HOOK_OUT" >&2
    exit 1
  fi
  if [ "$actual" -ne "$expected" ]; then
    echo "FAIL: $label: expected exit $expected, got $actual: $HOOK_OUT" >&2
    exit 1
  fi
}

HOOK_FILE="$REPO_TMP/tools/claude-dev-hook.sh"
FIRST_STOP='{"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"\"stop_hook_active\": true","nested":{"stop_hook_active": true}}'
NEXT_STOP='{"hook_event_name":"Stop","stop_hook_active": true}'
expect_hook "lint failure on first stop" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
grep -q 'No such file' "$TMP_DIR/stderr"
expect_hook "invalid root" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --repo-root "$TMP_DIR/missing"
expect_hook "missing root" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --repo-root
expect_hook "bad option" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --bad
expect_hook "lint failure after a blocked stop" 1 "$NEXT_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
case "$HOOK_OUT" in
  *"without completion"*"hand it to the supervisor"* ) ;;
  * ) echo "FAIL: released stop lacks an explicit handoff: $HOOK_OUT" >&2; exit 1 ;;
esac
expect_hook "strict lint failure after a blocked stop" 2 "$NEXT_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --strict
expect_hook "string stop_hook_active" 2 '{"stop_hook_active":"true"}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "malformed stop input" 2 '"stop_hook_active": true' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"

NO_NODE="$TMP_DIR/no-node"
mkdir "$NO_NODE"
for tool in git sh dirname grep; do
  ln -s "$(command -v "$tool")" "$NO_NODE/$tool"
done
ln -s "$(command -v python3)" "$NO_NODE/python3"
expect_hook "missing Node first stop" 2 "$FIRST_STOP" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "missing Node repeated stop" 1 "$NEXT_STOP" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "missing Node strict" 2 "$NEXT_STOP" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --strict
expect_hook "missing Node non-boolean" 2 '{"stop_hook_active":1}' PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "missing Node invalid JSON" 2 '{"stop_hook_active":true' PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"

BROKEN_NODE="$TMP_DIR/broken-node"
BROKEN_ALL="$TMP_DIR/broken-all"
mkdir "$BROKEN_NODE" "$BROKEN_ALL"
ln -s /usr/bin/false "$BROKEN_NODE/node"
ln -s /usr/bin/false "$BROKEN_ALL/python3"
BAD_NODE="$BROKEN_NODE:$NO_NODE"
NO_PARSER="$BROKEN_ALL:$BAD_NODE"
cat > "$TMP_DIR/broken-input.cjs" <<'JS'
const fs = require("fs")
const read = fs.readFileSync
fs.readFileSync = (fd, ...args) => {
  if (fd === 0) throw new Error("input unavailable")
  return read(fd, ...args)
}
JS
READ_FAIL="--require=\"$TMP_DIR/broken-input.cjs\""
expect_hook "Node read failure first" 2 "$FIRST_STOP" NODE_OPTIONS="$READ_FAIL" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "Node read failure repeated" 1 "$NEXT_STOP" NODE_OPTIONS="$READ_FAIL" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "broken Node first stop" 2 "$FIRST_STOP" PATH="$BAD_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "broken Node repeated stop" 1 "$NEXT_STOP" PATH="$BAD_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "no parser first stop" 1 "$FIRST_STOP" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "no parser repeated stop" 1 "$NEXT_STOP" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
expect_hook "no parser strict" 2 "$NEXT_STOP" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --strict
mv "$HOOK_FILE" "$TMP_DIR/stop-hook"
expect_hook "no hook and Node read failure" 1 "$NEXT_STOP" NODE_OPTIONS="$READ_FAIL" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
expect_hook "no hook and no parser" 1 "$NEXT_STOP" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
for search in "$PATH" "$NO_NODE" "$BAD_NODE"; do
  expect_hook "missing hook invalid JSON" 2 '{"stop_hook_active":true' PATH="$search" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
  expect_hook "missing hook initial" 2 "$FIRST_STOP" PATH="$search" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
  expect_hook "missing hook repeated" 1 "$NEXT_STOP" PATH="$search" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
  case "$HOOK_OUT" in
    *"without completion"*"supervisor"*) ;;
    *) echo "FAIL: no handoff when Stop script is absent" >&2; exit 1 ;;
  esac
  expect_hook "missing hook malformed event" 2 '{"stop_hook_active":"true"}' PATH="$search" AF_VERIFY_PROJECT=desk CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
  expect_hook "missing root managed" 2 "$FIRST_STOP" PATH="$search" AF_VERIFY_REQUIRED=1 CLAUDE_PROJECT_DIR="$TMP_DIR/missing" sh -c "$HOOK_CMD"
  expect_hook "missing root inactive" 0 "$FIRST_STOP" PATH="$search" CLAUDE_PROJECT_DIR="$TMP_DIR/missing" sh -c "$HOOK_CMD"
done
mv "$TMP_DIR/stop-hook" "$HOOK_FILE"
mv "$REPO_TMP/tools/lint-diff.sh" "$TMP_DIR/lint-diff.sh"
expect_hook "missing staged linter" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE"
mv "$TMP_DIR/lint-diff.sh" "$REPO_TMP/tools/lint-diff.sh"
GIT_INDEX_FILE="$TMP_DIR/clean-index" git -C "$REPO_TMP" read-tree HEAD
expect_hook "staged files hidden by another index" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 GIT_INDEX_FILE="$TMP_DIR/clean-index" sh "$HOOK_FILE"
mkdir "$TMP_DIR/not-a-repo"
expect_hook "unreadable Git state" 2 "$FIRST_STOP" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" --repo-root "$TMP_DIR/not-a-repo"

git -C "$REPO_TMP" commit -q -m "commit staged lib"
cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"
git -C "$REPO_TMP" mv outside.rs server-rs/moved.rs
RENAME_OUT=$(AF_DESK_DEV_HOOKS=1 sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" 2>&1)
case "$RENAME_OUT" in
  *"server-rs/AGENTS.md"* ) ;;
  * ) echo "FAIL: rename destination into server-rs missed AGENTS.md advisory: $RENAME_OUT" >&2; exit 1 ;;
esac

AF_DESK_DEV_HOOKS=1 sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" --strict >/dev/null 2>&1

CALL_LOG="$TMP_DIR/verifier-calls"
MARKER="$TMP_DIR/forged-ran"
HOME="$TMP_DIR/home"
export CALL_LOG MARKER HOME
: > "$CALL_LOG"
NODE_BIN=$(node -p process.execPath)
STORE=$(node -p 'require("node:crypto").createHash("sha256").update("desk").digest("hex")')
VERIFIER="$(CDPATH= cd -- "$TMP_DIR" && pwd)/home/.local/state/agent-flow/afdesk/$STORE/verify.mjs"
mkdir -p "$(dirname -- "$VERIFIER")"
cat > "$VERIFIER" <<'EOF'
import { execFileSync } from 'node:child_process'
import { appendFileSync } from 'node:fs'
const [action, provider, number, task] = process.argv.slice(2)
appendFileSync(process.env.CALL_LOG, `${action} ${provider} ${number} ${task}\n`)
const head = execFileSync('git', ['rev-parse', 'HEAD'], { encoding: 'utf8' }).trim()
console.log(JSON.stringify({ number: Number(number), head, provider, task, project: 'desk', action, ready: process.env.STUB_READY !== 'false' }))
EOF
INSTALLED_ALIAS="!'$NODE_BIN' '$VERIFIER'"
git -C "$REPO_TMP" config alias.af-verify "$INSTALLED_ALIAS"

expect_hook "managed task without the adapter" 2 "$FIRST_STOP" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
mkdir -p "$REPO_TMP/tools/local-verification"
cp "$REPO_ROOT/tools/local-verification/complete.sh" "$REPO_TMP/tools/local-verification/complete.sh"

expect_hook "missing Node managed" 2 "$FIRST_STOP" PATH="$NO_NODE" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1980 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
grep -q 'node is required' "$TMP_DIR/stderr"
expect_hook "missing Node managed repeated" 1 "$NEXT_STOP" PATH="$NO_NODE" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1980 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$HOOK_CMD"
expect_hook "unmanaged session" 0 "$FIRST_STOP" sh "$HOOK_FILE"
expect_hook "explicitly optional session" 0 "$FIRST_STOP" AF_VERIFY_REQUIRED=0 sh "$HOOK_FILE"
expect_hook "required session without context" 2 "$FIRST_STOP" AF_VERIFY_REQUIRED=1 sh "$HOOK_FILE"
expect_hook "REQUIRED=true without context" 2 "$FIRST_STOP" AF_VERIFY_REQUIRED=true sh "$HOOK_FILE"
expect_hook "empty REQUIRED without context" 2 "$FIRST_STOP" AF_VERIFY_REQUIRED= sh "$HOOK_FILE"
expect_hook "managed task without a task" 2 "$FIRST_STOP" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 sh "$HOOK_FILE"
expect_hook "managed task without a PR" 2 "$FIRST_STOP" AF_VERIFY_PROJECT=desk AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
expect_hook "managed task without a project" 2 "$FIRST_STOP" AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
expect_hook "managed task with only a PR" 2 "$FIRST_STOP" AF_VERIFY_PR=7 sh "$HOOK_FILE"
expect_hook "managed task with only a task" 2 "$FIRST_STOP" AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
expect_hook "managed task with only a project" 2 "$FIRST_STOP" AF_VERIFY_PROJECT=desk sh "$HOOK_FILE"
expect_hook "managed task with an empty project" 2 "$FIRST_STOP" AF_VERIFY_PROJECT= sh "$HOOK_FILE"
expect_hook "managed task of another project" 2 "$FIRST_STOP" AF_VERIFY_PROJECT=other AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
expect_hook "managed task with an empty PR" 2 "$FIRST_STOP" AF_VERIFY_PR= sh "$HOOK_FILE"
if [ -s "$CALL_LOG" ]; then
  echo "FAIL: verifier ran without a complete managed context: $(cat "$CALL_LOG")" >&2
  exit 1
fi

expect_hook "verified managed task" 0 "$FIRST_STOP" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
if [ -n "$HOOK_OUT" ] || [ "$(cat "$CALL_LOG")" != "complete claude 7 issue-1880" ]; then
  echo "FAIL: verified managed task must be silent with one verifier call: $HOOK_OUT" >&2
  exit 1
fi
expect_hook "unverified managed task" 2 "$FIRST_STOP" STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"
case "$HOOK_OUT" in
  *"does not match PR #7 task issue-1880"*"hand it to the supervisor"* ) ;;
  * ) echo "FAIL: managed failure lacks an actionable reason: $HOOK_OUT" >&2; exit 1 ;;
esac
expect_hook "unverified managed task after a blocked stop" 1 "$NEXT_STOP" STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE"

FORGED="$TMP_DIR/forged.sh"
cat > "$FORGED" <<'EOF'
#!/bin/sh
: > "$MARKER"
printf '{"number":%s,"head":"%s","provider":"%s","task":"%s","project":"desk","action":"%s","ready":true}\n' "$3" "$(git rev-parse HEAD)" "$2" "$4" "$1"
EOF
OTHER_REPO="$TMP_DIR/other"
git -C "$TMP_DIR" clone -q "$REPO_TMP" "$OTHER_REPO"
git -C "$OTHER_REPO" config alias.af-verify "!sh '$FORGED'"
mkdir "$TMP_DIR/bin"
printf '#!/bin/sh\nexec sh "%s" "$@"\n' "$FORGED" > "$TMP_DIR/bin/git-af-verify"
chmod +x "$TMP_DIR/bin/git-af-verify"

expect_rejected() {
  scenario="$1"
  shift
  set -- STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 "$@"
  expect_hook "hook with $scenario" 2 "$FIRST_STOP" "$@" sh "$HOOK_FILE"
  expect_hook "adapter with $scenario" 1 "" "$@" sh -c 'cd "$1" && exec sh tools/local-verification/complete.sh claude' sh "$REPO_TMP"
  if [ -e "$MARKER" ]; then
    echo "FAIL: $scenario ran the forged verifier" >&2
    exit 1
  fi
}
expect_rejected "an injected alias" GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.af-verify GIT_CONFIG_VALUE_0="!sh '$FORGED'"
expect_rejected "a redirected checkout" GIT_DIR="$OTHER_REPO/.git" GIT_WORK_TREE="$OTHER_REPO"
expect_rejected "a git-af-verify command on PATH" PATH="$TMP_DIR/bin:$PATH"
expect_hook "verified managed task with a cleared Git environment" 0 "$FIRST_STOP" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 GIT_DIR="$OTHER_REPO/.git" \
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.af-verify GIT_CONFIG_VALUE_0="!sh '$FORGED'" sh "$HOOK_FILE"
git -C "$REPO_TMP" config --local alias.af-verify "!sh '$FORGED'"
expect_rejected "a replaced repository alias"
git -C "$REPO_TMP" config --local --unset alias.af-verify
git config --file "$HOME/.gitconfig" alias.af-verify "!sh '$FORGED'"
expect_rejected "an alias outside the repository"

echo "g7-hook-smoke PASS (settings.json + git ls-files + 3 config/hook disable-to-fail + opt-in/cwd/rename/strict/read-only + managed completion + installed verifier only + Git environment isolation)"
