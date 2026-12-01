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

## 수락 확인 (macOS arm64, `cargo clean -p af-install -p af-cli` + `--release` 후 재빌드 검증)

- `cargo build --release --locked` → PASS (exit 0)
- `cargo fmt --all --check` → PASS (exit 0)
- `cargo clippy --locked --all-targets -- -D warnings` → PASS (0 warnings, exit 0)
- `cargo clippy -p af-cli --all-targets --locked --features test-seams -- -D warnings` → PASS (0 warnings, exit 0)
- `cargo deny check` → PASS (`advisories ok, bans ok, licenses ok, sources ok`; `ed25519-compact =2.6.1` 확인)
- `sh tools/lint-diff.sh --staged` 및 `sh tools/lint-diff.sh origin/main..HEAD` → PASS (exit 0)
- `cargo test --locked`:
  - 변경·관련 크레이트:
    - `af-install --lib skill_release`: **9 passed, 0 failed**
    - `af-install --lib user_skills`: **13 passed, 0 failed**
    - `af-cli` (기본): **531 passed, 0 failed, 1 ignored** (`af` unit 520 + `core_kit_skills` 4 + `diag_e2e` 2 + `registry_cli` 3 + `s3_skip_when_playbooks` 2)
    - `af-sandbox`: **50 passed, 0 failed, 5 ignored** (`af_sandbox` 38 + `launch_admission` 7 + `new_session` 1 + `worker_profile` 4, `a_profile_names_no_writable_rule_over_the_user_skills_state_files` 포함)
  - 비변경 통과 크레이트: `af-boundary` 33, `af-core` 181, `af-decl` 47, `af-evidence` 63, `af-git --lib` 2, `af-host` 44, `af-review` 35 (0 failed)
  - 기존 macOS 베이스라인 실패(`origin/main` `31627745` 동일, 본 브랜치 미변경): `af-install --lib` 6건(`install::tests::every_*` 4·`uninstall::tests::every_*` 2 — 비-Linux `probe_install_location` exit 127), `af-git` 35건(`task_git` 23·`task_journal` 6·`task_launch` 6 — `Os { code: 20, kind: NotADirectory }`), `af-sandbox --test worker_profile -- --ignored --exact a_landlocked_profile_cannot_write_the_user_skills_state_files`(`verify`·`reviewer` 통과, `managed-worker` macOS Seatbelt `SIGABRT`는 기존 `managed_worker_profile_confines_private_data_and_owner_first`와 동일).
- `AF_BIN=$PWD/target/release/af AF_SEAM_BIN=<test-seams release af> uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider tests/test_skill_user.py` → **29 passed, 0 failed**
- 관련 회귀 pytest(동일 바이너리):
  - `test_skill_apply.py` **23/23**, `test_skill_bundle_add.py` **23/23**, `test_skill_bundle_add_review.py` **3/3**, `test_skill_index.py` **6/6**, `test_skill_sources.py` **19/19**, `test_lint_gates.py` **156/156**, `test_package.py` **17/17** 전부 PASS
  - `LEDGER.md` 관련 가드(`test_install.py` 5건·`test_boundary.py` 2건·`test_cli_lifecycle.py` 1건·`test_recovery_matrix.py` 1건·`test_composition.py` 1건·`test_worktree.py::test_creation_refuses_symlinked_or_shared_write_state_root`) 전부 PASS
  - 기존 macOS/main 베이스라인 실패(본 브랜치 무관): `test_skills.py` 1/19(`assets/skills/` 18개), `test_skill_attach.py` 2/27(`.lock.anchor`·`diagnostics/..meta.json.tmp`), `test_uninstall.py` 3/20(`stat -c`·APFS `.Codex`·`control.lock`)
