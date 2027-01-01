# v1 참조 자산 (chonamdoo/agent-flow @ b421c9771eabb24482b78865cba163c17a382318)

읽기 전용 스냅샷. **수정하지 않는다.** v2 코드가 여기서 복사되지 않는다(AGENTS.md). 개발·리뷰·PR에서 "이 계약을 지킨다/바꾼다"를 말할 때 참조 경로로 쓴다.

| 경로 | 내용 | 쓰는 때 |
|---|---|---|
| `regression-ledger/ledger.md` | 회귀 원장 정본(MD). 영역별 "회귀 금지" 계약 + guard 테스트 node id | 모든 설계·구현·리뷰. 설계 §18이 이 원장을 대응시킨다 |
| `regression-ledger/bug-ledger.json` | 초기 조사 시점의 고정 원자료 | 원장 항목의 출처 확인 |
| `regression-ledger/guards-index.md` | 원장이 인용하는 guard 923개 → 테스트 정의 위치 | 같은 계약의 v2 guard를 쓰기 전에 원문 assertion 읽기 |
| `tests/` (97 파일) | 원장이 인용하는 guard 테스트 소스 | 위와 같음. v1 모듈에 의존하므로 실행 불가, 읽기용 |
| `pull-requests.md` | PR 368건(merged 335, 기준 포함 321) 인덱스 | "닫힌 PR의 worktree 수정" 추적. merged ≠ 기준 포함 |
| `issues.md` | 이슈 104건 인덱스 | 원장 항목·에픽 참조 |
| `AGENTS.md` | v1 Gotchas(경계 2규칙, lifecycle 면제, launcher 특권, leader drift 3조건) | 불변식의 원문 |
| `maintainer/verification-policy.md` | 변경 유형별 검증 범위, 회귀 대조 절차 | PR 검증 계획 |
| `maintainer/improvement-history-*.md` | 릴리스별 개선 기록·held-out 규칙 | 스킬 lifecycle(설계 §11) |
| `workflows/*.yaml`, `profiles/` | v1 phase 정의·profile 스키마 | 5단계 composition 변환, 6단계 migration |
| `templates/` | 리뷰 angle 템플릿 | multi_review 재사용 |
| `hooks/` | guard-host-worktree.sh, worktree-tripwire.py, record-command-run.py, comment-checker.py 등 | 설계가 재사용하는 hook 3종의 원문 |
| `skills/` (77) | v1 스킬 본문 | 5단계 registry·manifest 작성 |

## PR에서 참조하는 방법

1. 변경 영역을 고르고 `ledger.md`에서 해당 영역(`worktree-leader-isolation`, `hooks-host`, `approval-spec`, `cleanup-archive`, `installer`, `evidence-recording`, `gates`, `skills-prompt`, `review-independence`, `workflow-pin`)의 항목을 전부 읽는다.
2. 건드리는 계약마다 PR 본문에 `원장 #N — 유지|변경(사유)`를 적는다.
3. 유지하는 계약은 `guards-index.md`에서 원문 guard를 찾아 v2 `tests/`에 같은 의미의 테스트를 **먼저** 추가한다(RED) → 구현(GREEN).
4. 변경하는 계약은 설계 §18 표를 먼저 고친다.

## 하지 않을 것

- 이 디렉터리의 파일을 import·실행하지 않는다.
- 원장 항목을 지우지 않는다. 폐기할 계약은 v2 `docs/regression-ledger/`(생성 예정)에 "superseded by §N"으로 적는다.
