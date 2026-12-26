use std::path::Path;

pub const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "sh", "command", "app", "bash", "zsh", "csh", "ksh", "fish", "tool", "pkg", "dmg", "mpkg",
    "action", "workflow", "terminal", "scpt", "jar", "exe", "bat", "cmd", "com", "msi", "ps1",
    "vbs", "scr", "appimage", "run", "bin", "deb", "rpm",
];

fn has_app_bundle_component(name_or_path: &str) -> bool {
    name_or_path.split(['/', '\\']).any(|segment| {
        let trimmed = segment.trim_end();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return false;
        }
        trimmed
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("app"))
    })
}

fn has_executable_extension(name_or_path: &str) -> bool {
    let Some(last) = name_or_path
        .split(['/', '\\'])
        .rev()
        .find(|segment| !segment.trim_end().is_empty())
    else {
        return false;
    };
    let trimmed = last.trim_end();
    trimmed.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && EXECUTABLE_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
    })
}

pub fn is_executable_name_and_mode(
    name_or_path: &str,
    unix_mode: Option<u32>,
    is_regular_file: bool,
) -> bool {
    if has_app_bundle_component(name_or_path) || has_executable_extension(name_or_path) {
        return true;
    }
    is_regular_file && unix_mode.is_some_and(|mode| (mode & 0o111) != 0)
}

pub fn is_executable_file(name_or_path: &str, resolved_disk_path: Option<&Path>) -> bool {
    if is_executable_name_and_mode(name_or_path, None, false) {
        return true;
    }
    let Some(path) = resolved_disk_path else {
        return false;
    };
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let is_regular = meta.file_type().is_file();
    #[cfg(unix)]
    let mode = Some(std::os::unix::fs::PermissionsExt::mode(&meta.permissions()));
    #[cfg(not(unix))]
    let mode = None;
    let disk_name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    is_executable_name_and_mode(&disk_name, mode, is_regular)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_executable_extensions_and_app_bundles_case_insensitively() {
        for ext in EXECUTABLE_EXTENSIONS {
            let file = format!("sample.{ext}");
            assert!(
                is_executable_name_and_mode(&file, Some(0o644), true),
                "expected {file} to be executable"
            );
            let upper = format!("SAMPLE.{}", ext.to_ascii_uppercase());
            assert!(
                is_executable_name_and_mode(&upper, None, false),
                "expected {upper} to be executable without disk metadata"
            );
        }

        assert!(is_executable_name_and_mode("setup.sh", None, false));
        assert!(is_executable_name_and_mode("Install.APP", None, false));
        assert!(is_executable_name_and_mode("run.command", None, false));
        assert!(is_executable_name_and_mode("open.terminal", None, false));
        assert!(is_executable_name_and_mode("auto.scpt", None, false));
        assert!(is_executable_name_and_mode("app.jar", None, false));
        assert!(is_executable_name_and_mode("tool.exe", None, false));
        assert!(is_executable_name_and_mode(
            "C:\\tools\\script.bat",
            None,
            false
        ));
        assert!(is_executable_name_and_mode("deploy.ps1", None, false));
        assert!(is_executable_name_and_mode(
            "Foo.app/Contents/MacOS/Foo",
            Some(0o644),
            true
        ));
        assert!(is_executable_name_and_mode(
            "nested/MyTool.APP/Contents/Info.plist",
            None,
            false
        ));
        assert!(is_executable_name_and_mode(
            "Bundle.app/",
            Some(0o755),
            false
        ));
        assert!(is_executable_name_and_mode("launch.sh  ", None, false));
    }

    #[test]
    fn checks_unix_mode_only_for_regular_files_and_ignores_plain_files() {
        assert!(is_executable_name_and_mode("tool", Some(0o755), true));
        assert!(is_executable_name_and_mode("tool", Some(0o100755), true));
        assert!(is_executable_name_and_mode("tool", Some(0o100), true));
        assert!(is_executable_name_and_mode("tool", Some(0o010), true));
        assert!(is_executable_name_and_mode("tool", Some(0o001), true));
        assert!(!is_executable_name_and_mode("tool", Some(0o644), true));
        assert!(!is_executable_name_and_mode("tool", Some(0o100644), true));
        assert!(!is_executable_name_and_mode("subdir", Some(0o755), false));
        assert!(!is_executable_name_and_mode(
            "subdir",
            Some(0o040755),
            false
        ));
        assert!(is_executable_name_and_mode("MyApp.app", Some(0o755), false));

        for plain in [
            "README.md",
            "notes.txt",
            "diagram.png",
            "config.json",
            "foo.sh.txt",
            ".sh",
            ".app",
            ".bashrc",
            "archive.tar.gz",
            "",
        ] {
            assert!(
                !is_executable_name_and_mode(plain, Some(0o644), true),
                "expected {plain} not to be executable"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn inspects_disk_metadata_safely_without_following_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = std::env::temp_dir().join(format!(
            "af-file-guard-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("mkdir root");

        let exec_file = root.join("helper");
        std::fs::write(&exec_file, b"#!/bin/sh\necho ok\n").expect("write exec");
        std::fs::set_permissions(&exec_file, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        assert!(is_executable_file("helper", Some(&exec_file)));

        let plain_file = root.join("notes.txt");
        std::fs::write(&plain_file, b"hello").expect("write plain");
        std::fs::set_permissions(&plain_file, std::fs::Permissions::from_mode(0o644))
            .expect("chmod 644");
        assert!(!is_executable_file("notes.txt", Some(&plain_file)));

        let dir_755 = root.join("folder");
        std::fs::create_dir_all(&dir_755).expect("mkdir folder");
        std::fs::set_permissions(&dir_755, std::fs::Permissions::from_mode(0o755))
            .expect("chmod dir 755");
        assert!(!is_executable_file("folder", Some(&dir_755)));

        let app_dir = root.join("Demo.app");
        std::fs::create_dir_all(&app_dir).expect("mkdir app");
        std::fs::set_permissions(&app_dir, std::fs::Permissions::from_mode(0o755))
            .expect("chmod app 755");
        assert!(is_executable_file("Demo.app", Some(&app_dir)));

        let link_to_exec = root.join("alias");
        symlink(&exec_file, &link_to_exec).expect("symlink exec");
        assert!(!is_executable_file("alias", Some(&link_to_exec)));

        let nested_in_app = root
            .join("Host.app")
            .join("Contents")
            .join("Resources")
            .join("README.md");
        std::fs::create_dir_all(nested_in_app.parent().expect("parent")).expect("mkdir nested");
        std::fs::write(&nested_in_app, b"doc").expect("write nested");
        std::fs::set_permissions(&nested_in_app, std::fs::Permissions::from_mode(0o644))
            .expect("chmod nested 644");
        assert!(!is_executable_file("README.md", Some(&nested_in_app)));

        let missing_sh = root.join("missing.sh");
        assert!(is_executable_file("missing.sh", Some(&missing_sh)));
        let missing_txt = root.join("missing.txt");
        assert!(!is_executable_file("missing.txt", Some(&missing_txt)));

        let target_sh = root.join("payload.sh");
        std::fs::write(&target_sh, b"echo hi\n").expect("write payload.sh");
        std::fs::set_permissions(&target_sh, std::fs::Permissions::from_mode(0o644))
            .expect("chmod payload.sh 644");
        assert!(is_executable_file("alias.txt", Some(&target_sh)));

        let _ = std::fs::remove_dir_all(&root);
    }
}
