use std::path::Path;

use af_desk_db::settings::{read_provider_allowlist, try_read_settings_json};
use af_desk_db::{DeskDb, test_support::migrations_dir};

pub fn seed(data_dir: &Path, models: &[(&str, &str)]) {
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("fixture database");
    for &(provider, model) in models {
        let truncated = db
            .append_account_to_provider_allowlist(data_dir, provider, "default", Some(model))
            .expect("enroll fixture model");
        assert!(
            truncated.is_empty(),
            "fixture allowlist truncated: {truncated:?}"
        );
    }
    let settings = try_read_settings_json(data_dir).expect("read fixture settings");
    let entries = read_provider_allowlist(&settings).expect("fixture allowlist");
    for &(provider, model) in models {
        assert!(
            entries.iter().any(|entry| entry.provider == provider
                && entry.model == model
                && entry.account == "default"),
            "missing fixture allowlist entry for {provider}/{model}"
        );
    }
}
