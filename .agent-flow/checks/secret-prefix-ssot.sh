#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-secret-prefix-ssot}"

cd "$target"

if [ ! -d "server-rs/crates" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

prefix_pat='"(sk-|sk-ant-|sk-proj-|sk-live-|sk-test-|sk_live_|sk_test_|ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|glpat-|xox[abepr]-|xoxe[.]xox[abepr]-|AKIA|ASIA|akia|asia|AIza|aiza|npm_|pypi-|-----BEGIN( [A-Z0-9 ]*PRIVATE KEY-----)? ?)"'
symbols='SECRET_TOKEN_PREFIXES|SECRET_KEY_NAMES|is_mcp_sensitive_key'

if command -v rg >/dev/null 2>&1; then
  rg_rc=0
  rg_raw="$(rg -a -l --no-config --hidden --no-ignore -g '*.rs' -e "$prefix_pat|$symbols" server-rs/crates)" || rg_rc=$?
  if [ "$rg_rc" -ne 0 ] && [ "$rg_rc" -ne 1 ]; then
    exit "$rg_rc"
  fi
  candidates="$(printf '%s\n' "$rg_raw" | awk '
    $0 == "" { next }
    $0 ~ /^server-rs\/crates\/af-redact\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/.*\/tests\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/tests\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/.*\/benches\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/benches\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/.*\/examples\// { next }
    $0 ~ /^server-rs\/crates\/[^\/]+\/examples\// { next }
    { print }
  ')"
else
  candidates="$(find server-rs/crates -type f -name '*.rs' \
    ! -path 'server-rs/crates/af-redact/*' \
    ! -path 'server-rs/crates/*/tests/*' \
    ! -path 'server-rs/crates/*/benches/*' \
    ! -path 'server-rs/crates/*/examples/*' \
    -exec awk -v pat="$prefix_pat|$symbols" '
      FILENAME != hit && $0 ~ pat { hit = FILENAME; print hit }
    ' {} +)"
fi

printf '%s\n' "$candidates" \
  | sort \
  | awk -v rule="$rule_id" -v prefix_pat="$prefix_pat" -v symbols="$symbols" '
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

function strip_code(line, state,    out, i, n, c, nextc, raw_info, raw_end, ch_end) {
  if (state["block_comment"] == 0 && state["in_raw"] == 0 && state["in_str"] == 0) {
    if (index(line, "/") == 0 && index(line, "\"") == 0 && index(line, "'"'"'") == 0) {
      return line
    }
  } else if (state["in_raw"] > 0 && index(line, "\"") == 0) {
    return ""
  } else if (state["in_str"] > 0 && index(line, "\"") == 0) {
    state["str_esc"] = 0
    return ""
  } else if (state["block_comment"] > 0 && index(line, "/*") == 0 && index(line, "*/") == 0) {
    return ""
  }
  out = ""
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
        i += state["raw_hashes"]
        state["in_raw"] = 0
        state["raw_hashes"] = 0
      }
      continue
    }
    if (state["in_str"] > 0) {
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
        i = raw_end
        continue
      }
    }
    if (c == "\"") {
      state["in_str"] = 1
      state["str_esc"] = 0
      continue
    }
    if (c == "'"'"'") {
      ch_end = try_char_lit_end(line, i, n)
      if (ch_end > 0) {
        i = ch_end
        continue
      }
    }
    out = out c
  }
  state["str_esc"] = 0
  return out
}

function trim_ws(s) {
  sub(/^[[:space:]]+/, "", s)
  sub(/[[:space:]]+$/, "", s)
  return s
}

function emit_violation(path, line_no, message,    ep, er, em) {
  ep = json_escape(path)
  er = json_escape(rule)
  em = json_escape(message)
  if (count > 0) {
    printf ","
  }
  printf "{\"ruleId\":\"%s\",\"path\":\"%s\",\"line\":%d,\"fingerprint\":\"%s:%d\",\"message\":\"%s\"}", er, ep, line_no, ep, line_no, em
  count++
}

BEGIN {
  table_pat = "(^|[^A-Za-z0-9_])(" symbols ")([^A-Za-z0-9_]|$)"
  cfg_test_re = "^#\\[[[:space:]]*cfg[[:space:]]*\\([[:space:]]*test[[:space:]]*\\)[[:space:]]*\\]"
  mod_decl_re = "^(pub([[:space:]]*\\([^)]*\\))?[[:space:]]+)?mod[[:space:]]+[A-Za-z_][A-Za-z0-9_]*([[:space:]]*\\{|[[:space:]]*;|$)"
  count = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

$0 != "" {
  path = $0
  sub(/^\.\//, "", path)
  pending_cfg_mod = 0
  in_cfg_test = 0
  depth = 0
  state["block_comment"] = 0
  state["in_str"] = 0
  state["str_esc"] = 0
  state["in_raw"] = 0
  state["raw_hashes"] = 0
  line_no = 0
  while ((getline raw < path) > 0) {
    line_no++
    clean = strip_code(raw, state)
    trimmed = trim_ws(clean)
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)

    if (in_cfg_test) {
      depth += opens - closes
      if (depth <= 0) {
        in_cfg_test = 0
        depth = 0
      }
      continue
    }

    if (pending_cfg_mod == 2) {
      if (opens > 0) {
        in_cfg_test = 1
        pending_cfg_mod = 0
        depth = opens - closes
        if (depth <= 0) {
          in_cfg_test = 0
          depth = 0
        }
        continue
      }
      if (trimmed == "") {
        continue
      }
      pending_cfg_mod = 0
    }

    if (!pending_cfg_mod && trimmed ~ cfg_test_re) {
      sub(cfg_test_re, "", trimmed)
      trimmed = trim_ws(trimmed)
      pending_cfg_mod = 1
      if (trimmed == "") {
        continue
      }
    }

    if (pending_cfg_mod == 1) {
      if (trimmed == "" || trimmed ~ /^#\[.*\]$/) {
        continue
      }
      if (trimmed ~ mod_decl_re) {
        if (opens > 0) {
          in_cfg_test = 1
          pending_cfg_mod = 0
          depth = opens - closes
          if (depth <= 0) {
            in_cfg_test = 0
            depth = 0
          }
          continue
        }
        if (trimmed ~ /;$/) {
          pending_cfg_mod = 0
          continue
        }
        pending_cfg_mod = 2
        continue
      }
      pending_cfg_mod = 0
    }

    if (raw ~ prefix_pat) {
      emit_violation(path, line_no, "secret prefix literal outside af-redact")
    } else if (clean ~ table_pat) {
      emit_violation(path, line_no, "duplicate secret table symbol outside af-redact")
    }
  }
  close(path)
}

END {
  printf "]}\n"
}
'
