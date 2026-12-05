use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_af-token-codemod");
const TARGETS: [&str; 4] = [
    "pane.rs",
    "nested/inner.rs",
    "nested/plain.rs",
    "nested/wide.rs",
];
const QUALIFIED_PREFIX: &str = "crate::theme::";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/token_codemod")
}

fn fresh_copy(name: &str) -> PathBuf {
    let dest = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("token_codemod_{name}"));
    if dest.exists() {
        fs::remove_dir_all(&dest).expect("clear old copy");
    }
    copy_dir(&fixture().join("src"), &dest);
    dest
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for entry in fs::read_dir(from).expect("read fixture") {
        let path = entry.expect("entry").path();
        let target = to.join(path.file_name().expect("name"));
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy");
        }
    }
}

fn run(root: &Path, mode: &str) -> Output {
    Command::new(BIN)
        .args(["--root", &root.display().to_string(), mode])
        .output()
        .expect("run af-token-codemod")
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout.clone()).expect("utf8")
}

fn theme_values(theme_src: &str) -> BTreeMap<String, f32> {
    let mut modules: Vec<String> = Vec::new();
    let mut values = BTreeMap::new();
    for line in theme_src.lines().map(str::trim) {
        if let Some(name) = line
            .strip_prefix("pub mod ")
            .and_then(|r| r.strip_suffix(" {"))
        {
            modules.push(name.to_string());
        } else if line == "}" {
            modules.pop();
        } else if let Some(rest) = line.strip_prefix("pub const ") {
            let Some((name, value)) = rest.split_once(": f32 = ") else {
                continue;
            };
            let Ok(value) = value.trim_end_matches(';').parse::<f32>() else {
                continue;
            };
            if !modules.is_empty() {
                values.insert(format!("{}::{name}", modules.join("::")), value);
            }
        }
    }
    values
}

