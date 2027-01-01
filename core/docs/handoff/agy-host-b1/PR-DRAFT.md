# PR 초안 — 구현 P-b1: agy(Antigravity CLI) 1단계 host adapter·등록·fixture·conformance (`unmeasured`)

이 파일은 초안이다. PR을 열기 전 `AGENTS.md` 절대 규칙을 따른다: `gh api repos/chonamdoo/agentflow-core/actions/workflows --jq '.workflows[].state'`가 전부 `disabled_manually`인지 확인하고, 아니면 PR을 열지 않고 사람에게 묻는다(2026-12-02 전). 리뷰는 `REVIEW.md`의 `MAX_REVIEW_ROUNDS = 3`(초기 1회 + 재리뷰 2회)을 넘기지 않는다.

## 제목

`feat(agy): stage-1 agy host adapter, untracked group registration, documented fixtures and C01-C24 conformance row (P-b1, AGY_SPAWN_ENABLED=false)`

## 설계 정본 §번호 (v2.10.32, PR #239 병합됨)

- **§2·§3**: host 닫힌 enum에 `agy` 추가 (`{claude, codex, omp, pi, agy, generic}`)
- **§5**: `render.emitted.placement` 열거에 `system_message` 추가 (`af-host::caps::Placement`, `af-core::record::Placement`; 레코드 스키마·필드 불변)
- **§8.1·§31**: 빌드 상수 `AGY_SPAWN_ENABLED = false` 유지, `af start --provider agy` 및 `af run-tasks --provider agy` 거부(`claude|codex` 닫힌 집합 유지)
- **§8.2·§33.8**: `Host::Agy` capability 선언(`provides = {hook_events, post_tool_failure_event, local_registration_file, session_id, headless}`, `events.registered = {pre_tool}`, `events.declared = {pre_tool, post_tool, post_tool_failure, stop, session_start}`, `degraded_delta` = `pre_block` 제외 10항, `usage: null`, `reinject_on: []`, `REINJECT_ENABLED = false`), agy 어휘 정규화(중첩 `toolCall.{id,name,args}`, `CommandLine`/`Path`, `lastUserInput` 비수집), 결정 JSON 출력(PreToolUse `allow`/`deny`만, 무판정 경로에서도 JSON 응답, Stop 알림 규칙 `fullyIdle && !continuationActive`), `<checkout>/.agents/hooks.json`의 단일 이름 그룹 `agent-flow` 등록·병합·무결성 검증·제거 + `info/exclude`(`/.agents/hooks.json`), tracked/symlink 시 degraded 미등록, `doctor`의 trust 비접근 안내 및 Codex `.agents/skills` 공존 경고(`skill_export_visible_to: agy`, 차단 0)
- **§13·§16.2**: provider 쓰기 deny 목록(`HOST_CONFIG_NAMES`)에 `.gemini` 추가(`.agents` 포함; Linux Landlock + macOS Seatbelt 공용), agy trust/설정 파일(`trustedWorkspaces`, `antigravity-cli`, `gemini/config`) 읽기·쓰기 0, agy headless 누적 usage 차분(`usd: null`) 및 1단계 transcript usage `unobserved`
- **§33.15·§37**: 문서 예시 fixture 13종(`source: documented`, `tests/fixtures/host/conformance/agy/`), `assets/conformance.json` agy 행(`measured: false`, `last_verified_version: null`, 모든 `lh: unmeasured`, C01–C24 — 신규 C22 trust 게이트·C23 sandbox 안 af 쓰기·C24 취소 뒤 후손, C11 `none`/`not_applicable`, C05·C20 `degraded`)

## 주요 변경 요약

