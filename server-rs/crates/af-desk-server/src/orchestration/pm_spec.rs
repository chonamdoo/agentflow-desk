use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::pm_mcp::PmToolError;

pub(super) const SPEC_UNAVAILABLE: &str = "spec_unavailable";
const TASK_SPEC_DIR: &str = "pm-specs";
const SPEC_ID_MAX: usize = 64;
const VERIFY_OPEN: &str = " (verify: ";

fn is_verifier(verifier: &str) -> bool {
    match verifier.split_once(' ') {
        Some(("test" | "symbol", target)) => {
            let target = target.trim();
            !target.is_empty() && !target.contains(' ')
        }
        Some(_) => false,
        None => verifier == "manual",
    }
}

fn spec_item_id(line: &str) -> Option<&str> {
    let (id, rest) = line.strip_prefix("- ")?.split_once(": ")?;
    let id_is_valid = (1..=SPEC_ID_MAX).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'));
    let rest = rest.trim_end();
    let open = rest.rfind(VERIFY_OPEN)?;
    let verifier = rest[open + VERIFY_OPEN.len()..].strip_suffix(')')?;
    (id_is_valid && !rest[..open].trim().is_empty() && is_verifier(verifier)).then_some(id)
}

fn listed_items(task: &str) -> Option<Vec<&str>> {
    let items: Vec<&str> = task
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("- ") && line.contains("(verify:"))
        .collect();
    let mut ids = std::collections::BTreeSet::new();
    let all_valid = items
        .iter()
        .all(|line| spec_item_id(line).is_some_and(|id| ids.insert(id)));
    (all_valid && !items.is_empty()).then_some(items)
}

fn task_spec(task: &str) -> Option<String> {
    let whole = task.split_whitespace().collect::<Vec<_>>().join(" ");
    if whole.is_empty() {
        return None;
    }
    let items = listed_items(task).map_or_else(
        || format!("- task: {whole} (verify: manual)"),
        |items| items.join("\n"),
    );
    let request: String = task.lines().map(|line| format!("# {line}\n")).collect();
    Some(format!("{request}\n{items}\n"))
}

fn spec_path(data_dir: &Path, request_id: &str) -> io::Result<PathBuf> {
    let is_plain_name = !request_id.is_empty()
        && request_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    if !is_plain_name {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the request id is not a plain file name",
        ));
    }
    Ok(std::path::absolute(data_dir)?
        .join(TASK_SPEC_DIR)
        .join(format!("{request_id}.md")))
}

fn open_spec_dir(path: &Path) -> io::Result<std::fs::File> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir)
}

fn write_owner_only(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    open_spec_dir(path)?.set_permissions(std::fs::Permissions::from_mode(0o700))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_a_regular_file());
    }
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.set_len(0)?;
    file.write_all(text.as_bytes())
}

fn not_a_regular_file() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the SPEC path is not a regular file",
    )
}

fn remove_spec(path: &Path) -> io::Result<()> {
    open_spec_dir(path)?;
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(not_a_regular_file());
    }
    std::fs::remove_file(path)
}

pub(super) fn start_spec(
    data_dir: &Path,
    request_id: &str,
    task: &str,
) -> Result<String, PmToolError> {
    let prepare = || -> io::Result<String> {
        let path = spec_path(data_dir, request_id)?;
        let text = task_spec(task)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the task is empty"))?;
        write_owner_only(&path, &text)?;
        Ok(path.display().to_string())
    };
    prepare().map_err(|error| {
        PmToolError::new(
            SPEC_UNAVAILABLE,
            format!("the task's SPEC could not be prepared, so af start was not called: {error}"),
        )
    })
}

