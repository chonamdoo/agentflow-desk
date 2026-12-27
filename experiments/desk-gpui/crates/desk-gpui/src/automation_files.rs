use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use desk_protocol::{AutomationExportFile, SkippedAutomation};
use serde_json::{Value, json};

use crate::composer::{decode_base64, encode_base64};
use crate::ui_components::nara::NaraDisplayLang;
use desk_ui_kit::lang_format;

const SAME_NAME_TRIES: usize = 100;
const MAX_IMPORT_ZIP_BYTES: u64 = 1024 * 1024;
const MAX_FILE_NAME_BYTES: usize = 255;
const MAX_STEM_BYTES: usize = 200;

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(target_os = "macos")]
const O_NONBLOCK_FLAG: i32 = 0x0000_0004;
#[cfg(target_os = "macos")]
const O_NOFOLLOW_FLAG: i32 = 0x0000_0100;
#[cfg(target_os = "macos")]
const O_CLOEXEC_FLAG: i32 = 0x0100_0000;
#[cfg(target_os = "macos")]
const ELOOP_ERRNO: i32 = 62;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedAutomations {
    pub path: Option<PathBuf>,
    pub count: usize,
    pub skipped: Vec<SkippedAutomation>,
}

impl SavedAutomations {
    pub fn notice(&self, lang: NaraDisplayLang) -> String {
        match (self.count, self.skipped.len()) {
            (0, 0) => lang
                .text(
                    "내보낼 자동화가 없어요.",
                    "There are no automations to export.",
                )
                .to_string(),
            (0, skipped) => lang_format!(
                lang,
                "자동화 {skipped}개를 모두 내보내지 못했어요.",
                "None of the {skipped} automations could be exported."
            ),
            (count, 0) => lang_format!(
                lang,
                "자동화 {count}개를 저장했어요.",
                "Saved {count} automations."
            ),
            (count, skipped) => {
                lang_format!(
                    lang,
                    "자동화 {count}개를 저장했고 {skipped}개는 빠졌어요.",
                    "Saved {count} automations and left out {skipped}."
                )
            }
        }
    }

    pub fn lines(&self, lang: NaraDisplayLang) -> Vec<String> {
        let saved = self
            .path
            .iter()
            .map(|path| lang_format!(lang, "저장한 파일: {}", "Saved file: {}", path.display()));
        let skipped = self.skipped.iter().map(|item| {
            lang_format!(
                lang,
                "빠진 자동화: {} · {}",
                "Left out: {} · {}",
                item.name,
                skip_reason(&item.reason, lang)
            )
        });
        saved.chain(skipped).collect()
    }
}

fn skip_reason(reason: &str, lang: NaraDisplayLang) -> &str {
    match reason {
        "50 file limit" => lang.text(
            "한 번에 50개까지만 내보낼 수 있어요",
            "Only 50 can be exported at a time",
        ),
        "Invalid or larger than 128 KB" => lang.text(
            "내용이 올바르지 않거나 128KB보다 커요",
            "The content is invalid or larger than 128 KB",
        ),
        "1 MB ZIP limit" => lang.text("묶음 파일이 1MB를 넘어요", "The bundle is larger than 1 MB"),
        other => other,
    }
}

pub fn downloads_folder() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(std::env::temp_dir, PathBuf::from);
    let downloads = home.join("Downloads");
    if downloads.is_dir() { downloads } else { home }
}

pub fn save_automations_gated(
    folder: Option<&Path>,
    export: AutomationExportFile,
    gate: &Mutex<u64>,
    expected_gen: u64,
    lang: NaraDisplayLang,
) -> Result<Option<SavedAutomations>, String> {
    save_automations_gated_with_hook(folder, export, gate, expected_gen, || {}, lang)
}

