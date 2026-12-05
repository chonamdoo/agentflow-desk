#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-agy-argv-allowlist}"

cd "$target"

if [ ! -d "server-rs/crates" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

find server-rs/crates -type f -name '*.rs' \
  ! -path 'server-rs/crates/*/tests/*' \
  ! -path 'server-rs/crates/*/benches/*' \
  ! -path 'server-rs/crates/*/examples/*' \
  | LC_ALL=C sort \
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

function is_agy_launch_allowlisted(path) {
  return (path == "server-rs/crates/af-desk-server/src/providers/agy.rs" \
    || path == "server-rs/crates/af-desk-server/src/agy_acp.rs" \
    || path == "server-rs/crates/af-desk-server/src/providers/drivers.rs")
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

function has_agy_bin_const_in_cmd(code,    k) {
  if (index(code, "Command::new") == 0) {
    return 0
  }
  for (k in agy_bin_consts) {
    if (index(code, k) > 0 && code ~ ("Command::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*" k "([^A-Za-z0-9_]|$)")) {
      return 1
    }
  }
  return 0
}

function reset_fn_state() {
  in_fn = 0
  pending_fn = 0
  fn_depth = 0
  fn_has_agy_bin_lit = 0
  fn_has_agy_shell_cmd = 0
  fn_has_cmd_arg_agy = 0
  fn_any_cmd_line = 0
  fn_cmd_line = 0
  fn_cmd_is_shell_or_var = 0
  fn_emitted_launch = 0
}

BEGIN {
  cfg_test_re = "^#\\[[[:space:]]*cfg[[:space:]]*\\([[:space:]]*test[[:space:]]*\\)[[:space:]]*\\]"
  always_forbidden_flag_re = "\"[^\"]*(--(override_user_agent_name|cloud_code_endpoint|use_stubby_auth|worker|remote-agent|remote-control|json-schema))([^A-Za-z0-9_-]|$)"
  danger_skip_flag_re = "\"[^\"]*--dangerously-skip-permissions([^A-Za-z0-9_-]|$)"
  agy_cmd_direct_re = "Command::new[[:space:]]*\\([[:space:]]*\"([^\"]*/)?agy\""
  agy_cmd_ident_re = "command::new[[:space:]]*\\([[:space:]]*&?[[:space:]]*[a-z0-9_.:]*agy[a-z0-9_]*"
  agy_bin_lit_re = "\"([^\"]*/)?agy\""
  agy_shell_str_re = "\"([^\"]*[[:space:];&|/])?agy([[:space:]]+[^\"]*)?\""
  cmd_new_re = "Command::new[[:space:]]*\\("
  cmd_new_non_agy_literal_re = "Command::new[[:space:]]*\\([[:space:]]*\"(git|kill|/bin/kill|curl|df|/usr/bin/sips|tccutil|/usr/bin/id|id|tasklist)\""
  cmd_arg_agy_re = "\\.(arg|args)[[:space:]]*\\([^)]*\"([^\"]*/)?agy\""
  count = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)

  allowlisted = is_agy_launch_allowlisted(path)
  pending_cfg_item = 0
  in_cfg_test = 0
  cfg_depth = 0
  in_claude_arm = 0
  claude_arm_depth = 0
  split("", agy_bin_consts)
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

    if (path == "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs") {
      if (!in_claude_arm && clean ~ /SupportedProvider::Claude[[:space:]]*=>[[:space:]]*\{/) {
        in_claude_arm = 1
        claude_arm_depth = opens - closes
      } else if (in_claude_arm) {
        claude_arm_depth += opens - closes
      }
    }

    if (index(nocmt, "--") > 0) {
      if (nocmt ~ always_forbidden_flag_re) {
        emit_violation(path, line_no, "forbidden agy flag is disallowed in source (T2/T6)")
      }
      if (index(nocmt, "--dangerously-skip-permissions") > 0 && nocmt ~ danger_skip_flag_re) {
        claude_only_ok = 0
        if (path == "server-rs/crates/af-desk-server/src/providers/claude.rs") {
          claude_only_ok = 1
        } else if (path == "server-rs/crates/af-desk-server/src/features/af_cli/cli.rs" && clean ~ /SupportedProvider::Claude/) {
          claude_only_ok = 1
        } else if (path == "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs" && in_claude_arm) {
          claude_only_ok = 1
        }
        if (!claude_only_ok) {
          emit_violation(path, line_no, "forbidden --dangerously-skip-permissions flag outside Claude-only path (T2)")
        }
      }
    }

    if (in_claude_arm && claude_arm_depth <= 0) {
      in_claude_arm = 0
      claude_arm_depth = 0
    }

    if (!allowlisted) {
      if (!in_fn && index(nocmt, "agy") > 0 && nocmt ~ /=[[:space:]]*"([^"]*\/)?agy"[[:space:]]*;/) {
        cname = extract_const_name(clean)
        if (cname != "") {
          agy_bin_consts[cname] = 1
        }
      }

      if (!in_fn && !pending_fn) {
        fname = extract_fn_name(clean)
        if (fname != "") {
          if (opens > 0) {
            in_fn = 1
            fn_depth = opens - closes
          } else if (trimmed !~ /;$/) {
            pending_fn = 1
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

      has_cmd_call = (index(clean, "Command::new") > 0)
      if (has_cmd_call) {
        lower_code = tolower(clean)
        if ((index(nocmt, "agy") > 0 && nocmt ~ agy_cmd_direct_re) || (index(lower_code, "agy") > 0 && lower_code ~ agy_cmd_ident_re) || has_agy_bin_const_in_cmd(clean)) {
          emit_violation(path, line_no, "launching agy binary outside allowlisted modules is forbidden (T2)")
          if (in_fn) {
            fn_emitted_launch = 1
          }
        }
      }

      if (index(nocmt, "agy") > 0 && nocmt ~ cmd_arg_agy_re) {
        emit_violation(path, line_no, "launching agy binary via command wrapper outside allowlisted modules is forbidden (T2)")
        if (in_fn) {
          fn_has_cmd_arg_agy = 1
          fn_emitted_launch = 1
        }
      }

      if (in_fn) {
        if (index(nocmt, "agy") > 0) {
          if (nocmt ~ agy_bin_lit_re) {
            fn_has_agy_bin_lit = 1
          }
          if (nocmt ~ agy_shell_str_re) {
            fn_has_agy_shell_cmd = 1
          }
        }
        if (has_cmd_call && clean ~ cmd_new_re) {
          if (!fn_any_cmd_line) {
            fn_any_cmd_line = line_no
          }
          if (nocmt !~ cmd_new_non_agy_literal_re) {
            if (!fn_cmd_line) {
              fn_cmd_line = line_no
            }
            fn_cmd_is_shell_or_var = 1
          }
        }
        if (!fn_emitted_launch && fn_cmd_is_shell_or_var && (fn_has_agy_bin_lit || fn_has_agy_shell_cmd)) {
          emit_violation(path, fn_cmd_line, "launching agy binary outside allowlisted modules is forbidden (T2)")
          fn_emitted_launch = 1
        }
        if (!fn_emitted_launch && fn_any_cmd_line > 0 && fn_has_cmd_arg_agy) {
          emit_violation(path, fn_any_cmd_line, "launching agy binary via command wrapper outside allowlisted modules is forbidden (T2)")
          fn_emitted_launch = 1
        }
        if (fn_depth <= 0) {
          reset_fn_state()
        }
      }
    }
  }
  close(path)
}

END {
  printf "]}\n"
}
'
