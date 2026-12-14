use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;

pub fn install_fake_af(
    bin_dir: &Path,
    data_dir: &Path,
    state_root: &Path,
    board_file: &Path,
    watch_trigger: Option<&Path>,
) -> PathBuf {
    fs::create_dir_all(bin_dir).expect("mkdir bin_dir");
    fs::create_dir_all(state_root).expect("mkdir state_root");
    let af_bin = bin_dir.join("af");
    let trigger_line = watch_trigger
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let script = format!(
        r#"#!/bin/sh
set -eu
BOARD_FILE="{board}"
STATE_ROOT="{state_root}"
WATCH_TRIGGER="{trigger}"

if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"%s"}}\n' "$STATE_ROOT"
  exit 0
fi

if [ "${{1:-}}" = "status" ]; then
  has_board=0
  has_watch=0
  for arg in "$@"; do
    if [ "$arg" = "--board" ]; then has_board=1; fi
    if [ "$arg" = "--watch" ]; then has_watch=1; fi
  done
  if [ "$has_board" = "1" ]; then
    cat "$BOARD_FILE"
    printf '\n'
    exit 0
  fi
  if [ "$has_watch" = "1" ]; then
    if [ -n "$WATCH_TRIGGER" ]; then
      i=0
      while [ "$i" -lt 200 ]; do
        if [ -f "$WATCH_TRIGGER" ]; then
          cat "$WATCH_TRIGGER"
          printf '\n'
          rm -f "$WATCH_TRIGGER"
          exit 0
        fi
        sleep 0.05
        i=$((i + 1))
      done
    else
      sleep 5
    fi
    exit 0
  fi
fi

printf '{{"ok":true}}\n'
"#,
        board = board_file.display(),
        state_root = state_root.display(),
        trigger = trigger_line,
    );
    fs::write(&af_bin, script).expect("write fake af");
    fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_bin.display().to_string() }
        })
        .to_string(),
    )
    .expect("write tools.lock.json");
    af_bin
}
