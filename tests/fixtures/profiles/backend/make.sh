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

cp -- "$script_dir/settings.gradle" "$target/settings.gradle"
cp -- "$script_dir/build.gradle" "$target/build.gradle"
cp -- "$script_dir/gradlew" "$target/gradlew"
chmod +x "$target/gradlew"
mkdir -p -- "$target/gradle/wrapper"
cp -- "$script_dir/gradle/wrapper/gradle-wrapper.jar" "$script_dir/gradle/wrapper/gradle-wrapper.properties" "$target/gradle/wrapper/"

mkdir -p -- "$target/src/main/java/com/example/backend"
mkdir -p -- "$target/src/test/java/com/example/backend"
mkdir -p -- "$target/src/e2eTest/java/com/example/backend"

cp -- "$script_dir/src/main/java/com/example/backend/Application.java" "$target/src/main/java/com/example/backend/Application.java"
cp -- "$script_dir/src/main/java/com/example/backend/Item.java" "$target/src/main/java/com/example/backend/Item.java"
cp -- "$script_dir/src/main/java/com/example/backend/ItemRepository.java" "$target/src/main/java/com/example/backend/ItemRepository.java"
cp -- "$script_dir/src/main/java/com/example/backend/ItemService.java" "$target/src/main/java/com/example/backend/ItemService.java"
cp -- "$script_dir/src/main/java/com/example/backend/ItemController.java" "$target/src/main/java/com/example/backend/ItemController.java"
cp -- "$script_dir/src/test/java/com/example/backend/ItemServiceTest.java" "$target/src/test/java/com/example/backend/ItemServiceTest.java"
cp -- "$script_dir/src/e2eTest/java/com/example/backend/ItemE2ETest.java" "$target/src/e2eTest/java/com/example/backend/ItemE2ETest.java"

git add -A
git commit -q -m "good"
git tag good

sed 's/return itemRepository.findAll();/return null;/' "$script_dir/src/main/java/com/example/backend/ItemService.java" > "$target/src/main/java/com/example/backend/ItemService.java"
git add -A
git commit -q -m "broken"
git tag broken

cp "$script_dir/src/main/java/com/example/backend/ItemService.java" "$target/src/main/java/com/example/backend/ItemService.java"
sed 's/@RequestMapping("\/items")/@RequestMapping("\/other-items")/' "$script_dir/src/main/java/com/example/backend/ItemController.java" > "$target/src/main/java/com/example/backend/ItemController.java"
git add -A
git commit -q -m "e2e-only"
git tag e2e-only

test "$(git rev-list --all --count)" -eq 3
test "$(git tag --list --sort=refname)" = "$(printf 'broken\ne2e-only\ngood')"
test "$(git rev-parse good)" = "$(git rev-parse HEAD~2)"
test "$(git rev-parse broken)" = "$(git rev-parse HEAD~1)"
test "$(git rev-parse e2e-only)" = "$(git rev-parse HEAD)"
test -z "$(git status --porcelain --ignored)"
