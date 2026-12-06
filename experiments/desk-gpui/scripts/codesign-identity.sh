CODESIGN_TIMESTAMP_UNAVAILABLE_PATTERN="timestamp service is not available"
FORBIDDEN_ENTITLEMENTS_REGEX='com\.apple\.security\.(get-task-allow|cs\.disable-library-validation|cs\.allow-unsigned-executable-memory|cs\.allow-dyld-environment-variables|cs\.allow-jit)'

find_awk_bin() {
  if command -v awk >/dev/null 2>&1; then
    command -v awk
    return 0
  fi
  if [ -x /usr/bin/awk ]; then
    printf '%s\n' /usr/bin/awk
    return 0
  fi
  return 1
}

is_sensitive_cli_flag() {
  case "$1" in
    --password|-p|--apple-id|--team-id|--key|--key-id|--issuer|--api-key|--api-issuer|--keychain-password|--keychain-profile|--p12|--p12-path|--p12-password|--token|--secret|--auth-token|--credential|--credentials|--bearer|--csc-link|--csc-key-password)
      return 0
      ;;
  esac
  return 1
}

is_sensitive_cli_kv() {
  case "$1" in
    --password=*|-p=*|--apple-id=*|--team-id=*|--key=*|--key-id=*|--issuer=*|--api-key=*|--api-issuer=*|--keychain-password=*|--keychain-profile=*|--p12=*|--p12-path=*|--p12-password=*|--token=*|--secret=*|--auth-token=*|--credential=*|--credentials=*|--bearer=*|--csc-link=*|--csc-key-password=*)
      return 0
      ;;
  esac
  return 1
}

is_forbidden_credential_cli_flag() {
  case "$1" in
    --password|-p|--apple-id|--team-id|--key|--key-id|--issuer|--api-key|--api-issuer|--keychain-password|--p12|--p12-path|--p12-password|--token|--secret|--auth-token|--credential|--credentials|--bearer|--csc-link|--csc-key-password)
      return 0
      ;;
    --password=*|-p=*|--apple-id=*|--team-id=*|--key=*|--key-id=*|--issuer=*|--api-key=*|--api-issuer=*|--keychain-password=*|--p12=*|--p12-path=*|--p12-password=*|--token=*|--secret=*|--auth-token=*|--credential=*|--credentials=*|--bearer=*|--csc-link=*|--csc-key-password=*)
      return 0
      ;;
  esac
  return 1
}

