#[cfg(test)]
mod tests {
    #[test]
    fn invokes_sips_without_macos_gate() {
        let _ = std::process::Command::new("/usr/bin/sips");
    }
}
