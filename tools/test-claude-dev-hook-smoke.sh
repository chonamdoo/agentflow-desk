#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

node -e '
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(process.argv[1]);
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
for (const rule of deny) {
  if (typeof rule !== "string" || !/^(Read|Edit|Write)\(\.\//.test(rule)) {
    fail("deny rule must stay project-scoped with ./ prefix: " + rule);
  }
  if (rule.includes("settings.local") || rule.includes("~") || rule.includes("$HOME") || rule.includes(".ssh") || rule.includes("id_")) {
    fail("deny rule must not reference local overrides, home dir, or user secrets: " + rule);
  }
}

const stopHooks = settings?.hooks?.Stop;
if (!Array.isArray(stopHooks) || stopHooks.length !== 1) {
  fail(".claude/settings.json hooks.Stop must have 1 group");
}
const cmd = stopHooks[0]?.hooks?.[0]?.command;
if (cmd !== "sh tools/claude-dev-hook.sh") {
  fail("unexpected Stop hook command: " + cmd);
}

const hookSrc = fs.readFileSync(path.join(root, "tools/claude-dev-hook.sh"), "utf8");
for (const forbidden of ["settings.local", "~/.claude", "run.done", "git add", "git commit", "sed -i", "--write"]) {
  if (hookSrc.includes(forbidden)) {
    fail("tools/claude-dev-hook.sh contains forbidden token: " + forbidden);
  }
}
' "$REPO_ROOT"

TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-g7-smoke.XXXXXX")
trap 'rm -rf "$TMP_DIR"' EXIT

git -C "$TMP_DIR" init -q
git -C "$TMP_DIR" config user.email "test@example.com"
git -C "$TMP_DIR" config user.name "Test"
mkdir -p "$TMP_DIR/tools" "$TMP_DIR/server-rs/src"
cp "$REPO_ROOT/tools/claude-dev-hook.sh" "$TMP_DIR/tools/claude-dev-hook.sh"
printf 'pub fn sample() {}\n' > "$TMP_DIR/server-rs/src/lib.rs"
printf '# server-rs\n' > "$TMP_DIR/server-rs/AGENTS.md"
git -C "$TMP_DIR" add tools/claude-dev-hook.sh server-rs/src/lib.rs server-rs/AGENTS.md
git -C "$TMP_DIR" commit -q -m "init"

cat > "$TMP_DIR/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
echo "stub lint fail" >&2
exit 1
EOF
chmod +x "$TMP_DIR/tools/lint-diff.sh"

printf 'pub fn staged_change() {}\n' >> "$TMP_DIR/server-rs/src/lib.rs"
BEFORE_HASH=$(shasum -a 256 "$TMP_DIR/server-rs/src/lib.rs" | awk '{print $1}')
git -C "$TMP_DIR" add server-rs/src/lib.rs

OFF_OUT=$(env -u AF_DESK_DEV_HOOKS sh "$TMP_DIR/tools/claude-dev-hook.sh" --repo-root "$TMP_DIR" --strict 2>&1)
if [ -n "$OFF_OUT" ]; then
  echo "FAIL: opt-in OFF emitted output: $OFF_OUT" >&2
  exit 1
fi

ADV_OUT=$(AF_DESK_DEV_HOOKS=1 sh "$TMP_DIR/tools/claude-dev-hook.sh" --repo-root "$TMP_DIR" 2>&1)
AFTER_ADV_HASH=$(shasum -a 256 "$TMP_DIR/server-rs/src/lib.rs" | awk '{print $1}')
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

if AF_DESK_DEV_HOOKS=1 sh "$TMP_DIR/tools/claude-dev-hook.sh" --repo-root "$TMP_DIR" --strict >/dev/null 2>&1; then
  echo "FAIL: --strict passed when lint-diff failed" >&2
  exit 1
fi

cat > "$TMP_DIR/tools/lint-diff.sh" <<'EOF'
#!/bin/sh
exit 0
EOF
chmod +x "$TMP_DIR/tools/lint-diff.sh"
AF_DESK_DEV_HOOKS=1 sh "$TMP_DIR/tools/claude-dev-hook.sh" --repo-root "$TMP_DIR" --strict >/dev/null 2>&1

echo "g7-hook-smoke PASS (settings.json + .gitignore + .ignore + opt-in/advisory/strict/read-only)"
