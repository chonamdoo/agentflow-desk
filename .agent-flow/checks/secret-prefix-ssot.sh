#!/bin/sh
set -eu

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-secret-prefix-ssot}"

cd "$target"

if [ ! -d "server-rs/crates" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

find server-rs/crates -type f -name '*.rs' \
  ! -path 'server-rs/crates/af-redact/*' \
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

function strip_code(line, state,    out, i, n, c, nextc, in_str, esc, in_chr) {
  out = ""
  in_str = 0
  in_chr = 0
  esc = 0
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
    if (in_str) {
      if (esc) {
        esc = 0
      } else if (c == "\\") {
        esc = 1
      } else if (c == "\"") {
        in_str = 0
      }
      continue
    }
    if (in_chr) {
      if (esc) {
        esc = 0
      } else if (c == "\\") {
        esc = 1
      } else if (c == "'"'"'") {
        in_chr = 0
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
    if (c == "\"") {
      in_str = 1
      continue
    }
    if (c == "'"'"'" && i + 2 <= n) {
      if (nextc == "\\") {
        in_chr = 1
        continue
      }
      if (substr(line, i + 2, 1) == "'"'"'") {
        i += 2
        continue
      }
    }
    out = out c
  }
  return out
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
  prefix_pat = "\"(sk-|sk-ant-|sk-proj-|sk-live-|sk-test-|sk_live_|sk_test_|ghp_|gho_|ghu_|ghs_|ghr_|github_pat_|glpat-|xox[abepr]-|xoxe\\.xox[abepr]-|AKIA|ASIA|akia|asia|AIza|aiza|npm_|pypi-|-----BEGIN( [A-Z0-9 ]*PRIVATE KEY-----)? ?)\""
  table_pat = "(^|[^A-Za-z0-9_])(SECRET_TOKEN_PREFIXES|SECRET_KEY_NAMES|is_mcp_sensitive_key)([^A-Za-z0-9_]|$)"
  count = 0
  printf "{\"schemaVersion\":\"af-arch-check/1\",\"violations\":["
}

{
  path = $0
  sub(/^\.\//, "", path)
  pending_cfg_test = 0
  in_cfg_test = 0
  depth = 0
  state["block_comment"] = 0
  line_no = 0
  while ((getline raw < path) > 0) {
    line_no++
    clean = strip_code(raw, state)
    if (!in_cfg_test && clean ~ /#\[[[:space:]]*cfg[[:space:]]*\([[:space:]]*test[[:space:]]*\)[[:space:]]*\]/) {
      pending_cfg_test = 1
    }
    opens = gsub(/\{/, "{", clean)
    closes = gsub(/\}/, "}", clean)
    if (pending_cfg_test && !in_cfg_test) {
      if (opens > 0) {
        in_cfg_test = 1
        pending_cfg_test = 0
        depth = opens - closes
        if (depth <= 0) {
          in_cfg_test = 0
          depth = 0
        }
        continue
      }
      if (clean ~ /;/) {
        pending_cfg_test = 0
      }
      continue
    }
    if (in_cfg_test) {
      depth += opens - closes
      if (depth <= 0) {
        in_cfg_test = 0
        depth = 0
      }
      continue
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
