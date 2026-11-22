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

cp "$script_dir/settings.gradle" "$target/settings.gradle"
cp "$script_dir/build.gradle" "$target/build.gradle"
cp "$script_dir/gradlew" "$target/gradlew"
chmod +x "$target/gradlew"

mkdir -p "$target/src/main/java/com/example/backend"
mkdir -p "$target/src/test/java/com/example/backend"
mkdir -p "$target/src/e2eTest/java/com/example/backend"

cp "$script_dir/src/main/java/com/example/backend/Application.java" "$target/src/main/java/com/example/backend/Application.java"
cp "$script_dir/src/main/java/com/example/backend/Item.java" "$target/src/main/java/com/example/backend/Item.java"
cp "$script_dir/src/main/java/com/example/backend/ItemRepository.java" "$target/src/main/java/com/example/backend/ItemRepository.java"
cp "$script_dir/src/main/java/com/example/backend/ItemService.java" "$target/src/main/java/com/example/backend/ItemService.java"
cp "$script_dir/src/main/java/com/example/backend/ItemController.java" "$target/src/main/java/com/example/backend/ItemController.java"
cp "$script_dir/src/test/java/com/example/backend/ItemServiceTest.java" "$target/src/test/java/com/example/backend/ItemServiceTest.java"
cp "$script_dir/src/e2eTest/java/com/example/backend/ItemE2ETest.java" "$target/src/e2eTest/java/com/example/backend/ItemE2ETest.java"

git add -A
git commit -q -m "good"
git tag -f good

sed -i.bak 's/return itemRepository.findAll();/return null;/' "$target/src/main/java/com/example/backend/ItemService.java"
rm -f "$target/src/main/java/com/example/backend/ItemService.java.bak"
git add -A
git commit -q -m "broken"
git tag -f broken

cp "$script_dir/src/main/java/com/example/backend/ItemService.java" "$target/src/main/java/com/example/backend/ItemService.java"
sed -i.bak 's/@RequestMapping("\/items")/@RequestMapping("\/other-items")/' "$target/src/main/java/com/example/backend/ItemController.java"
rm -f "$target/src/main/java/com/example/backend/ItemController.java.bak"
git add -A
git commit -q -m "e2e-only"
git tag -f e2e-only
