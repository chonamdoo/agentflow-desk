#!/bin/sh
set -eu

target="${1:-.}"
mkdir -p "$target"
target="$(cd "$target" && pwd)"
script_dir="$(cd "$(dirname "$0")" && pwd)"

if [ ! -d "$target/.git" ]; then
    git init -q "$target"
fi

cd "$target"
git config user.name "afdesk-test"
git config user.email "afdesk-test@example.com"

cp "$script_dir/package.json" "$target/package.json"
cp "$script_dir/tsconfig.json" "$target/tsconfig.json"
cp "$script_dir/vite.config.ts" "$target/vite.config.ts"
cp "$script_dir/playwright.config.ts" "$target/playwright.config.ts"
cp "$script_dir/index.html" "$target/index.html"

mkdir -p "$target/src" "$target/e2e"
cp "$script_dir/src/main.tsx" "$target/src/main.tsx"
cp "$script_dir/src/App.tsx" "$target/src/App.tsx"
cp "$script_dir/src/App.test.tsx" "$target/src/App.test.tsx"
cp "$script_dir/e2e/app.spec.ts" "$target/e2e/app.spec.ts"

git add -A
git commit -q -m "good"
git tag -f good

sed -i.bak 's/setItems(\[...items, input.trim()\])/setItems([])/' "$target/src/App.tsx"
rm -f "$target/src/App.tsx.bak"
git add -A
git commit -q -m "broken"
git tag -f broken

cp "$script_dir/src/App.tsx" "$target/src/App.tsx"
sed -i.bak 's/onClick={handleAdd}/onClick={handleAdd} style={{ display: "none" }}/' "$target/src/App.tsx"
rm -f "$target/src/App.tsx.bak"
git add -A
git commit -q -m "e2e-only"
git tag -f e2e-only
