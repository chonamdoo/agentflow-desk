use serde::Deserialize;

const EMBEDDED_PUBLISH_CONFIG: &str = include_str!("../publish.config.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    pub releases: Vec<String>,
}

/// Parses and validates embedded `publish.config.json` release entries (`id@version`).
pub fn load_embedded_publish_config() -> Result<Vec<(String, String)>, String> {
    parse_publish_config_str(EMBEDDED_PUBLISH_CONFIG)
}

/// Parses a `publish.config.json` string into `(id, version)` pairs.
pub fn parse_publish_config_str(raw: &str) -> Result<Vec<(String, String)>, String> {
    let cfg: PublishConfig =
        serde_json::from_str(raw).map_err(|e| format!("Invalid publish.config.json: {e}"))?;
    let mut out = Vec::with_capacity(cfg.releases.len());
    for entry in cfg.releases {
        let Some((id, version)) = entry.split_once('@') else {
            return Err(format!("Invalid publish release spec '{entry}'"));
        };
        if id.trim().is_empty() || version.trim().is_empty() {
            return Err(format!("Invalid publish release spec '{entry}'"));
        }
        out.push((id.trim().to_string(), version.trim().to_string()));
    }
    Ok(out)
}

/// Parses CLI arguments, permitting ONLY zero flags or `--only <id>`.
pub fn parse_cli_args(args: &[String]) -> Result<Option<String>, String> {
    match args {
        [] => Ok(None),
        [flag, id] if flag == "--only" && !id.trim().is_empty() && !id.starts_with('-') => {
            Ok(Some(id.trim().to_string()))
        }
        _ => Err(
            "Unsupported arguments: desk-skills accepts only optional '--only <skill-id>'"
                .to_string(),
        ),
    }
}
