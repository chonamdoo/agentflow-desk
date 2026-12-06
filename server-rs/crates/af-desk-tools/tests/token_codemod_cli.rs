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

fn design_values(src: &str, theme: &BTreeMap<String, f32>) -> Vec<String> {
    let mut events: Vec<(usize, String)> = Vec::new();
    let bytes = src.as_bytes();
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
        events.push((at, evaluate(inner, theme)));
    }
    let tokens = af_desk_tools::token_codemod::lexer::tokenize(src);
    let skipped = af_desk_tools::token_codemod::scan::test_item_ranges(src, &tokens);
    for idx in 0..tokens.len() {
        let tok = tokens[idx];
        if skipped.iter().any(|r| r.contains(&tok.start)) {
            continue;
        }
        let is_unit_call = idx > 0
            && tokens[idx - 1].is_punct(src, ".")
            && tokens.get(idx + 1).is_some_and(|t| t.is_punct(src, "("))
            && tokens.get(idx + 2).is_some_and(|t| t.is_punct(src, ")"));
        if is_unit_call
            && let Some((_, value)) =
                af_desk_tools::token_codemod::scan::helper_value(tok.text(src))
        {
            events.push((tok.start, format!("value:{value}")));
        }
    }
    events.sort_by_key(|(pos, _)| *pos);
    events.into_iter().map(|(_, v)| v).collect()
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
            design_values(original, &theme),
            design_values(&after, &theme),
            "{rel}: a substitution changed a px or helper value"
        );
        let expected =
            fs::read_to_string(fixture().join("expected").join(rel)).expect("expected output");
        assert_eq!(after, expected, "{rel}: output differs from expected");
    }
    assert!(
        out.ends_with("applied: 38 substitutions and 3 import edits in 4 files\n"),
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
    let dirty = "use gpui::{Styled, div, px};\n\nuse crate::theme::space;\n\npub fn messy() -> impl Styled {\n    div().gap(px(8.0))  .p( px(6.0) ).rounded_md().w(px(240.0))\n}\n";
    fs::write(root.join("messy.rs"), dirty).expect("write dirty file");
    stdout(&run(&root, "--apply"));
    let expected = "use gpui::{Styled, div, px};\n\nuse crate::theme::{radius, space};\n\npub fn messy() -> impl Styled {\n    div().gap(px(space::S2U))  .p( px(space::S1_5U) ).rounded(px(radius::legacy::R6)).w(px(240.0))\n}\n";
    assert_eq!(
        fs::read_to_string(root.join("messy.rs")).expect("read"),
        expected
    );
}

