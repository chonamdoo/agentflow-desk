# Codex 클라우드 시작 프롬프트 — agentFlow v2 다음 작업

아래 블록을 Codex 클라우드 작업의 첫 메시지로 붙여 넣는다. 자격 증명은 이 파일에 넣지 않으며, Codex 환경의 정상 로그인으로 처리한다.

```text
[agentFlow v2 이어받기 — managed worker CLI 연결(3단계 첫 단위)]

대상: chonamdoo/agentFlow (Rust v2). 추적 이슈는 #12 하나다. v1 chonamdoo/agent-flow에서는 개발하지 않는다.
시작 브랜치: main. main에는 아래 1)·2)가 병합돼 있다.

0) 먼저 읽을 것
- AGENTS.md(특히 "재개 갱신"), CLAUDE.md
- docs/handoff/2026-11-05-user-stop/n1-resume-20261105/RESULT.md, CONTRACT.md
- docs/handoff/2026-11-05-user-stop/boundary-leader-20261105/RESULT.md, v1-leader-contract-map.json
- 정본 docs/design/agent-flow-v2-design.md: §7.1a, §7.2(특히 "도구 채널과 leader 보호의 층", "등록 모양과 관측 실패", "worker 메타데이터 도달"), §9, §20.3의 3단계 행
- 이슈 #12의 최신 댓글 3개

1) 이미 끝난 것(다시 하지 말 것)
- N1 연결 전 조건(R1·R2·U1·R3·R4·R5·F9)은 Linux 실측(Landlock ABI 7) 기준으로 충족했다.
- leader 보호의 층 결정(2026-11-05):
  - 1단계 보장은 채널 무관 관측이다(leader 변화 → 다음 continue가 leader_status_drift).
  - 사전 차단은 두 규칙과 adapter 어휘만 판정한다.
  - 도구별 예외는 추가하지 않는다. MCP 경로 휴리스틱은 시도했다가 철회했다.

2) 이번 작업: managed worker를 CLI에 연결하는 3단계 첫 단위
- 목적: 병렬 에이전트가 각자 task worktree에서 일하되, leader·sibling·runtime 쓰기는 커널(N1 managed-worker profile)이 막는다.
  - v1 원장 #91 계약: "worker의 쓰기와 git discovery는 검증된 자기 linked worktree에만 닿아야 하고, leader 식별이나 git 상태를 증명할 수 없으면 진행하지 않아야 하며, 미머지·미커밋 worktree는 정리하지 않아야 한다."
  - 이 계약의 v2 guard `tests/test_worktree.py::test_worker_writes_and_git_discovery_confined_to_own_workspace`와 `tests/test_cleanup.py::test_unmerged_or_uncommitted_workspace_is_never_removed`는 아직 없다.
- 순서(AGENTS.md 규칙):
  1. 정본 §7.1a·§20.3에 CLI 연결 설계를 먼저 확정한다. 다룰 것: 명령 표면, ledger 레코드, stop·collection·adoption 경계, INV-4·INV-7.
  2. 회귀 원장을 대조한다(#91, #144, #314, #140, #371).
  3. 위 guard를 실제 af 바이너리 black-box pytest로 RED로 쓴다.
  4. 최소 구현한다.
  5. GREEN을 확인한다.
  6. 고장 변형이 의도한 시험만 실패시키는지 확인한다.
- 지킬 것:
  - 사전 차단 규칙은 두 개를 넘기지 않는다. 도구별·명령별 예외 표를 만들지 않는다.
  - host 세션 안의 판정으로 병렬 격리를 만들지 않는다. 격리는 커널이 한다.
  - PID·start·boot만으로 다른 PID namespace나 후손의 완전 종료를 추정하지 않는다. SIGKILL을 전원 상실 시험이라고 부르지 않는다.
  - Landlock 미지원·ENOSYS·skip·환경 실패를 통과로 세지 않는다.
  - pytest는 고유한 --basetemp로 돌린다.

3) 검증과 병합
- 로컬 CI는 `sh tools/local-ci.sh`다. GitHub Actions는 2026-12-02 전에는 돌리지 않는다.
- 알려진 환경 차이:
  - root로 실행하면 `task_git::object_info_is_bounded_and_unreadable_info_fails_closed`가 실패한다(mode 000이 root에 무효). 비root에서는 통과한다.
  - 비root PATH에 uv가 없으면 provisioning 시험 3개, /root/.gradle 권한이 없으면 opt-in JDK 시험 1개가 실패한다.
  - schema 필드 분류 guard 1개는 기준 62d3에서도 실패한다.
  - 이 5개는 기준 62d3에서도 같게 실패하며, 통과로 세지 않는다.
- 로컬 CI가 기준과 같은 실패 집합이면 main에 병합한다.
- 이슈 #12 댓글 하나에 다음을 기록한다: 실제 사용 모델, SHA, 실행 명령, RED/GREEN, 변형 결과, 미측정 항목, 다음 작업.

4) 하지 말 것
- 자격 증명·구독 로그인·결제 설정을 바꾸거나 Git·로그에 넣지 않는다.
- Stage C v2의 동결 바이너리·핀·결과를 바꾸지 않는다.
- Mac 실기기 시험은 사용자가 마지막에 한다.
- 추가 유료 모델이나 독립 리뷰는 사용자가 요청할 때만 쓴다. 수행하지 않은 리뷰를 수행했다고 적지 않는다.
```

## 별도 조사 작업(선택)

leader 격리 문제를 다른 오픈소스 에이전트들과 비교하는 deep research 프롬프트는 [CODEX_RESEARCH_PROMPT.md](CODEX_RESEARCH_PROMPT.md)에 있다. 조사·기록 전용이며 위 개발 작업과 독립이다.
