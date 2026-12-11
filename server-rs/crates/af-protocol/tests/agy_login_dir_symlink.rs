use std::fs;
use std::path::PathBuf;

use af_protocol::policy::{
    collect_protected_login_dirs_with_env, is_protected_write_target, resolve_path_for_policy,
};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn agy_login_dir_behind_a_symlinked_gemini_dir_is_protected_at_its_real_path() {
    let guard = TempDirGuard(std::env::temp_dir().join(format!(
        "af-policy-agy-symlink-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    )));
    let root = &guard.0;
    let home = root.join("home");
    let real_gemini = root.join("real-gemini");
    fs::create_dir_all(real_gemini.join("antigravity-cli")).expect("create real agy dir");
    fs::create_dir_all(&home).expect("create home");
    std::os::unix::fs::symlink(&real_gemini, home.join(".gemini")).expect("symlink .gemini");

    let login_dirs =
        collect_protected_login_dirs_with_env(None, Some(&home.to_string_lossy()), &[]);
    let real_agy = resolve_path_for_policy(&real_gemini.join("antigravity-cli"));
    assert!(
        login_dirs.contains(&real_agy),
        "real agy login dir {real_agy} must be protected: {login_dirs:?}"
    );
    assert!(is_protected_write_target(
        &format!("{real_agy}/oauth_creds.json"),
        &login_dirs
    ));
}
