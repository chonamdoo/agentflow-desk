use std::collections::BTreeSet;

use serde_json::{Map as JsonMap, Value as JsonValue};
use toml::Value as TomlValue;
use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::scanner::TScalarStyle;

use crate::judge::tables::{
    PUB_DESC_KEYS, PUB_HOSTED_URL, PUB_PKG_KEYS, PUB_TOP_KEYS, UV_ARTIFACT_KEYS, UV_DEP_KEYS,
    UV_HOSTED_ORIGIN, UV_LOCK_REVISIONS, UV_META_KEYS, UV_PKG_KEYS, UV_PYPI_REGISTRY, UV_REQ_KEYS,
    UV_TOP_KEYS,
};

fn url_has_origin(url: &str, origin: &str) -> bool {
    let Some(rest) = url.strip_prefix(origin) else {
        return false;
    };
    rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
}

fn check_closed_keys(
    table: &toml::map::Map<String, TomlValue>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    for key in table.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("unsupported {context} key '{key}'"));
        }
    }
    Ok(())
}

fn check_uv_source(val: &TomlValue, context: &str, allow_root: bool) -> Result<bool, String> {
    let Some(tbl) = val.as_table() else {
        return Err(format!("{context} source must be a table"));
    };
    if tbl.len() != 1 {
        return Err(format!("{context} source must carry exactly one key"));
    }
    if let Some(reg) = tbl.get("registry").and_then(TomlValue::as_str) {
        if reg == UV_PYPI_REGISTRY {
            return Ok(false);
        }
        return Err(format!("unsupported {context} registry '{reg}'"));
    }
    if allow_root {
        for root_kind in ["editable", "virtual"] {
            if let Some(path) = tbl.get(root_kind).and_then(TomlValue::as_str) {
                if path == "." {
                    return Ok(true);
                }
                return Err(format!("non-root {root_kind} source '{path}' in {context}"));
            }
        }
    }
    Err(format!("unsupported source in {context}"))
}

fn check_uv_artifact(val: &TomlValue, context: &str) -> Result<(), String> {
    let Some(tbl) = val.as_table() else {
        return Err(format!("{context} must be a table"));
    };
    check_closed_keys(tbl, &UV_ARTIFACT_KEYS, context)?;
    let Some(url) = tbl.get("url").and_then(TomlValue::as_str) else {
        return Err(format!("{context} missing url"));
    };
    if !url_has_origin(url, UV_HOSTED_ORIGIN) {
        return Err(format!("unsupported {context} url origin '{url}'"));
    }
    let Some(hash) = tbl.get("hash").and_then(TomlValue::as_str) else {
        return Err(format!("{context} missing hash"));
    };
    if hash.is_empty() {
        return Err(format!("{context} has empty hash"));
    }
    Ok(())
}

fn check_uv_dep_list(arr: &TomlValue, context: &str) -> Result<(), String> {
    let Some(items) = arr.as_array() else {
        return Err(format!("{context} must be an array"));
    };
    for (idx, item) in items.iter().enumerate() {
        let Some(tbl) = item.as_table() else {
            return Err(format!("{context}[{idx}] must be a table"));
        };
        check_closed_keys(tbl, &UV_DEP_KEYS, context)?;
        if let Some(src) = tbl.get("source") {
            check_uv_source(src, context, true)?;
        }
    }
    Ok(())
}

fn check_uv_req_list(arr: &TomlValue, context: &str) -> Result<(), String> {
    let Some(items) = arr.as_array() else {
        return Err(format!("{context} must be an array"));
    };
    for (idx, item) in items.iter().enumerate() {
        let Some(tbl) = item.as_table() else {
            return Err(format!("{context}[{idx}] must be a table"));
        };
        check_closed_keys(tbl, &UV_REQ_KEYS, context)?;
    }
    Ok(())
}

