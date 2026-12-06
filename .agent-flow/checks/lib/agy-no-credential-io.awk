function is_allowlisted_probe_fn(path, fn_name) {
  return (path == "server-rs/crates/af-desk-server/src/agy_account.rs" && fn_name == "is_agy_dir_initialized")
}

function is_allowlisted_is_dir_fn(path, fn_name) {
  return (path == "server-rs/crates/af-desk-server/src/agy_account.rs" \
    && (fn_name == "is_agy_dir_initialized" || fn_name == "resolve_agy_account_env"))
}

function is_non_path_returning_helper(path, fn_name) {
  return (path == "server-rs/crates/af-desk-server/src/agy_account.rs" && fn_name == "is_agy_dir_initialized")
}

function check_cargo_toml(path,    rc, line_no, raw, nocmt) {
  line_no = 0
  while ((rc = (getline raw < path)) > 0) {
    line_no++
    nocmt = raw
    sub(/#.*$/, "", nocmt)
    if (nocmt ~ /^[[:space:]]*(security-framework|security-framework-sys|keyring|secret-service|oo7|libsecret)([[:space:]]*\.[[:space:]]*[A-Za-z0-9_-]+)*[[:space:]]*=/) {
      emit_violation(path, line_no, "keychain crate dependency is forbidden (T1)")
    } else if (nocmt ~ /^[[:space:]]*\[[^\]]*\.[[:space:]]*["'\'']?(security-framework|security-framework-sys|keyring|secret-service|oo7|libsecret)["'\'']?([[:space:]]*\]|\.)/) {
      emit_violation(path, line_no, "keychain crate dependency table is forbidden (T1)")
    } else if (nocmt ~ /package[[:space:]]*=[[:space:]]*"(security-framework|security-framework-sys|keyring|secret-service|oo7|libsecret)"/) {
      emit_violation(path, line_no, "renamed keychain crate dependency is forbidden (T1)")
    } else if (nocmt ~ /"Win32_Security_Credentials"/) {
      emit_violation(path, line_no, "Windows Credentials feature dependency is forbidden (T1)")
    }
  }
  close(path)
  if (rc < 0) {
    print "agy-no-credential-io: failed to read " path > "/dev/stderr"
    read_err = 1
    exit 2
  }
}

function register_fs_item(orig, alias_name) {
  if (orig == "*") {
    fs_wildcard = 1
    return
  }
  if (orig == "read" || orig == "read_to_string" || orig == "read_dir" || orig == "read_link" || orig == "copy" || orig == "rename" || orig == "hard_link" || orig == "soft_link" || orig == "symlink" || orig == "canonicalize") {
    bare_fs_read_imports[alias_name] = 1
  } else if (orig == "write" || orig == "remove_file" || orig == "remove_dir" || orig == "remove_dir_all") {
    bare_fs_write_imports[alias_name] = 1
  } else if (orig == "exists" || orig == "try_exists" || orig == "metadata" || orig == "symlink_metadata") {
    bare_fs_probe_imports[alias_name] = 1
  }
}