mask_sensitive_text() {
  awk_bin="$(find_awk_bin)" || {
    printf '%s\n' "Error: awk is required to mask sensitive signing logs" >&2
    return 1
  }
  "$awk_bin" '
    function replace_literal(str, needle, repl,    pos, out, nlen) {
      nlen = length(needle)
      if (nlen == 0) {
        return str
      }
      out = ""
      while ((pos = index(str, needle)) > 0) {
        out = out substr(str, 1, pos - 1) repl
        str = substr(str, pos + nlen)
      }
      return out str
    }
    function scrub_flag_values(line,    out, mstart, mlen, matched, lead, eqpos, sstart, slen) {
      out = ""
      while (match(line, /(^|[ \t])(--keychain-password|--keychain-profile|--csc-key-password|--csc-link|--p12-password|--p12-path|--p12|--credentials|--credential|--auth-token|--api-issuer|--api-key|--apple-id|--team-id|--password|--key-id|--issuer|--secret|--bearer|--token|--key|-p)(=|[ \t]+)[^ \t\r\n]+/)) {
        mstart = RSTART
        mlen = RLENGTH
        out = out substr(line, 1, mstart - 1)
        matched = substr(line, mstart, mlen)
        lead = ""
        if (substr(matched, 1, 1) ~ /[ \t]/) {
          lead = substr(matched, 1, 1)
          matched = substr(matched, 2)
        }
        eqpos = index(matched, "=")
        if (eqpos > 0) {
          out = out lead substr(matched, 1, eqpos) "[REDACTED]"
        } else if (match(matched, /[ \t]+/)) {
          sstart = RSTART
          slen = RLENGTH
          out = out lead substr(matched, 1, sstart + slen - 1) "[REDACTED]"
        } else {
          out = out lead "[REDACTED]"
        }
        line = substr(line, mstart + mlen)
      }
      return out line
    }
    function scrub_env_assignments(line,    out, mstart, mlen, matched, eqpos) {
      out = ""
      while (match(line, /(^|[ \t])(APPLE_ID|APPLE_PASSWORD|APPLE_APP_SPECIFIC_PASSWORD|APPLE_TEAM_ID|APPLE_API_KEY|APPLE_API_KEY_ID|APPLE_API_ISSUER|NOTARY_PASSWORD|NOTARY_APPLE_ID|NOTARY_TEAM_ID|NOTARY_KEY|NOTARY_KEY_ID|NOTARY_ISSUER|NOTARY_KEYCHAIN_PROFILE|KEYCHAIN_PASSWORD|CSC_KEY_PASSWORD|CSC_LINK|P12_PASSWORD|APPLE_CERT_P12|APPLE_CERTIFICATE_P12|CODESIGN_P12|SIGNING_P12|SIGNING_CERT_P12|P12_PATH|MAC_CERTS|GH_TOKEN|GITHUB_TOKEN)=[^ \t\r\n]+/)) {
        mstart = RSTART
        mlen = RLENGTH
        out = out substr(line, 1, mstart - 1)
        matched = substr(line, mstart, mlen)
        eqpos = index(matched, "=")
        out = out substr(matched, 1, eqpos) "[REDACTED]"
        line = substr(line, mstart + mlen)
      }
      return out line
    }
    function scrub_bearer(line,    out, mstart, mlen) {
      out = ""
      while (match(line, /Bearer[ \t]+[^ \t\r\n]+/)) {
        mstart = RSTART
        mlen = RLENGTH
        out = out substr(line, 1, mstart - 1) "Bearer [REDACTED]"
        line = substr(line, mstart + mlen)
      }
      return out line
    }
    BEGIN {
      nkeys = split("APPLE_ID APPLE_PASSWORD APPLE_APP_SPECIFIC_PASSWORD APPLE_TEAM_ID APPLE_API_KEY APPLE_API_KEY_ID APPLE_API_ISSUER NOTARY_PASSWORD NOTARY_APPLE_ID NOTARY_TEAM_ID NOTARY_KEY NOTARY_KEY_ID NOTARY_ISSUER NOTARY_KEYCHAIN_PROFILE KEYCHAIN_PASSWORD CSC_KEY_PASSWORD CSC_LINK P12_PASSWORD APPLE_CERT_P12 APPLE_CERTIFICATE_P12 CODESIGN_P12 SIGNING_P12 SIGNING_CERT_P12 P12_PATH MAC_CERTS GH_TOKEN GITHUB_TOKEN AF_SIGN_REDACT_VALUE AF_SIGN_REDACT_PROFILE", keys, " ")
      nvals = 0
      for (i = 1; i <= nkeys; i++) {
        k = keys[i]
        v = ENVIRON[k]
        if (length(v) >= 3) {
          nvals++
          vals[nvals] = v
        }
      }
      for (i = 1; i <= nvals; i++) {
        for (j = i + 1; j <= nvals; j++) {
          if (length(vals[j]) > length(vals[i])) {
            tmp = vals[i]
            vals[i] = vals[j]
            vals[j] = tmp
          }
        }
      }
    }
    {
      line = $0
      for (i = 1; i <= nvals; i++) {
        line = replace_literal(line, vals[i], "[REDACTED]")
      }
      line = scrub_flag_values(line)
      line = scrub_env_assignments(line)
      line = scrub_bearer(line)
      print line
    }
  '
}

