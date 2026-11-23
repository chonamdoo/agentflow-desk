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

cp -- "$script_dir/android.gradle" "$target/android.gradle"
mkdir -p -- "$target/screen"
cp -- "$script_dir/screen/build.gradle" "$script_dir/screen/settings.gradle" "$target/screen/"

mkdir -p -- "$target/src/main/java/com/example/android"
mkdir -p -- "$target/src/main/res/values"
mkdir -p -- "$target/src/test/java/com/example/android"
mkdir -p -- "$target/src/screenTest/java/com/example/android"

cp -- "$script_dir/src/main/AndroidManifest.xml" "$target/src/main/AndroidManifest.xml"
cp -- "$script_dir/src/main/res/values/ids.xml" "$target/src/main/res/values/ids.xml"
cp -- "$script_dir/src/main/java/com/example/android/Counter.kt" "$target/src/main/java/com/example/android/Counter.kt"
cp -- "$script_dir/src/main/java/com/example/android/MainActivity.kt" "$target/src/main/java/com/example/android/MainActivity.kt"
cp -- "$script_dir/src/test/java/com/example/android/ItemUnitTest.kt" "$target/src/test/java/com/example/android/ItemUnitTest.kt"
cp -- "$script_dir/src/screenTest/java/com/example/android/MainActivityTest.kt" "$target/src/screenTest/java/com/example/android/MainActivityTest.kt"

git add -A
git commit -q -m "good"
git tag good

sed 's/return counter + delta/return -1/' "$script_dir/src/main/java/com/example/android/Counter.kt" > "$target/src/main/java/com/example/android/Counter.kt"
git add -A
git commit -q -m "broken"
git tag broken

cp "$script_dir/src/main/java/com/example/android/Counter.kt" "$target/src/main/java/com/example/android/Counter.kt"
sed '/button.setOnClickListener {/,/}/d' "$script_dir/src/main/java/com/example/android/MainActivity.kt" > "$target/src/main/java/com/example/android/MainActivity.kt"
git add -A
git commit -q -m "e2e-only"
git tag e2e-only

test "$(git rev-list --all --count)" -eq 3
test "$(git tag --list --sort=refname)" = "$(printf 'broken\ne2e-only\ngood')"
test "$(git rev-parse good)" = "$(git rev-parse HEAD~2)"
test "$(git rev-parse broken)" = "$(git rev-parse HEAD~1)"
test "$(git rev-parse e2e-only)" = "$(git rev-parse HEAD)"
test -z "$(git status --porcelain --ignored)"
