use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .join("../../..")
        .canonicalize()
        .expect("resolve repository root")
}

fn run_bash_script(script_rel_path: &str) -> Output {
    let root = repo_root();
    let script = root.join(script_rel_path);
    Command::new("bash")
        .arg(&script)
        .current_dir(&root)
        .env("CODESIGN_IDENTITY", "-")
        .output()
        .expect("execute signing test script")
}

#[test]
fn entitlements_plists_are_minimal_and_forbid_unsafe_release_keys() {
    let root = repo_root();
    let app_ent =
        fs::read_to_string(root.join("experiments/desk-gpui/signing/AgentFlow.entitlements"))
            .expect("read AgentFlow.entitlements");
    let helper_ent = fs::read_to_string(
        root.join("experiments/desk-gpui/signing/AgentFlowComputerUse.entitlements"),
    )
    .expect("read AgentFlowComputerUse.entitlements");

    assert!(app_ent.contains("<plist version=\"1.0\">"));
    assert!(app_ent.contains("<key>com.apple.security.automation.apple-events</key>"));
    assert!(helper_ent.contains("<plist version=\"1.0\">"));
    assert!(helper_ent.contains("<dict/>"));
    assert!(!helper_ent.contains("com.apple.security.automation.apple-events"));

    for forbidden in [
        "com.apple.security.get-task-allow",
        "com.apple.security.cs.disable-library-validation",
        "com.apple.security.cs.allow-unsigned-executable-memory",
        "com.apple.security.cs.allow-dyld-environment-variables",
        "com.apple.security.cs.allow-jit",
    ] {
        assert!(
            !app_ent.contains(forbidden),
            "AgentFlow.entitlements must not contain {forbidden}"
        );
        assert!(
            !helper_ent.contains(forbidden),
            "AgentFlowComputerUse.entitlements must not contain {forbidden}"
        );
    }
}

#[test]
fn codesign_identity_and_masking_shell_suite_passes() {
    let output = run_bash_script("experiments/desk-gpui/scripts/test-codesign-identity.sh");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "test-codesign-identity.sh failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("PASS: all codesign identity selection checks passed"));
}

#[test]
fn macos_signing_and_release_preflight_shell_suite_passes() {
    let output = run_bash_script("experiments/desk-gpui/scripts/test-macos-signing.sh");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "test-macos-signing.sh failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(
            "PASS: all macOS signing, masking, entitlements, and release-mac checks passed"
        )
    );
}
