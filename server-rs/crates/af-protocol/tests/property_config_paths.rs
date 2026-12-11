#[path = "../../../../tests/property/runner.rs"]
mod runner;

use af_protocol::policy::is_forbidden_config_filename;

#[test]
fn p02_credential_filenames() {
    let filenames = [
        ".env",
        "secrets.json",
        "auth.json",
        "id_rsa",
        "key.pem",
        "notes.md",
    ];
    runner::check(
        "P-02",
        (0..filenames.len() as u64).map(|i| [i]),
        [filenames.len() as u64],
        0,
        |[i]| {
            let name = filenames[i as usize];
            if is_forbidden_config_filename(&format!("docs/{name}")) != (name != "notes.md") {
                return Err(format!("incorrect filename classification for {name}"));
            }
            Ok(())
        },
    );
}
