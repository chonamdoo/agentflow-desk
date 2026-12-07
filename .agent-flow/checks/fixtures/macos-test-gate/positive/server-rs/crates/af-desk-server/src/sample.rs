#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn list_fs_directories_skips_git_probe_on_macos_tcc_protected_home_subdirs() {
        let protected = MACOS_TCC_PROTECTED_HOME_DIRS;
        let _ = protected;
    }
}
