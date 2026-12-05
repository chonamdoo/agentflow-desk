#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-agy-no-text-driven-loop}"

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

function parse_use_aliases(stmt, path, line_no,    tmp, parts, n, j, entry, words, nw, orig, alias_name) {
  tmp = stmt
  sub(/^.*use[[:space:]]+/, "", tmp)
  gsub(/[\{\};]/, " ", tmp)
  n = split(tmp, parts, /,/)
  for (j = 1; j <= n; j++) {
    entry = trim_ws(parts[j])
    if (entry == "") {
      continue
    }
    sub(/^.*::[[:space:]]*/, "", entry)
    nw = split(entry, words, /[[:space:]]+/)
    orig = words[1]
    alias_name = orig
    if (nw >= 3 && words[2] == "as") {
      alias_name = words[3]
    }
    if (orig == "parse_subagent_plan") {
      subagent_aliases[alias_name] = 1
      if (path != "server-rs/crates/af-desk-server/src/bot_chat_runner.rs") {
        emit_violation(path, line_no, "importing or re-exporting parse_subagent_plan outside bot_chat_runner.rs is forbidden (T3)")
      }
    } else if (orig == "parse_room_response") {
      room_aliases[alias_name] = 1
      if (path != "server-rs/crates/af-desk-server/src/room_runner.rs") {
        emit_violation(path, line_no, "importing or re-exporting parse_room_response outside room_runner.rs is forbidden (T3)")
      }
    }
  }
}

function record_use_aliases(code, path, line_no) {
  if (in_use_stmt) {
    use_buf = use_buf " " code
    if (index(code, ";") > 0) {
      if (index(use_buf, "parse_subagent_plan") > 0 || index(use_buf, "parse_room_response") > 0) {
        parse_use_aliases(use_buf, path, line_no)
      }
      in_use_stmt = 0
      use_buf = ""
    }
    return
  }
  if (code !~ /^[[:space:]]*(pub([[:space:]]*\([^)]*\))?[[:space:]]+)?use[[:space:]]+/) {
    return
  }
  if (index(code, ";") > 0) {
    if (index(code, "parse_subagent_plan") > 0 || index(code, "parse_room_response") > 0) {
      parse_use_aliases(code, path, line_no)
    }
  } else {
    in_use_stmt = 1
    use_buf = code
  }
}

function clear_flag_var(v) {
  delete mcp_flag_vars[v]
  delete non_mcp_flag_vars[v]
}

function prune_flag_vars_above(depth,    v) {
  for (v in mcp_flag_vars) {
    if (mcp_flag_vars[v] > depth) {
      delete mcp_flag_vars[v]
    }
  }
  for (v in non_mcp_flag_vars) {
    if (non_mcp_flag_vars[v] > depth) {
      delete non_mcp_flag_vars[v]
    }
  }
}

