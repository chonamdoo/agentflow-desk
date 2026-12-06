function clear_flag_var(v) {
  delete mcp_flag_vars[v]
}

function prune_flag_vars_above(depth,    v, to_del, nd, j) {
  nd = 0
  for (v in mcp_flag_vars) {
    if (mcp_flag_vars[v] > depth) {
      nd++
      to_del[nd] = v
    }
  }
  for (j = 1; j <= nd; j++) {
    delete mcp_flag_vars[to_del[j]]
  }
}

function invalidate_shadowed_flags(clean,    v, to_del, nd, j) {
  nd = 0
  for (v in mcp_flag_vars) {
    if (index(clean, v) == 0) {
      continue
    }
    if (clean ~ ("(^|[^A-Za-z0-9_])" v "[[:space:]]*([&|^]?=[^=])") \
        || clean ~ ("(^|[^A-Za-z0-9_])(let|if[[:space:]]+let)[[:space:]]+[^;=]*[^A-Za-z0-9_]" v "([^A-Za-z0-9_]|$)") \
        || clean ~ ("\\|[^|]*(^|[^A-Za-z0-9_])" v "([^A-Za-z0-9_]|$)[^|]*\\|")) {
      nd++
      to_del[nd] = v
    }
  }
  for (j = 1; j <= nd; j++) {
    delete mcp_flag_vars[to_del[j]]
  }
}

function classify_let_stmt(stmt, def_depth,    vname, rhs) {
  if (stmt ~ /(^|[^A-Za-z0-9_])let[[:space:]]+mut[[:space:]]+/) {
    return
  }
  if (!match(stmt, /(^|[^A-Za-z0-9_])let[[:space:]]+[A-Za-z_][A-Za-z0-9_]*[[:space:]]*(=|:)/)) {
    return
  }
  vname = substr(stmt, RSTART, RLENGTH)
  sub(/^.*let[[:space:]]+/, "", vname)
  sub(/[[:space:]]*(=|:)$/, "", vname)
  clear_flag_var(vname)
  if (index(stmt, "=") == 0) {
    return
  }
  rhs = stmt
  sub(/^[^=]*=/, "", rhs)
  rhs = trim_ws(rhs)
  if (rhs ~ /!=/ || rhs ~ /&&/ || rhs ~ /\|\|/ || rhs ~ /(^|[^A-Za-z0-9_])!/) {
    return
  }
  if (rhs ~ /SupportedProvider::(Claude|Codex|Agy)/ || rhs ~ /BotRouting::ResponseTags/) {
    return
  }
  if (rhs ~ /^SupportedProvider::from_id[[:space:]]*\([^)]*\)[[:space:]]*\.[[:space:]]*is_ok_and[[:space:]]*\([[:space:]]*\|[[:space:]]*[A-Za-z_][A-Za-z0-9_]*[[:space:]]*\|[[:space:]]*\{?[[:space:]]*[A-Za-z_][A-Za-z0-9_]*\.descriptor\(\)\.capabilities\.bot_routing[[:space:]]*==[[:space:]]*BotRouting::DeskMcpTools[[:space:]]*\}?[[:space:]]*\)[[:space:]]*;$/) {
    mcp_flag_vars[vname] = def_depth
    return
  }
  if (rhs ~ /^[A-Za-z_][A-Za-z0-9_]*(\.descriptor\(\)\.capabilities\.bot_routing)?[[:space:]]*==[[:space:]]*BotRouting::DeskMcpTools[[:space:]]*;$/) {
    mcp_flag_vars[vname] = def_depth
  }
}

