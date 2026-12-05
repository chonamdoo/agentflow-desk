list_developer_id_identities() {
  if ! command -v security >/dev/null 2>&1; then
    return 0
  fi
  security find-identity -v -p codesigning 2>/dev/null \
    | sed -n 's/^ *[0-9][0-9]*) \([0-9A-F]\{40\}\) "\(Developer ID Application: [^"]*\)"$/\1 \2/p' \
    | sort -u
}

resolve_codesign_identity() {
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
  else
    CODESIGN_IDENTITY_LABEL="ad-hoc ($candidate_count Developer ID Application identities found; set CODESIGN_IDENTITY to choose one)"
  fi
}

codesign_target() {
  target_path="$1"
  if [ "$CODESIGN_IDENTITY" = "-" ]; then
    codesign --force --sign - "$target_path"
    return
  fi
  if codesign --force --options runtime --timestamp --sign "$CODESIGN_IDENTITY" "$target_path"; then
    return 0
  fi
  if [ "${CODESIGN_IDENTITY_SOURCE:-explicit}" != "keychain" ]; then
    return 1
  fi
  echo "Warning: secure timestamp unavailable; signing $target_path without a timestamp (cannot be notarized)" >&2
  codesign --force --options runtime --timestamp=none --sign "$CODESIGN_IDENTITY" "$target_path"
}
