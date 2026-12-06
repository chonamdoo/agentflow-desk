function json_escape(s) {
  gsub(/\\/, "\\\\", s)
  gsub(/"/, "\\\"", s)
  gsub(/\t/, "\\t", s)
  gsub(/\r/, "\\r", s)
  return s
}

function trim_ws(s) {
  sub(/^[[:space:]]+/, "", s)
  sub(/[[:space:]]+$/, "", s)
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

function try_char_lit_end(line, pos, n,    j, c1, sq) {
  sq = sprintf("%c", 39)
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
      if (j + 1 <= n && substr(line, j, 1) == "}" && substr(line, j + 1, 1) == sq) {
        return j + 1
      }
      return 0
    }
    if (substr(line, j, 1) == "x") {
      if (j + 3 <= n && substr(line, j + 3, 1) == sq) {
        return j + 3
      }
      return 0
    }
    if (j + 1 <= n && substr(line, j + 1, 1) == sq) {
      return j + 1
    }
    return 0
  }
  if (c1 != sq && substr(line, pos + 2, 1) == sq) {
    return pos + 2
  }
  return 0
}

function lex_init(state) {
  state["block_comment"] = 0
  state["in_str"] = 0
  state["str_esc"] = 0
  state["in_raw"] = 0
  state["raw_hashes"] = 0
}