function is_in_non_mcp_guard(depth,    d, k) {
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

function detect_open_block_kind(clean, nocmt, opens, closes,    v, cond, lhs_c, lhs_n) {
  if (opens != 1 || closes != 0) {
    return ""
  }
  if (index(clean, "=>") > 0 && clean ~ /=>[[:space:]]*\{[[:space:]]*$/) {
    lhs_c = extract_arm_lhs(clean)
    lhs_n = extract_arm_lhs(nocmt)
    if (arm_lhs_mentions_agy(lhs_c, lhs_n)) {
      return "agy_branch"
    }
    if (lhs_c == "BotRouting::ResponseTags") {
      return "non_mcp_guard"
    }
    return ""
  }
  if (index(clean, "if ") > 0 && match(clean, /(^|[^A-Za-z0-9_])if[[:space:]]+[^{]+\{[[:space:]]*$/)) {
    cond = substr(clean, RSTART, RLENGTH)
    sub(/^.*if[[:space:]]+/, "", cond)
    sub(/\{[[:space:]]*$/, "", cond)
    cond = trim_ws(cond)
    for (v in mcp_flag_vars) {
      if (cond == ("!" v)) {
        return "non_mcp_guard"
      }
      if (cond == v) {
        return "mcp_then"
      }
    }
    if (cond ~ /SupportedProvider::Agy/ || nocmt ~ /==[[:space:]]*"(agy|antigravity)"/ || nocmt ~ /"(agy|antigravity)"[[:space:]]*==/) {
      return "agy_branch"
    }
  }
  return ""
}

function references_symbol(clean, sym) {
  return (index(clean, sym) > 0 && clean ~ ("(^|[^A-Za-z0-9_])" sym "([^A-Za-z0-9_]|$)"))
}

function is_direct_call_only(clean, sym) {
  return (clean ~ ("(^|[^A-Za-z0-9_])" sym "[[:space:]]*\\("))
}

function check_use_for_forbidden_parser(stmt, path, line_no) {
  if (references_symbol(stmt, "parse_subagent_plan")) {
    emit_violation(path, line_no, "importing or re-exporting parse_subagent_plan is forbidden (T3)")
  }
  if (references_symbol(stmt, "parse_room_response")) {
    emit_violation(path, line_no, "importing or re-exporting parse_room_response is forbidden (T3)")
  }
}

function check_callsite_file(path, nlines,    i, clean, nocmt, trimmed, opens, closes, prev_depth, new_depth, is_else_transition, closed_kind, opened_kind, d, scan_clean, scan_nocmt, semi_pos, is_sub_def, is_room_def, arrow_cnt, open_cnt, fn_def_sym) {
  in_use_stmt = 0
  use_buf = ""
  in_let_stmt = 0
  let_buf = ""
  let_start_depth = 0
  brace_depth = 0
  split("", block_kind)
  split("", mcp_flag_vars)

  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    nocmt = nocmts[i]
    trimmed = trim_ws(clean)
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)

    scan_clean = clean
    scan_nocmt = nocmt
    if (in_use_stmt) {
      semi_pos = index(clean, ";")
      if (semi_pos > 0) {
        use_buf = use_buf " " substr(clean, 1, semi_pos)
        check_use_for_forbidden_parser(use_buf, path, i)
        in_use_stmt = 0
        use_buf = ""
        scan_clean = substr(clean, semi_pos + 1)
        scan_nocmt = nocmt
      } else {
        use_buf = use_buf " " clean
        scan_clean = ""
        scan_nocmt = ""
      }
    } else if (trimmed ~ /^(pub([[:space:]]*\([^)]*\))?[[:space:]]+)?use[[:space:]]+/) {
      semi_pos = index(clean, ";")
      if (semi_pos > 0) {
        check_use_for_forbidden_parser(substr(clean, 1, semi_pos), path, i)
        scan_clean = substr(clean, semi_pos + 1)
        scan_nocmt = nocmt
      } else {
        in_use_stmt = 1
        use_buf = clean
        scan_clean = ""
        scan_nocmt = ""
      }
    }

    if (clean ~ /(^|[^A-Za-z0-9_])fn[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/) {
      split("", mcp_flag_vars)
      if (clean ~ /(^|[^A-Za-z0-9_])pub([[:space:]]*\([^)]*\))?[[:space:]]+(async[[:space:]]+)?fn[[:space:]]+(parse_subagent_plan|parse_room_response)[[:space:]]*\(/) {
        emit_violation(path, i, "parse_subagent_plan and parse_room_response must remain module-private (T3)")
      }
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
    } else {
      invalidate_shadowed_flags(clean)
    }

    prev_depth = brace_depth
    is_else_transition = (trimmed ~ /^\}[[:space:]]*else[[:space:]]*\{[[:space:]]*$/)
    closed_kind = ""
    if (trimmed ~ /^\}/) {
      closed_kind = block_kind[prev_depth]
      delete block_kind[prev_depth]
    }

    opened_kind = ""
    if (is_else_transition) {
      if (closed_kind == "mcp_then") {
        opened_kind = "non_mcp_guard"
      } else if (closed_kind == "non_mcp_guard") {
        opened_kind = "mcp_then"
      }
    } else if (opens > 0) {
      opened_kind = detect_open_block_kind(clean, nocmt, opens, closes)
    }

    new_depth = prev_depth + opens - closes
    if (new_depth < 0) {
      new_depth = 0
    }

    if (is_else_transition) {
      if (opened_kind != "") {
        block_kind[new_depth] = opened_kind
      }
    } else if (opens > closes) {
      if (opened_kind != "") {
        block_kind[new_depth] = opened_kind
      }
    } else if (closes > opens) {
      for (d = prev_depth; d > new_depth; d--) {
        delete block_kind[d]
      }
    }

    if (closes > 0) {
      prune_flag_vars_above(new_depth)
    }

    is_sub_def = (path == "server-rs/crates/af-desk-server/src/bot_chat_runner.rs" && scan_clean ~ /^[[:space:]]*fn[[:space:]]+parse_subagent_plan[[:space:]]*\(/)
    is_room_def = (path == "server-rs/crates/af-desk-server/src/room_runner.rs" && scan_clean ~ /^[[:space:]]*fn[[:space:]]+parse_room_response[[:space:]]*\(/)

    open_cnt = gsub(/\{/, "{", scan_clean)
    arrow_cnt = gsub(/=>/, "=>", scan_clean)

    if (!is_sub_def && references_symbol(scan_clean, "parse_subagent_plan")) {
      if (!is_direct_call_only(scan_clean, "parse_subagent_plan")) {
        emit_violation(path, i, "referencing parse_subagent_plan as a value or alias is forbidden (T3)")
      } else if (path != "server-rs/crates/af-desk-server/src/bot_chat_runner.rs") {
        emit_violation(path, i, "parse_subagent_plan may only be called in bot_chat_runner.rs behind a non-agy BotRouting guard (T3)")
      } else if (open_cnt >= 2 || arrow_cnt >= 2 || !is_in_non_mcp_guard(new_depth)) {
        emit_violation(path, i, "parse_subagent_plan call can reach an agy/DeskMcpTools branch (T3)")
      }
    }

    if (!is_room_def && references_symbol(scan_clean, "parse_room_response")) {
      if (!is_direct_call_only(scan_clean, "parse_room_response")) {
        emit_violation(path, i, "referencing parse_room_response as a value or alias is forbidden (T3)")
      } else if (path != "server-rs/crates/af-desk-server/src/room_runner.rs") {
        emit_violation(path, i, "parse_room_response may only be called in room_runner.rs behind a non-agy BotRouting guard (T3)")
      } else if (open_cnt >= 2 || arrow_cnt >= 2 || !is_in_non_mcp_guard(new_depth)) {
        emit_violation(path, i, "parse_room_response call can reach an agy/DeskMcpTools branch (T3)")
      }
    }

    brace_depth = new_depth
  }
}

function check_descriptor_file(path, nlines,    i, clean, trimmed, saw_desk_mcp, saw_text_only_false, pending_text_only, pending_routing) {
  if (path != "server-rs/crates/af-desk-server/src/providers/agy.rs") {
    return
  }
  saw_desk_mcp = 0
  saw_text_only_false = 0
  pending_text_only = 0
  pending_routing = 0
  for (i = 1; i <= nlines; i++) {
    if (in_tests[i]) {
      continue
    }
    clean = codes[i]
    trimmed = trim_ws(clean)
    if (index(clean, "BotRouting::ResponseTags") > 0) {
      emit_violation(path, i, "agy provider must use BotRouting::DeskMcpTools, never ResponseTags (T3)")
    }
    if (pending_routing) {
      if (trimmed != "") {
        if (trimmed ~ /^BotRouting::DeskMcpTools([^A-Za-z0-9_]|$)/) {
          saw_desk_mcp = 1
        }
        pending_routing = 0
      }
    }
    if (index(clean, "bot_routing") > 0) {
      if (clean ~ /bot_routing[[:space:]]*:[[:space:]]*BotRouting::DeskMcpTools([^A-Za-z0-9_]|$)/) {
        saw_desk_mcp = 1
      } else if (clean ~ /bot_routing[[:space:]]*:[[:space:]]*$/) {
        pending_routing = 1
      }
    }
    if (pending_text_only) {
      if (trimmed != "") {
        if (trimmed ~ /^false([^A-Za-z0-9_]|$)/) {
          saw_text_only_false = 1
        } else {
          emit_violation(path, i, "agy provider must keep literal text_only_one_shot: false (T3)")
        }
        pending_text_only = 0
      }
    }
    if (index(clean, "text_only_one_shot") > 0) {
      if (clean ~ /text_only_one_shot[[:space:]]*:[[:space:]]*false([^A-Za-z0-9_]|$)/) {
        saw_text_only_false = 1
      } else if (clean ~ /text_only_one_shot[[:space:]]*:[[:space:]]*$/) {
        pending_text_only = 1
      } else if (clean !~ /text_only_one_shot[[:space:]]*:[[:space:]]*bool([^A-Za-z0-9_]|$)/) {
        emit_violation(path, i, "agy provider must keep literal text_only_one_shot: false (T3)")
      }
    }
  }
  if (!saw_desk_mcp) {
    emit_violation(path, 1, "agy provider must declare bot_routing: BotRouting::DeskMcpTools (T3)")
  }
  if (!saw_text_only_false) {
    emit_violation(path, 1, "agy provider must declare literal text_only_one_shot: false (T3)")
  }
}

BEGIN {
  if (mode == "") {
    mode = "callsite"
  }
  count = 0
  read_err = 0
  saw_agy_descriptor = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)
  if (path == "" || is_excluded_crate_path(path)) {
    next
  }
  if (mode == "descriptor" && path != "server-rs/crates/af-desk-server/src/providers/agy.rs") {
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
    in_tests[nlines] = cfg_test_step(cstate, lex["code"])
  }
  close(path)
  if (rc < 0) {
    print "agy-no-text-driven-loop: failed to read " path > "/dev/stderr"
    read_err = 1
    exit 2
  }

  if (mode == "callsite") {
    check_callsite_file(path, nlines)
  } else if (mode == "descriptor") {
    saw_agy_descriptor = 1
    check_descriptor_file(path, nlines)
  }
}

END {
  if (read_err) {
    exit 2
  }
  if (mode == "descriptor" && !saw_agy_descriptor) {
    emit_violation("server-rs/crates/af-desk-server/src/providers/agy.rs", 1, "missing agy provider descriptor file (T3)")
  }
  printf "]}\n"
}
