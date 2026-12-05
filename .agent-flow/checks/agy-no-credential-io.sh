#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-agy-no-credential-io}"

cd "$target"

if [ ! -d "server-rs/crates" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

{
  find server-rs/crates -type f -name '*.rs' \
    ! -path 'server-rs/crates/*/tests/*' \
    ! -path 'server-rs/crates/*/benches/*' \
    ! -path 'server-rs/crates/*/examples/*'
  find server-rs/crates -type f -name 'Cargo.toml'
} | LC_ALL=C sort \
  | awk -v rule="$rule_id" '
function json_escape(s) {
  gsub(/\\/, "\\\\", s)
  gsub(/"/, "\\\"", s)
  gsub(/\t/, "\\t", s)
  gsub(/\r/, "\\r", s)
  return s
}

function is_ident_char(ch) {
  return (ch ~ /^[A-Za-z0-9_]$/)
}

function try_raw_start(line, pos, n,    j, hashes) {
  if (pos > 1 && is_ident_char(substr(line, pos - 1, 1))) {
    return -1
  }
  j = pos
  if (substr(line, j, 1) == "b" || substr(line, j, 1) == "c") {
    j++
  }
  if (j > n || substr(line, j, 1) != "r") {
    return -1
  }
  j++
  hashes = 0
  while (j <= n && substr(line, j, 1) == "#") {
    hashes++
    j++
  }
  if (j <= n && substr(line, j, 1) == "\"") {
    return hashes * 100000 + j
  }
  return -1
}

function has_raw_close(line, pos, n, hashes,    k) {
  if (pos + hashes > n) {
    return 0
  }
  for (k = 1; k <= hashes; k++) {
    if (substr(line, pos + k, 1) != "#") {
      return 0
    }
  }
  return 1
}

function try_char_lit_end(line, pos, n,    j, c1) {
  if (pos > 1 && is_ident_char(substr(line, pos - 1, 1))) {
    if (!(substr(line, pos - 1, 1) == "b" && (pos == 2 || !is_ident_char(substr(line, pos - 2, 1))))) {
      return 0
    }
  }
  if (pos + 2 > n) {
    return 0
  }
  c1 = substr(line, pos + 1, 1)
  if (c1 == "\\") {
    j = pos + 2
    if (j > n) {
      return 0
    }
    if (substr(line, j, 1) == "u" && j + 1 <= n && substr(line, j + 1, 1) == "{") {
      j += 2
      while (j <= n && substr(line, j, 1) != "}") {
        j++
      }
      if (j + 1 <= n && substr(line, j, 1) == "}" && substr(line, j + 1, 1) == "'"'"'") {
        return j + 1
      }
      return 0
    }
    if (substr(line, j, 1) == "x") {
      if (j + 3 <= n && substr(line, j + 3, 1) == "'"'"'") {
        return j + 3
      }
      return 0
    }
    if (j + 1 <= n && substr(line, j + 1, 1) == "'"'"'") {
      return j + 1
    }
    return 0
  }
  if (c1 != "'"'"'" && substr(line, pos + 2, 1) == "'"'"'") {
    return pos + 2
  }
  return 0
}

function lex_rust_line(line, state, out,    code, nocmt, i, n, c, nextc, raw_info, raw_end, ch_end) {
  code = ""
  nocmt = ""
  n = length(line)
  for (i = 1; i <= n; i++) {
    c = substr(line, i, 1)
    nextc = (i < n) ? substr(line, i + 1, 1) : ""
    if (state["block_comment"] > 0) {
      if (c == "/" && nextc == "*") {
        state["block_comment"]++
        i++
      } else if (c == "*" && nextc == "/") {
        state["block_comment"]--
        i++
      }
      continue
    }
    if (state["in_raw"] > 0) {
      if (c == "\"" && has_raw_close(line, i, n, state["raw_hashes"])) {
        nocmt = nocmt substr(line, i, state["raw_hashes"] + 1)
        i += state["raw_hashes"]
        state["in_raw"] = 0
        state["raw_hashes"] = 0
      } else {
        nocmt = nocmt c
      }
      continue
    }
    if (state["in_str"] > 0) {
      nocmt = nocmt c
      if (state["str_esc"] > 0) {
        state["str_esc"] = 0
      } else if (c == "\\") {
        if (i < n) {
          state["str_esc"] = 1
        }
      } else if (c == "\"") {
        state["in_str"] = 0
      }
      continue
    }
    if (c == "/" && nextc == "/") {
      break
    }
    if (c == "/" && nextc == "*") {
      state["block_comment"]++
      i++
      continue
    }
    if (c == "r" || c == "b" || c == "c") {
      raw_info = try_raw_start(line, i, n)
      if (raw_info >= 0) {
        state["in_raw"] = 1
        state["raw_hashes"] = int(raw_info / 100000)
        raw_end = raw_info % 100000
        nocmt = nocmt substr(line, i, raw_end - i + 1)
        i = raw_end
        continue
      }
    }
    if (c == "\"") {
      state["in_str"] = 1
      state["str_esc"] = 0
      nocmt = nocmt c
      continue
    }
    if (c == "'"'"'") {
      ch_end = try_char_lit_end(line, i, n)
      if (ch_end > 0) {
        nocmt = nocmt substr(line, i, ch_end - i + 1)
        i = ch_end
        continue
      }
    }
    code = code c
    nocmt = nocmt c
  }
  state["str_esc"] = 0
  out["code"] = code
  out["nocmt"] = nocmt
}

function trim_ws(s) {
  sub(/^[[:space:]]+/, "", s)
  sub(/[[:space:]]+$/, "", s)
  return s
}

function emit_violation(path, line_no, message,    ep, er, em, key) {
  key = path ":" line_no ":" message
  if (key in seen_violations) {
    return
  }
  seen_violations[key] = 1
  ep = json_escape(path)
  er = json_escape(rule)
  em = json_escape(message)
  if (count > 0) {
    printf ","
  }
  printf "{\"ruleId\":\"%s\",\"path\":\"%s\",\"line\":%d,\"fingerprint\":\"%s:%d\",\"message\":\"%s\"}", er, ep, line_no, ep, line_no, em
  count++
}

function extract_fn_name(s,    tmp) {
  if (index(s, "fn ") == 0 && index(s, "fn\t") == 0) {
    return ""
  }
  if (match(s, /(^|[^A-Za-z0-9_])fn[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/)) {
    tmp = substr(s, RSTART, RLENGTH)
    sub(/^.*fn[[:space:]]+/, "", tmp)
    return tmp
  }
  return ""
}

function extract_const_name(s,    tmp) {
  if (index(s, "const ") == 0 && index(s, "static ") == 0) {
    return ""
  }
  if (match(s, /(^|[^A-Za-z0-9_])(const|static)[[:space:]]+(mut[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*/)) {
    tmp = substr(s, RSTART, RLENGTH)
    sub(/^.*(const|static)[[:space:]]+(mut[[:space:]]+)?/, "", tmp)
    return tmp
  }
  return ""
}

function has_agy_const_ref(code,    k) {
  for (k in agy_consts) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_])" k "([^A-Za-z0-9_]|$)")) {
      return 1
    }
  }
  return 0
}