fn save_automations_gated_with_hook(
    folder: Option<&Path>,
    export: AutomationExportFile,
    gate: &Mutex<u64>,
    expected_gen: u64,
    on_staged: impl FnOnce(),
    lang: NaraDisplayLang,
) -> Result<Option<SavedAutomations>, String> {
    let bytes = if export.count == 0 {
        None
    } else {
        Some(
            decode_base64(&export.zip_base64)
                .filter(|bytes| !bytes.is_empty())
                .ok_or(lang.text(
                    "서버가 보낸 파일을 읽지 못했어요. 다시 해 주세요.",
                    "Couldn't read the file the server sent. Try again.",
                ))?,
        )
    };
    if *gate.lock().unwrap_or_else(|err| err.into_inner()) != expected_gen {
        return Ok(None);
    }
    let Some(bytes) = bytes else {
        let guard = gate.lock().unwrap_or_else(|err| err.into_inner());
        if *guard != expected_gen {
            return Ok(None);
        }
        drop(guard);
        return Ok(Some(SavedAutomations {
            path: None,
            count: export.count,
            skipped: export.skipped,
        }));
    };
    let stem = sanitize_export_file_name(&export.file_name, lang)?;
    let resolved_folder = folder.map(PathBuf::from).unwrap_or_else(downloads_folder);
    let staged = stage_temp_file(&resolved_folder, &bytes, on_staged, lang)?;
    let published = publish_staged(&staged, &stem, gate, expected_gen, lang);
    cleanup_staged(&staged);
    Ok(published?.map(|path| SavedAutomations {
        path: Some(path),
        count: export.count,
        skipped: export.skipped,
    }))
}

#[cfg(test)]
pub fn save_automations(
    folder: &Path,
    export: AutomationExportFile,
) -> Result<SavedAutomations, String> {
    let gate = Mutex::new(0u64);
    save_automations_gated(Some(folder), export, &gate, 0, NaraDisplayLang::Ko)?
        .ok_or_else(|| "내보내기 요청이 취소됐어요.".to_string())
}

fn is_reserved_windows_name(stem: &str) -> bool {
    let head = stem
        .split('.')
        .next()
        .unwrap_or(stem)
        .trim()
        .to_ascii_uppercase();
    matches!(head.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (head.len() == 4
            && (head.starts_with("COM") || head.starts_with("LPT"))
            && matches!(head.as_bytes()[3], b'1'..=b'9'))
}

fn sanitize_export_file_name(raw: &str, lang: NaraDisplayLang) -> Result<String, String> {
    let invalid = || {
        lang.text(
            "서버가 보낸 파일 이름을 읽지 못했어요. 다시 해 주세요.",
            "Couldn't read the file name the server sent. Try again.",
        )
        .to_string()
    };
    if raw.is_empty()
        || raw.len() > MAX_FILE_NAME_BYTES
        || raw
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | ':'))
    {
        return Err(invalid());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.contains("..")
    {
        return Err(invalid());
    }
    let stem = match trimmed.rsplit_once('.') {
        Some((stem, ext)) => {
            if !ext.eq_ignore_ascii_case("zip") {
                return Err(invalid());
            }
            stem.trim()
        }
        None => trimmed,
    };
    if stem.is_empty()
        || stem.starts_with('.')
        || stem.ends_with('.')
        || stem.len() > MAX_STEM_BYTES
        || is_reserved_windows_name(stem)
    {
        return Err(invalid());
    }
    Ok(stem.to_string())
}

#[cfg(unix)]
fn file_id(meta: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(unix)]
fn folder_matches_id(folder: &Path, expected: (u64, u64)) -> bool {
    std::fs::symlink_metadata(folder).is_ok_and(|meta| {
        !meta.file_type().is_symlink() && meta.is_dir() && file_id(&meta) == expected
    })
}

#[cfg(unix)]
fn remove_if_same_file(
    folder: &Path,
    expected_folder: (u64, u64),
    path: &Path,
    created: (u64, u64),
) {
    if !folder_matches_id(folder, expected_folder) {
        return;
    }
    if std::fs::symlink_metadata(path).is_ok_and(|meta| {
        !meta.file_type().is_symlink() && meta.file_type().is_file() && file_id(&meta) == created
    }) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(unix))]
fn remove_if_same_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

struct StagedExport {
    folder: PathBuf,
    tmp_path: PathBuf,
    #[cfg(unix)]
    expected_folder: (u64, u64),
    #[cfg(unix)]
    created_id: (u64, u64),
}

