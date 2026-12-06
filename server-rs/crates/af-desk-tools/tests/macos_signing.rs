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

const ISOLATED_ENV_VARS: &[&str] = &[
    "SIGN_REQUIRE_DEVELOPER_ID",
    "CODESIGN_REQUIRE_ENTITLEMENTS",
    "CSC_NAME",
    "CSC_LINK",
    "CSC_KEY_PASSWORD",
    "APPLE_CERT_P12",
    "APPLE_CERTIFICATE_P12",
    "CODESIGN_P12",
    "SIGNING_P12",
    "SIGNING_CERT_P12",
    "P12_PATH",
    "P12_PASSWORD",
    "MAC_CERTS",
    "APP_ENTITLEMENTS",
    "HELPER_ENTITLEMENTS",
    "APPLE_ID",
    "APPLE_PASSWORD",
    "APPLE_APP_SPECIFIC_PASSWORD",
    "APPLE_TEAM_ID",
    "APPLE_API_KEY",
    "APPLE_API_KEY_ID",
    "APPLE_API_ISSUER",
    "NOTARY_PASSWORD",
    "NOTARY_APPLE_ID",
    "NOTARY_TEAM_ID",
    "NOTARY_KEY",
    "NOTARY_KEY_ID",
    "NOTARY_ISSUER",
    "NOTARY_KEYCHAIN_PROFILE",
    "KEYCHAIN_PASSWORD",
];

fn run_bash_script(script_rel_path: &str) -> Output {
    let root = repo_root();
    let script = root.join(script_rel_path);
    let mut cmd = Command::new("bash");
    cmd.arg(&script).current_dir(&root);
    for var in ISOLATED_ENV_VARS {
        cmd.env_remove(var);
    }
    cmd.env("CODESIGN_IDENTITY", "-")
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
