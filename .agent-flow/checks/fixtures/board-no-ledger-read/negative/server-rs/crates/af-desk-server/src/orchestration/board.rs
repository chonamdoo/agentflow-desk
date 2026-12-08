fn board(root: &Path) {
    let raw = std::fs::read_to_string(root.join("ledger.jsonl"));
    let state = af_state_root();
}
