use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

use af_evidence::gate::Outcome;
use af_evidence::lint::{self, FileAdds, Spec};
use serde_json::{Map, Value, json};

use crate::gitctl::Ctl;

#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) ctl: &'a Ctl,
    pub(crate) leader: &'a Path,
    pub(crate) sha: &'a str,
    pub(crate) base: Option<&'a str>,
    pub(crate) checkout: &'a Path,
}

pub(crate) struct Verdict {
    pub(crate) outcome: Outcome,
    pub(crate) reason: &'static str,
    pub(crate) detail: Map<String, Value>,
}

const DIFF_ARGS: [&str; 7] = [
    "diff",
    "-U0",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--ignore-submodules=none",
];

fn added_lines(src: &Source<'_>) -> Result<Vec<FileAdds>, &'static str> {
    let base = src.base.ok_or("base_unavailable")?;
    let mut args: Vec<&str> = DIFF_ARGS.to_vec();
    args.extend([base, src.sha]);
    let diff = src
        .ctl
        .observe(src.leader, &args)
        .map_err(|_| "diff_unavailable")?;
    Ok(lint::parse_added(&diff))
}

fn newline_lines(mut reader: impl Read) -> std::io::Result<u64> {
    let mut buf = [0u8; 64 * 1024];
    let (mut lines, mut last) = (0u64, b'\n');
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        lines += buf[..n].iter().filter(|b| **b == b'\n').count() as u64;
        last = buf[n - 1];
    }
    Ok(lines + u64::from(last != b'\n'))
}

fn file_line_count(checkout: &Path, raw: &[u8]) -> Result<Option<u64>, String> {
    let rel = Path::new(std::ffi::OsStr::from_bytes(raw));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("unsafe path".to_owned());
    }
    let path = checkout.join(rel);
    let meta = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    if !meta.file_type().is_file() {
        return Ok(None);
    }
    let file = File::open(&path).map_err(|e| e.to_string())?;
    newline_lines(file).map(Some).map_err(|e| e.to_string())
}

fn failed(kind: &str, params: &Value, base: Option<&str>, reason: &'static str) -> Verdict {
    let mut detail = Map::new();
    detail.insert("builtin".into(), json!(kind));
    detail.insert("params".into(), params.clone());
    detail.insert("base".into(), json!(base));
    Verdict {
        outcome: Outcome::Error,
        reason,
        detail,
    }
}

pub(crate) fn judge(src: &Source<'_>, spec: &Spec, params: &Value, root: &str) -> Verdict {
    verdict(added_lines(src), src, spec, params, root)
}

