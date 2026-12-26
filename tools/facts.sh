#!/usr/bin/env bash
set -euo pipefail

repo_dir="$(git rev-parse --show-toplevel 2>/dev/null || pwd)"

head_sha="$(git -C "$repo_dir" rev-parse --short HEAD 2>/dev/null || printf 'unknown')"
branch="$(git -C "$repo_dir" branch --show-current 2>/dev/null || true)"
if [ -z "$branch" ]; then
  if [ "$head_sha" != "unknown" ]; then
    branch="detached"
  else
    branch="unknown"
  fi
fi

origin_main="$(git -C "$repo_dir" rev-parse --short origin/main 2>/dev/null || printf 'missing')"
if [ "$origin_main" != "missing" ] && [ "$head_sha" != "unknown" ]; then
  counts="$(git -C "$repo_dir" rev-list --left-right --count origin/main...HEAD 2>/dev/null || printf '')"
  if [ -n "$counts" ]; then
    behind="$(printf '%s' "$counts" | awk '{print $1}')"
    ahead="$(printf '%s' "$counts" | awk '{print $2}')"
    behind_ahead="${behind}/${ahead}"
  else
    behind_ahead="unknown"
  fi
else
  behind_ahead="unknown"
fi

if git -C "$repo_dir" rev-parse --git-dir >/dev/null 2>&1; then
  dirty_count="$(git -C "$repo_dir" --no-optional-locks status --porcelain 2>/dev/null | wc -l | tr -d ' ')"
  worktree_count="$(git -C "$repo_dir" worktree list --porcelain 2>/dev/null | awk '/^worktree /{c++} END{print c+0}')"
else
  dirty_count="0"
  worktree_count="0"
fi

if [ -r /proc/loadavg ]; then
  host_load="$(awk '{print $1","$2","$3}' /proc/loadavg)"
elif command -v sysctl >/dev/null 2>&1; then
  host_load="$(sysctl -n vm.loadavg 2>/dev/null | awk '{gsub(/[{}]/,""); print $1","$2","$3}')"
else
  host_load="unknown"
fi
if [ -z "$host_load" ]; then
  host_load="unknown"
fi

if command -v sysctl >/dev/null 2>&1 && sysctl -n hw.ncpu >/dev/null 2>&1; then
  cpus="$(sysctl -n hw.ncpu)"
elif command -v nproc >/dev/null 2>&1; then
  cpus="$(nproc)"
elif command -v getconf >/dev/null 2>&1; then
  cpus="$(getconf _NPROCESSORS_ONLN 2>/dev/null || printf 'unknown')"
else
  cpus="unknown"
fi

if command -v rustc >/dev/null 2>&1; then
  rustc_ver="$(rustc --version 2>/dev/null || printf 'error')"
else
  rustc_ver="missing"
fi

if command -v cargo-nextest >/dev/null 2>&1; then
  nextest_ver="$(cargo-nextest --version 2>/dev/null | awk 'NR==1{print; exit}')"
  if [ -z "$nextest_ver" ]; then
    nextest_ver="error"
  fi
else
  nextest_ver="missing"
fi

if command -v sccache >/dev/null 2>&1; then
  if pgrep -u "$(id -u)" -x sccache >/dev/null 2>&1; then
    sccache_stats="$(sccache --show-stats 2>/dev/null || true)"
    hit_rate="$(printf '%s\n' "$sccache_stats" | awk -F'Cache hits rate' 'NF>1{gsub(/^[ \t]+|[ \t]+$/,"",$2); gsub(/[ \t]+/,"",$2); print $2; exit}')"
    max_cache="$(printf '%s\n' "$sccache_stats" | awk -F'Max cache size' 'NF>1{gsub(/^[ \t]+|[ \t]+$/,"",$2); gsub(/[ \t]+/,"",$2); print $2; exit}')"
    sccache_info="running"
    if [ -n "$hit_rate" ]; then
      sccache_info="${sccache_info} hit_rate=${hit_rate}"
    fi
    if [ -n "$max_cache" ]; then
      sccache_info="${sccache_info} max_cache=${max_cache}"
    fi
  else
    sccache_info="stopped"
  fi
else
  sccache_info="missing"
fi

target_dir="${CARGO_TARGET_DIR:-$repo_dir/server-rs/target}"
if [ -d "$target_dir" ]; then
  timeout_bin=""
  if command -v timeout >/dev/null 2>&1; then
    timeout_bin="timeout"
  elif command -v gtimeout >/dev/null 2>&1; then
    timeout_bin="gtimeout"
  fi
  du_rc=0
  if [ -n "$timeout_bin" ]; then
    target_out="$("$timeout_bin" 1 du -sh "$target_dir" 2>/dev/null)" || du_rc=$?
  else
    target_out="$(du -sh "$target_dir" 2>/dev/null)" || du_rc=$?
  fi
  if [ "$du_rc" -eq 0 ]; then
    server_target_size="$(printf '%s' "$target_out" | awk '{print $1}')"
    if [ -z "$server_target_size" ]; then
      server_target_size="error"
    fi
  elif [ -n "$timeout_bin" ] && [ "$du_rc" -eq 124 ]; then
    server_target_size="timeout"
  else
    server_target_size="error"
  fi
else
  server_target_size="missing"
fi

printf 'head=%s\n' "$head_sha"
printf 'branch=%s\n' "$branch"
printf 'origin_main=%s\n' "$origin_main"
printf 'behind_ahead=%s\n' "$behind_ahead"
printf 'dirty_count=%s\n' "$dirty_count"
printf 'worktree_count=%s\n' "$worktree_count"
printf 'host_load=%s\n' "$host_load"
printf 'cpus=%s\n' "$cpus"
printf 'rustc=%s\n' "$rustc_ver"
printf 'cargo_nextest=%s\n' "$nextest_ver"
printf 'sccache=%s\n' "$sccache_info"
printf 'server_target_size=%s\n' "$server_target_size"