- `crates/af-host/src/{agy.rs, caps.rs, collect.rs, decision.rs, event.rs, lib.rs, usage.rs}`: `Host::Agy` (`KNOWN_HOSTS` 6-host), `AGY_SPAWN_ENABLED = false`, `REINJECT_ENABLED = false`, agy payload 정규화·결정 JSON·headless 오류/usage 수집·capability 선언
- `crates/af-install/src/{agy.rs, claude.rs, install.rs, lib.rs, status.rs, uninstall.rs}`: `--hosts agy`, `.agents/hooks.json`의 `agent-flow` 그룹 병합/검증/제거, `info/exclude`, tracked·symlink 거부(degraded), HOME/`~/.gemini` 쓰기 0
- `crates/af-cli/src/{conformance.rs, control.rs, doctor.rs, hook.rs, host.rs, kit.rs, main.rs, start.rs}`: agy hook 무판정 JSON fallback, Stop 알림 출력 연결, `doctor` trust 안내·`skill_export_visible_to: agy` 경고, `start` carry 안내, provider 닫힌 집합(`claude|codex`) 단위 guard
- `crates/af-core/src/record.rs`: `Placement::SystemMessage` 추가 및 직렬화·거부 단위 guard
- `crates/af-decl/src/conformance.rs`, `assets/conformance.json`, `tools/conformance-regen.py`: 6-host 및 C01–C24 스키마/레코드
- `crates/af-sandbox/src/protect.rs`: `HOST_CONFIG_NAMES`에 `.gemini` 추가 + Linux(`tests`) 및 cross-platform/macOS(`host_config_tests`) 단위 guard
- `tests/test_agy_host.py`(25개 블랙박스 guard), `tests/fixtures/host/conformance/agy/*.json`(13개), `tests/fixtures/host/conformance/{catalog,scenarios}.json`, 6-host 열거 갱신(`conformance_ld.py`, `sandbox_helpers.py`, `test_conformance.py`, `test_conformance_graphs.py`, `test_host_adapter.py`, `test_managed_worker.py`, `test_orchestrate.py`, `test_parallel.py`, `test_review.py`)
- `docs/handoff/agy-host/LEDGER.md`, `docs/handoff/agy-host-b1/PR-DRAFT.md`

## 회귀 원장 (`docs/handoff/agy-host/LEDGER.md` 참조)

```
원장 #295 — 유지(agy session available·degraded; matrix guard는 pre-block 열만 agy에 성립)
원장 #203 — 유지
원장 #195 — 유지(agy 도구 이름·matcher 앵커는 M-4·M-5 전까지 [추정])
원장 #319 — 유지(agy 어휘에만 CommandLine 단일 키 추가)
원장 #196 — 유지
원장 #326 — 유지(v2 대응표 처분은 변경 — 라우팅 전용 부분만 닿음)
원장 #291 — 유지
원장 #327 — 유지
원장 #181 — 유지(v2 대응표 처분은 변경 — 비결속 세션 교착 금지만 닿음)
원장 #102 — 유지
원장 #162 — 유지
원장 #223 — 유지(매핑 약함)
원장 #87 — 유지
원장 #88 — 유지
원장 #89 — 유지
원장 #42 — 유지
원장 #164 — 유지
원장 #44 — 유지
원장 #62 — 유지
원장 #197 — 유지(deny 목록 상수 확장)
원장 #321 — 유지
원장 #200 — 유지
원장 #228 — 유지
원장 #344 — 유지(agy pool 밖)
원장 #232 — 유지(agy pool 밖)
```

## 수락 명령 실행 결과 (macOS arm64)

- `cargo fmt --all --check` → **PASS** (exit 0)
- `cargo build --release --locked` → **PASS** (exit 0)
- `cargo clippy --locked --all-targets -- -D warnings` → **PASS** (0 warnings, exit 0)
- `cargo clippy -p af-cli --all-targets --locked --features test-seams -- -D warnings` → **PASS** (0 warnings, exit 0)
- `sh tools/lint-diff.sh --staged` & `sh tools/lint-diff.sh origin/main...HEAD` → **PASS** (exit 0; Rust-only, ADR-0001 주석 0)
- `cargo test --locked`:
  - `af-host`: **59 passed, 0 failed** (모든 `agy::tests`·`caps`·`collect`·`decision`·`event`·`usage` 통과)
  - `af-sandbox`: **50 passed, 0 failed, 4 ignored** (단위 40: `host_config_tests` 2건 포함 + `launch_admission` 7 + `new_session` 1 + `worker_profile` 2)
  - `af-decl`: **47 passed, 0 failed** (단위 43 + `staging` 4)
  - `af-core`: **182 passed, 0 failed** (`render_emitted_placement_accepts_system_message_and_nothing_unknown` 포함)
  - `af-install --lib agy::tests`: **4 passed, 0 failed** (전체 `af-install --lib`: 73 passed, 6 failed — `core-baseline` `31627745`와 동일한 macOS 기존 실패 6건)
  - `af-cli`: **529 passed, 0 failed, 1 ignored** (단위 `--test-threads=1` 518 + `core_kit_skills` 4 + `diag_e2e` 2 + `registry_cli` 3 + `s3_skip_when_playbooks` 2; 병렬 실행 시 `diag_tests::` 2건의 `FaultGuard` 전역 경합은 `origin/main` 기존 사항이며 `--test-threads=1`에서 15/15 통과)
  - 미수정 통과 크레이트: `af-boundary` 33, `af-evidence` 63 (단위 56 + `judge_golden` 2 + `proxy_props` 5), `af-review` 35 (단위 33 + `cr5_eval_harness` 2), `af-git --lib` 2 (모두 0 failed; `af-git --test task_git` 23건은 `core-baseline` `31627745` 기존 macOS 실패)