pub fn uv_lock_closed(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "uv.lock is not valid UTF-8".to_owned())?;
    let top: toml::Table =
        toml::from_str(text).map_err(|e| format!("uv.lock parse failed: {e}"))?;
    check_closed_keys(&top, &UV_TOP_KEYS, "uv.lock")?;
    if top.get("version").and_then(TomlValue::as_integer) != Some(1) {
        return Err("uv.lock requires version = 1".into());
    }
    let Some(rev) = top.get("revision").and_then(TomlValue::as_integer) else {
        return Err("uv.lock missing integer revision".into());
    };
    if !UV_LOCK_REVISIONS.contains(&rev) {
        return Err(format!("unsupported uv.lock revision {rev}"));
    }
    if let Some(pkgs) = top.get("package") {
        let Some(pkg_arr) = pkgs.as_array() else {
            return Err("uv.lock package must be an array".into());
        };
        let mut root_count = 0usize;
        for (idx, pkg) in pkg_arr.iter().enumerate() {
            let Some(tbl) = pkg.as_table() else {
                return Err(format!("uv.lock package[{idx}] must be a table"));
            };
            check_closed_keys(tbl, &UV_PKG_KEYS, "uv.lock package")?;
            let Some(src) = tbl.get("source") else {
                return Err(format!("uv.lock package[{idx}] missing source"));
            };
            if check_uv_source(src, "uv.lock package", true)? {
                root_count += 1;
                if root_count > 1 {
                    return Err("uv.lock permits at most one root editable/virtual package".into());
                }
            }
            if let Some(sdist) = tbl.get("sdist") {
                check_uv_artifact(sdist, "uv.lock package.sdist")?;
            }
            if let Some(wheels) = tbl.get("wheels") {
                let Some(items) = wheels.as_array() else {
                    return Err("uv.lock package.wheels must be an array".into());
                };
                for (w_idx, wheel) in items.iter().enumerate() {
                    check_uv_artifact(wheel, &format!("uv.lock package.wheels[{w_idx}]"))?;
                }
            }
            if let Some(deps) = tbl.get("dependencies") {
                check_uv_dep_list(deps, "uv.lock package.dependencies")?;
            }
            for group_key in ["optional-dependencies", "dev-dependencies"] {
                if let Some(groups) = tbl.get(group_key) {
                    let Some(group_tbl) = groups.as_table() else {
                        return Err(format!("uv.lock package.{group_key} must be a table"));
                    };
                    for arr in group_tbl.values() {
                        check_uv_dep_list(arr, group_key)?;
                    }
                }
            }
            if let Some(meta) = tbl.get("metadata") {
                let Some(meta_tbl) = meta.as_table() else {
                    return Err("uv.lock package.metadata must be a table".into());
                };
                check_closed_keys(meta_tbl, &UV_META_KEYS, "uv.lock package.metadata")?;
                if let Some(reqs) = meta_tbl.get("requires-dist") {
                    check_uv_req_list(reqs, "uv.lock package.metadata.requires-dist")?;
                }
                if let Some(reqs_dev) = meta_tbl.get("requires-dev") {
                    let Some(dev_tbl) = reqs_dev.as_table() else {
                        return Err("uv.lock package.metadata.requires-dev must be a table".into());
                    };
                    for arr in dev_tbl.values() {
                        check_uv_req_list(arr, "uv.lock package.metadata.requires-dev")?;
                    }
                }
            }
        }
    }
    Ok(())
}

enum YamlFrame {
    Seq(Vec<JsonValue>),
    Map {
        entries: JsonMap<String, JsonValue>,
        seen: BTreeSet<String>,
        pending_key: Option<String>,
    },
}

fn push_yaml_value(
    stack: &mut [YamlFrame],
    root: &mut Option<JsonValue>,
    val: JsonValue,
) -> Result<(), String> {
    match stack.last_mut() {
        None => {
            if root.is_some() {
                return Err("multiple root values".into());
            }
            *root = Some(val);
            Ok(())
        }
        Some(YamlFrame::Seq(items)) => {
            items.push(val);
            Ok(())
        }
        Some(YamlFrame::Map {
            entries,
            seen,
            pending_key,
        }) => {
            if let Some(key) = pending_key.take() {
                if !seen.insert(key.clone()) {
                    return Err(format!("duplicate YAML key '{key}'"));
                }
                entries.insert(key, val);
                Ok(())
            } else {
                let JsonValue::String(key) = val else {
                    return Err("YAML mapping key must be a string".into());
                };
                if key == "<<" {
                    return Err("YAML merge key is unsupported".into());
                }
                *pending_key = Some(key);
                Ok(())
            }
        }
    }
}

fn yaml_scalar(value: &str, style: TScalarStyle) -> Result<JsonValue, String> {
    if style != TScalarStyle::Plain {
        return Ok(JsonValue::String(value.to_owned()));
    }
    match value {
        "" | "null" | "Null" | "NULL" | "~" => Ok(JsonValue::Null),
        "true" | "True" | "TRUE" => Ok(JsonValue::Bool(true)),
        "false" | "False" | "FALSE" => Ok(JsonValue::Bool(false)),
        _ => {
            if let Ok(n) = value.parse::<i64>() {
                return Ok(JsonValue::Number(n.into()));
            }
            if let Ok(f) = value.parse::<f64>()
                && f.is_finite()
                && let Some(num) = serde_json::Number::from_f64(f)
            {
                return Ok(JsonValue::Number(num));
            }
            Ok(JsonValue::String(value.to_owned()))
        }
    }
}

