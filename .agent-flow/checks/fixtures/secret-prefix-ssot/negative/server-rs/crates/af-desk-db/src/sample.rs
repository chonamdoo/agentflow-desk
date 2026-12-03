const DUPLICATE_PREFIXES: &[&str] = &[
    "sk-",
    "sk-ant-",
    "ghp_",
    "xoxe-",
    "AKIA",
    "-----BEGIN ",
];

pub fn has_duplicate_prefix(input: &str) -> bool {
    DUPLICATE_PREFIXES.iter().any(|p| input.starts_with(p))
}
