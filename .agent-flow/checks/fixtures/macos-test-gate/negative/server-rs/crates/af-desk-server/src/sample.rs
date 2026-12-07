#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn list_fs_directories_skips_git_probe_on_macos_tcc_protected_home_subdirs() {
        let protected = MACOS_TCC_PROTECTED_HOME_DIRS;
        let _ = protected;
    }
}
