use std::fs;
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::{DbError, Image, Migration, PrivateDir, build};

const DIR_ENV: &str = "AFDESK_TEST_DB_TEMPLATE_DIR";
const SQLITE_MAGIC: &[u8] = b"SQLite format 3\0";

pub(super) fn configured() -> bool {
    std::env::var_os(DIR_ENV).is_some()
}

pub(super) fn from_environment(
    hash: &[u8; 32],
    migrations: Vec<Migration>,
) -> Result<Arc<Image>, DbError> {
    match std::env::var_os(DIR_ENV) {
        Some(folder) => from_folder(Path::new(&folder), hash, migrations),
        None => build(migrations),
    }
}

fn from_folder(
    folder: &Path,
    hash: &[u8; 32],
    migrations: Vec<Migration>,
) -> Result<Arc<Image>, DbError> {
    if !is_private(folder) {
        return build(migrations);
    }
    let hex = hash.map(|byte| format!("{byte:02x}")).concat();
    let path = folder.join(format!("{hex}-{}.db", rusqlite::version()));
    if let Some(image) = load(&path) {
        return Ok(Arc::new(image));
    }
    let image = build(migrations)?;
    let _ = publish(folder, &path, &image);
    Ok(image)
}

fn is_private(folder: &Path) -> bool {
    let Ok(probe) = PrivateDir::new() else {
        return false;
    };
    match (fs::metadata(&probe.0), fs::symlink_metadata(folder)) {
        (Ok(own), Ok(meta)) => {
            meta.is_dir() && meta.mode() & 0o777 == 0o700 && meta.uid() == own.uid()
        }
        _ => false,
    }
}

