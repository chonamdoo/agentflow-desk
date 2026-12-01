# PR 초안 — 구현: 관리형 사용자 계층 스킬 (`feat/178-managed-user-skills-impl`)

## 제목

`feat(skill): 관리형 사용자 계층 스킬 구현 (설계 §32.x feat/178-managed-user-skills, v2.10.33)`

## 설계 참조 (§번호)

- `docs/design/agent-flow-v2-design.md` §32.x `feat/178-managed-user-skills` (1–15), §4.3 INV-8, §6, §11 R14, §13, §15, §16, §31
- 본 구현 브랜치 정정(`v2.10.33`): §32.x 3-9의 64 KiB 봉투 최소 path(1자리 size) 최대 파일 수 계산 `616` → `660` (유효 봉투 실측 확인)
- 근거 소유자 결정: `agentflow-desk` `docs/adr/0010-skills-over-mcp-central-distribution.md` §2.3–§2.6 (accepted 2026-12-01, 이슈 `chonamdoo/agentflow-desk#178`)

## 회귀 원장 (`docs/handoff/178-managed-user-skills/LEDGER.md` 참조)

- 원장 #4 — 유지
- 원장 #15 — 유지
- 원장 #64 — 유지 (원장이 인용하는 v1 guard는 kit metadata 절만 시험 — 서비스 입력 fail-closed 절은 신규 guard만)
- 원장 #87 — 유지 (유추: 복구 명령 목록에 `skill user *`는 없음)
- 원장 #89 — 유지 (의미 이관: 풀 수 없는 표지 없음)
- 원장 #100 — 유지
- 원장 #101 — 유지
- 원장 #109 — 유지
- 원장 #112 — 유지 (유추: 잠금 경합만 bounded 대기)
- 원장 #124 — 유지
- 원장 #125 — 유지
- 원장 #152 — 유지 (worker 쓰기 불가·linked worktree 무기록 부분만)
- 원장 #157 — 유지
- 원장 #161 — 유지
- 원장 #164 — 유지
- 원장 #166 — 유지
- 원장 #222 — 유지 (새 거부·새 CLI는 ADR-0010 소유자 결정에 속함; 사전 차단 규칙·lifecycle 면제 불변)
- 원장 #224 — 유지
- 원장 #354 — 유지

변경 항목 없음(설계 §18 표 수정 없음).

## 수락 확인 (Phase 2 실행 후 채움)

- `cargo build --release --locked`
- `AF_BIN=$PWD/target/release/af uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider tests/test_skill_user.py`
- `AF_BIN=$PWD/target/release/af uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider tests`
- `cargo test --locked`
- `cargo test -p af-sandbox --test worker_profile -- --ignored --exact a_landlocked_profile_cannot_write_the_user_skills_state_files`
- `cargo clippy --locked --all-targets -- -D warnings`
- `sh tools/lint-diff.sh origin/main..HEAD`