function classify_let_stmt(stmt, def_depth,    vname) {
  if (!match(stmt, /(^|[^A-Za-z0-9_])let[[:space:]]+(mut[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*/)) {
    return
  }
  vname = substr(stmt, RSTART, RLENGTH)
  sub(/^.*let[[:space:]]+(mut[[:space:]]+)?/, "", vname)
  clear_flag_var(vname)
  if (index(stmt, "BotRouting::DeskMcpTools") > 0) {
    if (stmt ~ /==[[:space:]]*BotRouting::DeskMcpTools/ && stmt !~ /!=/ && stmt !~ /&&/ && stmt !~ /\|\|/ && stmt !~ /(^|[^A-Za-z0-9_])!/) {
      mcp_flag_vars[vname] = def_depth
    } else if (stmt ~ /!=[[:space:]]*BotRouting::DeskMcpTools/ && stmt !~ /==/ && stmt !~ /&&/ && stmt !~ /\|\|/) {
      non_mcp_flag_vars[vname] = def_depth
    }
  } else if (index(stmt, "BotRouting::ResponseTags") > 0) {
    if (stmt ~ /==[[:space:]]*BotRouting::ResponseTags/ && stmt !~ /!=/ && stmt !~ /&&/ && stmt !~ /\|\|/ && stmt !~ /(^|[^A-Za-z0-9_])!/) {
      non_mcp_flag_vars[vname] = def_depth
    } else if (stmt ~ /!=[[:space:]]*BotRouting::ResponseTags/ && stmt !~ /==/ && stmt !~ /&&/ && stmt !~ /\|\|/) {
      mcp_flag_vars[vname] = def_depth
    }
  }
}

function is_in_non_mcp_guard(depth, same_line_kind,    d, k) {
  if (same_line_kind == "mcp_then" || same_line_kind == "agy_branch") {
    return 0
  }
  if (same_line_kind == "non_mcp_guard") {
    for (d = depth; d >= 1; d--) {
      if (block_kind[d] == "mcp_then" || block_kind[d] == "agy_branch") {
        return 0
      }
    }
    return 1
  }
  for (d = depth; d >= 1; d--) {
    k = block_kind[d]
    if (k == "mcp_then" || k == "agy_branch") {
      return 0
    }
    if (k == "non_mcp_guard") {
      return 1
    }
  }
  return 0
}

function extract_arm_lhs(s,    idx) {
  idx = index(s, "=>")
  if (idx == 0) {
    return ""
  }
  return trim_ws(substr(s, 1, idx - 1))
}

function arm_lhs_mentions_agy(lhs_clean, lhs_nocmt) {
  if (index(lhs_clean, "SupportedProvider::Agy") > 0) {
    return 1
  }
  if (index(lhs_clean, "BotRouting::DeskMcpTools") > 0) {
    return 1
  }
  if (index(lhs_nocmt, "\"agy\"") > 0 || index(lhs_nocmt, "\"antigravity\"") > 0) {
    return 1
  }
  return 0
}

function arm_lhs_is_pure_response_tags(lhs_clean, lhs_nocmt) {
  if (lhs_clean == "" || index(lhs_clean, "|") > 0) {
    return 0
  }
  if (arm_lhs_mentions_agy(lhs_clean, lhs_nocmt)) {
    return 0
  }
  return (lhs_clean ~ /^BotRouting::ResponseTags([[:space:]]+if[[:space:]]+[^|]+)?$/)
}

function detect_open_block_kind(clean, nocmt,    v, cond, lhs_c, lhs_n) {
  if (index(clean, "=>") > 0 && clean ~ /=>[[:space:]]*\{/) {
    lhs_c = extract_arm_lhs(clean)
    lhs_n = extract_arm_lhs(nocmt)
    if (arm_lhs_mentions_agy(lhs_c, lhs_n)) {
      return "agy_branch"
    }
    if (arm_lhs_is_pure_response_tags(lhs_c, lhs_n)) {
      return "non_mcp_guard"
    }
  }
  if (index(clean, "if ") > 0 && match(clean, /(^|[^A-Za-z0-9_])if[[:space:]]+[^{]+\{/)) {
    cond = substr(clean, RSTART, RLENGTH)
    sub(/^.*if[[:space:]]+/, "", cond)
    sub(/\{$/, "", cond)
    cond = trim_ws(cond)
    for (v in mcp_flag_vars) {
      if (cond == ("!" v) || (cond ~ ("^!" v "[[:space:]]*&&") && cond !~ /\|\|/)) {
        return "non_mcp_guard"
      }
      if (cond == v && cond !~ /&&/ && cond !~ /\|\|/) {
        return "mcp_then"
      }
    }
    for (v in non_mcp_flag_vars) {
      if (cond == v || (cond ~ ("^" v "[[:space:]]*&&") && cond !~ /\|\|/)) {
        return "non_mcp_guard"
      }
      if (cond == ("!" v) && cond !~ /&&/ && cond !~ /\|\|/) {
        return "mcp_then"
      }
    }
    if (cond !~ /(^|[^A-Za-z0-9_])![^=]/) {
      if (cond ~ /==[[:space:]]*BotRouting::ResponseTags/ && cond !~ /\|\|/) {
        return "non_mcp_guard"
      }
      if (cond ~ /!=[[:space:]]*BotRouting::DeskMcpTools/ && cond !~ /\|\|/) {
        return "non_mcp_guard"
      }
      if (cond ~ /==[[:space:]]*BotRouting::DeskMcpTools/ && cond !~ /&&/ && cond !~ /\|\|/) {
        return "mcp_then"
      }
    }
    if (cond ~ /SupportedProvider::Agy/ || nocmt ~ /==[[:space:]]*"(agy|antigravity)"/) {
      return "agy_branch"
    }
  }
  return ""
}

function line_inline_non_mcp_guard(clean, nocmt,    lhs_c, lhs_n) {
  if (index(clean, "=>") == 0) {
    return 0
  }
  lhs_c = extract_arm_lhs(clean)
  lhs_n = extract_arm_lhs(nocmt)
  return arm_lhs_is_pure_response_tags(lhs_c, lhs_n)
}

function line_inline_agy_branch(clean, nocmt,    lhs_c, lhs_n) {
  if (index(clean, "=>") == 0) {
    return 0
  }
  lhs_c = extract_arm_lhs(clean)
  lhs_n = extract_arm_lhs(nocmt)
  return arm_lhs_mentions_agy(lhs_c, lhs_n)
}

function references_symbol(clean, sym) {
  return (index(clean, sym) > 0 && clean ~ ("(^|[^A-Za-z0-9_])" sym "([^A-Za-z0-9_]|$)"))
}

function matches_any_alias(clean, arr,    k) {
  for (k in arr) {
    if (references_symbol(clean, k)) {
      return k
    }
  }
  return ""
}

function record_local_alias(clean, arr,    alias_var) {
  if (clean ~ /(^|[^A-Za-z0-9_])let[[:space:]]+(mut[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*[[:space:]]*(:|=)/) {
    alias_var = clean
    sub(/^.*let[[:space:]]+(mut[[:space:]]+)?/, "", alias_var)
    sub(/[[:space:]]*(:|=).*$/, "", alias_var)
    if (alias_var != "" && alias_var ~ /^[A-Za-z_][A-Za-z0-9_]*$/) {
      arr[alias_var] = 1
    }
  }
}

function clear_file_state() {
  pending_cfg_item = 0
  in_cfg_test = 0
  cfg_depth = 0
  in_use_stmt = 0
  use_buf = ""
  in_let_stmt = 0
  let_buf = ""
  let_start_depth = 0
  pending_text_only_field = 0
  brace_depth = 0
  split("", block_kind)
  split("", mcp_flag_vars)
  split("", non_mcp_flag_vars)
  split("", subagent_aliases)
  split("", room_aliases)
  subagent_aliases["parse_subagent_plan"] = 1
  room_aliases["parse_room_response"] = 1
}

BEGIN {
  cfg_test_re = "^#\\[[[:space:]]*cfg[[:space:]]*\\([[:space:]]*test[[:space:]]*\\)[[:space:]]*\\]"
  count = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)

  clear_file_state()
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

    if (path == "server-rs/crates/af-desk-server/src/providers/agy.rs") {
      if (index(clean, "BotRouting::ResponseTags") > 0) {
        emit_violation(path, line_no, "agy provider must use BotRouting::DeskMcpTools, never ResponseTags (T3)")
      }
      if (pending_text_only_field) {
        if (trimmed != "") {
          if (trimmed ~ /^true([^A-Za-z0-9_]|$)/) {
            emit_violation(path, line_no, "agy provider must keep text_only_one_shot = false (T3)")
          }
          pending_text_only_field = 0
        }
      }
      if (index(clean, "text_only_one_shot") > 0) {
        if (clean ~ /text_only_one_shot[[:space:]]*:[[:space:]]*true([^A-Za-z0-9_]|$)/) {
          emit_violation(path, line_no, "agy provider must keep text_only_one_shot = false (T3)")
        } else if (clean ~ /text_only_one_shot[[:space:]]*:[[:space:]]*$/) {
          pending_text_only_field = 1
        }
      }
    }

    record_use_aliases(clean, path, line_no)

    if (clean ~ /(^|[^A-Za-z0-9_])fn[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
      split("", mcp_flag_vars)
      split("", non_mcp_flag_vars)
    }

    if (in_let_stmt) {
      let_buf = let_buf " " clean
    } else if (index(clean, "let ") > 0 && clean ~ /(^|[^A-Za-z0-9_])let[[:space:]]+(mut[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*[[:space:]]*(=|:)/) {
      in_let_stmt = 1
      let_buf = clean
      let_start_depth = brace_depth
    }

    if (in_let_stmt && index(clean, ";") > 0 && (brace_depth + opens - closes) <= let_start_depth) {
      classify_let_stmt(let_buf, let_start_depth)
      in_let_stmt = 0
      let_buf = ""
    }

    if (index(clean, "=") > 0 && clean ~ /^[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*=[^=]/) {
      lhs = trimmed
      sub(/[[:space:]]*=.*$/, "", lhs)
      clear_flag_var(lhs)
    }

    prev_depth = brace_depth
    is_else_transition = (trimmed ~ /^\}[[:space:]]*else[[:space:]]*\{/)
    closed_kind = ""
    if (trimmed ~ /^\}/) {
      closed_kind = block_kind[prev_depth]
      delete block_kind[prev_depth]
    }

    opened_kind = ""
    same_line_kind = ""
    if (is_else_transition) {
      if (closed_kind == "mcp_then") {
        opened_kind = "non_mcp_guard"
      } else if (closed_kind == "non_mcp_guard") {
        opened_kind = "mcp_then"
      }
    } else if (opens > 0) {
      opened_kind = detect_open_block_kind(clean, nocmt)
    }

    new_depth = prev_depth + opens - closes
    if (new_depth < 0) {
      new_depth = 0
    }

    if (is_else_transition) {
      if (opens == 1 && closes == 1) {
        if (opened_kind != "") {
          block_kind[new_depth] = opened_kind
        }
      } else {
        same_line_kind = opened_kind
        for (d = prev_depth; d > new_depth; d--) {
          delete block_kind[d]
        }
      }
    } else if (opens > closes) {
      if (opened_kind != "") {
        block_kind[new_depth] = opened_kind
      }
    } else if (opens == closes && opens > 0) {
      same_line_kind = opened_kind
    } else if (closes > opens) {
      for (d = prev_depth; d > new_depth; d--) {
        delete block_kind[d]
      }
    }

    if (closes > 0) {
      prune_flag_vars_above(new_depth)
    }

    is_use_line = (clean ~ /^[[:space:]]*(pub([[:space:]]*\([^)]*\))?[[:space:]]+)?use[[:space:]]+/) || in_use_stmt
    is_subagent_def = (path == "server-rs/crates/af-desk-server/src/bot_chat_runner.rs" && clean ~ /(^|[^A-Za-z0-9_])fn[[:space:]]+parse_subagent_plan[[:space:]]*\(/)
    is_room_def = (path == "server-rs/crates/af-desk-server/src/room_runner.rs" && clean ~ /(^|[^A-Za-z0-9_])fn[[:space:]]+parse_room_response[[:space:]]*\(/)

    if (!is_use_line) {
      if (!is_subagent_def) {
        matched_sub = matches_any_alias(clean, subagent_aliases)
        if (matched_sub != "") {
          record_local_alias(clean, subagent_aliases)
          if (path != "server-rs/crates/af-desk-server/src/bot_chat_runner.rs") {
            emit_violation(path, line_no, "parse_subagent_plan may only be called in bot_chat_runner.rs behind a non-agy BotRouting guard (T3)")
          } else if (line_inline_agy_branch(clean, nocmt) || (!line_inline_non_mcp_guard(clean, nocmt) && !is_in_non_mcp_guard(new_depth, same_line_kind))) {
            emit_violation(path, line_no, "parse_subagent_plan call can reach an agy/DeskMcpTools branch (T3)")
          }
        }
      }

      if (!is_room_def) {
        matched_room = matches_any_alias(clean, room_aliases)
        if (matched_room != "") {
          record_local_alias(clean, room_aliases)
          if (path != "server-rs/crates/af-desk-server/src/room_runner.rs") {
            emit_violation(path, line_no, "parse_room_response may only be called in room_runner.rs behind a non-agy BotRouting guard (T3)")
          } else if (line_inline_agy_branch(clean, nocmt) || (!line_inline_non_mcp_guard(clean, nocmt) && !is_in_non_mcp_guard(new_depth, same_line_kind))) {
            emit_violation(path, line_no, "parse_room_response call can reach an agy/DeskMcpTools branch (T3)")
          }
        }
      }
    }

    brace_depth = new_depth
  }
  close(path)
}

END {
  printf "]}\n"
}
'