pub(super) fn discard_spec(data_dir: &Path, request_id: &str) {
    let removed = spec_path(data_dir, request_id).and_then(|path| remove_spec(&path));
    if let Err(error) = removed
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("SPEC of refused start {request_id} was not removed: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_requirements_are_kept_only_when_the_core_takes_every_one() {
        let longest = "a".repeat(SPEC_ID_MAX);
        let kept = [
            "- S1: wrong passwords fail (verify: test login_fails)".to_string(),
            "- a_b-c.1: the name stays (verify: symbol Login::check)".to_string(),
            "- S1: keep (verify: a) in the text (verify: manual)".to_string(),
            format!("- {longest}: longest id (verify: manual)"),
        ];
        for line in &kept {
            let spec = task_spec(&format!("Add login.\n  {line}  ")).expect("spec");
            assert!(spec.ends_with(&format!("\n\n{line}\n")), "{spec}");
        }
        let too_long = "a".repeat(SPEC_ID_MAX + 1);
        let refused_by_core = [
            "- : no id (verify: manual)".to_string(),
            "- 로그인: id is not ASCII (verify: manual)".to_string(),
            "- S 1: id has a space (verify: manual)".to_string(),
            format!("- {too_long}: id is too long (verify: manual)"),
            "- S1:  (verify: manual)".to_string(),
            "- S1: open question (verify: open)".to_string(),
            "- S1: extra word (verify: manual please)".to_string(),
            "- S1: no target (verify: test)".to_string(),
            "- S1: no target (verify: test  )".to_string(),
            "- S1: two targets (verify: test a b)".to_string(),
            "- S1: unknown (verify: command cargo)".to_string(),
            "- S1: not closed (verify: manual".to_string(),
            "- S1: text after (verify: manual) soon".to_string(),
            "- S1: no space (verify:manual)".to_string(),
            "- S0: another line (verify: manual)".to_string(),
        ];
        for line in &refused_by_core {
            let task = format!("- S0: good (verify: manual)\n{line}");
            let whole = task.split_whitespace().collect::<Vec<_>>().join(" ");
            let spec = task_spec(&task).expect("spec");
            let fallback = format!("\n\n- task: {whole} (verify: manual)\n");
            assert!(spec.ends_with(&fallback), "{line}: {spec}");
        }
        assert_eq!(task_spec(" \n\t"), None);
    }

    #[test]
    fn a_spec_is_private_and_never_leaves_its_folder() {
        let root = std::env::temp_dir().join(format!("af-pm-spec-{}", uuid::Uuid::new_v4()));
        let dir = root.join(TASK_SPEC_DIR);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("open dir");
        let path = start_spec(&root, "req-1_A", "Add login").expect("spec");
        let mode = |path: &Path| {
            let meta = std::fs::metadata(path).expect("metadata");
            meta.permissions().mode() & 0o777
        };
        assert_eq!((mode(&dir), mode(Path::new(&path))), (0o700, 0o600));

        for unsafe_id in [
            "", ".", "..", "../up", "/abs", "a/b", "a\\b", "a\0b", "a.b", "요청",
        ] {
            let refused = start_spec(&root, unsafe_id, "Add login").expect_err(unsafe_id);
            assert_eq!(refused.code, "spec_unavailable", "{unsafe_id}");
        }
        let files = || std::fs::read_dir(&dir).expect("list").count();
        assert_eq!(files(), 1);
        discard_spec(&root, "req-1_A");
        assert_eq!(files(), 0);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn a_linked_spec_folder_or_file_is_refused_and_left_as_it_was() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!("af-pm-spec-{}", uuid::Uuid::new_v4()));
        let outside = root.join("outside");
        let kept = outside.join("req-1.md");
        std::fs::create_dir_all(&outside).expect("outside");
        std::fs::write(&kept, "keep").expect("kept");
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).expect("mode");
        std::fs::set_permissions(&kept, std::fs::Permissions::from_mode(0o644)).expect("mode");
        let dir = root.join(TASK_SPEC_DIR);
        let file = dir.join("req-1.md");
        let assert_untouched = |link: &Path| {
            for id in ["req-1", "req-2"] {
                if id == "req-1" || link == dir {
                    let refused = start_spec(&root, id, "Add login").expect_err(id);
                    assert_eq!(refused.code, "spec_unavailable");
                }
                discard_spec(&root, id);
            }
            let mode = |path: &Path| {
                let meta = std::fs::metadata(path).expect("metadata");
                meta.permissions().mode() & 0o777
            };
            assert!(std::fs::symlink_metadata(link).expect("link").is_symlink());
            assert_eq!(std::fs::read_to_string(&kept).expect("kept"), "keep");
            assert_eq!((mode(&outside), mode(&kept)), (0o755, 0o644));
            assert_eq!(std::fs::read_dir(&outside).expect("list").count(), 1);
        };

        symlink(&outside, &dir).expect("link the folder");
        assert_untouched(&dir);
        std::fs::remove_file(&dir).expect("unlink");
        std::fs::create_dir(&dir).expect("dir");
        symlink(&kept, &file).expect("link the file");
        assert_untouched(&file);
        std::fs::remove_dir_all(&root).expect("cleanup");
    }
}