#[test]
fn helper_only_file_without_px_import_uses_qualified_gpui_px() {
    let root = fresh_copy("no_px_import");
    let src = "use gpui::{Styled, div};\n\npub fn pill() -> impl Styled {\n    div().px_2p5().rounded_lg().text_xs().border_l_2()\n}\n";
    fs::write(root.join("pill.rs"), src).expect("write pill");
    let out = stdout(&run(&root, "--apply"));
    assert!(
        out.contains("pill.rs:1: import crate::theme::{border, radius, space, type_scale}"),
        "{out}"
    );
    let expected = "use gpui::{Styled, div};\n\nuse crate::theme::{border, radius, space, type_scale};\n\npub fn pill() -> impl Styled {\n    div()\n        .px(gpui::px(space::S2_5U))\n        .rounded(gpui::px(radius::legacy::R8))\n        .text_size(gpui::px(type_scale::legacy::T12))\n        .border_l(gpui::px(border::THICK))\n}\n";
    assert_eq!(
        fs::read_to_string(root.join("pill.rs")).expect("read"),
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
        "pane.rs:20: px(18.0) -> px(type_scale::LH_UI)",
        "pane.rs:21: px(19.0) -> px(type_scale::legacy::LH_19)",
        "pane.rs:24: px(6.0) -> px(radius::legacy::R6)",
        "pane.rs:35: px(4.0) -> px(space::S1U)",
        "pane.rs:37: .p_2() -> .p(px(space::S2U))",
        "pane.rs:41: .rounded_md() -> .rounded(px(radius::legacy::R6))",
        "pane.rs:44: .text_xs() -> .text_size(px(type_scale::legacy::T12))",
        "pane.rs:47: .border_2() -> .border(px(border::THICK))",
        "pane.rs:48: .border_l_2() -> .border_l(px(border::THICK))",
        "pane.rs:63: px(12.0) -> px(crate::theme::space::S3U)",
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
    assert!(first.ends_with("dry-run: 38 substitutions and 3 import edits in 4 files\n"));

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
        "line-height        19 legacy       type_scale::legacy::LH_19       1",
        "line-height        22 ambiguous    -                               1",
        "radius              6 legacy       radius::legacy::R6              1",
        ".max()                                1",
        "(not a method argument)               1",
        "[px expression] px(...) holding a non-zero literal inside an expression: 1",
        "radius              4 legacy       radius::legacy::R4              1",
        "radius              6 legacy       radius::legacy::R6              1",
        "radius              8 legacy       radius::legacy::R8              1",
        "radius             12 scale        radius::LG                      1",
        "border              2 scale        border::THICK                   2",
        "totals: px-literal=36 px-expression=1 helper=13 substitutable-now=38",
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

#[test]
fn rewritten_pattern_shadowed_px_files_compile_with_rustc() {
    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let root = fresh_copy("rustc_compile");
    let _guard = TempDirGuard(root.clone());
    let cases = [
        (
            "for_loop",
            r#"use gpui::{Div, Styled, div, px};

pub fn run_case() -> Div {
    let mut last = div().p(px(1.0));
    for px in [1.0_f32] {
        let _ = px;
        last = div().p_2();
    }
    last
}
"#,
        ),
        (
            "match_arm",
            r#"use gpui::{Div, Styled, div, px};

pub fn run_case(v: Option<f32>) -> Div {
    match v {
        Some(px) => {
            let _ = px;
            div().p_2()
        }
        None => div().p(px(1.0)),
    }
}
"#,
        ),
        (
            "closure_second_param",
            r#"use gpui::{Div, Styled, div, px};

fn call_pair(f: impl Fn((), f32) -> Div) -> Div {
    f((), 1.0)
}

pub fn run_case() -> Div {
    let _ = div().p(px(1.0));
    call_pair(|el, px| {
        let _ = (el, px);
        div().p_2()
    })
}
"#,
        ),
        (
            "if_let_arm",
            r#"use gpui::{Div, Styled, div, px};

pub fn run_case(v: Option<f32>) -> Div {
    if let Some(px) = v {
        let _ = px;
        div().p_2()
    } else {
        div().p(px(1.0))
    }
}
"#,
        ),
        (
            "struct_destructure",
            r#"use gpui::{Div, Styled, div, px};

pub struct Boxed {
    pub px: f32,
}

pub fn run_case(s: Boxed) -> Div {
    let Boxed { px, .. } = s;
    let _ = px;
    div().p_2().p(gpui::px(1.0))
}
"#,
        ),
    ];

    for (name, snippet) in cases {
        fs::write(root.join(format!("{name}.rs")), snippet).expect("write case");
    }
    stdout(&run(&root, "--apply"));

    for (name, _) in cases {
        let rewritten =
            fs::read_to_string(root.join(format!("{name}.rs"))).expect("read rewritten case");
        assert!(
            rewritten.contains("gpui::px(space::S2U)"),
            "{name}: expected gpui::px qualification:\n{rewritten}"
        );
        let crate_src = format!(
            r#"pub mod gpui {{
    #[derive(Clone, Copy)]
    pub struct Pixels(pub f32);
    pub fn px(v: f32) -> Pixels {{
        Pixels(v)
    }}
    pub trait Styled: Sized {{
        fn p(self, _v: Pixels) -> Self {{
            self
        }}
    }}
    pub struct Div;
    impl Styled for Div {{}}
    pub fn div() -> Div {{
        Div
    }}
}}

pub mod theme {{
    pub mod space {{
        pub const S2U: f32 = 8.0;
    }}
}}

{rewritten}
"#
        );
        let lib_rs = root.join(format!("compile_{name}.rs"));
        let out_rlib = root.join(format!("libcompile_{name}.rlib"));
        fs::write(&lib_rs, crate_src).expect("write compile source");
        let rustc = Command::new("rustc")
            .args([
                "--edition",
                "2024",
                "--crate-type",
                "lib",
                "-o",
                &out_rlib.display().to_string(),
                &lib_rs.display().to_string(),
            ])
            .output()
            .expect("invoke rustc");
        assert!(
            rustc.status.success(),
            "{name}: rustc failed ({:?}):\nstdout:\n{}\nstderr:\n{}",
            rustc.status.code(),
            String::from_utf8_lossy(&rustc.stdout),
            String::from_utf8_lossy(&rustc.stderr)
        );
    }
}
