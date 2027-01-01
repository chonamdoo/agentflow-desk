#!/bin/sh
set -eu

nl="$(printf '\nx')"
nl="${nl%x}"

target="${1:-.}"
mkdir -p -- "$target"
target_x="$(cd -- "$target" && pwd && printf x)"
target="${target_x%"${nl}x"}"
script_parent_x="$(dirname -- "$0" && printf x)"
script_parent="${script_parent_x%"${nl}x"}"
script_dir_x="$(cd -- "$script_parent" && pwd && printf x)"
script_dir="${script_dir_x%"${nl}x"}"

entries_x="$(ls -Aq -- "$target" && printf x)"
if [ "$entries_x" != "x" ]; then
    printf 'Fixture target must be empty: %s\n' "$target" >&2
    exit 1
fi

git init -q --template= -b main -- "$target"
cd -- "$target"
git config user.name "afdesk-test"
git config user.email "afdesk-test@example.com"

cp -- "$script_dir/package.json" "$target/package.json"
cp -- "$script_dir/package-lock.json" "$target/package-lock.json"
cp -- "$script_dir/tsconfig.json" "$target/tsconfig.json"
cp -- "$script_dir/vite.config.ts" "$target/vite.config.ts"
cp -- "$script_dir/playwright.config.ts" "$target/playwright.config.ts"
cp -- "$script_dir/index.html" "$target/index.html"

mkdir -p -- "$target/src" "$target/e2e" "$target/scripts"
cp -- "$script_dir/scripts/lint.mjs" "$target/scripts/lint.mjs"
cp -- "$script_dir/src/main.tsx" "$target/src/main.tsx"
cp -- "$script_dir/src/App.tsx" "$target/src/App.tsx"
cp -- "$script_dir/src/App.test.tsx" "$target/src/App.test.tsx"
cp -- "$script_dir/e2e/app.spec.ts" "$target/e2e/app.spec.ts"

git add -A
git commit -q -m "good"
git tag good

sed 's/setItems(\[...items, input.trim()\])/setItems([])/' "$script_dir/src/App.tsx" > "$target/src/App.tsx"
git add -A
git commit -q -m "broken"
git tag broken

sed 's/aria-label="Add Item" onClick/aria-label="Add Item" style={{ display: "none" }} onClick/' "$script_dir/src/App.tsx" > "$target/src/App.tsx"
git add -A
git commit -q -m "e2e-only"
git tag e2e-only

test "$(git rev-list --all --count)" -eq 3
test "$(git tag --list --sort=refname)" = "$(printf 'broken\ne2e-only\ngood')"
test "$(git rev-parse good)" = "$(git rev-parse HEAD~2)"
test "$(git rev-parse broken)" = "$(git rev-parse HEAD~1)"
test "$(git rev-parse e2e-only)" = "$(git rev-parse HEAD)"
test -z "$(git status --porcelain --ignored)"
