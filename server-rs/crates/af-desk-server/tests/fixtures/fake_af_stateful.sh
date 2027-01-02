#!/bin/sh
set -u

st="$(cd "$(dirname "$0")" && pwd)/fake-af-state"
mkdir -p "$st/runs" "$st/wt"

HOST_ID="0190a1b2-c3d4-7e5f-8a9b-00000000f00d"
HEAD_SHA="cb98b60d3e83165203ce66ab856d97a4c275c030"
UUID_RE='^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'

record="CALL
HUMAN ${AF_HUMAN_SURFACE:-unset}
CWD $(pwd -P)
"
for a in "$@"; do
  record="${record}ARG ${a}
"
done
until mkdir "$st/calls.lock" 2>/dev/null; do sleep 0.01; done
printf '%sEND\n' "$record" >> "$st/calls.log"
rmdir "$st/calls.lock"

read_file() {
  if [ -f "$1" ]; then
    val=$(cat "$1")
    if [ -n "$val" ]; then
      printf '%s' "$val"
    else
      printf '%s' "$2"
    fi
  else
    printf '%s' "$2"
  fi
}

write_atomic() {
  tmp="${1}.tmp.$$"
  printf '%s' "$2" > "$tmp" && mv -f "$tmp" "$1"
}

write_atomic_line() {
  tmp="${1}.tmp.$$"
  printf '%s\n' "$2" > "$tmp" && mv -f "$tmp" "$1"
}

card_state_of() {
  d="$st/runs/$1"
  desired=$(read_file "$d/desired" live)
  if [ "$desired" = aborted ]; then
    printf CANCELLED
  elif [ "$desired" = done ]; then
    printf READY_TO_MERGE
  elif [ "$(read_file "$d/waiting_kind" "")" = human ]; then
    printf NEEDS_YOU
  elif [ -d "$d/lock" ]; then
    printf WORKING
  else
    printf IDLE
  fi
}

host_json_of() {
  h=$(read_file "$st/runs/$1/host" "")
  if [ -n "$h" ]; then printf '"%s"' "$h"; else printf null; fi
}

exec_args_json_of() {
  sep=""
  printf '['
  if [ -f "$st/runs/$1/exec_args" ]; then
    while IFS= read -r line; do
      escaped=$(printf '%s' "$line" | sed 's/\\/\\\\/g; s/"/\\"/g')
      printf '%s"%s"' "$sep" "$escaped"
      sep=","
    done < "$st/runs/$1/exec_args"
  fi
  printf ']'
}

run_json() {
  d="$st/runs/$1"
  desired=$(read_file "$d/desired" live)
  provider=$(read_file "$d/provider" claude)
  extra=""
  if [ -f "$d/waiting_kind" ]; then
    wk=$(cat "$d/waiting_kind")
    if [ -n "$wk" ]; then
      extra=$(printf '%s,"waiting":{"kind":"%s"}' "$extra" "$wk")
    fi
  fi
  if [ -f "$d/worker_path" ]; then
    extra=$(printf '%s,"worker":{"path":"%s"}' "$extra" "$(cat "$d/worker_path")")
  fi
  owner=$(read_file "$d/owner_session" "")
  if [ -n "$owner" ]; then
    extra=$(printf '%s,"binding":"bound","owner_session_id":"%s"' "$extra" "$owner")
  else
    extra=$(printf '%s,"binding":"unbound","owner_session_id":null' "$extra")
  fi
  printf '{"run":"%s","origin":"%s","host":%s,"provider":"%s","desired":"%s","card_state":"%s","attempt":{"task":"t1","n":%s},"turns":%s,"worktree":"%s","branch":"af/%s","exec_args":%s%s}' \
    "$1" "$(cat "$d/origin")" "$(host_json_of "$1")" "$provider" "$desired" "$(card_state_of "$1")" \
    "$(read_file "$d/attempt_n" 1)" "$(read_file "$d/turns" 0)" "$(cat "$d/worktree")" "$1" \
    "$(exec_args_json_of "$1")" "$extra"
}

