# agentFlow (v2)

결정론적 제어기 · 격리 작업 공간 · 플러그형 워크플로. [agent-flow](https://github.com/chonamdoo/agent-flow) v1의 재설계이며, v1은 `chonamdoo/agent-flow#409` 실험이 끝날 때까지 그대로 둔다.

- 설계: [docs/design/agent-flow-v2-design.md](docs/design/agent-flow-v2-design.md)
- 원본 에픽(사본): [docs/epic/origin-agent-flow-468.md](docs/epic/origin-agent-flow-468.md)
- 적대적 리뷰 12건: [docs/reviews/](docs/reviews/)
- 실험 중간 결과: [docs/references/](docs/references/)
- v1 참조 자산(회귀 원장·guard 923개·PR/이슈 인덱스·workflows·hooks·skills, b421c977 고정): [references/v1@b421c977/](references/v1@b421c977/)

## 원칙 (설계 §1)

1. 전이는 fact로 계산한다 — `next(ledger, policy)`는 순수 함수. gate 입력은 harness/profile이 고정한 것만.
2. 단일 writer — 제어기만 ledger를 쓴다. host 세션은 제어기가 아니다.
3. ledger만으로 재진입 — 프롬프트는 `render(ledger, step)`.
4. leader는 읽기 전용 — merge는 integration worktree에서 제어기만.
5. fail-closed, 단 복구 명령은 항상 통과. 사전 차단은 두 규칙만.
6. 측정 없이는 기본값이 아니다 — `#409` harness를 통과한 composition·skill만 `default`.
7. arm과 제품은 같은 코드.

## 상태

구현·검증 진행 중이다. #74의 승인·takeover 단일 action receipt와 로컬 검증 범위는 [구현 후속 기록](docs/reviews/issue74-redelivery-2026-11-04/COMMAND_IMPLEMENTATION.md)을 따른다. 이 경계의 검증을 전체 제품·managed 실행·배포 완료로 취급하지 않는다.

## 개발 환경

Linux 컨테이너(Python 3.12, git ≥ 2.45, `unshare` 가능). 로컬 macOS는 2순위. 비용 ledger는 1단계부터 켠다(설계 §16.2).

## 라이선스

MIT (v1과 동일).
