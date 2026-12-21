#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io::{self, Write};
use std::path::Path;

#[cfg(unix)]
use af_desk_db::write::sha256_lower_hex;
#[cfg(unix)]
use uuid::Uuid;

const OWNER: &str = "desktop_owner:local-human";

#[cfg(not(unix))]
pub(crate) fn initialize(_: &Path) -> Option<String> {
    None
}

#[cfg(unix)]
pub(crate) fn initialize(data_dir: &Path) -> Option<String> {
    let path = data_dir.join("setup-installation-id");
    let marker = match fs::File::create_new(&path) {
        Ok(mut file) => {
            let id = Uuid::new_v4().to_string();
            file.write_all(id.as_bytes()).ok()?;
            file.sync_all().ok()?;
            id
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let metadata = path.symlink_metadata().ok()?;
            if !metadata.is_file() || metadata.len() != 36 {
                return None;
            }
            fs::read_to_string(path).ok()?
        }
        Err(_) => return None,
    };
    let id = Uuid::parse_str(&marker).ok()?;
    if id.get_version_num() != 4 || id.to_string() != marker {
        return None;
    }
    let db = data_dir.join("agentflow.db").symlink_metadata().ok()?;
    if !db.is_file() {
        return None;
    }
    let owner = std::os::unix::fs::MetadataExt::uid(&db);
    let created = db
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(sha256_lower_hex(
        format!("setup-v1:{id}:{created}:{owner}:{OWNER}").as_bytes(),
    ))
}

pub(crate) fn for_actor<'a>(scope: Option<&'a str>, actor: &str) -> Option<&'a str> {
    scope.filter(|_| actor == OWNER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(unix))]
    #[test]
    fn setup_recovery_omits_scope_when_the_owner_is_unknown() {
        assert!(initialize(Path::new(".")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn setup_recovery_only_follows_the_same_owner_and_installation() {
        let root = std::env::temp_dir().join(format!("af-setup-scope-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("agentflow.db"), []).unwrap();
        let first = initialize(&root).unwrap();
        assert_eq!(initialize(&root).as_deref(), Some(first.as_str()));
        assert_eq!(for_actor(Some(&first), OWNER), Some(first.as_str()));
        for other in [
            "anonymous",
            "mobile:readonly",
            "ssh_attach:session",
            "desktop_owner:other",
        ] {
            assert!(for_actor(Some(&first), other).is_none());
        }
        let marker = root.join("setup-installation-id");
        fs::write(&marker, "corrupted").unwrap();
        assert!(initialize(&root).is_none());
        fs::remove_file(marker).unwrap();
        assert_ne!(initialize(&root).unwrap(), first);
        fs::remove_dir_all(root).unwrap();
    }
}
