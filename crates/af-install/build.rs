// Rebuild when anything under the embedded assets tree changes: include_dir
// does not track added or removed files on stable Rust by itself.
//
// Build provenance for kit.json `kit.build` (packaging r1 §4.3, design §32.6):
// the compiler (`$RUSTC -V`) and the source commit when the build
// environment names it (`AF_BUILD_COMMIT`, else CI's `GITHUB_SHA`). Absent
// values stay absent and are recorded as `null`, never guessed.
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=../../assets");
    println!("cargo:rerun-if-env-changed=AF_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    let commit = std::env::var("AF_BUILD_COMMIT")
        .or_else(|_| std::env::var("GITHUB_SHA"))
        .ok()
        .filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit()));
    if let Some(commit) = commit {
        println!("cargo:rustc-env=AF_BUILD_COMMIT={commit}");
    }
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    if let Ok(out) = Command::new(rustc).arg("-V").output()
        && out.status.success()
        && let Ok(text) = String::from_utf8(out.stdout)
    {
        println!("cargo:rustc-env=AF_BUILD_RUSTC={}", text.trim());
    }
}
