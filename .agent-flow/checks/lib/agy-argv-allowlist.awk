function is_agy_launch_allowlisted(path) {
  return (path == "server-rs/crates/af-desk-server/src/providers/agy.rs" \
    || path == "server-rs/crates/af-desk-server/src/agy_acp.rs")
}

function parse_cmd_aliases(stmt,    seg) {
  if (stmt ~ /Command[[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
    seg = stmt
    sub(/^.*Command[[:space:]]+as[[:space:]]+/, "", seg)
    sub(/[^A-Za-z0-9_].*$/, "", seg)
    if (seg != "") {
      cmd_aliases[seg] = 1
    }
  }
  if (stmt ~ /CommandBuilder[[:space:]]+as[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
    seg = stmt
    sub(/^.*CommandBuilder[[:space:]]+as[[:space:]]+/, "", seg)
    sub(/[^A-Za-z0-9_].*$/, "", seg)
    if (seg != "") {
      cmd_aliases[seg] = 1
    }
  }
}

function has_proc_spawn(code,    a) {
  if (code ~ /(Command|CommandBuilder)::new[[:space:]]*\(/ || code ~ /(^|[^A-Za-z0-9_])(posix_spawn|execvp|execve|execv)[[:space:]]*\(/) {
    return 1
  }
  for (a in cmd_aliases) {
    if (index(code, a "::new") > 0 && code ~ ("(^|[^A-Za-z0-9_])" a "::new[[:space:]]*\\(")) {
      return 1
    }
  }
  return 0
}

function has_agy_bin_const_in_cmd(code,    k, a) {
  for (k in agy_bin_consts) {
    if (index(code, k) == 0) {
      continue
    }
    if (code ~ ("(Command|CommandBuilder)::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*" k "([^A-Za-z0-9_]|$)")) {
      return 1
    }
    for (a in cmd_aliases) {
      if (code ~ (a "::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*" k "([^A-Za-z0-9_]|$)")) {
        return 1
      }
    }
  }
  return 0
}

function is_non_wrapper_static_cmd(nocmt,    low, bin) {
  low = tolower(nocmt)
  if (!match(low, /::new[[:space:]]*\([[:space:]]*"[^"]*"/)) {
    return 0
  }
  bin = substr(low, RSTART, RLENGTH)
  sub(/^[^"]*"/, "", bin)
  sub(/"$/, "", bin)
  sub(/^.*[\/\\]/, "", bin)
  sub(/\.exe$/, "", bin)
  if (bin == "agy") {
    return 0
  }
  if (bin ~ /^(sh|bash|zsh|dash|fish|env|sudo|nohup|timeout|xargs|nice|ionice|sandbox-exec|cmd|powershell|pwsh|tmux|screen|script|osascript|ssh|launchctl|open)$/) {
    return 0
  }
  return 1
}

function reset_launch_fn_acc() {
  fn_has_agy_bin_lit = 0
  fn_has_agy_shell_cmd = 0
  fn_has_cmd_arg_agy = 0
  fn_any_cmd_line = 0
  fn_cmd_line = 0
  fn_cmd_is_shell_or_var = 0
  fn_emitted_launch = 0
}

function check_launch_site(path, nlines,    i, clean, nocmt, low_nocmt, low_code, was_in_str, in_use, use_buf, pending_const, cname, has_spawn, a, direct_match) {
  split("", agy_bin_consts)
  split("", cmd_aliases)

  in_use = 0
  use_buf = ""
  pending_const = ""
  fn_track_init(ft)
  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    nocmt = nocmts[i]
    low_nocmt = tolower(nocmt)

    if (in_use) {
      use_buf = use_buf " " clean
      if (index(clean, ";") > 0) {
        parse_cmd_aliases(use_buf)
        in_use = 0
        use_buf = ""
      }
    } else if (clean ~ /(^|[^A-Za-z0-9_])use[[:space:]]+/) {
      if (index(clean, ";") > 0) {
        parse_cmd_aliases(clean)
      } else {
        in_use = 1
        use_buf = clean
      }
    }

    fn_track_step(ft, clean)

    if (!ft["in_fn"]) {
      if (pending_const != "") {
        if (low_nocmt ~ agy_bin_lit_re) {
          agy_bin_consts[pending_const] = 1
        }
        if (index(clean, ";") > 0) {
          pending_const = ""
        }
      } else {
        cname = extract_const_name(clean)
        if (cname != "") {
          if (low_nocmt ~ agy_bin_lit_re) {
            agy_bin_consts[cname] = 1
          }
          if (index(clean, ";") == 0) {
            pending_const = cname
          }
        }
      }
    }
    if (ft["closed_this_line"]) {
      fn_track_init(ft)
    }
  }

  fn_track_init(ft)
  reset_launch_fn_acc()
  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    nocmt = nocmts[i]
    low_nocmt = tolower(nocmt)
    low_code = tolower(clean)
    was_in_str = was_in_strs[i]

    if (path != "server-rs/crates/af-desk-server/src/providers/agy.rs") {
      if (index(clean, "AcpSession") > 0 \
          && clean ~ /TurnTransport::AcpSession[[:space:]]*\{/ \
          && clean !~ /=>/ \
          && clean !~ /(^|[^A-Za-z0-9_])let[[:space:]]+TurnTransport::AcpSession/ \
          && clean !~ /TurnTransport::AcpSession[[:space:]]*\{[[:space:]]*\.\.[[:space:]]*\}/) {
        emit_violation(path, i, "constructing TurnTransport::AcpSession outside providers/agy.rs is forbidden (T2)")
      }
    }

    if (is_agy_launch_allowlisted(path)) {
      continue
    }

    fn_track_step(ft, clean)

    has_spawn = has_proc_spawn(clean)
    if (has_spawn) {
      direct_match = 0
      if (index(low_nocmt, "agy") > 0 && low_nocmt ~ agy_cmd_direct_re) {
        direct_match = 1
      } else if (index(low_code, "agy") > 0 && low_code ~ agy_cmd_ident_re) {
        direct_match = 1
      } else if (has_agy_bin_const_in_cmd(clean)) {
        direct_match = 1
      } else {
        for (a in cmd_aliases) {
          if (low_code ~ (tolower(a) "::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*[a-z0-9_.:]*agy[a-z0-9_]*")) {
            direct_match = 1
            break
          }
        }
      }
      if (direct_match) {
        emit_violation(path, i, "launching agy binary outside allowlisted modules is forbidden (T2)")
        if (ft["in_fn"]) {
          fn_emitted_launch = 1
        }
      }
    }

    if (index(low_nocmt, "agy") > 0 && low_nocmt ~ cmd_arg_agy_re) {
      emit_violation(path, i, "launching agy binary via command wrapper outside allowlisted modules is forbidden (T2)")
      if (ft["in_fn"]) {
        fn_has_cmd_arg_agy = 1
        fn_emitted_launch = 1
      }
    }

    if (ft["in_fn"]) {
      if (index(low_nocmt, "agy") > 0) {
        if (low_nocmt ~ agy_bin_lit_re) {
          fn_has_agy_bin_lit = 1
        }
        if (low_nocmt ~ agy_shell_str_re || (was_in_str && low_nocmt ~ /(^|[[:space:];&|\/\\])agy(\.exe)?([[:space:]]|$)/)) {
          fn_has_agy_shell_cmd = 1
        }
      }
      if (has_spawn) {
        if (!fn_any_cmd_line) {
          fn_any_cmd_line = i
        }
        if (!is_non_wrapper_static_cmd(nocmt)) {
          if (!fn_cmd_line) {
            fn_cmd_line = i
          }
          fn_cmd_is_shell_or_var = 1
        }
      }
      if (!fn_emitted_launch && fn_any_cmd_line > 0 && fn_has_agy_shell_cmd) {
        emit_violation(path, fn_any_cmd_line, "launching agy binary via command string outside allowlisted modules is forbidden (T2)")
        fn_emitted_launch = 1
      }
      if (!fn_emitted_launch && fn_cmd_is_shell_or_var && fn_has_agy_bin_lit) {
        emit_violation(path, fn_cmd_line, "launching agy binary outside allowlisted modules is forbidden (T2)")
        fn_emitted_launch = 1
      }
      if (!fn_emitted_launch && fn_any_cmd_line > 0 && fn_has_cmd_arg_agy) {
        emit_violation(path, fn_any_cmd_line, "launching agy binary via command wrapper outside allowlisted modules is forbidden (T2)")
        fn_emitted_launch = 1
      }
      if (ft["closed_this_line"]) {
        fn_track_init(ft)
        reset_launch_fn_acc()
      }
    }
  }
}

function check_subcommand_and_endpoints(path, nlines,    i, clean, nocmt, low_nocmt, was_in_str, in_str_arr_const, pending_cmd_first_arg, first_arg, tmp, allowed_install_line, fn_has_disallowed_sub, fn_cmd_arg_line, fn_emitted_sub) {
  in_str_arr_const = 0
  pending_cmd_first_arg = 0
  fn_has_disallowed_sub = 0
  fn_cmd_arg_line = 0
  fn_emitted_sub = 0
  fn_track_init(ft)
  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    nocmt = nocmts[i]
    low_nocmt = tolower(nocmt)
    was_in_str = was_in_strs[i]

    if (index(low_nocmt, "googleapis.com") > 0 && (low_nocmt ~ /"[^"]*googleapis\.com/ || was_in_str)) {
      emit_violation(path, i, "direct Google API endpoint call is forbidden (T2)")
    }
    if (index(low_nocmt, "antigravity.google") > 0 && (low_nocmt ~ /https?:\/\/[^"]*antigravity\.google/ || (was_in_str && low_nocmt ~ /antigravity\.google/))) {
      allowed_install_line = 0
      if (path == "server-rs/crates/af-desk-server/src/providers/agy.rs") {
        if (low_nocmt ~ /command:[[:space:]]*"curl -fssl https:\/\/antigravity\.google\/install\.sh \| sh"/ \
            || low_nocmt ~ /docs_url:[[:space:]]*some\("https:\/\/antigravity\.google\/docs\/getting-started"\)/) {
          allowed_install_line = 1
        }
      }
      if (!allowed_install_line) {
        emit_violation(path, i, "direct antigravity.google endpoint reference outside install hint is forbidden (T2)")
      }
    }

    if (!is_agy_launch_allowlisted(path)) {
      continue
    }

    fn_track_step(ft, clean)

    if (!ft["in_fn"] && extract_const_name(clean) != "" && clean ~ /\[.*&str/) {
      in_str_arr_const = 1
      if (index(clean, "AGY_ACP_ARGS") > 0 && match(nocmt, /\[[[:space:]]*"[^"]*"/)) {
        first_arg = substr(nocmt, RSTART, RLENGTH)
        sub(/^[^"]*"/, "", first_arg)
        sub(/"$/, "", first_arg)
        if (first_arg != "acp") {
          emit_violation(path, i, "AGY_ACP_ARGS must start with allowlisted 'acp' subcommand (T2)")
        }
      }
    }
    if (in_str_arr_const) {
      if (low_nocmt ~ disallowed_agy_subcmd_re) {
        emit_violation(path, i, "disallowed agy subcommand or non-ACP mode flag in const argv array (T2)")
      }
      if (index(clean, ";") > 0) {
        in_str_arr_const = 0
      }
    }

    if (clean ~ /(Command|CommandBuilder)::new[[:space:]]*\(/) {
      pending_cmd_first_arg = 1
    }

    if (pending_cmd_first_arg && (index(clean, ".arg(") > 0 || index(clean, ".args(") > 0)) {
      if (match(nocmt, /\.args?[[:space:]]*\([[:space:]]*(\[|vec!\[|&\[)?[[:space:]]*"[^"]*"/)) {
        tmp = substr(nocmt, RSTART, RLENGTH)
        sub(/^[^"]*"/, "", tmp)
        sub(/"$/, "", tmp)
        if (tmp !~ /^(acp|usage|models|conversations|--version)$/) {
          emit_violation(path, i, "agy invocation must use allowlisted subcommand (acp, usage, models, conversations, --version) (T2)")
        }
        pending_cmd_first_arg = 0
      } else if (clean ~ /\.args?[[:space:]]*\(/) {
        pending_cmd_first_arg = 0
      }
    }

    if ((index(clean, ".arg(") > 0 || index(clean, ".args(") > 0 || index(clean, "args.push(") > 0) && low_nocmt ~ disallowed_agy_subcmd_re) {
      emit_violation(path, i, "disallowed agy subcommand or -p/print/mode flag in argv construction (T2)")
      fn_emitted_sub = 1
    }

    if (ft["in_fn"]) {
      if (low_nocmt ~ disallowed_agy_subcmd_re && nocmt !~ /login_args:|login_command:/) {
        fn_has_disallowed_sub = 1
      }
      if ((index(clean, ".arg(") > 0 || index(clean, ".args(") > 0 || index(clean, "args.push(") > 0) && !fn_cmd_arg_line) {
        fn_cmd_arg_line = i
      }
      if (!fn_emitted_sub && fn_has_disallowed_sub && fn_cmd_arg_line > 0) {
        emit_violation(path, fn_cmd_arg_line, "disallowed agy subcommand variable passed to argv construction (T2)")
        fn_emitted_sub = 1
      }
      if (ft["closed_this_line"]) {
        fn_track_init(ft)
        fn_has_disallowed_sub = 0
        fn_cmd_arg_line = 0
        fn_emitted_sub = 0
      }
    }
  }
}

function check_forbidden_flags(path, nlines,    i, clean, nocmt, trimmed, was_in_str, opens, closes, in_claude_arm, claude_arm_depth, claude_only_ok) {
  in_claude_arm = 0
  claude_arm_depth = 0
  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    nocmt = nocmts[i]
    trimmed = trim_ws(clean)
    was_in_str = was_in_strs[i]
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)

    if (path == "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs") {
      if (!in_claude_arm && trimmed ~ /^SupportedProvider::Claude[[:space:]]*=>[[:space:]]*\{$/) {
        in_claude_arm = 1
        claude_arm_depth = opens - closes
      } else if (in_claude_arm) {
        claude_arm_depth += opens - closes
      }
    }

    if (index(nocmt, "-") > 0) {
      if (nocmt ~ always_forbidden_flag_re || (was_in_str && nocmt ~ always_forbidden_flag_cont_re)) {
        emit_violation(path, i, "forbidden agy flag is disallowed in source (T2/T6)")
      }
      if (index(nocmt, "--dangerously-skip-permissions") > 0 && (nocmt ~ danger_skip_flag_re || (was_in_str && nocmt ~ danger_skip_flag_cont_re))) {
        claude_only_ok = 0
        if (path == "server-rs/crates/af-desk-server/src/providers/claude.rs") {
          claude_only_ok = 1
        } else if (path == "server-rs/crates/af-desk-server/src/features/af_cli/cli.rs" && trimmed ~ /^\([[:space:]]*Self::FullBypass[[:space:]]*,[[:space:]]*SupportedProvider::Claude[[:space:]]*\)[[:space:]]*=>/) {
          claude_only_ok = 1
        } else if (path == "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs" && in_claude_arm) {
          claude_only_ok = 1
        }
        if (!claude_only_ok) {
          emit_violation(path, i, "forbidden --dangerously-skip-permissions flag outside Claude-only path (T2)")
        }
      }
    }

    if (in_claude_arm && claude_arm_depth <= 0) {
      in_claude_arm = 0
      claude_arm_depth = 0
    }
  }
}

BEGIN {
  always_forbidden_flag_re = "\"[^\"]*(--?(override_user_agent_name|cloud_code_endpoint|use_stubby_auth|json-schema)|--(worker|remote-agent|remote-control))([^A-Za-z0-9_-]|$)"
  always_forbidden_flag_cont_re = "(^|[^A-Za-z0-9_-])(--?(override_user_agent_name|cloud_code_endpoint|use_stubby_auth|json-schema)|--(worker|remote-agent|remote-control))([^A-Za-z0-9_-]|$)"
  danger_skip_flag_re = "\"[^\"]*--dangerously-skip-permissions([^A-Za-z0-9_-]|$)"
  danger_skip_flag_cont_re = "(^|[^A-Za-z0-9_-])--dangerously-skip-permissions([^A-Za-z0-9_-]|$)"

  agy_cmd_direct_re = "(::new|(posix_spawn|execvp|execve|execv))[[:space:]]*\\([[:space:]]*\"([^\"]*[/\\\\])?agy(\\.exe)?\""
  agy_cmd_ident_re = "(command|commandbuilder)::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*[a-z0-9_.:]*agy[a-z0-9_]*"
  agy_bin_lit_re = "\"([^\"]*[/\\\\])?agy(\\.exe)?\""
  agy_shell_str_re = "\"([^\"]*[[:space:];&|/\\\\])?agy(\\.exe)?[[:space:]]+[^\"]*\""
  cmd_arg_agy_re = "\\.(arg|args)[[:space:]]*\\([^)]*\"([^\"]*[[:space:];&|/\\\\])?agy(\\.exe)?([[:space:]]+[^\"]*)?\""
  disallowed_agy_subcmd_re = "\"(-p|--print|chat|exec|run|agent|serve|login|auth|-c|--continue|--conversation|--prompt|--bare|--safe-mode|--mode)\""

  if (mode == "") {
    mode = "launch-site"
  }
  count = 0
  read_err = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)
  if (path == "" || is_excluded_crate_path(path)) {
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
    print "agy-argv-allowlist: failed to read " path > "/dev/stderr"
    read_err = 1
    exit 2
  }

  if (mode == "launch-site") {
    check_launch_site(path, nlines)
  } else if (mode == "subcommand") {
    check_subcommand_and_endpoints(path, nlines)
  } else if (mode == "forbidden-flags") {
    check_forbidden_flags(path, nlines)
  }
}

END {
  if (read_err) {
    exit 2
  }
  printf "]}\n"
}
