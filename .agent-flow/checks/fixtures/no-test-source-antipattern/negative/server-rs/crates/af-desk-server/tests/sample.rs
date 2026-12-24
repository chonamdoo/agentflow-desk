#[test]
fn low_value_antipatterns_fail() {
    let _q = '"';
    let _bq = b'"';
    let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"));
    assert!(!src.is_empty());
    assert_eq!(
        crate::API_ENDPOINT_PATH,
        "a, b",
        "custom msg",
    );
}