fn cleanup_staged(staged: &StagedExport) {
    #[cfg(unix)]
    remove_if_same_file(
        &staged.folder,
        staged.expected_folder,
        &staged.tmp_path,
        staged.created_id,
    );
    #[cfg(not(unix))]
    remove_if_same_file(&staged.tmp_path);
}

fn stage_temp_file(
    folder: &Path,
    bytes: &[u8],
    on_staging: impl FnOnce(),
    lang: NaraDisplayLang,
) -> Result<StagedExport, String> {
    let failed = |err: std::io::Error| {
        lang_format!(
            lang,
            "{} 폴더에 파일을 저장하지 못했어요. 폴더 권한과 남은 용량을 확인해 주세요. ({err})",
            "Couldn't save the file in the {} folder. Check the folder permission and free space. ({err})",
            folder.display()
        )
    };
    let folder_changed = || {
        lang_format!(
            lang,
            "{} 폴더가 저장 도중 바뀌어서 파일을 저장하지 않았어요.",
            "The {} folder changed while saving, so the file was not saved.",
            folder.display()
        )
    };
    let folder_meta = std::fs::symlink_metadata(folder).map_err(failed)?;
    if folder_meta.file_type().is_symlink() || !folder_meta.is_dir() {
        return Err(lang_format!(
            lang,
            "{} 폴더는 바로가기이거나 일반 폴더가 아니어서 저장하지 않았어요.",
            "The {} folder is a shortcut or not a regular folder, so nothing was saved.",
            folder.display()
        ));
    }
    #[cfg(unix)]
    let expected_folder = file_id(&folder_meta);
    let mut on_staging = Some(on_staging);
    for _ in 0..SAME_NAME_TRIES {
        #[cfg(unix)]
        if !folder_matches_id(folder, expected_folder) {
            return Err(folder_changed());
        }
        let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = folder.join(format!(".af-export-{}-{seq}.tmp", std::process::id()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(O_NOFOLLOW_FLAG | O_CLOEXEC_FLAG);
        }
        let mut file = match options.open(&tmp_path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(failed(err)),
        };
        #[cfg(unix)]
        let created_id = {
            let meta = match file.metadata() {
                Ok(meta) => meta,
                Err(err) => return Err(failed(err)),
            };
            file_id(&meta)
        };
        let staged = StagedExport {
            folder: folder.to_path_buf(),
            tmp_path,
            #[cfg(unix)]
            expected_folder,
            #[cfg(unix)]
            created_id,
        };
        #[cfg(unix)]
        if !folder_matches_id(&staged.folder, staged.expected_folder) {
            return Err(folder_changed());
        }
        if let Err(err) = file.write_all(bytes) {
            cleanup_staged(&staged);
            return Err(failed(err));
        }
        if let Some(hook) = on_staging.take() {
            hook();
        }
        if let Err(err) = file.sync_all() {
            cleanup_staged(&staged);
            return Err(failed(err));
        }
        return Ok(staged);
    }
    Err(lang_format!(
        lang,
        "{} 폴더에 임시 파일을 만들지 못했어요. 정리한 뒤 다시 해 주세요.",
        "Couldn't create a temporary file in the {} folder. Clean it up and try again.",
        folder.display()
    ))
}

fn publish_staged(
    staged: &StagedExport,
    stem: &str,
    gate: &Mutex<u64>,
    expected_gen: u64,
    lang: NaraDisplayLang,
) -> Result<Option<PathBuf>, String> {
    let failed = |err: std::io::Error| {
        lang_format!(
            lang,
            "{} 폴더에 파일을 저장하지 못했어요. 폴더 권한과 남은 용량을 확인해 주세요. ({err})",
            "Couldn't save the file in the {} folder. Check the folder permission and free space. ({err})",
            staged.folder.display()
        )
    };
    let folder_changed = || {
        lang_format!(
            lang,
            "{} 폴더가 저장 도중 바뀌어서 파일을 저장하지 않았어요.",
            "The {} folder changed while saving, so the file was not saved.",
            staged.folder.display()
        )
    };
    for turn in 1..=SAME_NAME_TRIES {
        #[cfg(unix)]
        if !folder_matches_id(&staged.folder, staged.expected_folder)
            || !std::fs::symlink_metadata(&staged.tmp_path).is_ok_and(|meta| {
                !meta.file_type().is_symlink()
                    && meta.file_type().is_file()
                    && file_id(&meta) == staged.created_id
            })
        {
            return Err(folder_changed());
        }
        let target = staged.folder.join(match turn {
            1 => format!("{stem}.zip"),
            _ => format!("{stem}-{turn}.zip"),
        });
        let guard = gate.lock().unwrap_or_else(|err| err.into_inner());
        if *guard != expected_gen {
            return Ok(None);
        }
        let link_result = std::fs::hard_link(&staged.tmp_path, &target);
        drop(guard);
        match link_result {
            Ok(()) => {
                #[cfg(unix)]
                if !folder_matches_id(&staged.folder, staged.expected_folder)
                    || !std::fs::symlink_metadata(&target).is_ok_and(|meta| {
                        !meta.file_type().is_symlink()
                            && meta.file_type().is_file()
                            && file_id(&meta) == staged.created_id
                    })
                {
                    return Err(folder_changed());
                }
                return Ok(Some(target));
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(failed(err)),
        }
    }
    Err(lang_format!(
        lang,
        "{} 폴더에 같은 이름의 파일이 너무 많아요. 정리한 뒤 다시 해 주세요.",
        "The {} folder has too many files with the same name. Clean it up and try again.",
        staged.folder.display()
    ))
}

pub fn is_absolute_zip_path(typed: &str) -> bool {
    let path = Path::new(typed.trim());
    let is_zip = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"));
    path.is_absolute() && is_zip
}

pub fn saved_file_payload(typed: &str, lang: NaraDisplayLang) -> Option<Result<Value, String>> {
    if !is_absolute_zip_path(typed) {
        return None;
    }
    let path = Path::new(typed.trim());
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(O_NOFOLLOW_FLAG | O_CLOEXEC_FLAG | O_NONBLOCK_FLAG);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(err) => {
            #[cfg(target_os = "macos")]
            if err.raw_os_error() == Some(ELOOP_ERRNO) {
                return Some(Err(lang_format!(
                    lang,
                    "{} 경로는 일반 파일이 아니어서 읽지 못했어요.",
                    "{} is not a regular file, so it was not read.",
                    path.display()
                )));
            }
            return Some(Err(lang_format!(
                lang,
                "{} 파일을 읽지 못했어요. ({err})",
                "Couldn't read the file {}. ({err})",
                path.display()
            )));
        }
    };
    let meta = match file.metadata() {
        Ok(meta) => meta,
        Err(err) => {
            return Some(Err(lang_format!(
                lang,
                "{} 파일을 읽지 못했어요. ({err})",
                "Couldn't read the file {}. ({err})",
                path.display()
            )));
        }
    };
    if !meta.file_type().is_file() {
        return Some(Err(lang_format!(
            lang,
            "{} 경로는 일반 파일이 아니어서 읽지 못했어요.",
            "{} is not a regular file, so it was not read.",
            path.display()
        )));
    }
    if meta.len() > MAX_IMPORT_ZIP_BYTES {
        return Some(Err(lang_format!(
            lang,
            "{} 파일이 1MB를 넘어 가져오지 못했어요.",
            "The file {} is larger than 1 MB, so it was not imported.",
            path.display()
        )));
    }
    let mut bytes = Vec::new();
    if let Err(err) = file.take(MAX_IMPORT_ZIP_BYTES + 1).read_to_end(&mut bytes) {
        return Some(Err(lang_format!(
            lang,
            "{} 파일을 읽지 못했어요. ({err})",
            "Couldn't read the file {}. ({err})",
            path.display()
        )));
    }
    if (bytes.len() as u64) > MAX_IMPORT_ZIP_BYTES {
        return Some(Err(lang_format!(
            lang,
            "{} 파일이 1MB를 넘어 가져오지 못했어요.",
            "The file {} is larger than 1 MB, so it was not imported.",
            path.display()
        )));
    }
    Some(Ok(json!({"zipBase64": encode_base64(&bytes)})))
}

pub fn import_result(answer: &Value, lang: NaraDisplayLang) -> Result<String, String> {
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
        (0, true) => Err(lang
            .text(
                "파일에 가져올 자동화가 없어요.",
                "The file has no automations to import.",
            )
            .to_string()),
        (0, false) => Err(lang_format!(
            lang,
            "가져오지 못했어요: {}",
            "Couldn't import: {}",
            refused.join(", ")
        )),
        (count, true) => Ok(lang_format!(
            lang,
            "자동화 {count}개를 가져왔습니다.",
            "Imported {count} automations."
        )),
        (count, false) => Ok(lang_format!(
            lang,
            "자동화 {count}개를 가져왔습니다. 가져오지 못한 파일: {}",
            "Imported {count} automations. Files not imported: {}",
            refused.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export_named(file_name: &str, count: usize, zip: &str) -> AutomationExportFile {
        serde_json::from_value(json!({
            "fileName": file_name, "count": count, "zipBase64": zip,
            "skipped": [{"name": "큰 자동화", "reason": "Invalid or larger than 128 KB"}]
        }))
        .expect("export answer")
    }

    fn export(count: usize, zip: &str) -> AutomationExportFile {
        export_named("agentflow-automations.zip", count, zip)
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
            assert_eq!(
                saved.notice(NaraDisplayLang::Ko),
                "자동화 2개를 저장했고 1개는 빠졌어요."
            );
            assert!(
                saved.lines(NaraDisplayLang::Ko)[1]
                    .contains("큰 자동화 · 내용이 올바르지 않거나 128KB보다 커요")
            );
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn stale_generation_never_writes_a_file() {
        let folder = folder("stale-gate");
        let gate = Mutex::new(2u64);
        let zip = encode_base64(b"PK\x05\x06");
        let res = save_automations_gated(
            Some(&folder),
            export(1, &zip),
            &gate,
            1,
            NaraDisplayLang::Ko,
        )
        .expect("stale check succeeds");
        assert_eq!(res, None);
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn gate_is_unlocked_during_staging_and_late_invalidation_cleans_temp_file() {
        let folder = folder("staging-gate");
        let gate = Mutex::new(5u64);
        let zip = encode_base64(b"PK\x05\x06");
        let mut hook_ran = false;
        let res = save_automations_gated_with_hook(
            Some(&folder),
            export(1, &zip),
            &gate,
            5,
            || {
                hook_ran = true;
                let mut guard = gate
                    .try_lock()
                    .expect("context_gate must not be held while staging temp file");
                assert_eq!(
                    std::fs::read_dir(&folder).expect("folder").count(),
                    1,
                    "temp file should already be staged outside the lock"
                );
                *guard = 6;
            },
            NaraDisplayLang::Ko,
        )
        .expect("late stale check succeeds");
        assert!(hook_ran);
        assert_eq!(res, None);
        assert_eq!(
            std::fs::read_dir(&folder).expect("folder").count(),
            0,
            "temp file must be removed when generation changes before publish"
        );
        let saved = save_automations_gated_with_hook(
            Some(&folder),
            export(1, &zip),
            &gate,
            6,
            || {
                assert!(gate.try_lock().is_ok());
            },
            NaraDisplayLang::Ko,
        )
        .expect("matching save succeeds")
        .expect("published");
        assert_eq!(
            saved.path.as_deref(),
            Some(folder.join("agentflow-automations.zip").as_path())
        );
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 1);
        assert_eq!(
            std::fs::read(folder.join("agentflow-automations.zip")).expect("published zip"),
            b"PK\x05\x06"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn unsafe_file_names_and_symlink_targets_are_rejected() {
        let folder = folder("unsafe");
        let zip = encode_base64(b"PK\x05\x06");
        for bad in [
            "",
            "   ",
            ".",
            "..",
            "../evil.zip",
            "..\\evil.zip",
            "/etc/evil.zip",
            "C:\\evil.zip",
            "evil\0.zip",
            "evil\n.zip",
            ".hidden.zip",
            ".env",
            "a..b.zip",
            "foo.",
            "CON.zip",
            "nul",
            "LPT1.zip",
            "CON.backup.zip",
            "CON .backup.zip",
            "evil.sh",
            "evil.command",
        ] {
            assert!(
                save_automations(&folder, export_named(bad, 1, &zip)).is_err(),
                "must reject {bad:?}"
            );
        }
        assert_eq!(std::fs::read_dir(&folder).expect("folder").count(), 0);
        let symlink_dir = folder.join("link-dir");
        let real_dir = folder.join("real-dir");
        std::fs::create_dir_all(&real_dir).expect("real dir");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real_dir, &symlink_dir).expect("symlink dir");
            assert!(save_automations(&symlink_dir, export(1, &zip)).is_err());
            assert_eq!(std::fs::read_dir(&real_dir).expect("real dir").count(), 0);

            let victim = real_dir.join("victim.zip");
            std::fs::write(&victim, b"keep-me").expect("victim");
            let leaf_link = real_dir.join("agentflow-automations.zip");
            std::os::unix::fs::symlink(&victim, &leaf_link).expect("leaf symlink");
            let saved = save_automations(&real_dir, export(1, &zip)).expect("saved beside link");
            assert_eq!(
                saved.path.as_deref(),
                Some(real_dir.join("agentflow-automations-2.zip").as_path())
            );
            assert_eq!(std::fs::read(&victim).expect("victim intact"), b"keep-me");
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
    fn only_a_full_path_to_a_regular_bounded_zip_is_read_as_a_file() {
        assert!(saved_file_payload(r#"{"automations":[]}"#, NaraDisplayLang::Ko).is_none());
        assert!(saved_file_payload("automations.zip", NaraDisplayLang::Ko).is_none());
        assert!(matches!(
            saved_file_payload("/no/such/automations.zip", NaraDisplayLang::Ko),
            Some(Err(reason)) if reason.contains("/no/such/automations.zip")
        ));
        let folder = folder("import-guard");
        let big = folder.join("big.zip");
        std::fs::write(&big, vec![0u8; (MAX_IMPORT_ZIP_BYTES as usize) + 1]).expect("big zip");
        assert!(matches!(
            saved_file_payload(big.to_str().expect("utf8"), NaraDisplayLang::Ko),
            Some(Err(reason)) if reason.contains("1MB")
        ));
        let real = folder.join("real.zip");
        std::fs::write(&real, b"PK\x05\x06").expect("real zip");
        #[cfg(target_os = "macos")]
        {
            let link = folder.join("link.zip");
            std::os::unix::fs::symlink(&real, &link).expect("symlink zip");
            assert!(matches!(
                saved_file_payload(link.to_str().expect("utf8"), NaraDisplayLang::Ko),
                Some(Err(reason)) if reason.contains("일반 파일")
            ));
        }
        let dir_zip = folder.join("dir.zip");
        std::fs::create_dir_all(&dir_zip).expect("dir zip");
        assert!(matches!(
            saved_file_payload(dir_zip.to_str().expect("utf8"), NaraDisplayLang::Ko),
            Some(Err(reason)) if reason.contains("일반 파일")
        ));
        assert_eq!(
            saved_file_payload(real.to_str().expect("utf8"), NaraDisplayLang::Ko),
            Some(Ok(json!({"zipBase64": encode_base64(b"PK\x05\x06")})))
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn an_import_that_made_nothing_is_not_a_success() {
        let refused = json!({"created": [], "failed": [{"fileName": "a.md", "error": "no name"}]});
        assert_eq!(
            import_result(&refused, NaraDisplayLang::Ko),
            Err("가져오지 못했어요: a.md (no name)".to_string())
        );
        let partly = json!({"created": [{}], "failed": [{"fileName": "a.md", "error": "no name"}]});
        assert!(
            import_result(&partly, NaraDisplayLang::Ko)
                .is_ok_and(|notice| notice.contains("a.md (no name)"))
        );
        assert_eq!(
            import_result(
                &json!({"ok": true, "count": 1, "imported": [{}]}),
                NaraDisplayLang::Ko
            ),
            Ok("자동화 1개를 가져왔습니다.".to_string())
        );
    }
}
