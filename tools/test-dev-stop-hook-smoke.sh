#!/bin/sh
set -eu
unset AF_DESK_DEV_HOOKS AF_VERIFY_PR AF_VERIFY_TASK AF_VERIFY_PROJECT AF_VERIFY_REQUIRED
unset AF_ADR_LINT_BIN AF_STOP_HOOK_FAST_OFF AF_STOP_HOOK_STRICT_LINT AFDESK_B_OFF
unset GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
ORIG_HOME="$HOME"
ORIG_RUSTUP_HOME="${RUSTUP_HOME:-$ORIG_HOME/.rustup}"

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

const hookFile = path.join(root, "tools/dev-stop-hook.sh");
if (!fs.existsSync(hookFile)) {
  fail("missing tools/dev-stop-hook.sh");
}
if (fs.existsSync(path.join(root, "tools/claude-dev-hook.sh"))) {
  fail("old tools/claude-dev-hook.sh must not remain");
}
const hookSrc = fs.readFileSync(hookFile, "utf8");
for (const forbidden of ["settings.local", "~/.claude", "run.done", "git add", "git commit", "sed -i", "--write"]) {
  if (hookSrc.includes(forbidden)) {
    fail("tools/dev-stop-hook.sh contains forbidden token: " + forbidden);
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
const requiredEnvRules = [
  "Read(./.env)",
  "Read(./.env.*)",
  "Read(./**/.env)",
  "Read(./**/.env.*)",
  "Edit(./.env)",
  "Edit(./.env.*)",
  "Edit(./**/.env)",
  "Edit(./**/.env.*)",
  "Write(./.env)",
  "Write(./.env.*)",
  "Write(./**/.env)",
  "Write(./**/.env.*)",
];
for (const envRule of requiredEnvRules) {
  if (!deny.includes(envRule)) {
    fail(".claude/settings.json permissions.deny missing env secret rule: " + envRule);
  }
}

const requiredDestructiveBashRules = [
  "Bash(git push --force*)",
  "Bash(git push -f*)",
  "Bash(git reset --hard*)",
  "Bash(rm -rf /)",
  "Bash(rm -rf / *)",
];
for (const bashRule of requiredDestructiveBashRules) {
  if (!deny.includes(bashRule)) {
    fail(".claude/settings.json permissions.deny missing destructive bash rule: " + bashRule);
  }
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

const allowedDestructiveBashDenies = new Set(requiredDestructiveBashRules);

for (const rule of deny) {
  if (allowedDestructiveBashDenies.has(String(rule))) {
    continue;
  }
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
if (typeof stopHooks[0] !== "object" || stopHooks[0] === null || !Array.isArray(stopHooks[0].hooks) || stopHooks[0].hooks.length !== 1) {
  fail(".claude/settings.json hooks.Stop[0] must use grouped { hooks: [handler] } shape");
}
if (Object.hasOwn(stopHooks[0], "command") || Object.hasOwn(stopHooks[0], "type")) {
  fail(".claude/settings.json hooks.Stop[0] must not be a flat handler");
}
const hookEntry = stopHooks[0].hooks[0];
if (hookEntry?.type !== "command") {
  fail("Claude Stop hook must be command type");
}
const claudeCmd = String(hookEntry?.command || "");
if (!claudeCmd.includes("tools/dev-stop-hook.sh") || !claudeCmd.includes("CLAUDE_PROJECT_DIR") || !claudeCmd.includes("claude")) {
  fail("unexpected Claude Stop hook command: " + claudeCmd);
}

const codexRaw = fs.readFileSync(path.join(root, ".codex/hooks.json"), "utf8");
const codexCfg = JSON.parse(codexRaw);
const codexStop = codexCfg?.hooks?.Stop;
if (!Array.isArray(codexStop) || codexStop.length !== 1) {
  fail(".codex/hooks.json hooks.Stop must have 1 group");
}
if (typeof codexStop[0] !== "object" || codexStop[0] === null || !Array.isArray(codexStop[0].hooks) || codexStop[0].hooks.length !== 1) {
  fail(".codex/hooks.json hooks.Stop[0] must use grouped { hooks: [handler] } shape");
}
if (Object.hasOwn(codexStop[0], "command") || Object.hasOwn(codexStop[0], "type")) {
  fail(".codex/hooks.json hooks.Stop[0] must not be a flat handler");
}
const codexEntry = codexStop[0].hooks[0];
if (codexEntry?.type !== "command" || !String(codexEntry.command).includes("tools/dev-stop-hook.sh") || !String(codexEntry.command).includes("codex")) {
  fail("unexpected Codex Stop hook config");
}

const agyRaw = fs.readFileSync(path.join(root, ".agents/hooks.json"), "utf8");
const agyCfg = JSON.parse(agyRaw);
const agyStop = agyCfg?.["agentflow-dev-stop"]?.Stop;
if (!Array.isArray(agyStop) || agyStop.length !== 1) {
  fail(".agents/hooks.json agentflow-dev-stop.Stop must have 1 handler");
}
const agyEntry = agyStop[0];
if (typeof agyEntry !== "object" || agyEntry === null || Array.isArray(agyEntry)) {
  fail(".agents/hooks.json Stop[0] must be a handler object");
}
if (Object.hasOwn(agyEntry, "matcher") || Object.hasOwn(agyEntry, "hooks")) {
  fail(".agents/hooks.json Stop must use flat handler objects without matcher/hooks wrapper");
}
for (const key of Object.keys(agyEntry)) {
  if (!["type", "command", "timeout"].includes(key)) {
    fail(".agents/hooks.json Stop[0] has unexpected key: " + key);
  }
}
if (agyEntry.type !== "command" || !String(agyEntry.command).includes("tools/dev-stop-hook.sh") || !String(agyEntry.command).includes("agy")) {
  fail("unexpected agy Stop hook config");
}
if (!Number.isInteger(agyEntry.timeout) || agyEntry.timeout < 30) {
  fail("agy Stop hook timeout must be an integer >= 30");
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
mkdir -p "$REPO_TMP/.claude" "$REPO_TMP/.codex" "$REPO_TMP/.agents" "$REPO_TMP/tools" "$REPO_TMP/server-rs/src" "$REPO_TMP/app/apps/web/src/generated/contracts"
cp "$REPO_ROOT/.gitignore" "$REPO_TMP/.gitignore"
cp "$REPO_ROOT/.ignore" "$REPO_TMP/.ignore"
cp "$REPO_ROOT/.claude/settings.json" "$REPO_TMP/.claude/settings.json"
cp "$REPO_ROOT/.codex/hooks.json" "$REPO_TMP/.codex/hooks.json"
cp "$REPO_ROOT/.agents/hooks.json" "$REPO_TMP/.agents/hooks.json"
cp "$REPO_ROOT/tools/dev-stop-hook.sh" "$REPO_TMP/tools/dev-stop-hook.sh"
printf 'pub fn sample() {}\n' > "$REPO_TMP/server-rs/src/lib.rs"
printf 'pub fn moved() {}\n' > "$REPO_TMP/outside.rs"
printf '# server-rs\n' > "$REPO_TMP/server-rs/AGENTS.md"
printf 'export const v = 1;\n' > "$REPO_TMP/app/apps/web/src/generated/contracts/index.ts"
git -C "$REPO_TMP" add .gitignore .ignore .claude/settings.json .codex/hooks.json .agents/hooks.json tools/dev-stop-hook.sh server-rs/src/lib.rs outside.rs server-rs/AGENTS.md app/apps/web/src/generated/contracts/index.ts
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

rm "$REPO_TMP/tools/dev-stop-hook.sh"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: deleting tools/dev-stop-hook.sh passed unexpectedly" >&2
  exit 1
fi
cp "$REPO_ROOT/tools/dev-stop-hook.sh" "$REPO_TMP/tools/dev-stop-hook.sh"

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

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.permissions.deny.push("Bash(git push*)");
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: broad Bash(git push*) deny passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.permissions.deny.push("Bash(rm -rf /*)");
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: overbroad Bash(rm -rf /*) deny passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.permissions.deny = data.permissions.deny.filter((r) => r !== "Edit(./.env)");
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: removing Edit(./.env) deny passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.permissions.deny = data.permissions.deny.filter((r) => r !== "Bash(rm -rf /)");
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: removing Bash(rm -rf /) deny passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

cp "$REPO_TMP/.codex/hooks.json" "$TMP_DIR/codex.orig.json"
cp "$REPO_TMP/.agents/hooks.json" "$TMP_DIR/agy.orig.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data["agentflow-dev-stop"].Stop = [{ matcher: "", hooks: data["agentflow-dev-stop"].Stop }];
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.agents/hooks.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: wrapped agy Stop hook shape passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/agy.orig.json" "$REPO_TMP/.agents/hooks.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.hooks.Stop = data.hooks.Stop[0].hooks;
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.claude/settings.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: flattened Claude Stop hook shape passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/settings.orig.json" "$REPO_TMP/.claude/settings.json"

node -e '
const fs = require("node:fs");
const p = process.argv[1];
const data = JSON.parse(fs.readFileSync(p, "utf8"));
data.hooks.Stop = data.hooks.Stop[0].hooks;
fs.writeFileSync(p, JSON.stringify(data, null, 2));
' "$REPO_TMP/.codex/hooks.json"
if validate_project_config "$REPO_TMP" >/dev/null 2>&1; then
  echo "FAIL: flattened Codex Stop hook shape passed unexpectedly" >&2
  exit 1
fi
cp "$TMP_DIR/codex.orig.json" "$REPO_TMP/.codex/hooks.json"

CLAUDE_CMD=$(node -e 'const d = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); console.log(d.hooks.Stop[0].hooks[0].command);' "$REPO_TMP/.claude/settings.json")
CODEX_CMD=$(node -e 'const d = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); console.log(d.hooks.Stop[0].hooks[0].command);' "$REPO_TMP/.codex/hooks.json")
AGY_CMD=$(node -e 'const d = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); console.log(d["agentflow-dev-stop"].Stop[0].command);' "$REPO_TMP/.agents/hooks.json")

HOOK_FILE="$REPO_TMP/tools/dev-stop-hook.sh"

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

check_agy_json() {
  label="$1"
  expected_decision="$2"
  node -e '
const fs = require("node:fs");
const raw = fs.readFileSync(process.argv[1], "utf8").trim();
let data;
try { data = JSON.parse(raw); } catch (err) {
  console.error("FAIL: " + process.argv[2] + ": invalid agy JSON: " + raw);
  process.exit(1);
}
if (data?.decision !== process.argv[3]) {
  console.error("FAIL: " + process.argv[2] + ": expected decision=" + process.argv[3] + ", got " + JSON.stringify(data));
  process.exit(1);
}
if (process.argv[3] === "continue" && (typeof data.reason !== "string" || data.reason.trim() === "")) {
  console.error("FAIL: " + process.argv[2] + ": continue decision missing reason: " + raw);
  process.exit(1);
}
' "$TMP_DIR/stdout" "$label" "$expected_decision"
}

make_event() {
  p="$1"
  sid="$2"
  kind="$3"
  case "$p" in
    agy)
      case "$kind" in
        first) printf '{"conversationId":"%s","executionNum":0,"continuationActive":false}' "$sid" ;;
        cont) printf '{"conversationId":"%s","executionNum":1,"continuationActive":false}' "$sid" ;;
        missing) printf '{"conversationId":"%s","continuationActive":false}' "$sid" ;;
        malformed) printf '{"conversationId":"%s","executionNum":"0","continuationActive":false}' "$sid" ;;
        bool) printf '{"conversationId":"%s","executionNum":false,"continuationActive":false}' "$sid" ;;
      esac
      ;;
    *)
      case "$kind" in
        first) printf '{"hook_event_name":"Stop","session_id":"%s","stop_hook_active":false,"last_assistant_message":"\\"stop_hook_active\\": true"}' "$sid" ;;
        cont) printf '{"hook_event_name":"Stop","session_id":"%s","stop_hook_active":true}' "$sid" ;;
        missing) printf '{"hook_event_name":"Stop","session_id":"%s"}' "$sid" ;;
        malformed) printf '{"hook_event_name":"Stop","session_id":"%s","stop_hook_active":"false"}' "$sid" ;;
        bool) printf '{"hook_event_name":"Stop","session_id":"%s","stop_hook_active":1}' "$sid" ;;
      esac
      ;;
  esac
}

cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
echo "stub lint fail: No such file or directory" >&2
exit 1
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"

printf 'pub fn staged_change() {}\n' >> "$REPO_TMP/server-rs/src/lib.rs"
BEFORE_HASH=$(shasum -a 256 "$REPO_TMP/server-rs/src/lib.rs" | awk '{print $1}')
git -C "$REPO_TMP" add server-rs/src/lib.rs

for p in claude codex; do
  OFF_OUT=$(env -u AF_DESK_DEV_HOOKS sh "$HOOK_FILE" "$p" --repo-root "$REPO_TMP" --strict 2>&1)
  if [ -n "$OFF_OUT" ]; then
    echo "FAIL: opt-in OFF for $p emitted output: $OFF_OUT" >&2
    exit 1
  fi
done
expect_hook "opt-in OFF agy" 0 '{}' env -u AF_DESK_DEV_HOOKS sh "$HOOK_FILE" agy --repo-root "$REPO_TMP" --strict
check_agy_json "opt-in OFF agy" "allow_stop"
if [ -s "$TMP_DIR/stderr" ]; then
  echo "FAIL: opt-in OFF agy emitted stderr" >&2
  exit 1
fi

UNTRACKED_BEFORE=$(git -C "$REPO_TMP" ls-files --others --exclude-standard)
ADV_STATUS=0
ADV_OUT=$(printf '%s' "$(make_event claude adv-1 first)" | (cd "$REPO_TMP/server-rs" && env -u CLAUDE_PROJECT_DIR AF_DESK_DEV_HOOKS=1 sh -c "$CLAUDE_CMD") 2>&1) || ADV_STATUS=$?
if [ "$ADV_STATUS" -ne 2 ]; then
  echo "FAIL: lint failure must block Stop with exit 2, got $ADV_STATUS: $ADV_OUT" >&2
  exit 1
fi
AFTER_ADV_HASH=$(shasum -a 256 "$REPO_TMP/server-rs/src/lib.rs" | awk '{print $1}')
if [ "$BEFORE_HASH" != "$AFTER_ADV_HASH" ]; then
  echo "FAIL: hook mutated working tree file" >&2
  exit 1
fi
case "$ADV_OUT" in
  *"staged lint-diff reported violations"*"(1/3)"*"Re-run: sh tools/lint-diff.sh --staged"*"Full log: "* ) ;;
  * ) echo "FAIL: retry message incomplete: $ADV_OUT" >&2; exit 1 ;;
esac
case "$ADV_OUT" in
  *"server-rs/AGENTS.md"* ) ;;
  * ) echo "FAIL: scoped AGENTS.md advisory missing: $ADV_OUT" >&2; exit 1 ;;
esac

if [ -n "$(git -C "$REPO_TMP" status --porcelain -- .git)" ]; then
  echo "FAIL: counter state polluted worktree" >&2
  exit 1
fi
STATUS_UNTRACKED=$(git -C "$REPO_TMP" ls-files --others --exclude-standard)
if [ "$STATUS_UNTRACKED" != "$UNTRACKED_BEFORE" ]; then
  echo "FAIL: hook created untracked worktree files: $STATUS_UNTRACKED" >&2
  exit 1
fi

LOG_PATH=$(printf '%s' "$ADV_OUT" | node -e 'const s = require("fs").readFileSync(0,"utf8"); const m = s.match(/Full log: (\S+)/); if (m) process.stdout.write(m[1]);')
if [ -z "$LOG_PATH" ] || [ ! -s "$LOG_PATH" ]; then
  echo "FAIL: full log file missing or empty: $LOG_PATH" >&2
  exit 1
fi
grep -q 'No such file' "$LOG_PATH"

bump_state() {
  printf '%s\n' "$1" > "$REPO_TMP/attempt.tmp"
}

run_provider_cfg() {
  p="$1"
  shift
  case "$p" in
    claude) (cd "$REPO_TMP" && env "$@" sh -c "$CLAUDE_CMD") ;;
    codex) (cd "$REPO_TMP" && env "$@" sh -c "$CODEX_CMD") ;;
    agy) (cd "$REPO_TMP" && env "$@" sh -c "$AGY_CMD") ;;
  esac
}

for p in claude codex agy; do
  sid="lint-cap-$p"
  for n in 1 2 3; do
    bump_state "$p-$n"
    kind="cont"
    [ "$n" -eq 1 ] && kind="first"
    evt=$(make_event "$p" "$sid" "$kind")
    if [ "$p" = "agy" ]; then
      expect_hook "$p lint block $n/3" 0 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
      check_agy_json "$p lint block $n/3" "continue"
    else
      expect_hook "$p lint block $n/3" 2 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    fi
    grep -q "($n/3)" "$TMP_DIR/stderr"
    grep -q 'No such file' "$TMP_DIR/stderr"
  done
  bump_state "$p-4"
  evt=$(make_event "$p" "$sid" cont)
  if [ "$p" = "agy" ]; then
    expect_hook "$p lint release on 4th" 0 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    check_agy_json "$p lint release on 4th" "allow_stop"
  else
    expect_hook "$p lint release on 4th" 1 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
  fi
  grep -q 'without completion' "$TMP_DIR/stderr"
  grep -q 'hand it to the supervisor' "$TMP_DIR/stderr"

  bump_state "$p-reset"
  evt=$(make_event "$p" "$sid" first)
  if [ "$p" = "agy" ]; then
    expect_hook "$p reset on new user request" 0 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    check_agy_json "$p reset on new user request" "continue"
  else
    expect_hook "$p reset on new user request" 2 "$evt" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
  fi
  grep -q '(1/3)' "$TMP_DIR/stderr"

  same_sid="same-state-$p"
  bump_state "$p-same"
  evt1=$(make_event "$p" "$same_sid" first)
  evt2=$(make_event "$p" "$same_sid" cont)
  if [ "$p" = "agy" ]; then
    expect_hook "$p same state 1st" 0 "$evt1" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    check_agy_json "$p same state 1st" "continue"
    expect_hook "$p same state 2nd early stop" 0 "$evt2" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    check_agy_json "$p same state 2nd early stop" "allow_stop"
  else
    expect_hook "$p same state 1st" 2 "$evt1" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
    expect_hook "$p same state 2nd early stop" 1 "$evt2" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" "$p"
  fi
  grep -q 'repeated' "$TMP_DIR/stderr"
done

for n in 1 2 3; do
  bump_state "agy-bug-$n"
  expect_hook "agy missing executionNum block $n/3" 0 '{"conversationId":"agy-1923","continuationActive":false}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
  check_agy_json "agy missing executionNum block $n/3" "continue"
  grep -q "($n/3)" "$TMP_DIR/stderr"
done
bump_state "agy-bug-4"
expect_hook "agy missing executionNum release 4th" 0 '{"conversationId":"agy-1923","continuationActive":false}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "agy missing executionNum release 4th" "allow_stop"
grep -q 'without completion' "$TMP_DIR/stderr"

bump_state "malformed-marker-1"
expect_hook "claude malformed marker 1" 2 "$(make_event claude mal-c malformed)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "malformed-marker-2"
expect_hook "claude malformed marker 2" 2 "$(make_event claude mal-c malformed)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "malformed-marker-3"
expect_hook "claude malformed marker 3" 2 "$(make_event claude mal-c malformed)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "malformed-marker-4"
expect_hook "claude malformed marker 4" 1 "$(make_event claude mal-c malformed)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude

for kind in malformed bool missing; do
  bump_state "agy-$kind-1"
  expect_hook "agy $kind marker does not reset 1" 0 "$(make_event agy "agy-$kind" "$kind")" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
  check_agy_json "agy $kind marker 1" "continue"
  grep -q '(1/3)' "$TMP_DIR/stderr"
  bump_state "agy-$kind-2"
  expect_hook "agy $kind marker does not reset 2" 0 "$(make_event agy "agy-$kind" "$kind")" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
  check_agy_json "agy $kind marker 2" "continue"
  grep -q '(2/3)' "$TMP_DIR/stderr"
done

bump_state "iso-shared"
expect_hook "iso claude s1 1" 2 "$(make_event claude shared-s first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
grep -q '(1/3)' "$TMP_DIR/stderr"
bump_state "iso-shared-2"
expect_hook "iso claude s1 2" 2 "$(make_event claude shared-s cont)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
grep -q '(2/3)' "$TMP_DIR/stderr"
expect_hook "iso codex s1 1" 2 "$(make_event codex shared-s first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" codex
grep -q '(1/3)' "$TMP_DIR/stderr"
expect_hook "iso agy s1 1" 0 "$(make_event agy shared-s first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "iso agy s1 1" "continue"
grep -q '(1/3)' "$TMP_DIR/stderr"
expect_hook "iso claude s2 1" 2 "$(make_event claude other-s first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
grep -q '(1/3)' "$TMP_DIR/stderr"

expect_hook "unsupported provider releases immediately" 1 '{"session_id":"u1","stop_hook_active":false}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" unknown-provider
grep -q 'no stop-hook adapter' "$TMP_DIR/stderr"

expect_hook "invalid root non-strict releases" 1 "$(make_event claude r1 first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --repo-root "$TMP_DIR/missing"
expect_hook "invalid root strict blocks" 2 "$(make_event claude r1 first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict --repo-root "$TMP_DIR/missing"
expect_hook "missing root strict blocks" 2 "$(make_event claude r1 first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict --repo-root
expect_hook "bad option strict blocks" 2 "$(make_event claude r1 first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict --bad
expect_hook "strict lint failure blocks even on cont" 2 "$(make_event claude r1 cont)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict

expect_hook "missing session_id releases" 1 '{"stop_hook_active":false}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
expect_hook "malformed JSON releases" 1 '"stop_hook_active": true' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
expect_hook "empty stdin releases" 1 '' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
expect_hook "agy missing conversationId returns allow_stop JSON" 0 '{"executionNum":0}' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "agy missing conversationId" "allow_stop"
expect_hook "agy malformed JSON returns allow_stop JSON" 0 '{broken' AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "agy malformed JSON" "allow_stop"

STATE_DIR_PATH="$REPO_TMP/$(git -C "$REPO_TMP" rev-parse --git-dir)/af-dev-stop-hook"
mkdir -p "$STATE_DIR_PATH"
CORRUPT_KEY=$(printf '%s\0%s' claude corrupt-s | shasum -a 256 | awk '{print $1}')
printf 'not-a-number\nshort\nshort\n' > "$STATE_DIR_PATH/claude-$CORRUPT_KEY.state"
expect_hook "corrupted counter file releases" 1 "$(make_event claude corrupt-s cont)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
grep -q 'corrupted' "$TMP_DIR/stderr"
CORRUPT_AGY_KEY=$(printf '%s\0%s' agy corrupt-a | shasum -a 256 | awk '{print $1}')
printf 'bad\n' > "$STATE_DIR_PATH/agy-$CORRUPT_AGY_KEY.state"
expect_hook "agy corrupted counter file returns allow_stop JSON" 0 "$(make_event agy corrupt-a cont)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "agy corrupted counter file" "allow_stop"
grep -q 'corrupted' "$TMP_DIR/stderr"

NO_NODE="$TMP_DIR/no-node"
mkdir "$NO_NODE"
for tool in git sh dirname grep mkdir mv rm cat; do
  ln -s "$(command -v "$tool")" "$NO_NODE/$tool"
done
ln -s "$(command -v python3)" "$NO_NODE/python3"
bump_state "nn-1"
expect_hook "missing Node first stop" 2 "$(make_event claude nn-s first)" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "nn-2"
expect_hook "missing Node cont 2" 2 "$(make_event claude nn-s cont)" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "nn-3"
expect_hook "missing Node cont 3" 2 "$(make_event claude nn-s cont)" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "nn-4"
expect_hook "missing Node release 4" 1 "$(make_event claude nn-s cont)" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
expect_hook "missing Node strict" 2 "$(make_event claude nn-s cont)" PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict
expect_hook "missing Node invalid JSON" 1 '{"session_id":"nn-bad","stop_hook_active":true' PATH="$NO_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude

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
bump_state "rf-1"
expect_hook "Node read failure first" 2 "$(make_event claude rf-s first)" NODE_OPTIONS="$READ_FAIL" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "bn-1"
expect_hook "broken Node first stop" 2 "$(make_event claude bn-s first)" PATH="$BAD_NODE" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
bump_state "bn-agy"
expect_hook "agy wrapper with broken Node" 0 "$(make_event agy bn-a first)" PATH="$BAD_NODE" AF_DESK_DEV_HOOKS=1 sh -c "cd '$REPO_TMP/.agents' && $AGY_CMD"
check_agy_json "agy wrapper with broken Node" "continue"
expect_hook "no parser first stop releases" 1 "$(make_event claude np-s first)" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
expect_hook "no parser strict blocks" 2 "$(make_event claude np-s cont)" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --strict
expect_hook "agy no parser returns allow_stop JSON" 0 "$(make_event agy np-a first)" PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" agy
check_agy_json "agy no parser" "allow_stop"

mv "$HOOK_FILE" "$TMP_DIR/stop-hook"
expect_hook "claude missing hook active releases" 1 "$(make_event claude mh first)" AF_DESK_DEV_HOOKS=1 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$CLAUDE_CMD"
expect_hook "codex missing hook active releases" 1 "$(make_event codex mh first)" AF_DESK_DEV_HOOKS=1 sh -c "cd '$REPO_TMP' && $CODEX_CMD"
expect_hook "agy missing hook active returns allow_stop" 0 "$(make_event agy mh first)" AF_DESK_DEV_HOOKS=1 sh -c "cd '$REPO_TMP' && $AGY_CMD"
check_agy_json "agy missing hook active" "allow_stop"
expect_hook "claude missing root inactive" 0 "$(make_event claude mh first)" CLAUDE_PROJECT_DIR="$TMP_DIR/missing" sh -c "$CLAUDE_CMD"
mkdir -p "$TMP_DIR/empty"
expect_hook "agy missing root inactive" 0 "$(make_event agy mh first)" sh -c "cd '$TMP_DIR/empty' && $AGY_CMD"
check_agy_json "agy missing root inactive" "allow_stop"

printf '#!/bin/sh\necho "not json"\nexit 0\n' > "$HOOK_FILE"
chmod +x "$HOOK_FILE"
expect_hook "agy invalid hook stdout falls back to valid JSON" 0 "$(make_event agy bad-out first)" AF_DESK_DEV_HOOKS=1 sh -c "cd '$REPO_TMP' && $AGY_CMD"
check_agy_json "agy invalid hook stdout" "allow_stop"
printf '#!/bin/sh\nexit 9\n' > "$HOOK_FILE"
chmod +x "$HOOK_FILE"
expect_hook "agy crashing hook falls back to valid JSON" 0 "$(make_event agy crash first)" AF_DESK_DEV_HOOKS=1 sh -c "cd '$REPO_TMP' && $AGY_CMD"
check_agy_json "agy crashing hook" "allow_stop"
mv "$TMP_DIR/stop-hook" "$HOOK_FILE"

mv "$REPO_TMP/tools/lint-diff.sh" "$TMP_DIR/lint-diff.sh"
expect_hook "missing staged linter releases immediately" 1 "$(make_event claude ml first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude
mv "$TMP_DIR/lint-diff.sh" "$REPO_TMP/tools/lint-diff.sh"
GIT_INDEX_FILE="$TMP_DIR/clean-index" git -C "$REPO_TMP" read-tree HEAD
expect_hook "staged files hidden by another index" 2 "$(make_event claude hi first)" AF_DESK_DEV_HOOKS=1 GIT_INDEX_FILE="$TMP_DIR/clean-index" sh "$HOOK_FILE" claude
mkdir "$TMP_DIR/not-a-repo"
expect_hook "unreadable Git state releases immediately" 1 "$(make_event claude ug first)" AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --repo-root "$TMP_DIR/not-a-repo"

rm -f "$REPO_TMP/attempt.tmp"
git -C "$REPO_TMP" commit -q -m "commit staged lib"
cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"
git -C "$REPO_TMP" mv outside.rs server-rs/moved.rs
RENAME_OUT=$(printf '%s' "$(make_event claude ren first)" | AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --repo-root "$REPO_TMP" 2>&1)
case "$RENAME_OUT" in
  *"server-rs/AGENTS.md"* ) ;;
  * ) echo "FAIL: rename destination into server-rs missed AGENTS.md advisory: $RENAME_OUT" >&2; exit 1 ;;
esac
AF_DESK_DEV_HOOKS=1 sh "$HOOK_FILE" claude --repo-root "$REPO_TMP" --strict </dev/null >/dev/null 2>&1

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
if (process.env.STUB_ERR) {
  console.error(process.env.STUB_ERR)
  process.exit(1)
}
console.log(JSON.stringify({ number: Number(number), head, provider, task, project: 'desk', action, ready: process.env.STUB_READY !== 'false' }))
EOF
INSTALLED_ALIAS="!'$NODE_BIN' '$VERIFIER'"
git -C "$REPO_TMP" config alias.af-verify "$INSTALLED_ALIAS"

expect_hook "managed task without adapter releases immediately" 1 "$(make_event claude ma first)" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
mkdir -p "$REPO_TMP/tools/local-verification"
cp "$REPO_ROOT/tools/local-verification/complete.sh" "$REPO_TMP/tools/local-verification/complete.sh"

expect_hook "missing Node managed releases immediately" 1 "$(make_event claude mn first)" PATH="$NO_NODE" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1980 CLAUDE_PROJECT_DIR="$REPO_TMP" sh -c "$CLAUDE_CMD"
grep -q 'node is required' "$TMP_DIR/stderr"
expect_hook "unmanaged session" 0 "$(make_event claude um first)" sh "$HOOK_FILE" claude
expect_hook "explicitly optional session" 0 "$(make_event claude op first)" AF_VERIFY_REQUIRED=0 sh "$HOOK_FILE" claude
expect_hook "required session without context releases immediately" 1 "$(make_event claude rq first)" AF_VERIFY_REQUIRED=1 sh "$HOOK_FILE" claude
expect_hook "REQUIRED=true without context releases immediately" 1 "$(make_event claude rq first)" AF_VERIFY_REQUIRED=true sh "$HOOK_FILE" claude
expect_hook "empty REQUIRED without context releases immediately" 1 "$(make_event claude rq first)" AF_VERIFY_REQUIRED= sh "$HOOK_FILE" claude
expect_hook "managed task without task releases" 1 "$(make_event claude rq first)" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 sh "$HOOK_FILE" claude
expect_hook "managed task without PR releases" 1 "$(make_event claude rq first)" AF_VERIFY_PROJECT=desk AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
expect_hook "managed task without project releases" 1 "$(make_event claude rq first)" AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
expect_hook "managed task of another project releases" 1 "$(make_event claude rq first)" AF_VERIFY_PROJECT=other AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
if [ -s "$CALL_LOG" ]; then
  echo "FAIL: verifier ran without a complete managed context: $(cat "$CALL_LOG")" >&2
  exit 1
fi

for p in claude codex agy; do
  : > "$CALL_LOG"
  evt=$(make_event "$p" "ok-$p" first)
  expect_hook "verified managed task $p" 0 "$evt" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
  if [ "$p" = "agy" ]; then
    check_agy_json "verified managed task agy" "allow_stop"
  elif [ -n "$HOOK_OUT" ]; then
    echo "FAIL: verified managed task $p must be silent: $HOOK_OUT" >&2
    exit 1
  fi
  if [ "$(cat "$CALL_LOG")" != "complete $p 7 issue-1880" ]; then
    echo "FAIL: unexpected verifier call for $p: $(cat "$CALL_LOG")" >&2
    exit 1
  fi

  unfix_evt=$(make_event "$p" "unfix-$p" first)
  if [ "$p" = "agy" ]; then
    expect_hook "unfixable integrity error $p" 0 "$unfix_evt" STUB_ERR=integrity_mismatch AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
    check_agy_json "unfixable integrity error agy" "allow_stop"
  else
    expect_hook "unfixable integrity error $p" 1 "$unfix_evt" STUB_ERR=integrity_mismatch AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
  fi
  grep -q 'without completion' "$TMP_DIR/stderr"

  fix_sid="managed-fix-$p"
  for n in 1 2 3; do
    bump_state "mf-$p-$n"
    kind="cont"
    [ "$n" -eq 1 ] && kind="first"
    evt=$(make_event "$p" "$fix_sid" "$kind")
    if [ "$p" = "agy" ]; then
      expect_hook "unverified managed $p $n/3" 0 "$evt" STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
      check_agy_json "unverified managed agy $n/3" "continue"
    else
      expect_hook "unverified managed $p $n/3" 2 "$evt" STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
    fi
    grep -q "($n/3)" "$TMP_DIR/stderr"
    grep -q "does not match PR #7 task issue-1880" "$TMP_DIR/stderr"
  done
  bump_state "mf-$p-pass"
  evt=$(make_event "$p" "$fix_sid" cont)
  expect_hook "managed $p fixed then pass" 0 "$evt" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" "$p"
  if [ "$p" = "agy" ]; then
    check_agy_json "managed agy fixed then pass" "allow_stop"
  fi
  KEY_AFTER=$(printf '%s\0%s' "$p" "$fix_sid" | shasum -a 256 | awk '{print $1}')
  if [ -e "$STATE_DIR_PATH/$p-$KEY_AFTER.state" ]; then
    echo "FAIL: passing check did not clear counter file for $p" >&2
    exit 1
  fi
done

cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
echo "stub lint fail: staged diagnostic" >&2
exit 1
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"
printf 'pub fn lint_plus_unfixable() {}\n' >> "$REPO_TMP/server-rs/src/lib.rs"
git -C "$REPO_TMP" add server-rs/src/lib.rs
expect_hook "lint fail plus unfixable complete.sh reports complete.sh reason" 1 "$(make_event claude both-fail first)" AF_DESK_DEV_HOOKS=1 STUB_ERR=integrity_mismatch AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
grep -q 'integrity_mismatch' "$TMP_DIR/stderr"
expect_hook "agy lint fail plus unfixable complete.sh reports complete.sh reason" 0 "$(make_event agy both-fail-agy first)" AF_DESK_DEV_HOOKS=1 STUB_ERR=integrity_mismatch AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" agy
check_agy_json "agy lint fail plus unfixable complete.sh" "allow_stop"
grep -q 'integrity_mismatch' "$TMP_DIR/stderr"
git -C "$REPO_TMP" reset -q HEAD server-rs/src/lib.rs
git -C "$REPO_TMP" checkout -q -- server-rs/src/lib.rs
cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"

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
  expected_hook_rc="$1"
  expected_adapter_rc="$2"
  scenario="$3"
  shift 3
  set -- STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 "$@"
  expect_hook "hook with $scenario" "$expected_hook_rc" "$(make_event claude "rej-$scenario" first)" "$@" sh "$HOOK_FILE" claude
  expect_hook "adapter with $scenario" "$expected_adapter_rc" "" "$@" sh -c 'cd "$1" && exec sh tools/local-verification/complete.sh claude' sh "$REPO_TMP"
  if [ -e "$MARKER" ]; then
    echo "FAIL: $scenario ran the forged verifier" >&2
    exit 1
  fi
}
expect_rejected 2 1 "an injected alias" GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.af-verify GIT_CONFIG_VALUE_0="!sh '$FORGED'"
expect_rejected 2 1 "a redirected checkout" GIT_DIR="$OTHER_REPO/.git" GIT_WORK_TREE="$OTHER_REPO"
expect_rejected 2 1 "a git-af-verify command on PATH" PATH="$TMP_DIR/bin:$PATH"
expect_hook "verified managed task with a cleared Git environment" 0 "$(make_event claude clr first)" AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 GIT_DIR="$OTHER_REPO/.git" \
  GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.af-verify GIT_CONFIG_VALUE_0="!sh '$FORGED'" sh "$HOOK_FILE" claude
git -C "$REPO_TMP" config --local alias.af-verify "!sh '$FORGED'"
expect_rejected 1 3 "a replaced repository alias"
git -C "$REPO_TMP" config --local --unset alias.af-verify
git config --file "$HOME/.gitconfig" alias.af-verify "!sh '$FORGED'"
expect_rejected 1 3 "an alias outside the repository"
git config --file "$HOME/.gitconfig" --unset alias.af-verify

MUT_HOOK="$REPO_TMP/tools/mut-hook.sh"
node -e '
const fs = require("node:fs");
const src = fs.readFileSync(process.argv[1], "utf8");
const target = "if [ \"$NEXT_COUNT\" -gt \"$MAX_BLOCKS\" ]; then";
if (!src.includes(target)) {
  console.error("FAIL: cap comparison line not found for mutation test");
  process.exit(1);
}
fs.writeFileSync(process.argv[2], src.replace(target, "if false; then"));
' "$HOOK_FILE" "$MUT_HOOK"
chmod +x "$MUT_HOOK"
git -C "$REPO_TMP" config alias.af-verify "$INSTALLED_ALIAS"
for n in 1 2 3 4; do
  bump_state "mut-$n"
  kind="cont"
  [ "$n" -eq 1 ] && kind="first"
  MUT_CODE=0
  printf '%s' "$(make_event claude mut-s "$kind")" | env STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$MUT_HOOK" claude --repo-root "$REPO_TMP" >"$TMP_DIR/stdout" 2>"$TMP_DIR/stderr" || MUT_CODE=$?
  if [ "$n" -eq 4 ] && [ "$MUT_CODE" -ne 2 ]; then
    echo "FAIL: mutated hook without cap did not exceed 3 retries (exit $MUT_CODE)" >&2
    exit 1
  fi
done
rm -f "$MUT_HOOK"
for n in 1 2 3 4; do
  bump_state "unmut-$n"
  kind="cont"
  [ "$n" -eq 1 ] && kind="first"
  expected_rc=2
  [ "$n" -eq 4 ] && expected_rc=1
  expect_hook "restored hook attempt $n" "$expected_rc" "$(make_event claude unmut-s "$kind")" STUB_READY=false AF_VERIFY_PROJECT=desk AF_VERIFY_PR=7 AF_VERIFY_TASK=issue-1880 sh "$HOOK_FILE" claude
done

FAST_REPO="$TMP_DIR/fast-repo"
git -C "$TMP_DIR" init -q "$FAST_REPO"
git -C "$FAST_REPO" config user.email "test@example.com"
git -C "$FAST_REPO" config user.name "Test"
mkdir -p "$FAST_REPO/tools" "$FAST_REPO/server-rs/crates/af-adr-lint/src" "$FAST_REPO/app/apps/web/src/components"
cp "$REPO_ROOT/tools/dev-stop-hook.sh" "$FAST_REPO/tools/dev-stop-hook.sh"
cp "$REPO_ROOT/tools/lint-diff.sh" "$FAST_REPO/tools/lint-diff.sh"
printf 'pub fn a() {}\n' > "$FAST_REPO/sample.rs"
printf 'export function Card() { return null; }\n' > "$FAST_REPO/app/apps/web/src/components/Card.tsx"
printf '[workspace]\n' > "$FAST_REPO/server-rs/Cargo.toml"
printf 'version = 4\n' > "$FAST_REPO/server-rs/Cargo.lock"
printf '[package]\nname = "af-adr-lint"\n' > "$FAST_REPO/server-rs/crates/af-adr-lint/Cargo.toml"
printf 'pub fn lint() {}\n' > "$FAST_REPO/server-rs/crates/af-adr-lint/src/lib.rs"
FAKE_CARGO_DIR="$TMP_DIR/fake-cargo"
mkdir -p "$FAKE_CARGO_DIR"
cat > "$FAKE_CARGO_DIR/cargo" <<'EOF'
#!/bin/sh
echo "FORBIDDEN_CARGO_BUILD" >&2
exit 99
EOF
chmod +x "$FAKE_CARGO_DIR/cargo"
git -C "$FAST_REPO" add sample.rs app/apps/web/src/components/Card.tsx tools/dev-stop-hook.sh tools/lint-diff.sh server-rs/Cargo.toml server-rs/Cargo.lock server-rs/crates/af-adr-lint/Cargo.toml server-rs/crates/af-adr-lint/src/lib.rs
git -C "$FAST_REPO" commit -q -m "init"

FAST_BIN="$TMP_DIR/fake-af-adr-lint"
cat > "$FAST_BIN" <<'EOF'
#!/bin/sh
diff_file=""
repo_root="."
staged=0
skip_vs=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --diff-file) diff_file="$2"; shift 2 ;;
    --repo-root) repo_root="$2"; shift 2 ;;
    --staged) staged=1; shift ;;
    --no-vertical-slice-dod) skip_vs=1; shift ;;
    *) shift ;;
  esac
done
if [ "$staged" -eq 1 ]; then
  if [ "$skip_vs" -eq 1 ]; then
    echo "FORBIDDEN_SKIP_VS_WITH_STAGED" >&2
    exit 2
  fi
  if git -C "$repo_root" diff --cached | grep -E '^\+($|[^+])' | grep -q 'BAD_COMMENT_TOKEN'; then
    echo "[no-comments] sample.rs:2: forbidden comment" >&2
    exit 1
  fi
fi
if [ -n "$diff_file" ] && grep -E '^\+($|[^+])' "$diff_file" | grep -q 'BAD_COMMENT_TOKEN'; then
  echo "[no-comments] sample.rs:2: forbidden comment" >&2
  exit 1
fi
if [ -n "$diff_file" ] && [ "$skip_vs" -eq 0 ] && grep -q 'app/apps/web/src/components/' "$diff_file"; then
  echo "[ADR-0029-VERTICAL-SLICE-DOD] Card.tsx:1: missing journey" >&2
  exit 1
fi
exit 0
EOF
chmod +x "$FAST_BIN"

printf 'BAD_COMMENT_TOKEN\n' >> "$FAST_REPO/sample.rs"
expect_hook "fast path blocks unstaged violation claude" 2 "$(make_event claude fast-u1 first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'forbidden comment' "$TMP_DIR/stderr"
if grep -q 'sh tools/lint-diff.sh --staged' "$TMP_DIR/stderr"; then
  echo "FAIL: unstaged lint violation recommended --staged" >&2
  cat "$TMP_DIR/stderr" >&2
  exit 1
fi
grep -q -- '--no-vertical-slice-dod --diff-file' "$TMP_DIR/stderr"
expect_hook "fast path blocks unstaged violation agy" 0 "$(make_event agy fast-u1 first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" agy
check_agy_json "fast path blocks unstaged violation agy" "continue"
grep -q 'forbidden comment' "$TMP_DIR/stderr"
if grep -q 'sh tools/lint-diff.sh --staged' "$TMP_DIR/stderr"; then
  echo "FAIL: unstaged lint violation recommended --staged (agy)" >&2
  cat "$TMP_DIR/stderr" >&2
  exit 1
fi

printf 'pub fn a() {}\n' > "$FAST_REPO/sample.rs"
expect_hook "fast path passes after unstaged fix claude" 0 "$(make_event claude fast-u1 cont)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
expect_hook "fast path passes after unstaged fix agy" 0 "$(make_event agy fast-u1 cont)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" agy
check_agy_json "fast path passes after unstaged fix agy" "allow_stop"

printf 'export function Card() { return <span>ok</span>; }\n' > "$FAST_REPO/app/apps/web/src/components/Card.tsx"
expect_hook "fast path skips vertical_slice_dod for UI tsx edit" 0 "$(make_event claude fast-ui first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
expect_hook "fast path skips vertical_slice_dod for UI tsx edit agy" 0 "$(make_event agy fast-ui first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" agy
check_agy_json "fast path skips vertical_slice_dod for UI tsx edit agy" "allow_stop"
git -C "$FAST_REPO" checkout -q -- app/apps/web/src/components/Card.tsx

printf 'pub fn a() {}\nBAD_COMMENT_TOKEN\n' > "$FAST_REPO/sample.rs"
git -C "$FAST_REPO" add sample.rs
printf 'pub fn a() {}\n' > "$FAST_REPO/sample.rs"
expect_hook "MM staged violation with reverted worktree blocks claude" 2 "$(make_event claude fast-mm first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'forbidden comment' "$TMP_DIR/stderr"
grep -q 'Re-run: sh tools/lint-diff.sh --staged\.' "$TMP_DIR/stderr"
expect_hook "MM staged violation with reverted worktree blocks agy" 0 "$(make_event agy fast-mm first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" agy
check_agy_json "MM staged violation with reverted worktree blocks agy" "continue"
grep -q 'forbidden comment' "$TMP_DIR/stderr"
grep -q 'Re-run: sh tools/lint-diff.sh --staged\.' "$TMP_DIR/stderr"
printf 'pub fn a() {}\nBAD_COMMENT_TOKEN\nBAD_COMMENT_TOKEN\n' > "$FAST_REPO/sample.rs"
expect_hook "both staged and unstaged violations report distinct commands" 2 "$(make_event claude fast-both first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'staged lint-diff reported violations; unstaged lint-diff reported violations' "$TMP_DIR/stderr"
grep -q 'Re-run: sh tools/lint-diff.sh --staged; (.*--no-vertical-slice-dod --diff-file' "$TMP_DIR/stderr"
git -C "$FAST_REPO" reset -q HEAD sample.rs
git -C "$FAST_REPO" checkout -q -- sample.rs

compute_lint_key() {
  target_repo="$1"
  node -e '
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const { execFileSync } = require("node:child_process");
const root = process.argv[1];
const os = execFileSync("uname", ["-sm"], { encoding: "utf8" }).trim();
const rustc = execFileSync(process.env.RUSTC || "rustc", ["--version"], { encoding: "utf8" }).trim();
const envLine = [
  process.env.RUSTC || "",
  process.env.RUSTFLAGS || "",
  process.env.CARGO_ENCODED_RUSTFLAGS || "",
  process.env.CARGO_BUILD_RUSTC_WRAPPER || "",
  process.env.CARGO_BUILD_TARGET || "",
  process.env.CARGO_PROFILE_RELEASE_OPT_LEVEL || "",
  process.env.CARGO_PROFILE_RELEASE_LTO || "off",
  process.env.CARGO_PROFILE_RELEASE_CODEGEN_UNITS || "16",
  process.env.CARGO_PROFILE_RELEASE_STRIP || "",
  process.env.CARGO_PROFILE_RELEASE_PANIC || "",
].join("|");
const files = [
  "server-rs/Cargo.toml",
  "server-rs/Cargo.lock",
  "server-rs/crates/af-adr-lint/Cargo.toml",
  "server-rs/crates/af-adr-lint/src/lib.rs",
].sort();
let keyIn = `profile=release\nos=${os}\nrustc=${rustc}\nenv=${envLine}\n`;
for (const rel of files) {
  const h = crypto.createHash("sha256").update(fs.readFileSync(path.join(root, rel))).digest("hex");
  keyIn += `${h}  ${rel}\n`;
}
process.stdout.write(crypto.createHash("sha256").update(keyIn).digest("hex"));
' "$target_repo"
}

EXACT_KEY=$(RUSTUP_HOME="$ORIG_RUSTUP_HOME" compute_lint_key "$FAST_REPO")
FAKE_XDG="$TMP_DIR/xdg-cache"
FAKE_CACHE_BIN_DIR="$FAKE_XDG/af-desk-lint-target/.af-adr-lint-cache/bin"
mkdir -p "$FAKE_CACHE_BIN_DIR"
cp "$FAST_BIN" "$FAKE_CACHE_BIN_DIR/af-adr-lint-$EXACT_KEY"
chmod +x "$FAKE_CACHE_BIN_DIR/af-adr-lint-$EXACT_KEY"
printf 'pub fn a() {}\nBAD_COMMENT_TOKEN\n' > "$FAST_REPO/sample.rs"
sleep 0.05
touch "$FAST_REPO/server-rs/crates/af-adr-lint/src/lib.rs"
expect_hook "exact hash cache works when src mtime is newer with same content" 2 "$(make_event claude fast-hash-hit first)" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$FAKE_XDG" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'forbidden comment' "$TMP_DIR/stderr"
RECHECK_CMD=$(sed -n 's/.*Re-run: \(.*\)\. Full log:.*/\1/p' "$TMP_DIR/stderr")
if [ -z "$RECHECK_CMD" ]; then
  echo "FAIL: could not extract Re-run command from stderr" >&2
  cat "$TMP_DIR/stderr" >&2
  exit 1
fi
case "$RECHECK_CMD" in
  *"--staged"*)
    echo "FAIL: unstaged Re-run command unexpectedly used --staged: $RECHECK_CMD" >&2
    exit 1
    ;;
esac
RECHECK_TMP="$TMP_DIR/recheck-tmp"
mkdir -p "$RECHECK_TMP"
RECHECK_RC=0
(cd "$FAST_REPO" && TMPDIR="$RECHECK_TMP" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$FAKE_XDG" sh -c "$RECHECK_CMD") >"$TMP_DIR/recheck-out" 2>"$TMP_DIR/recheck-err" || RECHECK_RC=$?
if [ "$RECHECK_RC" -eq 0 ]; then
  echo "FAIL: recommended unstaged Re-run command did not catch unstaged violation: $RECHECK_CMD" >&2
  exit 1
fi
if ! grep -q 'forbidden comment' "$TMP_DIR/recheck-err"; then
  echo "FAIL: recommended unstaged Re-run command missed expected diagnostic" >&2
  cat "$TMP_DIR/recheck-err" >&2
  exit 1
fi
if [ -n "$(ls -A "$RECHECK_TMP")" ]; then
  echo "FAIL: recommended unstaged Re-run command leaked temp files in $RECHECK_TMP" >&2
  ls -la "$RECHECK_TMP" >&2
  exit 1
fi
printf 'pub fn a() {}\n' > "$FAST_REPO/sample.rs"
(cd "$FAST_REPO" && TMPDIR="$RECHECK_TMP" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$FAKE_XDG" sh -c "$RECHECK_CMD") >"$TMP_DIR/recheck-out" 2>"$TMP_DIR/recheck-err"
printf 'pub fn a() {}\nBAD_COMMENT_TOKEN\n' > "$FAST_REPO/sample.rs"

EMPTY_XDG="$TMP_DIR/empty-xdg"
mkdir -p "$EMPTY_XDG"
expect_hook "missing cached bin emits advisory without cargo build" 0 "$(make_event claude fast-miss first)" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$EMPTY_XDG" HOME="$TMP_DIR/no-home" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'advisory: no cached af-adr-lint binary matches current source hash' "$TMP_DIR/stderr"
if grep -q 'FORBIDDEN_CARGO_BUILD' "$TMP_DIR/stderr"; then
  echo "FAIL: missing cached bin ran cargo" >&2
  exit 1
fi
expect_hook "missing cached bin agy returns allow_stop" 0 "$(make_event agy fast-miss first)" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$EMPTY_XDG" HOME="$TMP_DIR/no-home" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" agy
check_agy_json "missing cached bin agy" "allow_stop"

printf 'pub fn lint_changed() {}\n' >> "$FAST_REPO/server-rs/crates/af-adr-lint/src/lib.rs"
expect_hook "changed src content misses exact hash cache without cargo build" 0 "$(make_event claude fast-hash-miss first)" PATH="$FAKE_CARGO_DIR:$PATH" RUSTUP_HOME="$ORIG_RUSTUP_HOME" XDG_CACHE_HOME="$FAKE_XDG" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'advisory: no cached af-adr-lint binary matches current source hash' "$TMP_DIR/stderr"
if grep -q 'FORBIDDEN_CARGO_BUILD\|forbidden comment' "$TMP_DIR/stderr"; then
  echo "FAIL: changed src content executed cargo or mismatched binary" >&2
  exit 1
fi
git -C "$FAST_REPO" checkout -q -- server-rs/crates/af-adr-lint/src/lib.rs

printf 'pub fn lint_newer_for_explicit() {}\n' >> "$FAST_REPO/server-rs/crates/af-adr-lint/src/lib.rs"
expect_hook "explicit AF_ADR_LINT_BIN skips stale check" 2 "$(make_event claude fast-explicit first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_ADR_LINT_BIN="$FAST_BIN" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'forbidden comment' "$TMP_DIR/stderr"
git -C "$FAST_REPO" checkout -q -- server-rs/crates/af-adr-lint/src/lib.rs

cat > "$FAST_REPO/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
echo "legacy lint-diff invoked" >&2
exit 1
EOF
chmod +x "$FAST_REPO/tools/lint-diff.sh"
git -C "$FAST_REPO" add sample.rs
expect_hook "AFDESK_B_OFF falls back to legacy staged lint" 2 "$(make_event claude fast-off1 first)" PATH="$FAKE_CARGO_DIR:$PATH" AFDESK_B_OFF=1 AF_ADR_LINT_BIN="$FAST_BIN" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'legacy lint-diff invoked' "$TMP_DIR/stderr"
expect_hook "AF_STOP_HOOK_FAST_OFF falls back to legacy staged lint" 2 "$(make_event claude fast-off2 first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_STOP_HOOK_FAST_OFF=1 AF_ADR_LINT_BIN="$FAST_BIN" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude
grep -q 'legacy lint-diff invoked' "$TMP_DIR/stderr"

git -C "$FAST_REPO" reset -q HEAD sample.rs
git -C "$FAST_REPO" checkout -q -- sample.rs
rm -rf "$FAST_REPO/.git/af-dev-stop-hook"
expect_hook "clean tree skips node event parse when no state file exists" 0 '{not-valid-json' PATH="$NO_PARSER" AF_DESK_DEV_HOOKS=1 sh "$FAST_REPO/tools/dev-stop-hook.sh" claude

UNTRACKED_REPO="$TMP_DIR/untracked-repo"
git -C "$TMP_DIR" init -q "$UNTRACKED_REPO"
git -C "$UNTRACKED_REPO" config user.email "test@example.com"
git -C "$UNTRACKED_REPO" config user.name "Test"
mkdir -p "$UNTRACKED_REPO/tools" "$UNTRACKED_REPO/server-rs/crates/af-adr-lint/src"
cp "$REPO_ROOT/tools/dev-stop-hook.sh" "$UNTRACKED_REPO/tools/dev-stop-hook.sh"
printf 'pub fn lint() {}\n' > "$UNTRACKED_REPO/server-rs/crates/af-adr-lint/src/lib.rs"
PRINT_BIN_MARKER="$TMP_DIR/print-bin-called"
cat > "$UNTRACKED_REPO/tools/lint-diff.sh" <<EOF
#!/bin/sh
if [ "\${1:-}" = "--print-bin-path" ]; then
  : > "$PRINT_BIN_MARKER"
fi
exit 1
EOF
chmod +x "$UNTRACKED_REPO/tools/lint-diff.sh"
git -C "$UNTRACKED_REPO" add tools/dev-stop-hook.sh tools/lint-diff.sh server-rs/crates/af-adr-lint/src/lib.rs
git -C "$UNTRACKED_REPO" commit -q -m "init"
rm -f "$PRINT_BIN_MARKER"
printf 'untracked\n' > "$UNTRACKED_REPO/only-untracked.txt"
expect_hook "untracked-only tree skips --print-bin-path lookup" 0 "$(make_event claude fast-untracked first)" PATH="$FAKE_CARGO_DIR:$PATH" AF_DESK_DEV_HOOKS=1 sh "$UNTRACKED_REPO/tools/dev-stop-hook.sh" claude
if [ -e "$PRINT_BIN_MARKER" ]; then
  echo "FAIL: untracked-only tree invoked tools/lint-diff.sh --print-bin-path" >&2
  exit 1
fi

INIT_REPO="$TMP_DIR/init-repo"
git -C "$TMP_DIR" init -q "$INIT_REPO"
git -C "$INIT_REPO" config user.email "test@example.com"
git -C "$INIT_REPO" config user.name "Test"
mkdir -p "$INIT_REPO/tools"
cp "$REPO_ROOT/tools/dev-stop-hook.sh" "$INIT_REPO/tools/dev-stop-hook.sh"
printf 'BAD_COMMENT_TOKEN\n' > "$INIT_REPO/first.rs"
git -C "$INIT_REPO" add first.rs
expect_hook "initial commit without HEAD catches staged violation" 2 "$(make_event claude init-1 first)" AF_DESK_DEV_HOOKS=1 AF_ADR_LINT_BIN="$FAST_BIN" sh "$INIT_REPO/tools/dev-stop-hook.sh" claude
grep -q 'forbidden comment' "$TMP_DIR/stderr"

echo "g7-hook-smoke PASS (3-CLI configs + opt-in + 3-retry cap + same-state early stop + unfixable immediate release + agy JSON/bug-1923 + corrupt/missing guards + session/provider isolation + cap mutation + Git isolation + fast diff-file path + env deny)"