card_json() {
  d="$st/runs/$1"
  provider=$(read_file "$d/provider" claude)
  req=$(read_file "$d/request" "")
  if [ -n "$req" ]; then
    req_json=$(printf '"%s"' "$req")
  else
    req_json=null
  fi
  printf '{"key":"%s","origin":"%s","provider":"%s","card_state":"%s","host":%s,"request_id":%s,"run":"%s"}' \
    "$(cat "$d/origin")" "$(cat "$d/origin")" "$provider" "$(card_state_of "$1")" "$(host_json_of "$1")" "$req_json" "$1"
}

all_runs() {
  for d in "$st/runs"/*; do
    [ -d "$d" ] && basename "$d"
  done
}

join_json() {
  sep=""
  for r in $2; do
    printf '%s' "$sep"
    "$1" "$r"
    sep=","
  done
}

json_text() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}

start_args_json() {
  sep=""; skip=0
  printf '['
  for a in "$@"; do
    if [ "$skip" -eq 1 ]; then skip=0; continue; fi
    case "$a" in --request-id|--origin|--host) skip=1; continue ;; esac
    printf '%s"%s"' "$sep" "$(json_text "$a")"
    sep=","
  done
  printf ']'
}

queued_requests() {
  [ -f "$st/queue_order" ] || return 0
  while IFS= read -r q; do
    [ -d "$st/queue/$q" ] && printf '%s\n' "$q"
  done < "$st/queue_order"
}

request_json() {
  q="$st/queue/$1"
  refused=null
  [ -f "$q/refused" ] && refused="\"$(cat "$q/refused")\""
  state=$(read_file "$q/state" queued)
  card_state=QUEUED
  [ "$state" = cancelled ] && card_state=CANCELLED
  [ "${all:-0}" -eq 0 ] && [ -f "$st/project_board_running" ] && state=running
  printf '{"request_id":"%s","origin":"%s","run":"pending-%s","host":"%s","start_args":%s,"exec_args":[],"state":"%s","refused":%s,"card_state":"%s"}' \
    "$1" "$(cat "$q/origin")" "$1" "$(cat "$q/host")" "$(cat "$q/start_args")" "$state" "$refused" "$card_state"
}

counted_runs() {
  count=0
  for r in $(all_runs); do
    d="$st/runs/$r"
    if [ "$(read_file "$d/desired" live)" = live ] && [ "$(read_file "$d/waiting_kind" "")" != human ]; then
      count=$((count + 1))
    fi
  done
  printf '%s' "$count"
}

board_extra() {
  if [ -f "$st/max_live_runs" ] && [ ! -f "$st/capacity_unknown" ]; then
    printf ',"capacity":{"max_live_runs":%s,"counted":%s}' "$(cat "$st/max_live_runs")" "$(counted_runs)"
  fi
  if [ -f "$st/hold" ]; then
    printf ',"control":{"hold":{"gen":1,"mode":"pause","scope":"repo","drained":true}}'
  fi
}

refuse_start() {
  printf '{"refused":"%s"}\n' "$1"
  printf 'af: %s\n' "$1" >&2
  exit "$2"
}

refuse_scope() {
  if [ -n "$status_file" ]; then
    write_atomic_line "$status_file" "$(printf '{"scope":"refused","code":"%s"}' "$1")"
  fi
  printf 'af: %s\n' "$1" >&2
  exit "$2"
}

cmd="${1:-}"
[ $# -gt 0 ] && shift

case "$cmd" in
  state-root)
    if [ -f "$st/state_root" ]; then
      printf '{"resolved":"%s"}\n' "$(cat "$st/state_root")"
      exit 0
    fi
    exit 1
    ;;
  host)
    if [ "${1:-}" = id ] && [ $# -eq 1 ]; then
      if [ -f "$st/host_id_fail" ]; then
        printf 'af: cannot resolve or initialize host-id\n' >&2
        exit 1
      fi
      if [ -n "${AGENT_FLOW_STATE_ROOT:-}" ] && [ -f "$AGENT_FLOW_STATE_ROOT/host-id" ]; then
        cat "$AGENT_FLOW_STATE_ROOT/host-id"
        exit 0
      fi
      printf '%s\n' "$HOST_ID"
      exit 0
    fi
    printf 'af: unsupported host command\n' >&2
    exit 2
    ;;
  start)
    args_json=$(start_args_json "$@")
    request=""; origin=""; host=""; task=""; exec_args=""; provider=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --request-id) request="$2"; shift 2 ;;
        --origin) origin="$2"; shift 2 ;;
        --host) host="$2"; shift 2 ;;
        --provider) provider="$2"; shift 2 ;;
        --exec-arg) exec_args="${exec_args}${2}
"; shift 2 ;;
        --title|--composition|--model|--effort|--route|--flow|--reason|--spec|--profile)
          shift 2 ;;
        --*) shift ;;
        *) task="$1"; shift ;;
      esac
    done
    if [ -n "$request" ] && ! printf '%s' "$request" | grep -Eq "$UUID_RE"; then
      printf '{"refused":"invalid_request_id"}\n'
      exit 2
    fi
    if [ -n "$origin" ] && ! printf '%s' "$origin" | grep -Eq '^[a-z]+:[A-Za-z0-9_-]{1,64}$'; then
      printf '{"refused":"invalid_origin","message":"--origin must match ^[a-z]+:[A-Za-z0-9_-]{1,64}$"}\n'
      printf 'af: invalid_origin\n' >&2
      exit 2
    fi
    if [ -n "$host" ] && ! printf '%s' "$host" | grep -Eq "$UUID_RE"; then
      printf '{"refused":"invalid_host"}\n'
      printf 'af: invalid_host\n' >&2
      exit 2
    fi
    if [ -n "$host" ] && [ -f "$st/kit_caps" ] && ! grep -q 'afdesk/2' "$st/kit_caps"; then
      printf 'af: kit_too_old: installed kit lacks required capability "afdesk/2"\n' >&2
      exit 78
    fi
    [ -f "$st/hold" ] && refuse_start on_hold 2
    if [ -n "$request" ]; then
      for r in $(all_runs); do
        if [ "$(read_file "$st/runs/$r/request" "")" = "$request" ]; then
          printf '{"requested":"%s","origin":"%s","run":"%s"}\n' "$request" "$origin" "$r"
          printf '{"run":"%s","branch":"af/%s","worktree":"%s"}\n' "$r" "$r" "$st/wt/$r"
          exit 0
        fi
      done
      if [ -d "$st/queue/$request" ]; then
        [ "$(read_file "$st/queue/$request/state" queued)" = cancelled ] && refuse_start start_cancelled 2
        [ "$(cat "$st/queue/$request/start_args")" = "$args_json" ] || refuse_start conflict_state 2
        [ -f "$st/start_busy" ] && refuse_start busy 3
      else
        for q in $(queued_requests); do
          if [ "$(read_file "$st/queue/$q/origin" "")" = "$origin" ] && [ "$(read_file "$st/queue/$q/state" queued)" != cancelled ] && [ ! -f "$st/queue/$q/refused" ]; then
            refuse_start conflict_state 2
          fi
        done
        [ -f "$st/start_busy_unrecorded" ] && refuse_start busy 3
      fi
      if [ "$(read_file "$st/max_live_runs" 0)" -gt 0 ] && [ "$(counted_runs)" -ge "$(cat "$st/max_live_runs")" ]; then
        if [ ! -d "$st/queue/$request" ]; then
          mkdir -p "$st/queue/$request"
          write_atomic "$st/queue/$request/origin" "$origin"
          write_atomic "$st/queue/$request/host" "$host"
          write_atomic "$st/queue/$request/start_args" "$args_json"
          printf '%s\n' "$request" >> "$st/queue_order"
        fi
        refuse_start at_capacity 2
      fi
      rm -rf "$st/queue/$request"
    fi
    n=$(( $(read_file "$st/seq" 0) + 1 ))
    write_atomic "$st/seq" "$n"
    run=$(printf '0190a1b2-c3d4-7e5f-8a9b-%012d' "$n")
    [ -n "$request" ] || request=$(printf '0190a1b2-c3d4-4e5f-8a9b-%012d' "$n")
    [ -n "$origin" ] || origin="desk:$n"
    d="$st/runs/$run"
    mkdir -p "$d" "$st/wt/$run"
    write_atomic "$d/desired" "live"
    write_atomic "$d/host" "$host"
    write_atomic "$d/origin" "$origin"
    write_atomic "$d/request" "$request"
    write_atomic "$d/task" "$task"
    write_atomic "$d/provider" "${provider:-claude}"
    if [ -n "$exec_args" ]; then
      write_atomic "$d/exec_args" "$exec_args"
    else
      write_atomic "$d/exec_args" ""
    fi
    write_atomic "$d/attempt_n" "1"
    write_atomic "$d/turns" "0"
    write_atomic "$d/worktree" "$st/wt/$run"
    printf '{"requested":"%s","origin":"%s","run":"%s"}\n' "$request" "$origin" "$run"
    printf '{"run":"%s","branch":"af/%s","worktree":"%s"}\n' "$run" "$run" "$st/wt/$run"
    exit 0
    ;;
  status)
    all=0; run=""; summary=0; watch=0; project=""; board=0
    while [ $# -gt 0 ]; do
      case "$1" in
        --all) all=1; shift ;;
        --board) board=1; shift ;;
        --run) run="$2"; shift 2 ;;
        --project) project="$2"; shift 2 ;;
        --after-seq) shift 2 ;;
        --summary) summary=1; shift ;;
        --watch) watch=1; shift ;;
        *) shift ;;
      esac
    done
    if [ "$all" -eq 1 ]; then
      while [ -f "$st/status_hold" ]; do sleep 0.02; done
      runs=$(all_runs)
      broken=""
      if [ -f "$st/unreadable_project" ]; then
        broken=$(printf ',{"id":"%s","path":"/nowhere","error":"cannot read"}' "$(cat "$st/unreadable_project")")
      fi
      printf '{"schema":"af-board/1","projects":[{"id":"fake","path":"%s","board":{"runs":[%s],"cards":[%s],"requests":[%s]%s}}%s],"global":{}}\n' \
        "$st" "$(join_json run_json "$runs")" "$(join_json card_json "$runs")" \
        "$(join_json request_json "$(queued_requests)")" "$(board_extra)" "$broken"
      exit 0
    fi
    if [ -z "$run" ] && [ "$board" -eq 1 ]; then
      runs=$(all_runs)
      printf '{"schema":"af-board/1","runs":[%s],"cards":[%s],"requests":[%s]%s}\n' \
        "$(join_json run_json "$runs")" "$(join_json card_json "$runs")" \
        "$(join_json request_json "$(queued_requests)")" "$(board_extra)"
      exit 0
    fi
    if [ -z "$run" ] || [ ! -d "$st/runs/$run" ]; then
      printf '{"schema":"af-board/1","runs":[],"cards":[]}\n'
      exit 0
    fi
    if [ "$summary" -eq 1 ]; then
      if [ "$(read_file "$st/runs/$run/desired" live)" = done ]; then
        printf '{"summary":{"sha":"%s","base_oid":"%s","verify":[]}}\n' "$HEAD_SHA" "$HEAD_SHA"
      else
        printf '{"summary":null}\n'
      fi
      exit 0
    fi
    if [ "$watch" -eq 1 ]; then
      printf '{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.created","time":"2026-12-01T00:00:01Z","attributes":{"agent_flow.run_id":"%s","agent_flow.seq":1,"agent_flow.record.hash":"3ae8c66ad0605c0c743fe32c32ffcce2ac4dc45ec2ef3b812e265447012d9152","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}\n' "$run"
      if [ "$(read_file "$st/runs/$run/desired" live)" = done ]; then
        printf '{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{"agent_flow.run_id":"%s","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}\n' "$run"
      fi
      exit 0
    fi
    project_json=""
    if [ -n "$project" ]; then
      project_json=$(printf '"project":{"id":"%s","registered":true},' "$project")
    fi
    printf '{"schema":"af-board/1",%s"runs":[%s],"cards":[%s]}\n' "$project_json" "$(run_json "$run")" "$(card_json "$run")"
    exit 0
    ;;
  abort)
    run=""; request=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --run) run="$2"; shift 2 ;;
        --request) request="$2"; shift 2 ;;
        *) shift ;;
      esac
    done
    if [ -n "$request" ]; then
      for r in $(all_runs); do
        [ "$(read_file "$st/runs/$r/request" "")" = "$request" ] && run="$r"
      done
      if [ -z "$run" ]; then
        [ -d "$st/queue/$request" ] || refuse_start request_not_found 2
        write_atomic "$st/queue/$request/state" cancelled
        printf '{"aborted_request":"%s","converged":true,"tombstoned":true}\n' "$request"
        exit 0
      fi
    fi
    if [ -n "$run" ] && [ -d "$st/runs/$run" ]; then
      write_atomic "$st/runs/$run/desired" "aborted"
      if [ -f "$st/runs/$run/worker_pid" ]; then
        kill "$(cat "$st/runs/$run/worker_pid")" 2>/dev/null
      fi
    fi
    printf '{"aborted":"%s"}\n' "$run"
    exit 0
    ;;
  continue)
    ws=""; inspect=""; command=""; resolve=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --worktree) ws="$2"; shift 2 ;;
        --inspect-action) inspect="$2"; shift 2 ;;
        --command) command="$2"; shift 2 ;;
        --resolve-command) resolve="$2"; shift 2 ;;
        *) printf 'af: continue: unsupported argument\n' >&2; exit 2 ;;
      esac
    done
    run="${ws#int-}"
    d="$st/runs/$run"
    [ "$ws" != "$run" ] && [ -d "$d" ] || exit 2
    attempt=$(read_file "$d/attempt_n" 1)
    applied() {
      printf '{"state":"applied","receipt":{"command_id":"%s","result":{"kind":"takeover","attempt":%s}}}\n' "$1" "$(cat "$d/command-$1")"
    }
    if [ -n "$inspect" ]; then
      [ -f "$st/owner_after_inspect" ] && cp "$st/owner_after_inspect" "$d/owner_session"
      printf '{"action":{"run":"%s","head":"h%s","attempt":%s,"kind":"%s"}}\n' "$run" "$attempt" "$attempt" "$inspect"
      exit 0
    fi
    if [ -n "$resolve" ]; then
      if [ -f "$d/command-$resolve" ]; then applied "$resolve"; else printf '{"state":"not_started"}\n'; fi
      exit 0
    fi
    [ -f "$command" ] || exit 2
    id=$(sed 's/.*"command_id":"\([^"]*\)".*/\1/' "$command")
    if [ -f "$d/command-$id" ]; then applied "$id"; exit 0; fi
    if [ -n "${FAKE_AF_IN_SCOPE:-}" ]; then
      printf '{"state":"rejected"}\n'
      exit 2
    fi
    if [ -f "$st/take_over_answer" ]; then
      read -r rc state < "$st/take_over_answer"
      [ -f "$st/take_over_answer_keep" ] || rm -f "$st/take_over_answer"
      printf '{"state":"%s"}\n' "$state"
      exit "$rc"
    fi
    grep -q "\"attempt\":$attempt[,}]" "$command" || { printf '{"state":"superseded"}\n'; exit 2; }
    write_atomic "$d/attempt_n" "$((attempt + 1))"
    write_atomic "$d/command-$id" "$((attempt + 1))"
    rm -f "$d/owner_session"
    applied "$id"
    exit 0
    ;;
  scope)
    if [ "${1:-}" != exec ]; then
      printf 'af: unsupported scope command\n' >&2
      exit 2
    fi
    shift
    run=""; attempt=""; status_file=""; role=""; task=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --) shift; break ;;
        --run) run="$2"; shift 2 ;;
        --attempt) attempt="$2"; shift 2 ;;
        --status-file) status_file="$2"; shift 2 ;;
        --role) role="$2"; shift 2 ;;
        --task) task="$2"; shift 2 ;;
        --stdio|--status-fd) shift 2 ;;
        *) refuse_scope invalid_args 2 ;;
      esac
    done
    [ $# -gt 0 ] || refuse_scope invalid_args 2
    [ "$role" = worker ] || refuse_scope invalid_args 2
    if [ -f "$st/next_exit_before_status" ]; then
      rc=$(cat "$st/next_exit_before_status")
      rm -f "$st/next_exit_before_status"
      printf 'af: exited before status\n' >&2
      exit "$rc"
    fi
    if [ -f "$st/next_refusal" ]; then
      code=$(cat "$st/next_refusal")
      rm -f "$st/next_refusal"
      case "$code" in
        busy) refuse_scope busy 3 ;;
        no_scope) refuse_scope no_scope 78 ;;
        *) refuse_scope "$code" 2 ;;
      esac
    fi
    d="$st/runs/$run"
    if [ -z "$run" ] || [ ! -d "$d" ] || [ "$(read_file "$d/desired" live)" != live ]; then
      refuse_scope run_not_live 2
    fi
    if [ "$attempt" != "$(read_file "$d/attempt_n" 1)" ]; then
      refuse_scope stale_attempt 2
    fi
    if [ -n "$task" ] && [ "$task" != t1 ]; then
      refuse_scope stale_attempt 2
    fi
    mkdir "$d/lock" 2>/dev/null || refuse_scope already_running 2
    if [ -f "$st/admit_gate_dir" ]; then
      ag=$(cat "$st/admit_gate_dir")
      : > "$ag/waiting"
      while [ ! -f "$ag/release" ]; do sleep 0.01; done
      rm -f "$ag/waiting" "$ag/release"
    fi
    if [ -f "$st/admit_immediate_exit" ]; then
      rc=$(cat "$st/admit_immediate_exit")
      if [ -n "$status_file" ]; then
        write_atomic_line "$status_file" "$(printf '{"scope":"admitted","run":"%s","leaf":"worker-1","pid":%s}' "$run" "$$")"
      fi
      printf 'late admitted immediate exit\n' >&2
      rmdir "$d/lock" 2>/dev/null
      exit "$rc"
    fi
    gate="$d/admit.$$"
    child=""
    on_term() {
      printf 'TERM\n' >> "$d/signals"
      if [ ! -f "$st/supervisor_term_keeps_worker" ]; then
        [ -n "$child" ] && kill "$child" 2>/dev/null
      fi
      rm -f "$d/worker_pid" "$gate"
      rmdir "$d/lock" 2>/dev/null
      exit 143
    }
    trap on_term TERM
    wt=$(cat "$d/worktree")
    (while [ ! -f "$gate" ]; do sleep 0.01; done; cd "$wt" && FAKE_AF_IN_SCOPE=1 exec "$@") &
    child=$!
    write_atomic "$d/worker_pid" "$child"
    if [ "$(read_file "$d/desired" live)" != live ]; then
      kill "$child" 2>/dev/null
      wait "$child" 2>/dev/null
      rm -f "$d/worker_pid"
      rmdir "$d/lock" 2>/dev/null
      refuse_scope run_not_live 2
    fi
    if [ -n "$status_file" ]; then
      write_atomic_line "$status_file" "$(printf '{"scope":"admitted","run":"%s","leaf":"worker-1","pid":%s}' "$run" "$$")"
    fi
    : > "$gate"
    wait "$child"
    rc=$?
    rm -f "$d/worker_pid" "$gate"
    if [ "$rc" -eq 0 ]; then
      turns=$(( $(read_file "$d/turns" 0) + 1 ))
      write_atomic "$d/turns" "$turns"
      if [ "$(read_file "$d/desired" live)" = live ] && [ "$turns" -ge "$(read_file "$st/turns_to_done" 1)" ]; then
        write_atomic "$d/desired" "done"
      fi
    fi
    rmdir "$d/lock" 2>/dev/null
    exit "$rc"
    ;;
  *)
    printf 'af: unsupported command %s\n' "$cmd" >&2
    exit 2
    ;;
esac
