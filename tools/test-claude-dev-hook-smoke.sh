#!/bin/sh
set -eu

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
echo "stub lint fail" >&2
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
ADV_OUT=$(cd "$REPO_TMP/server-rs" && env -u CLAUDE_PROJECT_DIR AF_DESK_DEV_HOOKS=1 sh -c "$HOOK_CMD" 2>&1)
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

if AF_DESK_DEV_HOOKS=1 sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" --strict >/dev/null 2>&1; then
  echo "FAIL: --strict passed when lint-diff failed" >&2
  exit 1
fi

git -C "$REPO_TMP" commit -q -m "commit staged lib"
git -C "$REPO_TMP" mv outside.rs server-rs/moved.rs
RENAME_OUT=$(AF_DESK_DEV_HOOKS=1 sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" 2>&1)
case "$RENAME_OUT" in
  *"server-rs/AGENTS.md"* ) ;;
  * ) echo "FAIL: rename destination into server-rs missed AGENTS.md advisory: $RENAME_OUT" >&2; exit 1 ;;
esac

cat > "$REPO_TMP/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod +x "$REPO_TMP/tools/lint-diff.sh"
AF_DESK_DEV_HOOKS=1 sh "$REPO_TMP/tools/claude-dev-hook.sh" --repo-root "$REPO_TMP" --strict >/dev/null 2>&1

echo "g7-hook-smoke PASS (settings.json + git ls-files + 3 config/hook disable-to-fail + opt-in/cwd/rename/strict/read-only)"