fn verdict(
    files: Result<Vec<FileAdds>, &'static str>,
    src: &Source<'_>,
    spec: &Spec,
    params: &Value,
    root: &str,
) -> Verdict {
    let kind = spec.kind.name();
    let files = match files {
        Ok(files) => files,
        Err(reason) => return failed(kind, params, src.base, reason),
    };
    let mut count = |raw: &[u8]| file_line_count(src.checkout, raw);
    let report = match lint::run(spec, &files, root, &mut count) {
        Ok(report) => report,
        Err(_) => return failed(kind, params, src.base, "file_unreadable"),
    };
    let mut detail = match report.to_json() {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    detail.insert("builtin".into(), json!(kind));
    detail.insert("params".into(), params.clone());
    detail.insert("base".into(), json!(src.base));
    detail.insert("stdout".into(), json!(report.text(spec.kind)));
    let (outcome, reason) = if report.clean() {
        (Outcome::Green, "lint_clean")
    } else {
        (Outcome::Fail, "lint_findings")
    };
    Verdict {
        outcome,
        reason,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn line_counts_treat_a_missing_final_newline_as_a_line_and_an_empty_file_as_none() {
        assert_eq!(newline_lines(&b""[..]).unwrap(), 0);
        assert_eq!(newline_lines(&b"a\nb\n"[..]).unwrap(), 2);
        assert_eq!(newline_lines(&b"a\nb"[..]).unwrap(), 2);
        assert_eq!(newline_lines(&b"\n"[..]).unwrap(), 1);
    }

    #[test]
    fn line_counts_span_the_read_buffer() {
        let body = "x\n".repeat(100_000);
        assert_eq!(newline_lines(body.as_bytes()).unwrap(), 100_000);
    }

    #[test]
    fn a_path_that_leaves_the_checkout_is_refused_and_a_symlink_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("af-lint-gate-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("real.txt"), "a\nb\n").unwrap();
        std::os::unix::fs::symlink("real.txt", dir.join("link.txt")).unwrap();
        assert_eq!(file_line_count(&dir, b"real.txt").unwrap(), Some(2));
        assert_eq!(file_line_count(&dir, b"link.txt").unwrap(), None);
        assert!(file_line_count(&dir, b"../x").is_err());
        assert!(file_line_count(&dir, b"/etc/passwd").is_err());
        assert!(file_line_count(&dir, b"missing.txt").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    fn spec_of(kind: &str, params: &Value) -> Spec {
        Spec::from_json(kind, params).unwrap()
    }

    fn adds(path: &str, lines: &[&str]) -> Vec<FileAdds> {
        vec![FileAdds {
            path: path.as_bytes().to_vec(),
            lines: lines
                .iter()
                .enumerate()
                .map(|(i, text)| lint::AddedLine {
                    no: u32::try_from(i + 1).unwrap(),
                    text: text.as_bytes().to_vec(),
                    unterminated: false,
                })
                .collect(),
        }]
    }

    fn with_source<T>(checkout: &Path, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let ctl = Ctl {
            path: PathBuf::from("/nonexistent/git"),
            gitconfig: PathBuf::from("/nonexistent/gitconfig"),
        };
        let source = Source {
            ctl: &ctl,
            leader: checkout,
            sha: "sha",
            base: Some("base"),
            checkout,
        };
        run(&source)
    }

    #[test]
    fn an_unreadable_input_is_an_error_with_a_fixed_reason_never_a_pass() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-lint-verdict-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let params = json!({"exclude": [], "max_file_lines": 3});
        let spec = spec_of("size-limits", &params);
        let diff = with_source(&dir, |src| {
            verdict(Err("diff_unavailable"), src, &spec, &params, ".")
        });
        assert_eq!(
            (diff.outcome, diff.reason),
            (Outcome::Error, "diff_unavailable")
        );
        let base = with_source(&dir, |src| {
            verdict(Err("base_unavailable"), src, &spec, &params, ".")
        });
        assert_eq!(
            (base.outcome, base.reason),
            (Outcome::Error, "base_unavailable")
        );
        let missing = with_source(&dir, |src| {
            verdict(Ok(adds("gone.txt", &["a"])), src, &spec, &params, ".")
        });
        assert_eq!(
            (missing.outcome, missing.reason),
            (Outcome::Error, "file_unreadable")
        );
        assert!(missing.detail.get("findings").is_none());
        let escaped = with_source(&dir, |src| {
            verdict(Ok(adds("../escape.txt", &["a"])), src, &spec, &params, ".")
        });
        assert_eq!(
            (escaped.outcome, escaped.reason),
            (Outcome::Error, "file_unreadable")
        );
        assert!(escaped.detail.get("findings").is_none());
        let unreadable = dir.join("locked.txt");
        fs::write(&unreadable, "a\nb\nc\nd\n").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&unreadable).is_err() {
            let locked = with_source(&dir, |src| {
                verdict(Ok(adds("locked.txt", &["a"])), src, &spec, &params, ".")
            });
            assert_eq!(
                (locked.outcome, locked.reason),
                (Outcome::Error, "file_unreadable")
            );
            assert!(locked.detail.get("findings").is_none());
        }
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn findings_fail_and_a_clean_diff_is_green_with_the_pinned_params_in_the_receipt() {
        let dir = std::env::temp_dir().join(format!("af-lint-verdict2-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let params = json!({"exclude": [], "rules": ["trailing_whitespace"]});
        let spec = spec_of("diff-check", &params);
        let dirty = with_source(&dir, |src| {
            verdict(Ok(adds("a.txt", &["ok", "bad "])), src, &spec, &params, ".")
        });
        assert_eq!(
            (dirty.outcome, dirty.reason),
            (Outcome::Fail, "lint_findings")
        );
        assert_eq!(dirty.detail["findings_count"], 1);
        assert_eq!(dirty.detail["params"], params);
        assert_eq!(dirty.detail["base"], "base");
        let clean = with_source(&dir, |src| {
            verdict(Ok(adds("a.txt", &["ok"])), src, &spec, &params, ".")
        });
        assert_eq!(
            (clean.outcome, clean.reason),
            (Outcome::Green, "lint_clean")
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
