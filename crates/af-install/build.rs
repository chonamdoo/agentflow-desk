// Rebuild when anything under the embedded assets tree changes: include_dir
// does not track added or removed files on stable Rust by itself.
fn main() {
    println!("cargo:rerun-if-changed=../../assets");
}