function lex_rust_line(line, state, out,    code, nocmt, i, n, c, nextc, raw_info, raw_end, ch_end, sq) {
  sq = sprintf("%c", 39)
  out["was_in_str"] = (state["in_str"] > 0 || state["in_raw"] > 0) ? 1 : 0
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
    if (c == sq) {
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

function is_excluded_crate_path(path) {
  return (path ~ /^server-rs\/crates\/[^\/]+\/(tests|benches|examples)\//)
}

function cfg_test_init(st) {
  st["in_cfg"] = 0
  st["pending"] = 0
  st["depth"] = 0
  st["paren"] = 0
  st["bracket"] = 0
  st["is_decl"] = 0
}

function cfg_test_scan_pending(st, fragment,    i, n, ch, body_started) {
  n = length(fragment)
  body_started = 0
  if (!st["is_decl"] && fragment ~ /(^|[^A-Za-z0-9_])((fn|trait|mod|struct|enum|union)[[:space:]]+[A-Za-z_]|impl([[:space:]]*<|[[:space:]]+[A-Za-z_]))/) {
    st["is_decl"] = 1
  }
  for (i = 1; i <= n; i++) {
    ch = substr(fragment, i, 1)
    if (body_started) {
      if (ch == "{") {
        st["depth"]++
      } else if (ch == "}") {
        st["depth"]--
        if (st["depth"] <= 0) {
          st["in_cfg"] = 0
          st["depth"] = 0
          body_started = 0
        }
      }
      continue
    }
    if (ch == "(") {
      st["paren"]++
    } else if (ch == ")") {
      if (st["paren"] > 0) {
        st["paren"]--
      }
    } else if (ch == "[") {
      st["bracket"]++
    } else if (ch == "]") {
      if (st["bracket"] > 0) {
        st["bracket"]--
      }
    } else if (st["paren"] == 0 && st["bracket"] == 0) {
      if (ch == "{") {
        st["in_cfg"] = 1
        st["pending"] = 0
        st["depth"] = 1
        st["is_decl"] = 0
        body_started = 1
      } else if (ch == ";") {
        st["pending"] = 0
        st["is_decl"] = 0
        return 1
      } else if (ch == "," && !st["is_decl"]) {
        st["pending"] = 0
        return 1
      } else if (ch == "}") {
        st["pending"] = 0
        st["is_decl"] = 0
        return 0
      }
    }
  }
  return 1
}

function cfg_test_step(st, clean,    trimmed, opens, closes, rest, cfg_re) {
  cfg_re = "^#\\[[[:space:]]*cfg[[:space:]]*\\([[:space:]]*test[[:space:]]*\\)[[:space:]]*\\]"
  trimmed = trim_ws(clean)
  opens = gsub(/\{/, "{", clean)
  closes = gsub(/\}/, "}", clean)

  if (st["in_cfg"]) {
    st["depth"] += opens - closes
    if (st["depth"] <= 0) {
      st["in_cfg"] = 0
      st["depth"] = 0
    }
    return 1
  }

  if (st["pending"]) {
    if (trimmed == "") {
      return 1
    }
    if (st["paren"] == 0 && st["bracket"] == 0 && trimmed ~ /^#\[.*\]$/) {
      return 1
    }
    if (st["paren"] == 0 && st["bracket"] == 0 && trimmed ~ /^\}/) {
      st["pending"] = 0
      st["is_decl"] = 0
      return 0
    }
    return cfg_test_scan_pending(st, trimmed)
  }

  if (index(trimmed, "cfg") > 0 && trimmed ~ cfg_re) {
    rest = trimmed
    sub(cfg_re, "", rest)
    rest = trim_ws(rest)
    st["pending"] = 1
    st["paren"] = 0
    st["bracket"] = 0
    st["is_decl"] = 0
    if (rest == "") {
      return 1
    }
    if (rest ~ /^#\[.*\]$/) {
      return 1
    }
    cfg_test_scan_pending(st, rest)
    return 1
  }

  return 0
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
  if (match(s, /^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?(const|static)[[:space:]]+(mut[[:space:]]+)?[A-Za-z_][A-Za-z0-9_]*[[:space:]]*:/)) {
    tmp = substr(s, RSTART, RLENGTH)
    sub(/^[[:space:]]*(pub(\([^)]*\))?[[:space:]]+)?(const|static)[[:space:]]+(mut[[:space:]]+)?/, "", tmp)
    sub(/[[:space:]]*:$/, "", tmp)
    return tmp
  }
  return ""
}

function fn_track_init(ft) {
  ft["in_fn"] = 0
  ft["pending"] = 0
  ft["name"] = ""
  ft["depth"] = 0
  ft["sig_paren"] = 0
  ft["sig_bracket"] = 0
  ft["seen_params"] = 0
  ft["closed_this_line"] = 0
}

function fn_track_scan_sig(ft, frag,    i, n, ch) {
  n = length(frag)
  for (i = 1; i <= n; i++) {
    ch = substr(frag, i, 1)
    if (ft["in_fn"]) {
      if (ch == "{") {
        ft["depth"]++
      } else if (ch == "}") {
        ft["depth"]--
        if (ft["depth"] <= 0) {
          ft["closed_this_line"] = 1
        }
      }
      continue
    }
    if (ch == "(") {
      ft["sig_paren"]++
      ft["seen_params"] = 1
    } else if (ch == ")") {
      if (ft["sig_paren"] > 0) {
        ft["sig_paren"]--
      }
    } else if (ch == "[") {
      ft["sig_bracket"]++
    } else if (ch == "]") {
      if (ft["sig_bracket"] > 0) {
        ft["sig_bracket"]--
      }
    } else if (ft["sig_paren"] == 0 && ft["sig_bracket"] == 0) {
      if (ch == "{" && ft["seen_params"]) {
        ft["in_fn"] = 1
        ft["pending"] = 0
        ft["depth"] = 1
      } else if (ch == ";") {
        fn_track_init(ft)
        return
      }
    }
  }
}

function fn_track_step(ft, clean,    fname, frag, opens, closes) {
  ft["closed_this_line"] = 0
  if (ft["in_fn"]) {
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)
    ft["depth"] += opens - closes
    if (ft["depth"] <= 0) {
      ft["closed_this_line"] = 1
    }
    return
  }
  if (ft["pending"]) {
    fn_track_scan_sig(ft, clean)
    return
  }
  if (match(clean, /(^|[^A-Za-z0-9_])fn[[:space:]]+[A-Za-z_][A-Za-z0-9_]*/)) {
    fname = substr(clean, RSTART, RLENGTH)
    sub(/^.*fn[[:space:]]+/, "", fname)
    ft["pending"] = 1
    ft["name"] = fname
    ft["sig_paren"] = 0
    ft["sig_bracket"] = 0
    ft["seen_params"] = 0
    frag = substr(clean, RSTART + RLENGTH)
    fn_track_scan_sig(ft, frag)
  }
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
