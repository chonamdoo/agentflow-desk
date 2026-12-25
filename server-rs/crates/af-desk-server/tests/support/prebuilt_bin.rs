use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

pub fn from_env(var: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(var)?);
    assert!(
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0),
        "{var} is not an executable file: {}",
        path.display()
    );
    Some(path)
}