format_masked_command() {
  redact_next=0
  formatted=""
  for arg in "$@"; do
    if [ "$redact_next" -eq 1 ]; then
      display="[REDACTED]"
      redact_next=0
    elif is_sensitive_cli_flag "$arg"; then
      display="$arg"
      redact_next=1
    elif is_sensitive_cli_kv "$arg"; then
      display="${arg%%=*}=[REDACTED]"
    else
      case "$arg" in
        *[!A-Za-z0-9_./:@=-]*|"")
          escaped="$(printf '%s' "$arg" | sed "s/'/'\\\\''/g")"
          display="'$escaped'"
          ;;
        *)
          display="$arg"
          ;;
      esac
    fi
    if [ -n "$formatted" ]; then
      formatted="$formatted $display"
    else
      formatted="$display"
    fi
  done
  printf '%s\n' "$formatted" | mask_sensitive_text
}

run_masked() {
  rm_out="$(mktemp)"
  rm_err="$(mktemp)"
  if "$@" >"$rm_out" 2>"$rm_err"; then
    rm_rc=0
  else
    rm_rc=$?
  fi
  if [ -s "$rm_out" ]; then
    mask_sensitive_text < "$rm_out" || {
      rm -f "$rm_out" "$rm_err"
      return 1
    }
  fi
  if [ -s "$rm_err" ]; then
    mask_sensitive_text < "$rm_err" >&2 || {
      rm -f "$rm_out" "$rm_err"
      return 1
    }
  fi
  rm -f "$rm_out" "$rm_err"
  return "$rm_rc"
}