function parse_use_statement(stmt,    tmp, seg, parts, n, j, entry, orig, alias_name, words, nw) {
  tmp = stmt
  if (tmp ~ /Command[[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
    seg = tmp
    sub(/^.*Command[[:space:]]+as[[:space:]]+/, "", seg)
    sub(/[^A-Za-z0-9_].*$/, "", seg)
    if (seg != "") {
      cmd_aliases[seg] = 1
    }
  }
  if (tmp ~ /CommandBuilder[[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
    seg = tmp
    sub(/^.*CommandBuilder[[:space:]]+as[[:space:]]+/, "", seg)
    sub(/[^A-Za-z0-9_].*$/, "", seg)
    if (seg != "") {
      cmd_aliases[seg] = 1
    }
  }
  if (tmp ~ /(std::|tokio::|unix::|windows::)?fs[[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
    seg = tmp
    sub(/^.*fs[[:space:]]+as[[:space:]]+/, "", seg)
    sub(/[^A-Za-z0-9_].*$/, "", seg)
    if (seg != "") {
      fs_aliases[seg] = 1
    }
  }
  if (index(tmp, "fs::") == 0) {
    return
  }
  if (tmp !~ /(^|[^A-Za-z0-9_])use[[:space:]]+(std::|tokio::|std::os::(unix|windows)::)?(\{[^;]*fs::|fs::)/) {
    return
  }
  while (match(tmp, /fs::(\{[^}]*\}|\*|[A-Za-z_][A-Za-z0-9_]*([[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*)?)/)) {
    seg = substr(tmp, RSTART + 4, RLENGTH - 4)
    tmp = substr(tmp, RSTART + RLENGTH)
    gsub(/[{};]/, " ", seg)
    n = split(seg, parts, /,/)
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
      register_fs_item(orig, alias_name)
    }
  }
}

function line_has_agy_literal(nocmt, was_in_str,    low) {
  low = tolower(nocmt)
  if (was_in_str) {
    if (low ~ /\.gemini([^a-z0-9_-]|$)/ || index(low, "antigravity-cli") > 0 || low ~ /\.config[\/\\]agy([^a-z0-9_-]|$)/ || low ~ /(^|[^a-z0-9_])\.agy([^a-z0-9_-]|$)/) {
      return 1
    }
  }
  if (index(low, ".gemini") > 0 && low ~ /"[^"]*\.gemini([^a-z0-9_-]|$)/) {
    return 1
  }
  if (index(low, "antigravity-cli") > 0 && low ~ /"[^"]*antigravity-cli[^"]*"/) {
    return 1
  }
  if (index(low, ".config") > 0 && low ~ /"[^"]*\.config[\/\\]agy([^a-z0-9_-]|$)/) {
    return 1
  }
  if (index(low, ".agy") > 0 && low ~ /"([^"]*[\/\\])?\.agy([^a-z0-9_-]|$)/) {
    return 1
  }
  if (index(low, "agy_home") > 0 && low ~ /"agy_home"/) {
    return 1
  }
  if (index(low, ".config") > 0 && index(low, "\"agy\"") > 0 && low ~ /join[[:space:]]*\([[:space:]]*"\.config"[[:space:]]*\)[[:space:]]*\.[[:space:]]*join[[:space:]]*\([[:space:]]*"agy"[[:space:]]*\)/) {
    return 1
  }
  if (index(low, "config_dir") > 0 && index(low, "\"agy\"") > 0 && low ~ /config_dir[[:space:]]*\([^)]*\).*join[[:space:]]*\([[:space:]]*"agy"[[:space:]]*\)/) {
    return 1
  }
  if (index(low, "\"profiles\"") > 0 && low ~ /join[[:space:]]*\([[:space:]]*"profiles"[[:space:]]*\)/) {
    return 1
  }
  return 0
}

function line_has_config_parent(clean, nocmt,    low) {
  low = tolower(nocmt)
  if (index(low, "\".config\"") > 0 || (index(clean, "config_dir") > 0 && clean ~ /config_dir[[:space:]]*\(/)) {
    return 1
  }
  return 0
}

function line_has_join_agy(nocmt,    low) {
  low = tolower(nocmt)
  return (index(low, "\"agy\"") > 0 && low ~ /\.join[[:space:]]*\([[:space:]]*"agy"[[:space:]]*\)/)
}

function line_has_tempdir_marker(clean, nocmt) {
  return (clean ~ /(^|[^A-Za-z0-9_])(temp_dir|tempdir|temp_root|TempDir|tempfile)([^A-Za-z0-9_]|$)/ || nocmt ~ /"\/tmp\//)
}

function line_has_agy_ident_source(code) {
  if (code ~ /(^|[^A-Za-z0-9_])(resolve_agy_account_env|resolve_isolated_profile_path|legacy_candidates)([^A-Za-z0-9_]|$)/) {
    return 1
  }
  if (code ~ /\.agy_home([^A-Za-z0-9_]|$)/) {
    return 1
  }
  return 0
}

function has_agy_const_ref(code,    k) {
  for (k in agy_consts) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_])" k "([^A-Za-z0-9_]|$)")) {
      return 1
    }
  }
  return 0
}

