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
cp "$script_dir/jest.config.js" "$target/jest.config.js"

mkdir -p "$target/src"
mkdir -p "$target/src/__tests__"
mkdir -p "$target/src/screens/__tests__"

cp "$script_dir/src/Counter.ts" "$target/src/Counter.ts"
cp "$script_dir/src/App.tsx" "$target/src/App.tsx"
cp "$script_dir/src/__tests__/Counter.test.ts" "$target/src/__tests__/Counter.test.ts"
cp "$script_dir/src/screens/__tests__/AppScreen.test.tsx" "$target/src/screens/__tests__/AppScreen.test.tsx"

git add -A
git commit -q -m "good"
git tag -f good

sed -i.bak 's/return count + 1/return count/' "$target/src/Counter.ts"
rm -f "$target/src/Counter.ts.bak"
git add -A
git commit -q -m "broken"
git tag -f broken

cp "$script_dir/src/Counter.ts" "$target/src/Counter.ts"
sed -i.bak 's/onPress={handlePress}//' "$target/src/App.tsx"
rm -f "$target/src/App.tsx.bak"
git add -A
git commit -q -m "e2e-only"
git tag -f e2e-only