fn load(path: &Path) -> Option<Image> {
    let binary = std::env::current_exe().and_then(fs::metadata).ok()?;
    let mut file = fs::File::open(path).ok()?;
    if file.metadata().ok()?.modified().ok()? <= binary.modified().ok()? {
        return None;
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let (image, copy) = bytes.split_at(bytes.len() / 2);
    (image == copy && image.starts_with(SQLITE_MAGIC)).then(|| Image {
        len: image.len(),
        file: Mutex::new(file),
    })
}

fn publish(folder: &Path, path: &Path, image: &Image) -> io::Result<()> {
    let mut bytes = Vec::new();
    let mut source = image
        .file
        .lock()
        .map_err(|_| io::Error::other("poisoned migration template"))?;
    source.rewind()?;
    source.read_to_end(&mut bytes)?;
    drop(source);
    let staged = folder.join(uuid::Uuid::new_v4().to_string());
    let published = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)
        .and_then(|mut target| {
            target.write_all(&bytes)?;
            target.write_all(&bytes)
        })
        .and_then(|()| fs::rename(&staged, path));
    if published.is_err() {
        let _ = fs::remove_file(&staged);
    }
    published
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::SystemTime;

    use super::super::{digest, read_migrations};
    use super::*;

    const TABLE: &str = "CREATE TABLE sample(id);";

    fn migration_dir(root: &Path, name: &str, sql: &str) -> io::Result<PathBuf> {
        let dir = root.join(uuid::Uuid::new_v4().to_string());
        fs::create_dir_all(dir.join(name))?;
        fs::write(dir.join(name).join("migration.sql"), sql)?;
        Ok(dir)
    }

    fn read(dir: &Path) -> Result<([u8; 32], Vec<Migration>), DbError> {
        let migrations = read_migrations(dir)?.collect::<Result<Vec<_>, _>>()?;
        Ok((digest(&migrations), migrations))
    }

    fn lookup(folder: &Path, dir: &Path) -> Result<Arc<Image>, DbError> {
        let (hash, migrations) = read(dir)?;
        from_folder(folder, &hash, migrations)
    }

    fn files(folder: &Path) -> io::Result<Vec<PathBuf>> {
        fs::read_dir(folder)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect()
    }

    fn pages(image: &Arc<Image>) -> Result<Vec<u8>, DbError> {
        let conn = image.source()?;
        let data = conn.serialize("main")?;
        Ok(data.to_vec())
    }

    fn contents(image: &Arc<Image>) -> Result<Vec<(String, Option<String>)>, DbError> {
        let conn = image.source()?;
        let mut statement = conn.prepare(
            "SELECT name, sql FROM sqlite_schema
             UNION ALL SELECT name, hash FROM __drizzle_migrations",
        )?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    #[test]
    fn a_second_lookup_reads_the_published_image() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let folder = PrivateDir::new()?;
        let dir = migration_dir(&root.0, "01", TABLE)?;
        let first = lookup(&folder.0, &dir)?;
        let second = lookup(&folder.0, &dir)?;
        assert!(pages(&second)? == pages(&first)?);
        assert_eq!(files(&folder.0)?.len(), 1);
        assert!(pages(&build(read(&dir)?.1)?)? != pages(&first)?);
        Ok(())
    }

    #[test]
    fn file_names_follow_migration_names_and_sql_but_not_their_path() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let folder = PrivateDir::new()?;
        for (name, sql) in [
            ("01", TABLE),
            ("02", TABLE),
            ("01", "CREATE TABLE sample(name);"),
            ("01", TABLE),
        ] {
            lookup(&folder.0, &migration_dir(&root.0, name, sql)?)?;
        }
        assert_eq!(files(&folder.0)?.len(), 3);
        Ok(())
    }

    #[test]
    fn damaged_or_outdated_files_are_rebuilt() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let folder = PrivateDir::new()?;
        let dir = migration_dir(&root.0, "01", TABLE)?;
        let original = lookup(&folder.0, &dir)?;
        let path = files(&folder.0)?.remove(0);
        let good = fs::read(&path)?;
        let mut flipped = good.clone();
        flipped[good.len() / 4] ^= 1;
        let truncated = good[..good.len() - 1].to_vec();
        let single_copy = good[..good.len() / 2].to_vec();
        let zeros = vec![0; good.len()];
        for damaged in [flipped, truncated, single_copy, zeros, Vec::new()] {
            fs::write(&path, damaged)?;
            assert!(load(&path).is_none());
            assert_eq!(contents(&lookup(&folder.0, &dir)?)?, contents(&original)?);
            assert!(load(&path).is_some());
        }
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(SystemTime::UNIX_EPOCH)?;
        assert!(load(&path).is_none());
        lookup(&folder.0, &dir)?;
        assert!(load(&path).is_some());
        Ok(())
    }

    #[test]
    fn only_a_real_folder_with_mode_0700_is_used() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let folder = PrivateDir::new()?;
        let dir = migration_dir(&root.0, "01", TABLE)?;
        let link = root.0.join("link");
        std::os::unix::fs::symlink(&folder.0, &link)?;
        lookup(&link, &dir)?;
        for mode in [0o777, 0o750, 0o705] {
            fs::set_permissions(&folder.0, fs::Permissions::from_mode(mode))?;
            lookup(&folder.0, &dir)?;
        }
        assert!(files(&folder.0)?.is_empty());
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o700))?;
        lookup(&folder.0, &dir)?;
        assert_eq!(files(&folder.0)?.len(), 1);
        Ok(())
    }

    #[test]
    fn concurrent_publishers_only_expose_complete_files() -> Result<(), DbError> {
        let root = PrivateDir::new()?;
        let folder = PrivateDir::new()?;
        let dir = migration_dir(&root.0, "01", TABLE)?;
        let image = build(read(&dir)?.1)?;
        let path = folder.0.join("image.db");
        std::thread::scope(|scope| {
            let publishers: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        for _ in 0..25 {
                            publish(&folder.0, &path, &image).unwrap();
                        }
                    })
                })
                .collect();
            while publishers.iter().any(|publisher| !publisher.is_finished()) {
                if path.exists() {
                    assert!(load(&path).is_some());
                }
            }
        });
        assert!(load(&path).is_some());
        assert_eq!(files(&folder.0)?, [path]);
        Ok(())
    }

    #[test]
    fn processes_share_one_image_through_the_environment_variable() -> Result<(), DbError> {
        let folder = PrivateDir::new()?;
        let run = || -> io::Result<()> {
            let output = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "migrate::template::tests::empty_file_receives_template_pages_and_migration_history",
                ])
                .env(DIR_ENV, &folder.0)
                .output()?;
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            Ok(())
        };
        run()?;
        let published = files(&folder.0)?;
        assert_eq!(published.len(), 1);
        let written = fs::metadata(&published[0])?.modified()?;
        run()?;
        assert_eq!(files(&folder.0)?, published);
        assert_eq!(fs::metadata(&published[0])?.modified()?, written);
        Ok(())
    }
}
