#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.email=t@example.com", "-c", "user.name=t"])
        .args(args)
        .current_dir(root)
        .output()
        .expect("git");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, content).expect("write");
}

fn lint(root: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_af-adr-lint"))
        .arg("--repo-root")
        .arg(root)
        .args(args)
        .output()
        .expect("af-adr-lint");
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.code(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[test]
fn core_changes_run_core_lint_and_keep_the_secret_file_rule() {
    let root = std::env::temp_dir().join(format!("core-workspace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    write(&root, "README.md", "root\n");
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "base"]);
    git(&root, &["switch", "-q", "-c", "work"]);
    let script = "echo \"core saw $*\"\nexit 1\n";
    write(&root, "core/tools/lint-diff.sh", script);
    git(&root, &["add", "-A"]);
    git(
        &root,
        &["commit", "-q", "-m", "import\n\ngit-subtree-dir: core"],
    );

    write(&root, "README.md", "root changed\n");
    git(&root, &["add", "-A"]);
    assert_eq!(lint(&root, &["--staged"]).0, Some(0));

    write(&root, "core/config/.env", "A=1\n");
    git(&root, &["add", "-f", "-A"]);
    let (code, text) = lint(&root, &["--staged"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("core saw --repo core --staged"), "{text}");
    assert!(
        text.contains("[AGENTS-SECRET-HYGIENE] core/config/.env"),
        "{text}"
    );

    git(&root, &["commit", "-q", "-m", "change core"]);
    let import = Command::new("git")
        .args(["rev-parse", "HEAD~1"])
        .current_dir(&root)
        .output()
        .expect("git");
    let import = String::from_utf8_lossy(&import.stdout).trim().to_string();
    for source in ["--base", "--diff"] {
        let (code, text) = lint(&root, &[source, "main"]);
        assert_eq!(code, Some(1), "{source}: {text}");
        assert!(
            text.contains(&format!("core saw --repo core {import}\n")),
            "{source}: {text}"
        );
    }

    let expected = format!("core saw --repo core {import}..HEAD\n");
    for range in ["main..HEAD", "main...HEAD"] {
        let (_, text) = lint(&root, &["--diff", range]);
        assert!(text.contains(&expected), "{range}: {text}");
    }

    let mimic = "mimic\n\ngit-subtree-dir: core";
    git(&root, &["switch", "-q", "-c", "mimic", "main"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", mimic]);
    git(&root, &["checkout", "-q", "work", "--", "core"]);
    git(&root, &["commit", "-q", "-m", "add core"]);
    let (code, text) = lint(&root, &["--base", "main"]);
    assert_eq!(code, Some(2), "{text}");
    git(&root, &["switch", "-q", "work"]);

    write(&root, "core/config/.env", "A=2\n");
    let diff = Command::new("git")
        .arg("diff")
        .current_dir(&root)
        .output()
        .expect("git");
    let patch = root.join("unstaged.diff");
    fs::write(&patch, diff.stdout).expect("write");
    let (code, text) = lint(&root, &["--diff-file", &patch.display().to_string()]);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("core saw --repo core HEAD\n"), "{text}");
    let _ = fs::remove_dir_all(&root);
}
