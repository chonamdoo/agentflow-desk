use std::io::Write;
use std::path::{Path, PathBuf};

use desk_protocol::{AutomationExportFile, SkippedAutomation};
use serde_json::{Value, json};

use crate::composer::{decode_base64, encode_base64};

const SAME_NAME_TRIES: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAutomations {
    pub path: Option<PathBuf>,
    pub count: usize,
    pub skipped: Vec<SkippedAutomation>,
}

impl SavedAutomations {
    pub fn notice(&self) -> String {
        match (self.count, self.skipped.len()) {
            (0, 0) => "내보낼 자동화가 없어요.".to_string(),
            (0, skipped) => format!("자동화 {skipped}개를 모두 내보내지 못했어요."),
            (count, 0) => format!("자동화 {count}개를 저장했어요."),
            (count, skipped) => {
                format!("자동화 {count}개를 저장했고 {skipped}개는 빠졌어요.")
            }
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let saved = self
            .path
            .iter()
            .map(|path| format!("저장한 파일: {}", path.display()));
        let skipped = self
            .skipped
            .iter()
            .map(|item| format!("빠진 자동화: {} · {}", item.name, skip_reason(&item.reason)));
        saved.chain(skipped).collect()
    }
}

fn skip_reason(reason: &str) -> &str {
    match reason {
        "50 file limit" => "한 번에 50개까지만 내보낼 수 있어요",
        "Invalid or larger than 128 KB" => "내용이 올바르지 않거나 128KB보다 커요",
        "1 MB ZIP limit" => "묶음 파일이 1MB를 넘어요",
        other => other,
    }
}

pub fn downloads_folder() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

pub fn save_automations(
    folder: &Path,
    export: AutomationExportFile,
) -> Result<SavedAutomations, String> {
    let path = if export.count == 0 {
        None
    } else {
        let bytes = decode_base64(&export.zip_base64)
            .filter(|bytes| !bytes.is_empty())
            .ok_or("서버가 보낸 파일을 읽지 못했어요. 다시 해 주세요.")?;
        Some(write_new_file(folder, &export.file_name, &bytes)?)
    };
    Ok(SavedAutomations {
        path,
        count: export.count,
        skipped: export.skipped,
    })
}

fn write_new_file(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("서버가 보낸 파일 이름을 읽지 못했어요. 다시 해 주세요.")?;
    let (stem, extension) = name.rsplit_once('.').unwrap_or((name, "zip"));
    let failed = |err: std::io::Error| {
        format!(
            "{} 폴더에 파일을 저장하지 못했어요. 폴더 권한과 남은 용량을 확인해 주세요. ({err})",
            folder.display()
        )
    };
    for turn in 1..=SAME_NAME_TRIES {
        let path = folder.join(match turn {
            1 => format!("{stem}.{extension}"),
            _ => format!("{stem}-{turn}.{extension}"),
        });
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(failed(err)),
        };
        if let Err(err) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            let _ = std::fs::remove_file(&path);
            return Err(failed(err));
        }
        return Ok(path);
    }
    Err(format!(
        "{} 폴더에 같은 이름의 파일이 너무 많아요. 정리한 뒤 다시 해 주세요.",
        folder.display()
    ))
}

pub fn saved_file_payload(typed: &str) -> Option<Result<Value, String>> {
    let path = Path::new(typed.trim());
    let is_zip = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"));
    if !path.is_absolute() || !is_zip {
        return None;
    }
    Some(
        std::fs::read(path)
            .map(|bytes| json!({"zipBase64": encode_base64(&bytes)}))
            .map_err(|err| format!("{} 파일을 읽지 못했어요. ({err})", path.display())),
    )
}

pub fn import_result(answer: &Value) -> Result<String, String> {
    let refused: Vec<String> = answer["failed"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| {
            let part = |key: &str| item[key].as_str().unwrap_or_default().to_string();
            format!("{} ({})", part("fileName"), part("error"))
        })
        .collect();
    let brought = ["created", "imported"]
        .iter()
        .find_map(|key| answer[*key].as_array())
        .map_or(0, Vec::len);
    match (brought, refused.is_empty()) {
        (0, true) => Err("파일에 가져올 자동화가 없어요.".to_string()),
        (0, false) => Err(format!("가져오지 못했어요: {}", refused.join(", "))),
        (count, true) => Ok(format!("자동화 {count}개를 가져왔습니다.")),
        (count, false) => Ok(format!(
            "자동화 {count}개를 가져왔습니다. 가져오지 못한 파일: {}",
            refused.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(count: usize, zip: &str) -> AutomationExportFile {
        serde_json::from_value(json!({
            "fileName": "agentflow-automations.zip", "count": count, "zipBase64": zip,
            "skipped": [{"name": "큰 자동화", "reason": "Invalid or larger than 128 KB"}]
        }))
        .expect("export answer")
    }

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("af-export-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("folder");
        path
    }

    #[test]
    fn the_file_is_saved_byte_for_byte_and_never_replaces_another() {
        let folder = folder("saved");
        let bytes: Vec<u8> = (0..=255).collect();
        for name in ["agentflow-automations.zip", "agentflow-automations-2.zip"] {
            let saved =
                save_automations(&folder, export(2, &encode_base64(&bytes))).expect("saved");
            assert_eq!(saved.path.as_deref(), Some(folder.join(name).as_path()));
            assert_eq!(std::fs::read(folder.join(name)).expect("file"), bytes);
            assert_eq!(saved.notice(), "자동화 2개를 저장했고 1개는 빠졌어요.");
            assert!(saved.lines()[1].contains("큰 자동화 · 내용이 올바르지 않거나 128KB보다 커요"));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_cannot_be_saved_is_not_a_success() {
        let folder = folder("refused");
        assert!(save_automations(&folder, export(1, "not base64")).is_err());
        assert!(save_automations(&folder, export(1, "AAAB====")).is_err());
        assert!(save_automations(&folder.join("missing"), export(1, "UEsFBg==")).is_err());
        let nothing = save_automations(&folder, export(0, "UEsFBg==")).expect("nothing");
        assert_eq!(nothing.path, None);
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_a_full_path_to_a_zip_is_read_as_a_file() {
        assert!(saved_file_payload(r#"{"automations":[]}"#).is_none());
        assert!(saved_file_payload("automations.zip").is_none());
        assert!(matches!(
            saved_file_payload("/no/such/automations.zip"),
            Some(Err(reason)) if reason.contains("/no/such/automations.zip")
        ));
    }

    #[test]
    fn an_import_that_made_nothing_is_not_a_success() {
        let refused = json!({"created": [], "failed": [{"fileName": "a.md", "error": "no name"}]});
        assert_eq!(
            import_result(&refused),
            Err("가져오지 못했어요: a.md (no name)".to_string())
        );
        let partly = json!({"created": [{}], "failed": [{"fileName": "a.md", "error": "no name"}]});
        assert!(import_result(&partly).is_ok_and(|notice| notice.contains("a.md (no name)")));
        assert_eq!(
            import_result(&json!({"ok": true, "count": 1, "imported": [{}]})),
            Ok("자동화 1개를 가져왔습니다.".to_string())
        );
    }
}
