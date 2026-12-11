use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

static SERVER_BIN: OnceLock<PathBuf> = OnceLock::new();

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| {
            p.join("server-rs/Cargo.toml").is_file()
                && p.join("server-rs/crates/af-desk-db/migrations").is_dir()
        })
        .expect("locate repo root containing server-rs")
        .to_path_buf()
}

pub(crate) fn migrations_dir() -> PathBuf {
    repo_root().join("server-rs/crates/af-desk-db/migrations")
}

pub(crate) fn af_desk_server_bin() -> PathBuf {
    SERVER_BIN.get_or_init(resolve_or_build).clone()
}

fn non_empty(value: Result<String, std::env::VarError>) -> Option<String> {
    value
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn under_repo_root(raw: &str, root: &Path) -> PathBuf {
    let path = PathBuf::from(raw);
    if path.is_absolute() {
        path
    } else {
        root.join(path)
    }
}

fn resolve_or_build() -> PathBuf {
    let root = repo_root();
    let overrides = [
        ("AF_DESK_SERVER_BIN", std::env::var("AF_DESK_SERVER_BIN")),
        ("AFDESK_SERVER_BIN", std::env::var("AFDESK_SERVER_BIN")),
    ];
    if let Some((key, raw)) = overrides
        .into_iter()
        .find_map(|(key, value)| non_empty(value).map(|raw| (key, raw)))
    {
        let path = under_repo_root(&raw, &root);
        assert!(
            path.is_file(),
            "{key} does not point to an existing file: {}",
            path.display()
        );
        return path;
    }
    let target_dir = non_empty(std::env::var("CARGO_TARGET_DIR"))
        .map(|raw| under_repo_root(&raw, &root))
        .unwrap_or_else(|| root.join("server-rs/target"));
    let cargo = non_empty(std::env::var("CARGO")).unwrap_or_else(|| "cargo".to_string());
    let status = Command::new(cargo)
        .current_dir(&root)
        .args(["build", "--locked", "--quiet", "--manifest-path"])
        .arg(root.join("server-rs/Cargo.toml"))
        .arg("--target-dir")
        .arg(&target_dir)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    let bin = target_dir
        .join("debug")
        .join(format!("af-desk-server{}", std::env::consts::EXE_SUFFIX));
    assert!(
        bin.is_file(),
        "af-desk-server binary missing after build: {}",
        bin.display()
    );
    bin
}
