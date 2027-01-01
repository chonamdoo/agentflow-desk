# Codex deep research 프롬프트 — leader(main checkout) 격리

아래 블록을 Codex 클라우드 작업의 첫 메시지로 붙여 넣는다.

```text
[Deep research — agentFlow v2 leader(main checkout) 격리 문제]

대상 저장소: chonamdoo/agentFlow (Rust v2). 추적 이슈: #12.
이 작업은 조사·기록 전용이다. 제품 코드를 바꾸지 말고, main 병합·배포를 하지 말고, GitHub CI를 돌리지 마(2026-12-02 전 금지). 자격 증명·토큰을 파일·로그에 넣지 마.

## 배경 (먼저 원문으로 확인할 것)
- 문제: 병렬 작업 중 코딩 에이전트가 할당된 git worktree를 벗어나 사용자의 main checkout(agentFlow 용어로 leader)에 쓴다.
- agentFlow v1은 hook 패턴 판정에 예외를 계속 추가하는 방식으로 대응했고, 회귀 원장 `worktree-leader-isolation`에 32건이 쌓였다(`references/v1@b421c977/regression-ledger/ledger.md`).
- v2 정본(`docs/design/agent-flow-v2-design.md` §7.2·§9·§7.1a)의 구조:
  - 사전 차단은 두 규칙(보호 경로 리터럴, 파괴 명령 도달)뿐이다.
  - 1단계 대화형 세션의 보장은 채널 무관 사후 탐지(`leader.observed` → `leader_status_drift`)다.
  - 3단계 병렬 worker는 커널 sandbox(N1 managed-worker profile, Landlock/Seatbelt)를 쓴다.
- 재현 기록(이슈 #12, `docs/handoff/2026-11-05-user-stop/boundary-leader-20261105/`):
  - MCP 같은 어휘 밖 도구의 leader 쓰기는 사전 차단을 통과한다.
  - 다음 `af continue`가 채널과 무관하게 `leader_status_drift`로 막는다.
  - 도구별 경로 휴리스틱은 예외 추가라서 철회했다.
- 사용자 원칙: v2는 v1처럼 예외를 계속 추가하는 방식으로 leader 문제를 다루지 않는다.

## 질문
1. 오픈소스 코딩 에이전트와 병렬 에이전트 도구는 "할당된 작업공간 밖(main checkout) 쓰기"를 어디서 막는가? 최종 관문을 기준으로 분류하라.
   - 프롬프트 지시 / hook·패턴 판정 / 권한 규칙 / OS sandbox(Landlock·Seatbelt·bubblewrap·seccomp) / 컨테이너·VM / 별도 clone / 사후 diff·게이트
2. 각 방식은 실제로 어떻게 뚫렸는가? 다음 유형별로 사고 원문을 모아라.
   - (a) worktree 이탈 쓰기
   - (b) 병렬 에이전트 간 파일·브랜치·index 오염
   - (c) MCP·플러그인·하위 프로세스 등 도구 채널 우회
   - (d) 과차단
3. 패턴·예외 기반 구현에서 예외와 bypass 수정은 시간이 지나며 늘었는가? 수치로 보여라.
4. 위 결과를 근거로, agentFlow v2의 세 층 구조(두 규칙 사전 차단, 채널 무관 사후 탐지, 3단계 커널 sandbox)에서 빠진 것이 있는가? "예외를 추가하라"는 답은 근거로 쓰지 마. 구조 수준의 결론만 내라.

## 조사 대상 (최소 범위, 더 찾으면 추가)
- 에이전트: anthropics/claude-code(이슈·권한 규칙·sandbox·hooks 문서), openai/codex(linux-sandbox, Landlock/seccomp, Seatbelt 정책 소스), All-Hands-AI/OpenHands(runtime 격리), Aider-AI/aider, cline/cline, RooCodeInc/Roo-Code, block/goose, continuedev/continue, SWE-agent/SWE-agent, can1357/oh-my-pi
- 병렬·worktree 오케스트레이터: smtg-ai/claude-squad, stravu/crystal, BloopAI/vibe-kanban, dagger/container-use, imbue-ai/sculptor, devflowinc/uzi, Cursor background agents·worktree 문서, cursor/plugins의 pstack(poteto-mode·swarm), gitbutlerapp/gitbutler
- OS 원문: Linux Landlock 문서와 ABI 이력(특히 chmod·utimes 미중재), containers/bubblewrap, macOS sandbox-exec·Seatbelt 규칙 사례
- 보안 권고: 위 저장소들의 GHSA·CVE 중 sandbox·경로·작업공간 탈출 관련

## 방법
- 원문만 근거로 쓴다: 이슈·PR·commit diff·GHSA, 그리고 고정 SHA의 소스 파일:줄. 블로그·요약은 원문을 찾는 실마리로만 쓴다.
- 검색: `gh search issues|prs|code`, Advisory DB, 기간 지정. 찾은 이슈의 참조를 따라간다(snowball). 쓴 검색어는 모두 남긴다.
- 증거 표 열: 도구 | 고장 유형(a–d) | 최종 관문 | 사건 또는 구현 | 원문 링크 | SHA·파일:줄 | 인용 1–2줄 | maintainer 확인 여부 | 결론
- 시계열: 패턴 기반 구현 2개 이상에 대해, 경로 판정 코드를 바꾼 commit과 bypass 수정 PR 수를 분기별로 센다(`git log -S`, `git log -- <file>`).
- 재현: 일회용 컨테이너에서 핵심 주장 2–3개를 스크립트로 돌린다.
  - 예: Codex Linux sandbox 안에서 MCP 서버 자식 프로세스가 workspace 밖에 쓸 수 있는가
  - 예: Landlock 아래에서 chmod가 허용되는가
  - 명령·출력·커널 버전·ABI를 원시로 남긴다. 실행하지 못한 것은 "미재현"으로 둔다.
- 반례: "이 방식이면 문제없다"는 주장마다 반대 증거를 같은 강도로 찾는다. 찾지 못했으면 검색 범위와 함께 "반례 미발견"으로 적는다.

## 결과물
- 브랜치 `research/leader-isolation-20261105`(main에서 분기)에 `docs/research/leader-isolation-2026-11.md`(한국어) 하나와 재현 스크립트·원시 로그 폴더를 커밋하고 push한다. PR·병합은 하지 않는다.
- 문서 구성:
  1. 문제 정의와 고장 유형 (a)–(d)
  2. 강제 지점 분류표
  3. 증거 표
  4. 예외 증가 시계열
  5. 재현 결과
  6. 반례 검색 결과
  7. agentFlow v2 세 층 구조에 대한 결론: 유지 / 보완(구조 수준만) / 근거 부족
  8. 결론을 뒤집을 관측
  9. 미확인 목록
- 이슈 #12에 댓글 하나로 요약과 문서 링크를 남긴다.
- 확인한 사실, 원문 해석, 추정을 표시로 구분한다. 원문을 찾지 못한 주장은 결론에 쓰지 마.
```
