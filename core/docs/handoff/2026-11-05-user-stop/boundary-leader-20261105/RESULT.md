# 병렬 작업 중 leader 이탈 — 재현·결정·검증 (2026-11-05)

사용자 질문은 이것이었습니다. "병렬 작업 중 에이전트가 자기 worktree를 벗어나 leader에서 작업하는 문제가 v2에도 있는가?" 사용자가 정한 원칙은 "v2는 v1처럼 예외를 계속 추가하는 방식으로 leader 문제를 다루지 않는다"입니다.

이 작업은 이 세션(Claude Code)이 직접 구현하고 시험했습니다. 독립 리뷰는 하지 않았고, 추가 유료 모델도 호출하지 않았습니다.

## 1. 원자료 대조 — v1 원장 `worktree-leader-isolation` 32건
- 기계 대조표: [v1-leader-contract-map.json](v1-leader-contract-map.json). 항목마다 v1 계약 원문, v2 처분, 단계, guard, guard 실재 여부를 담았습니다.
- 30건은 v2 1a에서 "유지"이고 guard가 실제로 존재합니다.
- #91(병렬 다중 에이전트 worktree 격리)과 #144는 **3단계 행이며 guard가 아직 없습니다**. #91이 "각자 worktree에서 병렬 작업" 기능의 v1 계약입니다.
- 실행: 존재하는 guard 50개를 static release `f01791a`(= 이 브랜치의 제품 코드)로 돌렸습니다. **61 통과, 1 건너뜀**입니다.
  - 50개가 61개가 된 이유는 parametrize입니다.
  - 건너뜀 1개는 기존의 root 권한 필요 시험입니다.

## 2. 재현
- **사전 차단의 틈(실제 바이너리)**: bound 세션이 adapter 어휘 밖 도구(예: `mcp__filesystem__write_file`)로 leader 경로를 지정하면 PreToolUse guard가 rc 0으로 통과시켰습니다. 원인은 `hook.rs`에서 `ToolClass::Other`를 판정하지 않는 것입니다(`_ => None`).
  - Bash·Write·Edit·NotebookEdit로 leader에 쓰기, leader cwd에서 실행하는 Bash, `<leader>/.claude/worktrees` 아래 host worktree는 **원래부터 차단**됩니다.
  - 이 칸들은 `tests/test_boundary.py::test_parallel_subagents_and_host_worktrees_stay_inside_the_bound_worktree`로 고정했습니다.
- **사후 탐지(실제 `af start` run)**: leader의 tracked 수정, untracked 추가, tracked 삭제 모두 다음 `af continue`에서 `blocked: leader_status_drift`가 났습니다. 이 탐지는 어떤 채널로 바뀌었는지 묻지 않습니다.
  - 처음 탐침은 합성 ledger fixture(`bh.make_run`)로 했는데, 이 fixture에는 `start`가 쓰는 기준 `leader.observed`가 없습니다. 그래서 "탐지 안 됨"으로 보였고, 이 결과는 증거로 쓰지 않고 버렸습니다.
- **실제 host 캡처**: 미실행입니다. 중첩 `claude -p`(권한 우회 모드) 실행을 이 세션의 auto mode 분류기가 거부했고, 우회하지 않았습니다. 시험 payload는 문서화된 Claude hook 모양으로 만든 합성 payload입니다.

## 3. 결정 — 예외를 추가하지 않는다
- 처음에는 MCP 경로 휴리스틱을 넣었습니다(`a3a4bac`): 어휘 밖 도구의 경로 키와 절대 경로 문자열을 bound 세션에서 판정하는 방식입니다. RED→GREEN과 고장 변형 빌드까지는 했습니다.
- 그러나 이것은 도구가 늘 때마다 판정기에 예외를 덧붙이는 v1 방식이라 **철회했습니다**(`5b8e6ad`). 이 브랜치의 제품 코드는 `main-local`과 같습니다.
- 정본 §7.2에 기록한 층은 다음과 같습니다.
  - 1단계 보장: 채널 무관 관측. 어떤 도구로 leader가 바뀌든 다음 `continue`가 막습니다.
  - 사전 차단: 두 규칙과 adapter 어휘에만 적용하는 조기 경고입니다. 도구별 판정을 덧붙이지 않습니다.
  - 병렬 에이전트 격리: 3단계 managed worker(N1 Landlock profile)의 커널 강제입니다. host 세션 안의 도구별 판정으로 만들지 않습니다.
- guard: `tests/test_worktree.py::test_a_leader_change_through_any_channel_blocks_the_next_continue`(3가지 경우). 원장 #86의 guard에 추가했습니다.

## 4. 판정 능력
- 관측을 끈 변형(`continue`의 leader 측정 `wanted=false`)에서는 새 guard 3개가 **모두 실패**했습니다.
- 철회한 휴리스틱에서 만든 변형 3개(분기 제거, bound 조건 제거, 절대 경로 추출 제거)는 철회와 함께 대상 코드가 없어져 실행하지 않았습니다.

## 5. 남는 한계 (정본에 명시)
- PostToolUse tripwire는 셸 도구에서만 즉시 경고합니다. 다른 채널의 변화는 다음 셸 호출이나 `continue`에서 막힙니다.
- 막는 시점은 변화 **뒤**이고, af는 leader를 되돌리지 않습니다(v1 #97).
- unbound 세션은 판정 범위가 원래 쓰기 위치뿐입니다.

## 6. 검증
로컬 CI 결과는 이슈 #12 기록을 참고하세요. GitHub Actions는 2026-12-02 전에는 돌리지 않습니다.