- `AF_BIN=$PWD/target/release/af uv run --python 3.13 --project tests --locked pytest -q -p no:cacheprovider`:
  - `tests/test_agy_host.py` + `tests/test_host_adapter.py` + `tests/test_codex_omp_adapters.py` + `tests/test_doctor.py` + `tests/test_evals_host_conformance.py` + `tests/test_lint_gates.py` + `tests/test_review.py::test_reviewer_pool_excludes_hosts_without_isolation_flags` → **271 passed, 0 failed**
  - `tests/test_hooks.py` → **ALL PASSED** (0 failed)
  - `tests/test_conformance.py` → **57 passed, 2 failed** (실패 2건 `test_ld_c18_claude_and_generic_runs_reach_done_with_one_projection`·`test_projection_negative_controls_change_the_projection`은 `install_helpers.py`의 `PATH=/usr/bin:/bin`이 macOS Apple `/usr/bin/python3` xcrun 스텁을 실행해 Seatbelt가 `libxcrun.dylib`를 차단하는 macOS 기존 환경 차이이며, `origin/main`과 동일)

## macOS 우선 전환 메모 (후속 agy P-b2 설계 개정 대상)

- **P-b1 코드에는 Linux 전용 경로가 없다**: `af-host`·`af-install`·`af-core`·`af-decl`·`af-cli` 전부 플랫폼 독립이며, `af-sandbox::protect::HOST_CONFIG_NAMES`(`.gemini`·`.agents` 포함)는 Linux Landlock과 macOS Seatbelt(`seatbelt::protected_paths`, `protect::check`) 모두에서 동작한다.
- **후속 agy P-b2를 macOS(MacBook)에서 지원하려면 설계 정본(`docs/design/agent-flow-v2-design.md`)의 아래 Linux 전용 가정을 먼저 개정해야 한다** (`AGY_SPAWN_ENABLED`는 설계 개정 전까지 `false` 유지):
  1. **§8.1 (407–408행)·§8.2 (437행)·§31 (1428–1433행)**: 3단계 ACP launcher를 "Linux 전용(Landlock ABI ≥ 6, PID namespace subreaper)"으로 한정한 문구와 "Mac은 1단계 session만" 제한을 macOS Seatbelt + `af-sandbox` supervisor(`pgrp`·`groups_macos`) 지원으로 확장 필요(동시에 기존 `af run-tasks`의 Linux Landlock ABI ≥ 6 전용 제한과의 정합 필요).
  2. **§8.1 취소·정지 (412행)**: Linux `pidfd` + PID namespace subreaper + `waitpid(-1, WNOHANG) == ECHILD` 기준에 대응하는 macOS `af-sandbox::supervise` / `groups_macos` 프로세스 그룹 종료 검증 절차 명시 필요.
  3. **§8.1 HOME 예외·자격 증명 (415행)**: Linux Landlock 규칙 및 `DBUS_SESSION_BUS_ADDRESS` 비전달(file-only) 조건에 대응하는 macOS Seatbelt SBPL 규칙(`~/.gemini` 읽기/상태 디렉터리 쓰기/`config/**`·`settings.json` 읽기 전용)과 macOS Keychain 대 file-only 자격 증명 동작 정의 필요.
  4. **§33.15 측정 장소 규칙 (2882·2897–2898행)**: M-11·M-12·M-13(및 3단계 판정용 M-6·M-7·M-16)의 "Linux에서만 인정" 제한을 macOS(MacBook) 측정 허용으로 개정 필요.