function has_bare_fs_io_call(code,    k) {
  for (k in bare_fs_io_imports) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_.])" k "[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function has_bare_fs_probe_call(code,    k) {
  for (k in bare_fs_probe_imports) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_.])" k "[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function parse_fs_use_statement(stmt,    tmp, parts, n, j, entry, orig, alias_name, words, nw) {
  tmp = stmt
  sub(/^.*fs::/, "", tmp)
  gsub(/[\{\};]/, " ", tmp)
  n = split(tmp, parts, /,/)
  for (j = 1; j <= n; j++) {
    entry = trim_ws(parts[j])
    if (entry == "") {
      continue
    }
    nw = split(entry, words, /[[:space:]]+/)
    orig = words[1]
    alias_name = orig
    if (nw >= 3 && words[2] == "as") {
      alias_name = words[3]
    }
    if (orig == "read" || orig == "read_to_string" || orig == "read_dir" || orig == "read_link" || orig == "copy" || orig == "rename" || orig == "hard_link") {
      bare_fs_io_imports[alias_name] = 1
    } else if (orig == "exists" || orig == "try_exists" || orig == "metadata" || orig == "symlink_metadata") {
      bare_fs_probe_imports[alias_name] = 1
    }
  }
}

function record_bare_fs_imports(code) {
  if (in_fs_use) {
    fs_use_buf = fs_use_buf " " code
    if (index(code, ";") > 0) {
      parse_fs_use_statement(fs_use_buf)
      in_fs_use = 0
      fs_use_buf = ""
    }
    return
  }
  if (index(code, "fs::") == 0 || code !~ /(^|[^A-Za-z0-9_])use[[:space:]]+(std::|tokio::)?fs::/) {
    return
  }
  if (index(code, ";") > 0) {
    parse_fs_use_statement(code)
  } else {
    in_fs_use = 1
    fs_use_buf = code
  }
}

function is_allowlisted_probe_fn(path, fn_name) {
  return (path == "server-rs/crates/af-desk-server/src/agy_account.rs" && fn_name == "is_agy_dir_initialized")
}

function is_allowlisted_is_dir_fn(path, fn_name) {
  return (path == "server-rs/crates/af-desk-server/src/agy_account.rs" && (fn_name == "is_agy_dir_initialized" || fn_name == "resolve_agy_account_env"))
}

function check_cargo_toml(path,    line_no, raw, nocmt) {
  line_no = 0
  while ((getline raw < path) > 0) {
    line_no++
    nocmt = raw
    sub(/#.*$/, "", nocmt)
    if (nocmt ~ /^[[:space:]]*(security-framework|security-framework-sys|keyring|secret-service)([[:space:]]*\.[[:space:]]*[A-Za-z0-9_-]+)*[[:space:]]*=/) {
      emit_violation(path, line_no, "keychain crate dependency is forbidden (T1)")
    } else if (nocmt ~ /^[[:space:]]*\[[^\]]*(\.|^\[)[[:space:]]*(security-framework|security-framework-sys|keyring|secret-service)([[:space:]]*\]|\.)/) {
      emit_violation(path, line_no, "keychain crate dependency table is forbidden (T1)")
    }
  }
  close(path)
}

function reset_fn_state() {
  in_fn = 0
  pending_fn = 0
  cur_fn_name = ""
  fn_depth = 0
  fn_has_agy_path = 0
  fn_io_line = 0
  fn_probe_line = 0
  fn_is_dir_line = 0
  fn_has_sec_lit = 0
  fn_cmd_line = 0
  fn_emitted_io = 0
  fn_emitted_probe = 0
  fn_emitted_is_dir = 0
  fn_emitted_sec = 0
}

BEGIN {
  cfg_test_re = "^#\\[[[:space:]]*cfg[[:space:]]*\\([[:space:]]*test[[:space:]]*\\)[[:space:]]*\\]"
  agy_path_re = "\"[^\"]*(\\.gemini|antigravity-cli)[^\"]*\""
  fs_io_re = "(^|[^A-Za-z0-9_])((std::|tokio::)?fs::(read|read_to_string|read_dir|read_link|copy|rename|hard_link)|((std::|tokio::)?fs::)?(File::open|File::options|OpenOptions::new))[[:space:]]*\\(|\\.(read_dir|read_link)[[:space:]]*\\("
  fs_probe_re = "(^|[^A-Za-z0-9_])(std::|tokio::)?fs::(exists|try_exists|metadata|symlink_metadata)[[:space:]]*\\(|\\.(exists|try_exists|metadata|symlink_metadata|is_file)[[:space:]]*\\("
  fs_is_dir_re = "\\.is_dir[[:space:]]*\\("
  keychain_api_re = "(^|[^A-Za-z0-9_])(security_framework|SecItemCopyMatching|SecKeychainFindGenericPassword|SecKeychainFindInternetPassword|SecKeychainItemCopyContent|SecKeychainCopyDefault|SecKeychainSearchCreateFromAttributes|CredReadW|CredReadA|CredEnumerateW|CredEnumerateA)([^A-Za-z0-9_]|$)"
  keychain_use_re = "(^|[^A-Za-z0-9_])(keyring|secret_service)::|^[[:space:]]*(pub[[:space:]]+)?use[[:space:]]+(keyring|secret_service)([^A-Za-z0-9_]|$)"
  keychain_subcmd_re = "\"(find-generic-password|find-internet-password|dump-keychain)\""
  sec_cmd_direct_re = "Command::new[[:space:]]*\\([[:space:]]*\"(/usr/bin/)?security\""
  sec_shell_re = "\"[^\"]*security[[:space:]]+(find-|dump-|export|show-keychain)"
  sec_lit_re = "\"(/usr/bin/)?security\""
  cmd_new_re = "Command::new[[:space:]]*\\("
  count = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)
  if (path ~ /\/Cargo\.toml$/) {
    check_cargo_toml(path)
    next
  }

  pending_cfg_item = 0
  in_cfg_test = 0
  cfg_depth = 0
  in_fs_use = 0
  fs_use_buf = ""
  split("", agy_consts)
  split("", bare_fs_io_imports)
  split("", bare_fs_probe_imports)
  reset_fn_state()
  state["block_comment"] = 0
  state["in_str"] = 0
  state["str_esc"] = 0
  state["in_raw"] = 0
  state["raw_hashes"] = 0
  line_no = 0

  while ((getline raw < path) > 0) {
    line_no++
    lex_rust_line(raw, state, lex)
    clean = lex["code"]
    nocmt = lex["nocmt"]
    trimmed = trim_ws(clean)
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)

    if (in_cfg_test) {
      cfg_depth += opens - closes
      if (cfg_depth <= 0) {
        in_cfg_test = 0
        cfg_depth = 0
      }
      continue
    }

    if (pending_cfg_item) {
      if (trimmed == "" || trimmed ~ /^#\[.*\]$/) {
        continue
      }
      if (opens > 0) {
        in_cfg_test = 1
        pending_cfg_item = 0
        cfg_depth = opens - closes
        if (cfg_depth <= 0) {
          in_cfg_test = 0
          cfg_depth = 0
        }
        continue
      }
      if (trimmed ~ /;$/) {
        pending_cfg_item = 0
        continue
      }
      continue
    }

    if (index(trimmed, "cfg") > 0 && trimmed ~ cfg_test_re) {
      sub(cfg_test_re, "", trimmed)
      trimmed = trim_ws(trimmed)
      pending_cfg_item = 1
      if (trimmed == "") {
        continue
      }
      if (opens > 0) {
        in_cfg_test = 1
        pending_cfg_item = 0
        cfg_depth = opens - closes
        if (cfg_depth <= 0) {
          in_cfg_test = 0
          cfg_depth = 0
        }
        continue
      }
      if (trimmed ~ /;$/) {
        pending_cfg_item = 0
        continue
      }
      continue
    }

    record_bare_fs_imports(clean)

    line_has_agy_lit = ((index(nocmt, ".gemini") > 0 || index(nocmt, "antigravity-cli") > 0) && nocmt ~ agy_path_re)

    if (!in_fn && line_has_agy_lit) {
      cname = extract_const_name(clean)
      if (cname != "") {
        agy_consts[cname] = 1
      }
    }

    if (!in_fn && !pending_fn) {
      fname = extract_fn_name(clean)
      if (fname != "") {
        if (opens > 0) {
          in_fn = 1
          cur_fn_name = fname
          fn_depth = opens - closes
        } else if (trimmed !~ /;$/) {
          pending_fn = 1
          cur_fn_name = fname
        }
      }
    } else if (pending_fn) {
      if (opens > 0) {
        in_fn = 1
        pending_fn = 0
        fn_depth = opens - closes
      } else if (trimmed ~ /;$/) {
        reset_fn_state()
      }
    } else if (in_fn) {
      fn_depth += opens - closes
    }

    if (clean ~ keychain_api_re || clean ~ keychain_use_re || (index(nocmt, "-") > 0 && nocmt ~ keychain_subcmd_re)) {
      emit_violation(path, line_no, "keychain query API or CLI subcommand is forbidden (T1)")
    }

    if (index(nocmt, "security") > 0 && (nocmt ~ sec_cmd_direct_re || nocmt ~ sec_shell_re)) {
      emit_violation(path, line_no, "invoking macOS security CLI is forbidden (T1)")
      if (in_fn) {
        fn_emitted_sec = 1
      }
    }

    line_has_agy_path = (line_has_agy_lit || has_agy_const_ref(clean))
    line_has_fs_io = ((index(clean, "fs::") > 0 || index(clean, "File::open") > 0 || index(clean, "File::options") > 0 || index(clean, "OpenOptions::new") > 0 || index(clean, ".read_dir") > 0 || index(clean, ".read_link") > 0) && clean ~ fs_io_re) || has_bare_fs_io_call(clean)
    line_has_fs_probe = ((index(clean, "exists") > 0 || index(clean, "metadata") > 0 || index(clean, ".is_file") > 0) && clean ~ fs_probe_re) || has_bare_fs_probe_call(clean)
    line_has_fs_is_dir = (index(clean, ".is_dir") > 0 && clean ~ fs_is_dir_re)
    line_has_sec_lit = (index(nocmt, "security") > 0 && nocmt ~ sec_lit_re)
    line_has_cmd_new = (index(clean, "Command::new") > 0 && clean ~ cmd_new_re)

    if (line_has_agy_path && line_has_fs_io) {
      emit_violation(path, line_no, "file read/copy/rename on .gemini or antigravity-cli path is forbidden (T1)")
      if (in_fn) {
        fn_emitted_io = 1
      }
    }

    if (line_has_agy_path && line_has_fs_probe && !is_allowlisted_probe_fn(path, cur_fn_name)) {
      emit_violation(path, line_no, "filesystem probe on .gemini or antigravity-cli path is only allowlisted in agy_account::is_agy_dir_initialized (T1)")
      if (in_fn) {
        fn_emitted_probe = 1
      }
    }

    if (line_has_agy_path && line_has_fs_is_dir && !is_allowlisted_is_dir_fn(path, cur_fn_name)) {
      emit_violation(path, line_no, "directory probe on .gemini or antigravity-cli path is only allowlisted in agy_account.rs (T1)")
      if (in_fn) {
        fn_emitted_is_dir = 1
      }
    }

    if (in_fn) {
      if (line_has_agy_path && !fn_has_agy_path) {
        fn_has_agy_path = 1
      }
      if (line_has_fs_io && !fn_io_line) {
        fn_io_line = line_no
      }
      if (line_has_fs_probe && !fn_probe_line) {
        fn_probe_line = line_no
      }
      if (line_has_fs_is_dir && !fn_is_dir_line) {
        fn_is_dir_line = line_no
      }
      if (line_has_sec_lit) {
        fn_has_sec_lit = 1
      }
      if (line_has_cmd_new && !fn_cmd_line) {
        fn_cmd_line = line_no
      }
      if (!fn_emitted_io && fn_has_agy_path && fn_io_line > 0) {
        emit_violation(path, fn_io_line, "file read/copy/rename in function touching .gemini or antigravity-cli path is forbidden (T1)")
        fn_emitted_io = 1
      }
      if (!fn_emitted_probe && fn_has_agy_path && fn_probe_line > 0 && !is_allowlisted_probe_fn(path, cur_fn_name)) {
        emit_violation(path, fn_probe_line, "filesystem probe on .gemini or antigravity-cli path is only allowlisted in agy_account::is_agy_dir_initialized (T1)")
        fn_emitted_probe = 1
      }
      if (!fn_emitted_is_dir && fn_has_agy_path && fn_is_dir_line > 0 && !is_allowlisted_is_dir_fn(path, cur_fn_name)) {
        emit_violation(path, fn_is_dir_line, "directory probe on .gemini or antigravity-cli path is only allowlisted in agy_account.rs (T1)")
        fn_emitted_is_dir = 1
      }
      if (!fn_emitted_sec && fn_has_sec_lit && fn_cmd_line > 0) {
        emit_violation(path, fn_cmd_line, "invoking security CLI in function referencing security binary is forbidden (T1)")
        fn_emitted_sec = 1
      }
      if (fn_depth <= 0) {
        reset_fn_state()
      }
    }
  }
  close(path)
}

END {
  printf "]}\n"
}
'
