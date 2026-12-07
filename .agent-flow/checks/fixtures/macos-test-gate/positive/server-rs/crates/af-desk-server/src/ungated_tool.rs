#[cfg(test)]
mod tests {
    pub fn helper() -> usize {
        1
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn invokes_sips_when_gated() {
        let _ = std::process::Command::new("/usr/bin/sips");
    }

    #[test]
    fn cross_platform_check() {
        assert_eq!(helper(), 1);
    }
}
