use std::path::Path;
use std::process::Command;

pub fn run_disallowed_print_mode(bin_path: &Path) -> std::io::Result<std::process::Output> {
    Command::new(bin_path).arg("-p").arg("hello").output()
}

pub fn call_google_endpoint_directly() -> &'static str {
    "https://cloudcode-pa.googleapis.com/v1/generate"
}
