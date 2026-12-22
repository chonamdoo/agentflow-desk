use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub fn ready_cli_files(
    root: &Path,
    author: &str,
    issue_at: &str,
) -> (PathBuf, PathBuf, String, PathBuf, PathBuf) {
    let repo_dir = root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let git = |args: &[&str]| -> String {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let commit_file = |rel: &str, body: &str, msg: &str| {
        let p = repo_dir.join(rel);
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(&p, body).expect("write");
        git(&["add", rel]);
        git(&["commit", "-m", msg]);
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.name", "Factory T1"]);
    git(&["config", "user.email", "t1@example.invalid"]);
    commit_file("src/lib.rs", "pub fn base() {}\n", "init");
    git(&["checkout", "-b", "feat-t1"]);
    commit_file(
        "src/feature.rs",
        "pub fn feat() -> i32 {\n    42\n}\n",
        "feat",
    );
    let feat_sha = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "main"]);

    let af_home = root.join("af-home");
    fs::create_dir_all(&af_home).expect("af home");
    let af_stage_file = root.join("af-stage");
    fs::write(&af_stage_file, "empty").expect("stage");
    let af_bin = root.join("fake-af.sh");
    let af_script = format!(
        r#"#!/bin/sh
STAGE=$(cat "{stage}")
case "$1" in
  host)
    printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\n'
    ;;
  status)
    if [ "${{2-}}" = "--board" ]; then
      if [ "$STAGE" = "live" ]; then
        printf '{{"schema":"af-board/1","runs":[{{"run":"run-t1","origin":"issue:101","desired":"live","waiting":{{"kind":"none"}},"card_state":"IDLE"}}],"requests":[],"prs":[]}}\n'
      elif [ "$STAGE" = "done" ]; then
        printf '{{"schema":"af-board/1","runs":[{{"run":"run-t1","origin":"issue:101","desired":"done","waiting":{{"kind":"none"}},"card_state":"DONE"}}],"requests":[],"prs":[]}}\n'
      elif [ "$STAGE" = "published" ]; then
        printf '{{"schema":"af-board/1","runs":[{{"run":"run-t1","origin":"issue:101","desired":"done","waiting":{{"kind":"none"}},"card_state":"DONE"}}],"requests":[],"prs":[{{"run":"run-t1","sha":"{sha}","url":"https://github.com/acme/demo/pull/101","number":101,"merged":false}}]}}\n'
      else
        printf '{{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}}\n'
      fi
    else
      printf '{{"summary":{{"schema":1,"run":"run-t1","outcome":"done","run_done_event_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","sha":"{sha}"}}}}\n'
    fi
    ;;
  start)
    printf 'live' > "{stage}"
    printf '{{"run":"run-t1"}}\n'
    ;;
  publish)
    printf 'published' > "{stage}"
    printf '{{"url":"https://github.com/acme/demo/pull/101","number":101,"sha":"{sha}"}}\n'
    ;;
  cost)
    printf '{{"format":"af-cost/1","currency":"USD","by":"run","summary":{{"calls":0,"usd":0.0,"known_usd":0.0,"usd_missing":0}},"calls":[],"groups":[]}}\n'
    ;;
  *)
    exit 99
    ;;
esac
"#,
        stage = af_stage_file.display(),
        sha = feat_sha
    );
    fs::write(&af_bin, af_script).expect("write af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod af");
    fs::write(
        af_home.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
    )
    .expect("tools lock");

    let gh_pr_file = root.join("gh-pr-state");
    fs::write(&gh_pr_file, "open_pending").expect("gh pr");
    let gh_bin = root.join("fake-gh.sh");
    let gh_script = format!(
        r#"#!/bin/sh
if [ "$1" = "api" ] && [ "$2" = "user" ]; then
  echo '{{"login":"maintainer"}}'
  exit 0
fi
if [ "$1 $2" = "api repos/acme/demo/labels/codeden-follow-up" ]; then
  if [ -f "$0.missing-label" ]; then echo 'HTTP 404: label not found' >&2; exit 1; fi
  echo '{{"name":"codeden-follow-up"}}'
  exit 0
fi
if [ "$1 $2" = "issue create" ]; then
  if [ -f "$0.auth-required" ]; then echo 'authentication required' >&2; exit 4; fi
  echo create >> "$0.creates"
  while [ "$#" -gt 0 ]; do
    if [ "$1" = "--body" ]; then printf '%s\n' "$2" | tail -1 > "$0.marker"; break; fi
    shift
  done
  echo 'context canceled' >&2
  exit 1
fi
case "$*" in
  "api repos/"*"/issues?state=all"*)
    cat "$0.results"
    exit $?
    ;;
esac
if [ "$1" = "issue" ] && [ "$2" = "list" ]; then
  echo '[{{"number":101,"title":"Fix S7 gate wiring","body":"Implement S7","author":{{"login":"{author}"}},"labels":[{{"name":"factory"}}],"state":"OPEN","createdAt":"{issue_at}","updatedAt":"{issue_at}","url":"https://github.com/acme/demo/issues/101"}}]'
  exit 0
fi
if [ "$1" = "issue" ] && [ "$2" = "view" ]; then
  echo '{{"number":101,"title":"Fix S7 gate wiring","body":"Implement S7","author":{{"login":"{author}"}},"labels":[{{"name":"factory"}}],"state":"OPEN","createdAt":"{issue_at}","updatedAt":"{issue_at}","url":"https://github.com/acme/demo/issues/101"}}'
  exit 0
fi
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
  STATE=$(cat "{pr_state}")
  if [ "$STATE" = "open_pending" ]; then
    echo '{{"number":101,"url":"https://github.com/acme/demo/pull/101","state":"OPEN","headRefOid":"{sha}","mergeable":"MERGEABLE","statusCheckRollup":[{{"name":"ci","status":"IN_PROGRESS","conclusion":null}}]}}'
  elif [ "$STATE" = "open_green" ]; then
    echo '{{"number":101,"url":"https://github.com/acme/demo/pull/101","state":"OPEN","headRefOid":"{sha}","mergeable":"MERGEABLE","statusCheckRollup":[{{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS"}}]}}'
  else
    echo '{{"number":101,"url":"https://github.com/acme/demo/pull/101","state":"MERGED","headRefOid":"{sha}","mergeCommit":{{"oid":"{merge_sha}"}},"mergeable":"UNKNOWN","statusCheckRollup":[{{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS"}}]}}'
  fi
  exit 0
fi
exit 1
"#,
        pr_state = gh_pr_file.display(),
        sha = feat_sha,
        merge_sha = "c".repeat(40)
    );
    fs::write(&gh_bin, gh_script).expect("write gh");
    fs::set_permissions(&gh_bin, fs::Permissions::from_mode(0o755)).expect("chmod gh");

    (af_stage_file, gh_pr_file, feat_sha, af_home, gh_bin)
}