function has_agy_helper_call(code,    k) {
  for (k in agy_path_fns) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_])" k "[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function has_aliased_fs_call(code, kind,    a, pat) {
  if (kind == "read") {
    pat = "(read|read_to_string|read_dir|read_link|copy|rename|hard_link|soft_link|symlink|canonicalize|File::open|File::options|OpenOptions::new)[[:space:]]*\\("
  } else if (kind == "write") {
    pat = "(write|remove_file|remove_dir|remove_dir_all|File::create|File::create_new)[[:space:]]*\\("
  } else {
    pat = "(exists|try_exists|metadata|symlink_metadata)[[:space:]]*\\("
  }
  for (a in fs_aliases) {
    if (index(code, a "::") > 0 && code ~ ("(^|[^A-Za-z0-9_])" a "::" pat)) {
      return 1
    }
  }
  return 0
}

function has_bare_fs_call(code, map,    k) {
  for (k in map) {
    if (index(code, k) > 0 && code ~ ("(^|[^A-Za-z0-9_.])" k "[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function has_cmd_spawn(code,    a) {
  if (code ~ /(Command|CommandBuilder)::new[[:space:]]*\(/) {
    return 1
  }
  for (a in cmd_aliases) {
    if (index(code, a "::new") > 0 && code ~ ("(^|[^A-Za-z0-9_])" a "::new[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function line_has_child_fs_io(code, nocmt,    low) {
  if (!has_cmd_spawn(code)) {
    return 0
  }
  low = tolower(nocmt)
  if (low ~ /::new[[:space:]]*\([[:space:]]*"([^"]*\/)?(cp|cat|tar|rsync|ditto|mv|ln|dd|head|tail)"/) {
    return 1
  }
  if (low ~ /::new[[:space:]]*\([[:space:]]*"([^"]*\/)?(sh|bash|zsh|dash|fish)"/ && low ~ /(cp|cat|tar|rsync|ditto|mv|ln)[[:space:]]+/) {
    return 1
  }
  return 0
}

function line_has_fs_read_copy_io(code, nocmt) {
  if (code ~ fs_read_io_re) {
    return 1
  }
  if (has_aliased_fs_call(code, "read")) {
    return 1
  }
  if (has_bare_fs_call(code, bare_fs_read_imports)) {
    return 1
  }
  if (fs_wildcard && code ~ bare_fs_read_wildcard_re) {
    return 1
  }
  if (code ~ third_party_fs_re) {
    return 1
  }
  if (line_has_child_fs_io(code, nocmt)) {
    return 1
  }
  return 0
}

function line_has_fs_write_remove_io(code) {
  if (code ~ fs_write_io_re) {
    return 1
  }
  if (has_aliased_fs_call(code, "write")) {
    return 1
  }
  if (has_bare_fs_call(code, bare_fs_write_imports)) {
    return 1
  }
  if (fs_wildcard && code ~ bare_fs_write_wildcard_re) {
    return 1
  }
  return 0
}

function line_has_fs_probe(code) {
  if (code ~ fs_probe_re) {
    return 1
  }
  if (has_aliased_fs_call(code, "probe")) {
    return 1
  }
  if (has_bare_fs_call(code, bare_fs_probe_imports)) {
    return 1
  }
  if (fs_wildcard && code ~ bare_fs_probe_wildcard_re) {
    return 1
  }
  return 0
}

function reset_fs_fn_acc() {
  fn_has_agy_path = 0
  fn_has_config_parent = 0
  fn_has_join_agy = 0
  fn_has_tempdir = 0
  fn_read_io_line = 0
  fn_write_io_line = 0
  fn_write_io_in_test = 0
  fn_probe_line = 0
  fn_is_dir_line = 0
  fn_has_shell_fs_cmd = 0
  fn_has_shell_spawn_line = 0
  fn_emitted_read_io = 0
  fn_emitted_write_io = 0
  fn_emitted_probe = 0
  fn_emitted_is_dir = 0
}

function reset_kc_fn_acc() {
  fn_has_sec_lit = 0
  fn_cmd_line = 0
  fn_emitted_sec = 0
}

function is_path_returning_fn_sig(sig) {
  if (sig !~ /->/) {
    return 0
  }
  return (sig ~ /->[^{;]*(PathBuf|Path|OsString|String|str|AgyResolvedEnv)/)
}

function line_is_test_only_assert_exists(clean, nocmt) {
  return (clean ~ /(^|[^A-Za-z0-9_])assert![[:space:]]*\(/ && clean ~ /\.exists[[:space:]]*\(/ && clean !~ fs_read_io_re)
}

function line_is_test_env_map_insert(clean, nocmt) {
  return (tolower(nocmt) ~ /\.insert[[:space:]]*\([[:space:]]*"agy_home"/ && tolower(nocmt) !~ /\.gemini|antigravity-cli/)
}

function check_rs_fs(path, nlines,    i, clean, nocmt, in_test, was_in_str, in_use, use_buf, pending_const, cname, pass, changed, fn_name, fn_sig_buf, lp, lp_fn_taint, lr, lw, lpr, lisd, lshell_cmd, lshell_spawn) {
  split("", agy_consts)
  split("", agy_path_fns)
  split("", fn_is_path_ret)
  split("", bare_fs_read_imports)
  split("", bare_fs_write_imports)
  split("", bare_fs_probe_imports)
  split("", fs_aliases)
  split("", cmd_aliases)
  fs_wildcard = 0

  in_use = 0
  use_buf = ""
  pending_const = ""
  fn_sig_buf = ""
  p1_has_cfg = 0
  p1_has_jagy = 0
  fn_track_init(ft)
  for (i = 1; i <= nlines; i++) {
    clean = codes[i]
    nocmt = nocmts[i]
    was_in_str = was_in_strs[i]

    if (in_use) {
      use_buf = use_buf " " clean
      if (index(clean, ";") > 0) {
        parse_use_statement(use_buf)
        in_use = 0
        use_buf = ""
      }
    } else if (clean ~ /(^|[^A-Za-z0-9_])use[[:space:]]+/) {
      if (index(clean, ";") > 0) {
        parse_use_statement(clean)
      } else {
        in_use = 1
        use_buf = clean
      }
    }

    was_in_fn = ft["in_fn"]
    was_pending_fn = ft["pending"]
    fn_track_step(ft, clean)
    if (!was_in_fn && (ft["pending"] || ft["in_fn"])) {
      if (!was_pending_fn) {
        fn_sig_buf = clean
      } else {
        fn_sig_buf = fn_sig_buf " " clean
      }
      if (ft["in_fn"]) {
        if (ft["name"] != "" && is_path_returning_fn_sig(fn_sig_buf)) {
          fn_is_path_ret[ft["name"]] = 1
        }
        fn_sig_buf = ""
        p1_has_cfg = 0
        p1_has_jagy = 0
      }
    } else if (!ft["pending"] && !ft["in_fn"]) {
      fn_sig_buf = ""
    }

    if (!ft["in_fn"]) {
      if (pending_const != "") {
        if (line_has_agy_literal(nocmt, was_in_str)) {
          agy_consts[pending_const] = 1
        }
        if (index(clean, ";") > 0) {
          pending_const = ""
        }
      } else {
        cname = extract_const_name(clean)
        if (cname != "") {
          if (line_has_agy_literal(nocmt, was_in_str)) {
            agy_consts[cname] = 1
          }
          if (index(clean, ";") == 0) {
            pending_const = cname
          }
        }
      }
    }

    if (ft["in_fn"] && !in_tests[i]) {
      fn_name = ft["name"]
      if (fn_name != "" && (fn_name in fn_is_path_ret) && !is_non_path_returning_helper(path, fn_name)) {
        if (line_has_config_parent(clean, nocmt)) {
          p1_has_cfg = 1
        }
        if (line_has_join_agy(nocmt)) {
          p1_has_jagy = 1
        }
        if (line_has_agy_literal(nocmt, was_in_str) || line_has_agy_ident_source(clean) || (p1_has_cfg && p1_has_jagy)) {
          agy_path_fns[fn_name] = 1
        }
      }
    }
    if (ft["closed_this_line"]) {
      fn_track_init(ft)
      fn_sig_buf = ""
      p1_has_cfg = 0
      p1_has_jagy = 0
    }
  }

  for (pass = 1; pass <= 3; pass++) {
    changed = 0
    fn_track_init(ft)
    for (i = 1; i <= nlines; i++) {
      clean = codes[i]
      fn_track_step(ft, clean)
      if (ft["in_fn"] && !in_tests[i]) {
        fn_name = ft["name"]
        if (fn_name != "" && (fn_name in fn_is_path_ret) && !(fn_name in agy_path_fns) && !is_non_path_returning_helper(path, fn_name)) {
          if (has_agy_const_ref(clean) || has_agy_helper_call(clean)) {
            agy_path_fns[fn_name] = 1
            changed = 1
          }
        }
      }
      if (ft["closed_this_line"]) {
        fn_track_init(ft)
      }
    }
    if (!changed) {
      break
    }
  }

  fn_track_init(ft)
  reset_fs_fn_acc()
  for (i = 1; i <= nlines; i++) {
    clean = codes[i]
    nocmt = nocmts[i]
    was_in_str = was_in_strs[i]
    in_test = in_tests[i]

    fn_track_step(ft, clean)
    fn_name = ft["in_fn"] ? ft["name"] : ""

    lp = (line_has_agy_literal(nocmt, was_in_str) || line_has_agy_ident_source(clean) || has_agy_const_ref(clean) || has_agy_helper_call(clean))
    lp_fn_taint = lp
    if (in_test && lp_fn_taint && (line_is_test_only_assert_exists(clean, nocmt) || line_is_test_env_map_insert(clean, nocmt))) {
      lp_fn_taint = 0
    }
    lr = line_has_fs_read_copy_io(clean, nocmt)
    lw = line_has_fs_write_remove_io(clean)
    lpr = (!in_test && line_has_fs_probe(clean))
    lisd = (!in_test && index(clean, ".is_dir") > 0 && clean ~ fs_is_dir_re)
    lshell_spawn = has_cmd_spawn(clean)
    lshell_cmd = (tolower(nocmt) ~ /"[^"]*(cp|cat|tar|rsync|ditto|mv|ln)[[:space:]]+/)

    if (lp && lr) {
      emit_violation(path, i, "file read/copy/rename/open on agy credential or home path is forbidden (T1)")
      if (ft["in_fn"]) {
        fn_emitted_read_io = 1
      }
    }
    if (lp && lw && !in_test) {
      emit_violation(path, i, "file write/remove on agy credential or home path is forbidden (T1)")
      if (ft["in_fn"]) {
        fn_emitted_write_io = 1
      }
    }
    if (lp && lpr && !is_allowlisted_probe_fn(path, fn_name)) {
      emit_violation(path, i, "filesystem probe on agy credential or home path is only allowlisted in agy_account::is_agy_dir_initialized (T1)")
      if (ft["in_fn"]) {
        fn_emitted_probe = 1
      }
    }
    if (lp && lisd && !is_allowlisted_is_dir_fn(path, fn_name)) {
      emit_violation(path, i, "directory probe on agy credential or home path is only allowlisted in agy_account.rs (T1)")
      if (ft["in_fn"]) {
        fn_emitted_is_dir = 1
      }
    }

    if (ft["in_fn"]) {
      if (line_has_config_parent(clean, nocmt)) {
        fn_has_config_parent = 1
      }
      if (line_has_join_agy(nocmt)) {
        fn_has_join_agy = 1
      }
      if (line_has_tempdir_marker(clean, nocmt)) {
        fn_has_tempdir = 1
      }
      if ((lp_fn_taint || (fn_has_config_parent && fn_has_join_agy)) && !fn_has_agy_path) {
        fn_has_agy_path = 1
      }
      if (lr && !fn_read_io_line) {
        fn_read_io_line = i
      }
      if (lw && !fn_write_io_line) {
        fn_write_io_line = i
        fn_write_io_in_test = in_test
      }
      if (lpr && !fn_probe_line) {
        fn_probe_line = i
      }
      if (lisd && !fn_is_dir_line) {
        fn_is_dir_line = i
      }
      if (lshell_cmd) {
        fn_has_shell_fs_cmd = 1
      }
      if (lshell_spawn && !fn_has_shell_spawn_line) {
        fn_has_shell_spawn_line = i
      }
      if (!fn_emitted_read_io && fn_has_agy_path && fn_read_io_line > 0) {
        emit_violation(path, fn_read_io_line, "file read/copy/rename/open in function touching agy credential or home path is forbidden (T1)")
        fn_emitted_read_io = 1
      }
      if (!fn_emitted_read_io && fn_has_agy_path && fn_has_shell_fs_cmd && fn_has_shell_spawn_line > 0) {
        emit_violation(path, fn_has_shell_spawn_line, "child process filesystem command in function touching agy credential or home path is forbidden (T1)")
        fn_emitted_read_io = 1
      }
      if (!fn_emitted_write_io && fn_has_agy_path && fn_write_io_line > 0 && !fn_write_io_in_test) {
        emit_violation(path, fn_write_io_line, "file write/remove in function touching agy credential or home path is forbidden (T1)")
        fn_emitted_write_io = 1
      }
      if (!fn_emitted_probe && fn_has_agy_path && fn_probe_line > 0 && !is_allowlisted_probe_fn(path, fn_name)) {
        emit_violation(path, fn_probe_line, "filesystem probe on agy credential or home path is only allowlisted in agy_account::is_agy_dir_initialized (T1)")
        fn_emitted_probe = 1
      }
      if (!fn_emitted_is_dir && fn_has_agy_path && fn_is_dir_line > 0 && !is_allowlisted_is_dir_fn(path, fn_name)) {
        emit_violation(path, fn_is_dir_line, "directory probe on agy credential or home path is only allowlisted in agy_account.rs (T1)")
        fn_emitted_is_dir = 1
      }
      if (ft["closed_this_line"]) {
        if (!fn_emitted_write_io && fn_has_agy_path && fn_write_io_line > 0 && fn_write_io_in_test && !fn_has_tempdir) {
          emit_violation(path, fn_write_io_line, "file write/remove on agy path in test without tempdir isolation is forbidden (T1)")
        }
        fn_track_init(ft)
        reset_fs_fn_acc()
      }
    }
  }
}

function check_rs_keychain(path, nlines,    i, clean, nocmt, in_use, use_buf, low) {
  split("", cmd_aliases)
  in_use = 0
  use_buf = ""
  for (i = 1; i <= nlines; i++) {
    clean = codes[i]
    if (in_use) {
      use_buf = use_buf " " clean
      if (index(clean, ";") > 0) {
        parse_use_statement(use_buf)
        in_use = 0
        use_buf = ""
      }
    } else if (clean ~ /(^|[^A-Za-z0-9_])use[[:space:]]+/) {
      if (index(clean, ";") > 0) {
        parse_use_statement(clean)
      } else {
        in_use = 1
        use_buf = clean
      }
    }
  }

  fn_track_init(ft)
  reset_kc_fn_acc()
  for (i = 1; i <= nlines; i++) {
    clean = codes[i]
    nocmt = nocmts[i]
    low = tolower(nocmt)

    fn_track_step(ft, clean)

    if (clean ~ keychain_api_re || clean ~ keychain_use_re || (index(low, "-") > 0 && low ~ keychain_subcmd_re)) {
      emit_violation(path, i, "keychain query API or CLI subcommand is forbidden (T1)")
    }
    if ((index(low, "security") > 0 || index(low, "secret-tool") > 0) && (low ~ sec_cmd_direct_re || low ~ sec_shell_re)) {
      emit_violation(path, i, "invoking OS keychain CLI (security/secret-tool) is forbidden (T1)")
      if (ft["in_fn"]) {
        fn_emitted_sec = 1
      }
    }

    if (ft["in_fn"]) {
      if ((index(low, "security") > 0 || index(low, "secret-tool") > 0) && low ~ sec_lit_re) {
        fn_has_sec_lit = 1
      }
      if (has_cmd_spawn(clean) && !fn_cmd_line) {
        fn_cmd_line = i
      }
      if (!fn_emitted_sec && fn_has_sec_lit && fn_cmd_line > 0) {
        emit_violation(path, fn_cmd_line, "invoking OS keychain CLI in function referencing security/secret-tool binary is forbidden (T1)")
        fn_emitted_sec = 1
      }
      if (ft["closed_this_line"]) {
        fn_track_init(ft)
        reset_kc_fn_acc()
      }
    }
  }
}

BEGIN {
  fs_read_io_re = "(^|[^A-Za-z0-9_])((std::|tokio::|std::os::(unix|windows)::)?fs::(read|read_to_string|read_dir|read_link|copy|rename|hard_link|soft_link|symlink|canonicalize)|((std::|tokio::)?fs::)?(File::open|File::options|OpenOptions::new))[[:space:]]*\\(|\\.(read_dir|read_link|canonicalize)[[:space:]]*\\("
  bare_fs_read_wildcard_re = "(^|[^A-Za-z0-9_.])(read|read_to_string|read_dir|read_link|copy|rename|hard_link|soft_link|symlink|canonicalize)[[:space:]]*\\("
  fs_write_io_re = "(^|[^A-Za-z0-9_])((std::|tokio::)?fs::(write|remove_file|remove_dir|remove_dir_all)|((std::|tokio::)?fs::)?(File::create|File::create_new))[[:space:]]*\\("
  bare_fs_write_wildcard_re = "(^|[^A-Za-z0-9_.])(write|remove_file|remove_dir|remove_dir_all)[[:space:]]*\\("
  fs_probe_re = "(^|[^A-Za-z0-9_])(std::|tokio::)?fs::(exists|try_exists|metadata|symlink_metadata)[[:space:]]*\\(|\\.(exists|try_exists|metadata|symlink_metadata|is_file)[[:space:]]*\\("
  bare_fs_probe_wildcard_re = "(^|[^A-Za-z0-9_.])(exists|try_exists|metadata|symlink_metadata)[[:space:]]*\\("
  fs_is_dir_re = "\\.is_dir[[:space:]]*\\("
  third_party_fs_re = "(^|[^A-Za-z0-9_])(walkdir::WalkDir::new|WalkDir::new|glob::glob|fs_extra::[A-Za-z0-9_:]+|rusqlite::Connection::open|Connection::open)[[:space:]]*\\("

  keychain_api_re = "(^|[^A-Za-z0-9_])(security_framework|SecItemCopyMatching|SecKeychainFindGenericPassword|SecKeychainFindInternetPassword|SecKeychainItemCopyContent|SecKeychainCopyDefault|SecKeychainSearchCreateFromAttributes|CredReadW|CredReadA|CredEnumerateW|CredEnumerateA)([^A-Za-z0-9_]|$)"
  keychain_use_re = "(^|[^A-Za-z0-9_])(keyring|secret_service|oo7|libsecret)::|^[[:space:]]*(pub[[:space:]]+)?use[[:space:]]+(keyring|secret_service|oo7|libsecret)([^A-Za-z0-9_]|$)"
  keychain_subcmd_re = "\"(find-generic-password|find-internet-password|dump-keychain)\""
  sec_cmd_direct_re = "::new[[:space:]]*\\([[:space:]]*\"((/usr/bin/)?security|(/usr/bin/)?secret-tool)\""
  sec_shell_re = "\"[^\"]*(security[[:space:]]+(find-|dump-|export|show-keychain)|secret-tool[[:space:]]+(lookup|search|store))"
  sec_lit_re = "\"((/usr/bin/)?security|(/usr/bin/)?secret-tool)\""

  if (mode == "") {
    mode = "fs"
  }
  count = 0
  read_err = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)
  if (path == "") {
    next
  }
  if (path ~ /(^|\/)Cargo\.toml$/) {
    if (mode == "keychain") {
      check_cargo_toml(path)
    }
    next
  }
  if (is_excluded_crate_path(path)) {
    next
  }

  lex_init(lstate)
  cfg_test_init(cstate)
  nlines = 0
  while ((rc = (getline raw < path)) > 0) {
    nlines++
    lex_rust_line(raw, lstate, lex)
    codes[nlines] = lex["code"]
    nocmts[nlines] = lex["nocmt"]
    was_in_strs[nlines] = lex["was_in_str"]
    in_tests[nlines] = cfg_test_step(cstate, lex["code"])
  }
  close(path)
  if (rc < 0) {
    print "agy-no-credential-io: failed to read " path > "/dev/stderr"
    read_err = 1
    exit 2
  }

  if (mode == "fs") {
    check_rs_fs(path, nlines)
  } else if (mode == "keychain") {
    check_rs_keychain(path, nlines)
  }
}

END {
  if (read_err) {
    exit 2
  }
  printf "]}\n"
}