fn px_arguments(src: &str) -> Vec<String> {
    let bytes = src.as_bytes();
    let mut args = Vec::new();
    let mut i = 0usize;
    while let Some(found) = src[i..].find("px(") {
        let at = i + found;
        i = at + 3;
        let prev = at.checked_sub(1).map(|p| bytes[p]);
        if prev.is_some_and(|b| b == b'.' || b == b'_' || b.is_ascii_alphanumeric()) {
            continue;
        }
        let mut depth = 1usize;
        let mut end = i;
        while depth > 0 {
            match bytes[end] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        let inner = src[i..end - 1].trim().trim_end_matches(',').trim();
        args.push(inner.to_string());
    }
    args
}

fn evaluate(arg: &str, theme: &BTreeMap<String, f32>) -> String {
    let numeric = arg.trim_end_matches("f32").replace('_', "");
    if let Ok(value) = numeric.parse::<f32>() {
        return format!("value:{value}");
    }
    let path = arg.strip_prefix(QUALIFIED_PREFIX).unwrap_or(arg);
    match theme.get(path) {
        Some(value) => format!("value:{value}"),
        None => format!("expr:{arg}"),
    }
}

fn px_values(src: &str, theme: &BTreeMap<String, f32>) -> Vec<String> {
    px_arguments(src)
        .iter()
        .map(|arg| evaluate(arg, theme))
        .collect()
}

#[test]
fn apply_keeps_every_px_value_and_matches_expected_output() {
    let root = fresh_copy("apply");
    let theme = theme_values(&fs::read_to_string(root.join("theme.rs")).expect("theme"));
    let before: Vec<String> = TARGETS
        .iter()
        .map(|rel| fs::read_to_string(root.join(rel)).expect("read before"))
        .collect();

    let out = stdout(&run(&root, "--apply"));

    for (rel, original) in TARGETS.iter().zip(&before) {
        let after = fs::read_to_string(root.join(rel)).expect("read after");
        assert_eq!(
            px_values(original, &theme),
            px_values(&after, &theme),
            "{rel}: a substitution changed a px value"
        );
        let expected =
            fs::read_to_string(fixture().join("expected").join(rel)).expect("expected output");
        assert_eq!(after, expected, "{rel}: output differs from expected");
    }
    assert!(
        out.ends_with("applied: 25 substitutions and 3 import edits in 4 files\n"),
        "{out}"
    );

    for untouched in ["theme.rs", "ui_components.rs"] {
        assert_eq!(
            fs::read(root.join(untouched)).expect("read"),
            fs::read(fixture().join("src").join(untouched)).expect("read fixture"),
            "{untouched} must not be rewritten"
        );
    }

    let again = stdout(&run(&root, "--apply"));
    let lines: Vec<&str> = again.lines().collect();
    assert!(lines[0].starts_with("rustfmt: "), "{again}");
    assert_eq!(
        lines[1..],
        ["applied: 0 substitutions and 0 import edits in 0 files"]
    );
}

#[test]
fn dirty_files_get_token_edits_without_reformatting() {
    let root = fresh_copy("dirty");
    let dirty = "use gpui::{Styled, div, px};\n\nuse crate::theme::space;\n\npub fn messy() -> impl Styled {\n    div().gap(px(8.0))  .p( px(6.0) ).w(px(240.0))\n}\n";
    fs::write(root.join("messy.rs"), dirty).expect("write dirty file");
    stdout(&run(&root, "--apply"));
    let expected = "use gpui::{Styled, div, px};\n\nuse crate::theme::space;\n\npub fn messy() -> impl Styled {\n    div().gap(px(space::S2U))  .p( px(space::S1_5U) ).w(px(240.0))\n}\n";
    assert_eq!(
        fs::read_to_string(root.join("messy.rs")).expect("read"),
        expected
    );
}

#[cfg(unix)]
#[test]
fn a_formatter_failure_writes_no_file() {
    use std::os::unix::fs::PermissionsExt;

    let root = fresh_copy("atomic");
    fs::write(
        root.join("zz_last.rs"),
        "use gpui::{div, px};\n\nuse crate::theme::space;\n\npub fn last() {\n    div().gap(px(8.0));\n    let _ = \"FAIL_FORMAT\";\n}\n",
    )
    .expect("write failing file");
    let fake_dir = root.with_file_name("token_codemod_atomic_bin");
    fs::create_dir_all(&fake_dir).expect("fake bin dir");
    let fake = fake_dir.join("rustfmt");
    fs::write(
        &fake,
        "#!/bin/sh\ninput=$(cat)\ncase \"$input\" in *FAIL_FORMAT*) echo forced >&2; exit 1;; esac\nprintf '%s\\n' \"$input\"\n",
    )
    .expect("write fake rustfmt");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = format!(
        "{}:{}",
        fake_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let snapshot: Vec<Vec<u8>> = TARGETS
        .iter()
        .chain(["zz_last.rs"].iter())
        .map(|rel| fs::read(root.join(rel)).expect("read before"))
        .collect();

    let output = Command::new(BIN)
        .env("PATH", path)
        .args(["--root", &root.display().to_string(), "--apply"])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no file was written"));
    for (rel, before) in TARGETS.iter().chain(["zz_last.rs"].iter()).zip(&snapshot) {
        assert_eq!(
            &fs::read(root.join(rel)).expect("read after"),
            before,
            "{rel} was written although formatting failed"
        );
    }
}

#[test]
fn dry_run_is_deterministic_and_writes_nothing() {
    let root = fresh_copy("dry_run");
    let first = stdout(&run(&root, "--dry-run"));
    let second = stdout(&run(&root, "--dry-run"));
    assert_eq!(first, second);
    let expected_lines = [
        "pane.rs:3: import crate::theme::{border, type_scale}",
        "pane.rs:11: px(6.0) -> px(space::S1_5U)",
        "pane.rs:33: px(4.0) -> px(space::S1U)",
        "pane.rs:52: px(12.0) -> px(crate::theme::space::S3U)",
        "nested/inner.rs:9: px(12.0) -> px(type_scale::legacy::T12)",
        "nested/plain.rs:4: import crate::theme::{radius, space}",
    ];
    for line in expected_lines {
        assert!(
            first.lines().any(|l| l == line),
            "missing `{line}`:\n{first}"
        );
    }
    assert!(!first.contains("ui_components.rs"));
    assert!(first.ends_with("dry-run: 25 substitutions and 3 import edits in 4 files\n"));

    for rel in TARGETS {
        assert_eq!(
            fs::read(root.join(rel)).expect("read"),
            fs::read(fixture().join("src").join(rel)).expect("read fixture"),
            "dry run rewrote {rel}"
        );
    }
}

#[test]
fn report_classifies_value_by_usage() {
    let root = fresh_copy("report");
    let report = stdout(&run(&root, "--report"));
    assert_eq!(report, stdout(&run(&root, "--report")));
    let expected_lines = [
        "files: 4",
        "padding      spacing           7            5            2            0            0            0            0",
        "margin       spacing           3            3            0            0            0            0            0",
        "spacing            16 off-scale    -                               1",
        "size              240 dim          -                               1",
        "text               13 off-scale    -                               1",
        "line-height        22 ambiguous    -                               1",
        "radius              6 off-scale    -                               1",
        ".max()                                1",
        "(not a method argument)               1",
        "[px expression] px(...) holding a non-zero literal inside an expression: 1",
        "border       border            1            0            0            0            1            0            0",
        "totals: px-literal=34 px-expression=1 helper=4 substitutable-now=25",
    ];
    for line in expected_lines {
        assert!(
            report.lines().any(|l| l == line),
            "missing line `{line}` in report:\n{report}"
        );
    }
}

#[test]
fn rejects_files_outside_the_target_set() {
    let root = fresh_copy("reject");
    let output = Command::new(BIN)
        .args([
            "--root",
            &root.display().to_string(),
            "--file",
            "ui_components.rs",
            "--apply",
        ])
        .output()
        .expect("run");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        fs::read(root.join("ui_components.rs")).expect("read"),
        fs::read(fixture().join("src/ui_components.rs")).expect("read fixture")
    );
}
