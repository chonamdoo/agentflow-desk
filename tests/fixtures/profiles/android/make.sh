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

mkdir -p "$target/src/main"
mkdir -p "$target/src/main/java/com/example/android"
mkdir -p "$target/src/test/java/com/example/android"
mkdir -p "$target/src/screenTest/java/com/example/android"

cp "$script_dir/src/main/AndroidManifest.xml" "$target/src/main/AndroidManifest.xml"
cp "$script_dir/src/main/java/com/example/android/MainActivity.kt" "$target/src/main/java/com/example/android/MainActivity.kt"
cp "$script_dir/src/test/java/com/example/android/ItemUnitTest.kt" "$target/src/test/java/com/example/android/ItemUnitTest.kt"
cp "$script_dir/src/screenTest/java/com/example/android/MainActivityTest.kt" "$target/src/screenTest/java/com/example/android/MainActivityTest.kt"

git add -A
git commit -q -m "good"
git tag -f good

sed -i.bak 's/return counter + delta/return -1/' "$target/src/main/java/com/example/android/MainActivity.kt"
rm -f "$target/src/main/java/com/example/android/MainActivity.kt.bak"
git add -A
git commit -q -m "broken"
git tag -f broken

cp "$script_dir/src/main/java/com/example/android/MainActivity.kt" "$target/src/main/java/com/example/android/MainActivity.kt"
sed -i.bak '/button.setOnClickListener {/,/}/d' "$target/src/main/java/com/example/android/MainActivity.kt"
rm -f "$target/src/main/java/com/example/android/MainActivity.kt.bak"
git add -A
git commit -q -m "e2e-only"
git tag -f e2e-only
