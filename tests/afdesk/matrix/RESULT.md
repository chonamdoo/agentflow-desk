# M0 Fault-Injection Matrix Results (K9)

Executed against `feat/afdesk-m0-parity-fixes` (`ff7f7175`) + `feat/afdesk-m0-k9-matrix` in Colima `afdesk-m0` (`systemd-run --user --scope`, `umask 022`).
Summary: **90/90 통과 (`33 run + 32 origin + 4 det S0..S3 + 21 disable D01..D21`), `0 미실행`, `0 실패`**; P6 `p6_harness_no_direct_writes() == (True, 'ok')`, `systemctl --user list-units --all "afdesk-*"` == `0 loaded units listed.`
Note on `X16 (a)` `origin`: per `#165` Option A, `CONTRACTS.md §13` single `ledger.corrupt_on_read` seam is shared with `control::read` (`control.rs:481`, used by K7 `test_start_request.py:866`), so `X16 (a)` stays `run`-column only (`--origin` dispatch path to `abort_cmd` is verified by `X16 (b)` and `X17` on both `run` and `origin`).

| X | 열 | 결과(통과/실패/미실행) | 걸린 시간(초) | 실패한 판정 | 비고 |
|---|---|---|---:|---|---|
| X1 | run | 통과 | 10.30 | - | abort.start:kill, abort.guard:kill -> no change -> second abort P1–P3 |
| X2 | run | 통과 | 4.26 | - | abort.intent_written:kill -> P1–P3 |
| X3 | run | 통과 | 12.81 | - | abort.frozen/killed/locked:kill -> P1–P3 |
| X4 | run | 통과 | 3.40 | - | abort.recorded:kill + pre_record_kill + P7 |
| X5 | run | 통과 | 4.27 | - | reconcile.killed:kill -> P1–P3 |
| X6 | run | 통과 | 4.31 | - | reconcile.claim:kill -> P1–P3 |
| X7 | run | 통과 | 4.28 | - | reconcile.residue:kill + --hold-index-lock -> P1–P3 |
| X8 (a) | run | 통과 | 4.24 | - | supervisor SIGKILL before abort -> P1–P3 |
| X8 (b) | run | 통과 | 3.37 | - | abort.frozen:hang + supervisor SIGKILL + SIGCONT -> P1–P3 |
| X11 | run | 통과 | 4.25 | - | --ignore-term --setsid-children 3 --nohup-child --chdir-child /tmp -> P1–P3 |
| X12 | run | 통과 | 14.85 | - | verify owner SIGKILL in-leaf & out-of-leaf -> P1–P3 |
| X13 | run | 통과 | 25.37 | - | reviewer & provision abort + owner SIGKILL -> P1–P3 |
| X15 (a) | run | 통과 | 9.40 | - | continue.locked:hang + lock_evidence -> rc0 + P1–P3 + P5 |
| X15 (b) | run | 통과 | 15.88 | - | AF_TEST_DISABLE=lock_evidence -> rc4 + P1a + P5(busy) -> SIGCONT -> P1–P3 |
| X16 (a) | run | 통과 | 5.52 | - | ledger.corrupt_on_read:fail -> P1a/P1b + aborted.json + abort_marker (run 전용: #165 Option A; control.rs:481 공용 seam) |
| X16 (b) | run | 통과 | 4.14 | - | strace openat EACCES -> rc4 + P1a -> reconcile -> P1–P3 |
| X17 | run | 통과 | 5.04 | - | strace renameat ENOSPC (-P ledger.jsonl) -> rc4 + P1a -> reconcile -> P1–P3 |
| X18 | run | 통과 | 4.23 | - | --silent --ignore-term -> P1–P3 |
| X19 | run | 통과 | 67.54 | - | post-abort 60s P4/P5 + af continue rc2 + live stimuli (att 0/1/2, concurrent 4 already_running verified, af work) |
| X23 | run | 통과 | 42.59 | - | 2x concurrent aborts, 10x -> single run.aborted + P1–P3 |
| X24 | run | 통과 | 3.72 | - | in-scope af abort -> call rc4 + P1–P3 |
| X26 | run | 통과 | 4.51 | - | orphan setsid reclaimed on new af scope exec |
| X27 | run | 통과 | 6.17 | - | outside continue provision killed without wake -> P1–P3 |
| X27 (b) | run | 통과 | 11.17 | - | control.checked:hang killed under lock without wake (#63) -> P1–P3 |
| X28 (a) | run | 통과 | 8.47 | - | guard-only (sup_watch disabled) & supervisor-only recovery -> P1–P3 |
| X28 (b) | run | 통과 | 5.72 | - | single follow-up af continue sweeps aborted run -> P1–P3 |
| X28 (b') | run | 통과 | 12.30 | - | sweep handover with stuck lock holder -> P1–P3 |
| X28 (c) | run | 통과 | 55.95 | - | M0-9: timer S19 + doctor limits + ABORTING pending_cleanup + 1x reconcile --all |
| X28 (d) | run | 통과 | 5.74 | - | stopped guard replaced on follow-up -> P1–P3 |
| X30 | run | 통과 | 9.29 | - | default build lock holder via strace flock SIGSTOP + /proc/locks + seam abort -> rc0 + P1–P3 |
| X42 | run | 통과 | 6.36 | - | stopped old sup -> normal already_running rc2 -> gate_live_sup attach -> SIGCONT old -> new worker survives |
| X43 | run | 통과 | 8.29 | - | strace -y fsync order + EIO -> rc4 + intent_durability + reconcile |
| X47 | run | 통과 | 23.91 | - | #65 DC-1a: 14 write verbs rc2 + 9 read verbs + scope error fail-closed + apply != Human |
| X14 | origin | 통과 | 19.31 | - | 4 pre-genesis faults + idempotent retry + #62 full 36-char UUID |
| X14 (b) | origin | 통과 | 63.48 | - | stopped starter + hook setsid child + 60s worktree absent |
| X25 | origin | 통과 | 4.17 | - | restart then cancel by origin -> cancelled request, run1 untouched |
| X1 | origin | 통과 | 10.32 | - | origin 열 통과 |
| X2 | origin | 통과 | 4.28 | - | origin 열 통과 |
| X3 | origin | 통과 | 12.93 | - | origin 열 통과 |
| X4 | origin | 통과 | 3.41 | - | origin 열 통과 |
| X5 | origin | 통과 | 4.30 | - | origin 열 통과 |
| X6 | origin | 통과 | 4.30 | - | origin 열 통과 |
| X7 | origin | 통과 | 4.31 | - | origin 열 통과 |
| X8 (a) | origin | 통과 | 4.23 | - | origin 열 통과 |
| X8 (b) | origin | 통과 | 3.36 | - | origin 열 통과 |
| X11 | origin | 통과 | 4.23 | - | origin 열 통과 |
| X12 | origin | 통과 | 14.85 | - | origin 열 통과 |
| X13 | origin | 통과 | 25.35 | - | origin 열 통과 |
| X15 (a) | origin | 통과 | 9.43 | - | origin 열 통과 |
| X15 (b) | origin | 통과 | 15.87 | - | origin 열 통과 |
| X16 (b) | origin | 통과 | 4.17 | - | origin 열 통과 |
| X17 | origin | 통과 | 5.05 | - | origin 열 통과 (strace -P ledger.jsonl) |
| X18 | origin | 통과 | 4.24 | - | origin 열 통과 |
| X19 | origin | 통과 | 67.53 | - | origin 열 통과 |
| X23 | origin | 통과 | 42.62 | - | origin 열 통과 |
| X24 | origin | 통과 | 3.73 | - | origin 열 통과 |
| X27 | origin | 통과 | 6.17 | - | origin 열 통과 |
| X27 (b) | origin | 통과 | 11.18 | - | origin 열 통과 |
| X28 (a) | origin | 통과 | 8.40 | - | origin 열 통과 |
| X28 (b) | origin | 통과 | 5.69 | - | origin 열 통과 |
| X28 (b') | origin | 통과 | 12.32 | - | origin 열 통과 |
| X28 (c) | origin | 통과 | 56.86 | - | origin 열 통과 |
| X28 (d) | origin | 통과 | 5.71 | - | origin 열 통과 |
| X30 | origin | 통과 | 9.33 | - | origin 열 통과 (strace flock SIGSTOP + /proc/locks) |
| X43 | origin | 통과 | 8.34 | - | origin 열 통과 |
| S0 | det | 통과 | 17.05 | - | cmp ledger.jsonl/control.jsonl 2x SAME |
| S1 | det | 통과 | 15.80 | - | cmp ledger.jsonl/control.jsonl 2x SAME |
| S2 | det | 통과 | 4.80 | - | cmp control.jsonl 2x SAME |
| S3 | det | 통과 | 17.23 | - | cmp ledger.jsonl/control.jsonl 2x SAME |
| D01 spawn_gate | disable | 통과 | 2.65 | - | X19 -> P4 실패 |
| D02 cgroup_kill | disable | 통과 | 3.53 | - | X8 (a) -> P1a 실패 |
| D03 sweep | disable | 통과 | 7.07 | - | X28 (b) -> P1–P3 실패 |
| D04 sweep_handover | disable | 통과 | 11.28 | - | X28 (b') -> P3 실패 |
| D05 control_leaf | disable | 통과 | 5.55 | - | X27 -> P1a 실패 |
| D06 run_scope_pin | disable | 통과 | 3.58 | - | K3 test_scope_pinned_to_run -> P1a 실패 |
| D07 sup_watch | disable | 통과 | 4.69 | - | X24 -> P1a 실패 |
| D08 intent,lock_evidence | disable | 통과 | 8.48 | - | X15 (b) 앞부분 -> rc4/P1a 실패 |
| D09 frozen_wait,pre_record_kill | disable | 통과 | 3.40 | - | X4 -> P7 실패 (frozen_wait,pre_record_kill 비활성화 시 fork at 확인) |
| D10 commit_gate | disable | 통과 | 5.99 | - | K6 done vs intent -> abort.intent 뒤 run.done 기록 |
| D11 gate_recheck | disable | 통과 | 2.51 | - | K3 test_gate_rechecks_intent_before_admit -> 자식 실행 |
| D12 relock_recheck | disable | 통과 | 2.78 | - | K5 test_stale_reconcile_does_not_kill_new_worker -> 새 워커 rep2[pid] 종료됨 |
| D13 landlock | disable | 통과 | 2.68 | - | K2 worker_cannot_migrate -> 쓰기 성공 |
| D14 guard_validity | disable | 통과 | 10.50 | - | X28 (d) -> P3 실패 |
| D15 empty_under_lock,lock_evidence | disable | 통과 | 16.75 | - | X27 (b) (#63) -> P1a/P2/P3 및 P1b 실패 |
| D16 gate_live_sup,sup_identity | disable | 통과 | 4.33 | - | X42 -> gate_live_sup/sup_identity 비활성화 시 구 감독자가 신규 워커 종료 |
| D17 start_scope | disable | 통과 | 7.62 | - | X14 (b) -> 훅 자식이 마커 재생성 |
| D18 intent_fsync | disable | 통과 | 3.48 | - | X43 -> cgroup.kill 전 fsync 없음 |
| D19 inleaf_no_sweep | disable | 통과 | 7.33 | - | K3 test_inscope_af_does_not_sweep -> in-leaf sweep 시도 (guard.started:hang cleanup 확인) |
| D20 pin_verb_guard | disable | 통과 | 4.66 | - | X47 -> in-leaf staging verb rc 0 통과 |
| D21 pin_verb_guard,apply_human_only | disable | 통과 | 11.36 | - | X47 -> in-leaf apply rc 0 통과 |