is_forbidden_cert_path_value() {
  lower_val="$(printf '%s' "$1" | sed 'y/ABCDEFGHIJKLMNOPQRSTUVWXYZ/abcdefghijklmnopqrstuvwxyz/')"
  case "$lower_val" in
    *.p12*|*.pfx*|*.pem|*.p8|*.key|*.cer|*.crt|*.der|*.keystore|*.jks|/*|./*|../*|~/*|file://*|base64:*)
      return 0
      ;;
  esac
  return 1
}

is_blank_value() {
  trimmed="$(printf '%s' "$1" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
  [ -z "$trimmed" ]
}

reject_forbidden_p12_inputs() {
  for forbidden_var in \
    CSC_LINK \
    CSC_KEY_PASSWORD \
    APPLE_CERT_P12 \
    APPLE_CERTIFICATE_P12 \
    CODESIGN_P12 \
    SIGNING_P12 \
    SIGNING_CERT_P12 \
    P12_PATH \
    P12_PASSWORD \
    MAC_CERTS
  do
    eval "forbidden_val=\${$forbidden_var:-}"
    if [ -n "$forbidden_val" ]; then
      printf 'Error: %s is forbidden; .p12/.pfx signing files are not supported — use macOS keychain CSC_NAME only\n' "$forbidden_var" >&2
      return 1
    fi
  done
  if [ -n "${CODESIGN_IDENTITY:-}" ]; then
    if is_blank_value "$CODESIGN_IDENTITY"; then
      printf '%s\n' "Error: CODESIGN_IDENTITY must not be whitespace-only" >&2
      return 1
    fi
    if [ "$CODESIGN_IDENTITY" != "-" ]; then
      case "$CODESIGN_IDENTITY" in
        -*)
          printf '%s\n' "Error: CODESIGN_IDENTITY must not start with '-' except literal '-'" >&2
          return 1
          ;;
      esac
    fi
    if is_forbidden_cert_path_value "$CODESIGN_IDENTITY"; then
      printf '%s\n' "Error: CODESIGN_IDENTITY must be a macOS keychain identity or '-', not a certificate file path or .p12/.pfx value" >&2
      return 1
    fi
  fi
  if [ -n "${CSC_NAME:-}" ]; then
    if is_blank_value "$CSC_NAME"; then
      printf '%s\n' "Error: CSC_NAME must not be whitespace-only" >&2
      return 1
    fi
    case "$CSC_NAME" in
      -*)
        printf '%s\n' "Error: CSC_NAME must be a macOS keychain Developer ID identity; use CODESIGN_IDENTITY=- for ad-hoc signing" >&2
        return 1
        ;;
    esac
    if is_forbidden_cert_path_value "$CSC_NAME"; then
      printf '%s\n' "Error: CSC_NAME must be a macOS keychain identity name, not a certificate file path or .p12/.pfx value" >&2
      return 1
    fi
  fi
  return 0
}

validate_entitlements_plist() {
  plist_path="${1:-}"
  if [ -z "$plist_path" ]; then
    printf '%s\n' "Error: entitlements path is empty" >&2
    return 1
  fi
  if [ -L "$plist_path" ]; then
    printf 'Error: entitlements file must not be a symlink: %s\n' "$plist_path" >&2
    return 1
  fi
  if [ ! -f "$plist_path" ] || [ ! -r "$plist_path" ] || [ ! -s "$plist_path" ]; then
    printf 'Error: entitlements file missing or unreadable: %s\n' "$plist_path" >&2
    return 1
  fi
  if ! grep -q '<plist' "$plist_path" || ! grep -q '<dict' "$plist_path"; then
    printf 'Error: invalid entitlements plist structure: %s\n' "$plist_path" >&2
    return 1
  fi
  if command -v plutil >/dev/null 2>&1; then
    if ! run_masked plutil -lint -s "$plist_path"; then
      printf 'Error: plutil rejected entitlements file: %s\n' "$plist_path" >&2
      return 1
    fi
  fi
  if grep -Eq "$FORBIDDEN_ENTITLEMENTS_REGEX" "$plist_path"; then
    printf 'Error: entitlements file contains forbidden release entitlement key: %s\n' "$plist_path" >&2
    return 1
  fi
  return 0
}

list_developer_id_identities() {
  if ! command -v security >/dev/null 2>&1; then
    return 0
  fi
  security find-identity -v -p codesigning 2>/dev/null \
    | sed -n 's/^ *[0-9][0-9]*) \([0-9A-F]\{40\}\) "\(Developer ID Application: [^"]*\)"$/\1 \2/p' \
    | sort -u
}

resolve_codesign_identity() {
  reject_forbidden_p12_inputs || return 1
  CODESIGN_TIMESTAMP_SKIPPED=0
  if [ -n "${CODESIGN_IDENTITY:-}" ]; then
    CODESIGN_IDENTITY_SOURCE="explicit"
    CODESIGN_IDENTITY_LABEL="explicit CODESIGN_IDENTITY=$CODESIGN_IDENTITY"
    return 0
  fi
  if [ -n "${CSC_NAME:-}" ]; then
    if [ "$CSC_NAME" = "-" ]; then
      printf '%s\n' "Error: CSC_NAME must be a macOS keychain Developer ID identity; use CODESIGN_IDENTITY=- for ad-hoc signing" >&2
      return 1
    fi
    CODESIGN_IDENTITY="$CSC_NAME"
    CODESIGN_IDENTITY_SOURCE="csc_name"
    CODESIGN_IDENTITY_LABEL="keychain CSC_NAME=$CSC_NAME"
    return 0
  fi
  if [ "${SIGN_REQUIRE_DEVELOPER_ID:-0}" = "1" ]; then
    printf '%s\n' "Error: Developer ID signing requires macOS keychain CSC_NAME (or explicit non-adhoc CODESIGN_IDENTITY)" >&2
    return 1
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

resolve_release_codesign_identity() {
  reject_forbidden_p12_inputs || return 1
  if [ "${CODESIGN_IDENTITY:-}" = "-" ]; then
    printf '%s\n' "Error: release signing and notarization forbid ad-hoc CODESIGN_IDENTITY=-; export macOS keychain CSC_NAME" >&2
    return 1
  fi
  prev_require_dev_id="${SIGN_REQUIRE_DEVELOPER_ID:-0}"
  SIGN_REQUIRE_DEVELOPER_ID=1
  if ! resolve_codesign_identity; then
    SIGN_REQUIRE_DEVELOPER_ID="$prev_require_dev_id"
    return 1
  fi
  SIGN_REQUIRE_DEVELOPER_ID="$prev_require_dev_id"
  if [ -z "${CODESIGN_IDENTITY:-}" ] || [ "$CODESIGN_IDENTITY" = "-" ]; then
    printf '%s\n' "Error: release signing requires a non-adhoc macOS keychain identity via CSC_NAME" >&2
    return 1
  fi
  return 0
}

codesign_target() {
  target_path="${1:-}"
  entitlements_path="${2:-}"
  if [ -z "$target_path" ]; then
    printf '%s\n' "Error: codesign_target requires a target path" >&2
    return 1
  fi
  if [ -z "${CODESIGN_IDENTITY:-}" ]; then
    printf '%s\n' "Error: CODESIGN_IDENTITY is unset; call resolve_codesign_identity first" >&2
    return 1
  fi
  if [ -n "$entitlements_path" ]; then
    validate_entitlements_plist "$entitlements_path" || return 1
  fi
  if [ "$CODESIGN_IDENTITY" = "-" ]; then
    if [ -n "$entitlements_path" ]; then
      run_masked codesign --force --sign - --entitlements "$entitlements_path" "$target_path"
    else
      run_masked codesign --force --sign - "$target_path"
    fi
    return $?
  fi
  if [ "${CODESIGN_REQUIRE_ENTITLEMENTS:-0}" = "1" ] && [ -z "$entitlements_path" ]; then
    printf 'Error: non-adhoc signing requires an entitlements plist for %s\n' "$target_path" >&2
    return 1
  fi
  sign_stderr="$(mktemp)"
  if [ -n "$entitlements_path" ]; then
    if codesign --force --options runtime --timestamp --entitlements "$entitlements_path" --sign "$CODESIGN_IDENTITY" "$target_path" 2>"$sign_stderr"; then
      if [ -s "$sign_stderr" ]; then
        mask_sensitive_text < "$sign_stderr" >&2 || {
          rm -f "$sign_stderr"
          return 1
        }
      fi
      rm -f "$sign_stderr"
      return 0
    fi
  else
    if codesign --force --options runtime --timestamp --sign "$CODESIGN_IDENTITY" "$target_path" 2>"$sign_stderr"; then
      if [ -s "$sign_stderr" ]; then
        mask_sensitive_text < "$sign_stderr" >&2 || {
          rm -f "$sign_stderr"
          return 1
        }
      fi
      rm -f "$sign_stderr"
      return 0
    fi
  fi
  if [ -s "$sign_stderr" ]; then
    mask_sensitive_text < "$sign_stderr" >&2 || {
      rm -f "$sign_stderr"
      return 1
    }
  fi
  if [ "${CODESIGN_IDENTITY_SOURCE:-explicit}" != "keychain" ] \
    || ! grep -qi "$CODESIGN_TIMESTAMP_UNAVAILABLE_PATTERN" "$sign_stderr"; then
    rm -f "$sign_stderr"
    return 1
  fi
  rm -f "$sign_stderr"
  printf 'Warning: secure timestamp service unavailable; signing %s without a timestamp (cannot be notarized)\n' "$target_path" >&2
  if [ -n "$entitlements_path" ]; then
    run_masked codesign --force --options runtime --timestamp=none --entitlements "$entitlements_path" --sign "$CODESIGN_IDENTITY" "$target_path" || return 1
  else
    run_masked codesign --force --options runtime --timestamp=none --sign "$CODESIGN_IDENTITY" "$target_path" || return 1
  fi
  CODESIGN_TIMESTAMP_SKIPPED=1
}

codesign_result_label() {
  if [ "${CODESIGN_TIMESTAMP_SKIPPED:-0}" = "1" ]; then
    printf '%s\n' "$CODESIGN_IDENTITY_LABEL; no secure timestamp, not notarizable"
    return 0
  fi
  printf '%s\n' "$CODESIGN_IDENTITY_LABEL"
}