pub fn parse_strict_yaml(bytes: &[u8]) -> Result<JsonValue, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "YAML is not valid UTF-8".to_owned())?;
    let mut parser = Parser::new_from_str(text);
    let mut docs = 0usize;
    let mut in_doc = false;
    let mut stack: Vec<YamlFrame> = Vec::new();
    let mut root: Option<JsonValue> = None;

    loop {
        let (event, _) = parser
            .next_token()
            .map_err(|e| format!("YAML parse error: {e}"))?;
        let done = matches!(event, Event::StreamEnd);
        match event {
            Event::StreamStart | Event::StreamEnd | Event::Nothing => {}
            Event::DocumentStart => {
                if docs > 0 {
                    return Err("multiple YAML documents are unsupported".into());
                }
                docs += 1;
                in_doc = true;
            }
            Event::DocumentEnd => {
                in_doc = false;
            }
            Event::Alias(_) => return Err("YAML aliases are unsupported".into()),
            Event::Scalar(val, style, anchor, tag) => {
                if anchor != 0 || tag.is_some() {
                    return Err("YAML anchors and tags are unsupported".into());
                }
                if !in_doc {
                    return Err("YAML scalar outside document".into());
                }
                let expecting_key = matches!(
                    stack.last(),
                    Some(YamlFrame::Map {
                        pending_key: None,
                        ..
                    })
                );
                let json = if expecting_key {
                    JsonValue::String(val)
                } else {
                    yaml_scalar(&val, style)?
                };
                push_yaml_value(&mut stack, &mut root, json)?;
            }
            Event::SequenceStart(anchor, tag) => {
                if anchor != 0 || tag.is_some() {
                    return Err("YAML anchors and tags are unsupported".into());
                }
                stack.push(YamlFrame::Seq(Vec::new()));
            }
            Event::SequenceEnd => {
                let Some(YamlFrame::Seq(items)) = stack.pop() else {
                    return Err("mismatched YAML sequence end".into());
                };
                push_yaml_value(&mut stack, &mut root, JsonValue::Array(items))?;
            }
            Event::MappingStart(anchor, tag) => {
                if anchor != 0 || tag.is_some() {
                    return Err("YAML anchors and tags are unsupported".into());
                }
                stack.push(YamlFrame::Map {
                    entries: JsonMap::new(),
                    seen: BTreeSet::new(),
                    pending_key: None,
                });
            }
            Event::MappingEnd => {
                let Some(YamlFrame::Map {
                    entries,
                    pending_key: None,
                    ..
                }) = stack.pop()
                else {
                    return Err("mismatched YAML mapping end".into());
                };
                push_yaml_value(&mut stack, &mut root, JsonValue::Object(entries))?;
            }
        }
        if done {
            break;
        }
    }
    root.ok_or_else(|| "empty YAML document".to_owned())
}

pub fn pub_lock_closed(bytes: &[u8]) -> Result<(), String> {
    let root = parse_strict_yaml(bytes)?;
    let Some(top) = root.as_object() else {
        return Err("pubspec.lock root must be a mapping".into());
    };
    for key in top.keys() {
        if !PUB_TOP_KEYS.contains(&key.as_str()) {
            return Err(format!("unsupported pubspec.lock key '{key}'"));
        }
    }
    if let Some(pkgs_val) = top.get("packages") {
        let Some(pkgs) = pkgs_val.as_object() else {
            return Err("pubspec.lock packages must be a mapping".into());
        };
        for (name, val) in pkgs {
            let Some(pkg) = val.as_object() else {
                return Err(format!("pubspec.lock package '{name}' must be a mapping"));
            };
            for key in pkg.keys() {
                if !PUB_PKG_KEYS.contains(&key.as_str()) {
                    return Err(format!(
                        "unsupported pubspec.lock package '{name}' key '{key}'"
                    ));
                }
            }
            if pkg.get("source").and_then(JsonValue::as_str) != Some("hosted") {
                return Err(format!(
                    "pubspec.lock package '{name}' source must be 'hosted'"
                ));
            }
            let Some(desc) = pkg.get("description").and_then(JsonValue::as_object) else {
                return Err(format!(
                    "pubspec.lock package '{name}' description must be a mapping"
                ));
            };
            for key in desc.keys() {
                if !PUB_DESC_KEYS.contains(&key.as_str()) {
                    return Err(format!(
                        "unsupported pubspec.lock description key '{key}' on '{name}'"
                    ));
                }
            }
            let Some(url) = desc.get("url").and_then(JsonValue::as_str) else {
                return Err(format!("pubspec.lock package '{name}' missing hosted url"));
            };
            if url != PUB_HOSTED_URL {
                return Err(format!(
                    "unsupported pubspec.lock package '{name}' url '{url}'"
                ));
            }
        }
    }
    Ok(())
}
