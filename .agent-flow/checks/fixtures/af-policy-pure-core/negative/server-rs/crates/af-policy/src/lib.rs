pub fn host_inputs() -> std::io::Result<()> {
    let _ = std::env::current_dir()?;
    let _ = std::fs::metadata(".")?;
    let _ = std::net::Ipv4Addr::LOCALHOST;
    let _ = std::process::id();
    let _ = std::thread::current();
    let _ = std::time::SystemTime::now();
    Ok(())
}
