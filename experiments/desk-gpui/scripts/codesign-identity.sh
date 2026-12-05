CODESIGN_TIMESTAMP_UNAVAILABLE_PATTERN="timestamp service is not available"

list_developer_id_identities() {
  if ! command -v security >/dev/null 2>&1; then
    return 0
  fi
  security find-identity -v -p codesigning 2>/dev/null \
    | sed -n 's/^ *[0-9][0-9]*) \([0-9A-F]\{40\}\) "\(Developer ID Application: [^"]*\)"$/\1 \2/p' \
    | sort -u
}

resolve_codesign_identity() {
  CODESIGN_TIMESTAMP_SKIPPED=0
  if [ -n "${CODESIGN_IDENTITY:-}" ]; then
    CODESIGN_IDENTITY_SOURCE="explicit"
    CODESIGN_IDENTITY_LABEL="explicit CODESIGN_IDENTITY=$CODESIGN_IDENTITY"
    return 0
  fi
  candidates="$(list_developer_id_identities)"
  candidate_count="$(printf '%s' "$candidates" | grep -c . || true)"
  if [ "$candidate_count" -eq 1 ]; then
    CODESIGN_IDENTITY="${candidates%% *}"
    CODESIGN_IDENTITY_SOURCE="keychain"
    CODESIGN_IDENTITY_LABEL="${candidates#* }"
    return 0
  fi
  CODESIGN_IDENTITY="-"
  CODESIGN_IDENTITY_SOURCE="adhoc"
  if [ "$candidate_count" -eq 0 ]; then
    CODESIGN_IDENTITY_LABEL="ad-hoc (no Developer ID Application identity found)"
    return 0
  fi
  candidate_list=""
  while IFS= read -r candidate; do
    candidate_list="${candidate_list:+$candidate_list; }${candidate%% *} = ${candidate#* }"
  done <<EOF
$candidates
EOF
  CODESIGN_IDENTITY_LABEL="ad-hoc ($candidate_count valid Developer ID Application identities: $candidate_list; rerun with CODESIGN_IDENTITY=<hash> to sign with one of them)"
}

codesign_target() {
  target_path="$1"
  if [ "$CODESIGN_IDENTITY" = "-" ]; then
    codesign --force --sign - "$target_path"
    return
  fi
  sign_stderr="$(mktemp)"
  if codesign --force --options runtime --timestamp --sign "$CODESIGN_IDENTITY" "$target_path" 2>"$sign_stderr"; then
    cat "$sign_stderr" >&2
    rm -f "$sign_stderr"
    return 0
  fi
  cat "$sign_stderr" >&2
  if [ "${CODESIGN_IDENTITY_SOURCE:-explicit}" != "keychain" ] \
    || ! grep -qi "$CODESIGN_TIMESTAMP_UNAVAILABLE_PATTERN" "$sign_stderr"; then
    rm -f "$sign_stderr"
    return 1
  fi
  rm -f "$sign_stderr"
  echo "Warning: secure timestamp service unavailable; signing $target_path without a timestamp (cannot be notarized)" >&2
  codesign --force --options runtime --timestamp=none --sign "$CODESIGN_IDENTITY" "$target_path" || return 1
  CODESIGN_TIMESTAMP_SKIPPED=1
}

codesign_result_label() {
  if [ "${CODESIGN_TIMESTAMP_SKIPPED:-0}" = "1" ]; then
    printf '%s\n' "$CODESIGN_IDENTITY_LABEL; no secure timestamp, not notarizable"
    return 0
  fi
  printf '%s\n' "$CODESIGN_IDENTITY_LABEL"
}
