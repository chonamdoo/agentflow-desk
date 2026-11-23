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
cp -- "$script_dir/jest.config.js" "$target/jest.config.js"
cp -- "$script_dir/babel.config.js" "$target/babel.config.js"
cp -- "$script_dir/tsconfig.json" "$target/tsconfig.json"

mkdir -p -- "$target/scripts"
cp -- "$script_dir/scripts/lint.mjs" "$target/scripts/lint.mjs"

mkdir -p -- "$target/src"
mkdir -p -- "$target/src/__tests__"
mkdir -p -- "$target/src/screens/__tests__"

cp -- "$script_dir/src/Counter.ts" "$target/src/Counter.ts"
cp -- "$script_dir/src/App.tsx" "$target/src/App.tsx"
cp -- "$script_dir/src/__tests__/Counter.test.ts" "$target/src/__tests__/Counter.test.ts"
cp -- "$script_dir/src/screens/__tests__/AppScreen.test.tsx" "$target/src/screens/__tests__/AppScreen.test.tsx"

git add -A
git commit -q -m "good"
git tag good

sed 's/return count + 1/return count - 999/' "$script_dir/src/Counter.ts" > "$target/src/Counter.ts"
git add -A
git commit -q -m "broken"
git tag broken

cp "$script_dir/src/Counter.ts" "$target/src/Counter.ts"
sed 's/onPress={handlePress}//' "$script_dir/src/App.tsx" > "$target/src/App.tsx"
git add -A
git commit -q -m "e2e-only"
git tag e2e-only

test "$(git rev-list --all --count)" -eq 3
test "$(git tag --list --sort=refname)" = "$(printf 'broken\ne2e-only\ngood')"
test "$(git rev-parse good)" = "$(git rev-parse HEAD~2)"
test "$(git rev-parse broken)" = "$(git rev-parse HEAD~1)"
test "$(git rev-parse e2e-only)" = "$(git rev-parse HEAD)"
test -z "$(git status --porcelain --ignored)"
