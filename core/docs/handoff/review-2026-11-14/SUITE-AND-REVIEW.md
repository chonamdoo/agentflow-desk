# PR 132 head 전체 시험 + 병합 4건 검토 (2026-11-14)

- 대상: `chonamdoo/agentFlow` `claude/final-design-review-cgmhu6` head `6453c9d727c6f07194816ecf14ce15a71f76003c`(PR 132, 보류·병합 안 함).
- 실행: 로컬 Linux x86_64(커널 6.18, 4코어, **root**로 실행), Rust 1.97.0, Python 3.13.18(uv 잠긴 `tests/` 환경). GitHub CI는 쓰지 않았다(2026-12-02 전 규칙).
- 검토자: Opus(high). 제품 코드는 바꾸지 않았다. 결함 수정은 이후 Sonnet-medium 에이전트 몫이다.
- 자격 증명·토큰·환경 덤프는 이 문서와 로그에 없다.

## 결론

- **blocking 1건(F1)**: `tests/test_composition_schema.py`가 잠금 파일에 없는 `jsonschema`를 import한다. 그래서 `uv run --locked pytest -q`(local-ci `pytest` 잡과 ci.yml pytest 3잡)는 **수집 단계에서 중단되어 시험 0개로 실패**한다. 파일 단위로 돌리면 나머지 101개 파일은 영향이 없다.
- 그 밖의 실패는 모두 환경 원인이다. 하나는 이미 알려진 긴 temp 경로(`test_sandbox_hardening` 1건)이고, 다른 하나는 root 실행 때문인 `af-git` 단위 시험 1건(mode 000 디렉터리를 root는 읽는다)이다.
- 검토(Part B): blocking 1(F1), should-fix 4(F2–F5), nit 3(F6–F8).

## Part A — 전체 시험

### A1. Rust

| 단계 | 명령 | 결과 |
|---|---|---|
| fmt | `cargo fmt --all --check` | pass |
| clippy | `cargo clippy --workspace --all-targets --locked -- -D warnings`(local-ci `rust` 잡; 지시의 `--workspace`보다 넓음) | pass(경고 0) |
| test | `cargo test --workspace --locked --no-fail-fast` | 테스트 바이너리 17개 + doc-test 9개: **496 pass / 1 fail / 5 ignored** |

- 실패 1건(환경, root): `af-git` `tests/task_git.rs::object_info_is_bounded_and_unreadable_info_fails_closed` — `crates/af-git/tests/task_git.rs:800` `assertion failed: result.is_err()`. 시험은 `.git/objects/info`를 mode 000으로 만들고 읽기 실패를 기대한다. 이 환경은 uid 0이라 읽기가 성공한다. pytest의 같은 종류 guard는 root에서 스스로 skip한다(`test_managed_task_relay.py:252` "mode 000 does not deny root"). 이 Rust 시험에는 그 skip이 없다. 마지막 변경은 `3acc637`이고, 검토 대상 4건과 무관하다. **기대 목록 밖이지만 결함이 아니라 환경 원인이다.** 비root CI 러너에서는 통과할 것으로 본다(미확인). 이 시험에도 root skip을 두는 것은 별건 nit이다.
- local-ci `rust` 잡은 `cargo test`가 첫 실패 바이너리에서 멈춘다. 그래서 `--no-fail-fast`로 다시 돌려 나머지를 확인했다. 새 단위 시험 `skill_cmd::tests::add_takes_several_subjects_of_one_form`, `verify::tests::in_flight_can_leave_out_the_callers_own_job`, `frontmatter::tests::{lists_read_in_flow_and_block_form, an_unindented_block_list_is_the_value_of_the_key_above, quotes_protect_commas_and_hashes_in_list_items}`는 모두 통과했다.

### A2. CLI 빌드

- `sh tools/local-ci.sh build-linux-x64` → pass(165 s): `cargo build --release --locked --target x86_64-unknown-linux-musl`, `tools/check-release-binary.sh` 통과, static-pie, 8,692,512 B.
- pytest의 `AF_BIN` = `target/x86_64-unknown-linux-musl/release/af`(절대 경로).

### A3. pytest — 파일 단위

방식은 다음과 같다. `AF_BIN=<위 바이너리> uv run --project tests --locked pytest -q -p no:cacheprovider -rfEs --basetemp <파일별 디렉터리> <파일>`. 각 파일이 끝나면 basetemp를 지웠다. 두 파일씩 병렬로 돌렸다(`xargs -P 2`). 파일은 102개다: `tests/test_*.py` 97개와 하위 디렉터리 5개(`concurrency/test_concurrency_index.py`·`test_t3_kill_seam.py`·`test_t6_four_int_ws.py`, `recovery/test_provider_recovery.py`·`test_recovery_matrix.py`; 2026-11-14 정정 — 처음 판은 하위 디렉터리에 시험이 없다고 잘못 적었다). basetemp는 세션 scratchpad 아래의 긴 경로이고, 그래서 아래 알려진 실패가 재현됐다.

**합계: 102개 파일, 2,319 pass / 1 fail / 4 skip / 수집 오류 1(파일 1개 전체)**

실패·오류(첫 오류):

| 파일 | 분류 | 첫 오류 |
|---|---|---|
| `test_composition_schema.py` | **결함(F1)** | 수집 오류 `ModuleNotFoundError: No module named 'jsonschema'`(`tests/test_composition_schema.py:20`). 따로 `--with jsonschema`로 돌리면 10 passed(31 s). 시험 내용은 맞고 의존성 선언만 빠졌다 |
| `test_sandbox_hardening.py` | 알려진 환경 실패 | `test_unix_socket_by_pathname_is_not_mediated` — `OSError: AF_UNIX path too long`(긴 basetemp) |

알려진 환경 실패 목록과의 대조:
- `test_sandbox_hardening` 1건: 예상대로 실패했다.
- `test_dev_config` 2건(stripped release 바이너리 필요): **이번에는 통과**(38 passed). musl release 산출물이 stripped라 조건이 맞은 것으로 본다.

skip(모두 환경 사유, 시험 자신의 판정):
- `test_hooks.py:761` — root는 mode-000 파일을 읽는다(af-boundary 단위 시험이 덮음)
- `test_managed_task_relay.py:252` ×2 — mode 000이 root를 막지 않는다
- `test_verify_jvm.py:839` — `/opt/android-sdk` 없음

중요: 파일 단위가 아니라 **스위트 한 번**(`pytest -q`, local-ci·ci.yml 방식)으로 돌리면 F1 때문에 `Interrupted: 1 error during collection`(2,324 collected)으로 끝나고 시험이 하나도 돌지 않는다. 그래서 local-ci `pytest` 잡은 이 head에서 fail이다(위 표는 파일 단위 결과).

파일별 결과:

| 파일 | 결과 | 요약 | 시간 |
|---|---|---|---|
| `test_approval` | pass | 19 passed | 8s |
| `test_boundary_attacks` | pass | 36 passed | 11s |
| `test_boundary` | pass | 74 passed | 21s |
| `test_budget_admission` | pass | 18 passed | 17s |
| `test_budget_recovery` | pass | 24 passed | 31s |
| `test_bugfix_test_first` | pass | 3 passed | 4s |
| `test_ci_policy` | pass | 25 passed | 2s |
| `test_cleanup` | pass | 3 passed | 2s |
| `test_cli_lifecycle` | pass | 46 passed | 44s |
| `test_cli` | pass | 14 passed | 2s |
| `test_codex_omp_adapters` | pass | 18 passed | 7s |
| `test_command_receipts` | pass | 30 passed | 13s |
| `test_composition_schema` | **fail** | 1 error | 1s |
| `test_composition` | pass | 119 passed | 14s |
| `test_concurrency_index` | pass | 1 passed | 1s |
| `test_concurrent_runs` | pass | 1 passed | 7s |
| `test_conformance` | pass | 53 passed | 24s |
| `test_cost_report` | pass | 27 passed | 7s |
| `test_cost` | pass | 16 passed | 5s |
| `test_decl_robustness` | pass | 42 passed | 4s |
| `test_dev_config` | pass | 38 passed | 1s |
| `test_doctor` | pass | 18 passed | 8s |
| `test_evals_host_conformance` | pass | 7 passed | 2s |
| `test_evals_midrun` | pass | 4 passed | 2s |
| `test_evals_multi` | pass | 5 passed | 3s |
| `test_evidence` | pass | 17 passed | 12s |
| `test_export` | pass | 10 passed | 4s |
| `test_fanout_revision` | pass | 3 passed | 15s |
| `test_figure_out` | pass | 10 passed | 7s |
| `test_hooks` | pass | 87 passed, 1 skipped | 11s |
| `test_host_adapter` | pass | 42 passed | 1s |
| `test_input_integrity` | pass | 20 passed | 7s |
| `test_install_integrity` | pass | 44 passed | 15s |
| `test_install` | pass | 91 passed | 31s |
| `test_installer_script` | pass | 13 passed | 18s |
| `test_leader_ff` | pass | 3 passed | 7s |
| `test_leader_protected_set` | pass | 1 passed | 2s |
| `test_ledger` | pass | 108 passed | 52s |
| `test_managed_task_relay` | pass | 23 passed, 2 skipped | 10s |
| `test_managed_worker` | pass | 20 passed | 17s |
| `test_midrun` | pass | 24 passed | 10s |
| `test_observability` | pass | 11 passed | 12s |
| `test_orchestrate` | pass | 18 passed | 138s |
| `test_package` | pass | 22 passed | 7s |
| `test_parallel` | pass | 27 passed | 73s |
| `test_plan` | pass | 9 passed | 6s |
| `test_profile_yaml` | pass | 70 passed | 9s |
| `test_prompt_context` | pass | 6 passed | 4s |
| `test_provider_recovery` | pass | 3 passed | 4s |
| `test_recovery_matrix` | pass | 25 passed | 7s |
| `test_refactor_contract` | pass | 5 passed | 7s |
| `test_registration_shared` | pass | 13 passed | 4s |
| `test_release` | pass | 25 passed | 10s |
| `test_render` | pass | 33 passed | 15s |
| `test_review_loop` | pass | 26 passed | 18s |
| `test_review_session_auth` | pass | 5 passed | 8s |
| `test_review` | pass | 137 passed | 97s |
| `test_reviewer_error_excerpt` | pass | 6 passed | 8s |
| `test_reviewer_reads` | pass | 5 passed | 5s |
| `test_revision` | pass | 13 passed | 10s |
| `test_rework_delivery` | pass | 15 passed | 16s |
| `test_rework_reasons` | pass | 14 passed | 9s |
| `test_router` | pass | 10 passed | 11s |
| `test_sandbox_hardening` | **fail** | 1 failed, 9 passed | 2s |
| `test_sandbox` | pass | 4 passed | 1s |
| `test_session_render` | pass | 23 passed | 14s |
| `test_skill_apply` | pass | 23 passed | 8s |
| `test_skill_attach` | pass | 29 passed | 13s |
| `test_skill_bundle_add_review` | pass | 3 passed | 1s |
| `test_skill_bundle_add` | pass | 21 passed | 13s |
| `test_skill_index` | pass | 14 passed | 13s |
| `test_skill_sources` | pass | 16 passed | 9s |
| `test_skills` | pass | 24 passed | 4s |
| `test_spec_entry` | pass | 6 passed | 2s |
| `test_spec_revision_fanout` | pass | 18 passed | 90s |
| `test_spec_revision_workflow` | pass | 2 passed | 4s |
| `test_stack_apply` | pass | 7 passed | 5s |
| `test_stack_staging` | pass | 20 passed | 10s |
| `test_stack_verify` | pass | 10 passed | 10s |
| `test_stack` | pass | 121 passed | 27s |
| `test_start_carry` | pass | 3 passed | 2s |
| `test_start_fin` | pass | 5 passed | 5s |
| `test_start_review` | pass | 21 passed | 12s |
| `test_start_rr2` | pass | 10 passed | 5s |
| `test_start_rr` | pass | 13 passed | 7s |
| `test_start` | pass | 37 passed | 11s |
| `test_status_summary` | pass | 3 passed | 2s |
| `test_stop_gate` | pass | 46 passed | 23s |
| `test_t3_kill_seam` | pass | 10 passed | 11s |
| `test_t6_four_int_ws` | pass | 1 passed | 1s |
| `test_uninstall` | pass | 19 passed | 6s |
| `test_verify_done` | pass | 4 passed | 3s |
| `test_verify_fixed_snapshot` | pass | 1 passed | 21s |
| `test_verify_jvm` | pass | 62 passed, 1 skipped | 25s |
| `test_verify_network` | pass | 4 passed | 5s |
| `test_verify_npm` | pass | 4 passed | 7s |
| `test_verify_proxy` | pass | 21 passed | 16s |
| `test_verify_review` | pass | 19 passed | 28s |
| `test_verify_running` | pass | 3 passed | 5s |
| `test_verify_zero_executed` | pass | 2 passed | 4s |
| `test_verify` | pass | 8 passed | 8s |
| `test_worktree` | pass | 18 passed | 9s |

### A4. `tools/local-ci.sh`의 나머지 잡

`tools/local-ci.sh`를 읽었다. 원격 발행은 없고 결과는 `target/local-ci/<sha>/`에 남는다. 실행 결과:

| 잡 | 결과 | 비고 |
|---|---|---|
| rust | fail(환경) | 위 A1의 root 실패 1건. fmt·clippy pass |
| cargo-deny | **실행 안 함** | `cargo-deny` 미설치. 설치(`cargo install cargo-deny --locked --version 0.20.2`)는 이번 범위에서 하지 않았다 |
| build-linux-x64 | pass | 165 s |
| build-linux-arm64 | **실행 안 함** | rustup 타깃 `aarch64-unknown-linux-musl` 미설치(qemu도 없음) |
| landlock | pass | `landlock_abi=7 required>=2` |
| pytest | (파일 단위로 대체) | 잡 그대로면 F1로 fail. 파일 단위 결과는 A3 |
| install-smoke | pass | release-dry-run → install.sh → launcher → kit.json sha → worktree skip → 설치 바이너리로 pytest 1건 |
| v1-roundtrip | pass | |
| install-smoke-npm | pass | node 22, `npm-pack-dry-run.py --allow-partial`(x64 바이너리 한 개) |
| darwin-check / build-darwin-arm64 | 실행 안 함 | Linux 호스트·타깃 미설치(macOS 시험은 사용자 마지막 규칙) |

## Part B — 병합 4건 Opus-high 검토

범위: 각 병합 M에 대해 `git diff M^1 M`을 해당 설계 절과 대조했다. 제품 코드는 고치지 않았다(수정은 이후 Sonnet-medium 에이전트 몫). 심각도: **blocking** / **should-fix** / **nit**. "확인" = 코드 경로를 읽어 확인했거나 로컬 실험으로 재현함.

### 요약(심각도 순)

| # | 심각도 | 병합 | 위치 | 한 줄 | 확인 |
|---|---|---|---|---|---|
| F1 | **blocking** | 6453c9d | `tests/test_composition_schema.py:20` | `import jsonschema`가 `tests/pyproject.toml`·`tests/uv.lock`에 없어 `uv run --locked pytest`(local-ci `pytest` 잡·ci.yml pytest-3.11/3.12/3.13) 수집 단계가 중단된다 — 시험 0개 실행 | 실험(재현) |
| F2 | should-fix | 7e1c37c | `crates/af-cli/src/skill_source.rs:2169` + `:1545` | `add <name>@<source> --node N --composition <없는 것>`의 V25 오류가 `errors[]`에 **두 번** 나온다. 단일 subject도 해당 — B4 "단일 subject 불변"의 오류 경로 회귀 | 실험(재현) |
| F3 | should-fix | 25cf6c8 | `crates/af-cli/src/review_excerpt.rs:121` | Codex 발췌가 `launch::codex_outage`와 다른 순서로 줄을 고른다: `unexpected status 400` 줄 + `Too Many Requests` 줄이면 category는 `rate_limit`(too-many-requests 줄에서)인데 발췌는 `line_class: unexpected_status`·400 줄 — 분류표 개선용 증거가 엉뚱한 줄을 가리킨다 | 코드 읽기 |
| F4 | should-fix | 25cf6c8 | `crates/af-cli/src/review_excerpt.rs:69` | Claude 발췌는 `serde_json::from_slice`로 줄을 읽는데, 분류기(`af_host::collect` → `input::parse_object`)는 lone surrogate를 먼저 고친다. 잘린 이모지(`\ud83d`)가 든 result 이벤트는 `provider.error`를 만들지만 발췌는 이벤트를 못 찾아 `subtype`·`is_error`·`error_status`·`message_excerpt`가 전부 null | 코드 읽기(실행 미검증) |
| F5 | should-fix | 7e1c37c | `crates/af-install/src/frontmatter.rs:123-141`, `:320-324` | §16 범위 밖의 공유 파서 동작 변화: (a) 키 들여쓰기의 `- a` 블록 목록이 오류 → 수락, (b) `strip_comment`가 따옴표를 인식해 짝 없는 따옴표 뒤의 `# 주석`이 값에 남음. `skills/index.json`의 `conflicts`·description, `skill_export::derive`(W-S6) 수락 여부가 바뀐다. 설계 문서에 기록 없음 | 실험(이전/이후 파서 비교) |
| F6 | nit | 7e1c37c | `crates/af-install/src/frontmatter.rs:59` | 블록 목록 항목이 매핑(`- name: x`)이면 `list()`가 `"name: x"`를 이름으로 내고 W-S8이 그것을 "빠진 스킬"로 말한다 | 실험(파서) |
| F7 | nit | e318ddb | `crates/af-cli/src/verify.rs:2746-2751` | `running_note`는 `run_root`의 `unsafe_dir` 검사 없이 상태 루트를 읽는다(표시 전용이라 영향은 문구뿐). 같은 stack의 live job이 둘이면 `read_dir` 순서의 첫 ts를 쓴다(정상 경로에선 starter의 busy 검사로 둘이 생기지 않음) | 코드 읽기 |
| F8 | nit | 25cf6c8 | `crates/af-cli/src/review_excerpt.rs:44-51` | `request_id`는 `clean()`(비밀 모양 검사)을 거치지 않는다. 설계 §35 18은 "모든 문자열"을 검사한다고 적었다. 실제 위험은 낮다(`request_id`는 ≤128 B이고 같은 값이 원장 `provider.error`에도 들어간다) | 코드 읽기 |

6453c9d의 핵심 요구("비정본, composition으로 로드되지 않음")는 **충족**한다(아래 B4). 결함은 시험 의존성(F1)뿐이다.

### B1. 7e1c37c — `af skill add` 여러 subject + W-S2/W-S8/V24 (skill-sources §16)

**F2 (should-fix, 재현됨) — V25 중복.**
`add_from`은 `--node`가 있고 고른 subject가 하나라도 있으면 `skill_cmd::target(&decls, composition)`을 부르고 실패하면 V25를 넣는다(`skill_source.rs:2166-2172`). 그 뒤 `w.collect = true`이고 `trees`가 비어 있지 않으므로, `Job::finish`는 `refused_early`인데도 해석 블록으로 들어가 같은 `composition`으로 `skill_cmd::target(&new, …)`을 다시 부르고 V25를 또 넣는다(`:1545`, 중복 검사 없음). 이전 단일 코드에서는 오류가 있으면 `finish`가 해석을 건너뛰어 V25가 하나였다.
- 재현(head 바이너리, file:// git source `s`에 `aa`·`bb`):
  `af skill add aa@s --node work --composition core-stage1@99` → rc 2, `errors = [{V25 no composition "core-stage1@99"}, {V25 no composition "core-stage1@99"}]`. 두 subject도 같다.
- 영향: 출력 계약(B4 "단일 subject 출력 바이트 불변", B8 "subject마다 오류 하나") 위반. 쓰기는 0이라 상태 손상은 없다.
- 고치는 방향: `finish`의 V25 push에 `!self.errors.contains(&f)`를 두거나, `add_from`이 target 실패를 기록했으면 `finish`가 target을 다시 판정하지 않게 한다. guard: B4 단일 경로에 `--composition` 없는 판본 추가.

**F5 (should-fix) — 공유 frontmatter 파서의 범위 밖 변화.**
§16.3은 "frontmatter 목록 읽기는 파서 확장이 필요"라고만 적었고 §16.6은 "읽히지 않는 frontmatter(파서 오류는 지금처럼 경고 없이 지나간다)"를 범위 밖으로 둔다. 변경은 `af_install::frontmatter`의 **scalar 경로**도 바꾼다. 이 파서는 `af-install/src/skills.rs:64`(설치 index `conflicts`·description), `skill_export.rs:51`(host export 수락), `skill_source.rs:2581`(search description)도 쓴다. 이전/이후 파서를 rustc로 함께 빌드해 비교했다:

| 입력 frontmatter | 이전(`7e1c37c^1`) | 이후(`7e1c37c`) |
|---|---|---|
| `description: rock 'n roll # note` | `"rock 'n roll"` | `"rock 'n roll # note"`(YAML 의미와 다름: 평문 scalar 중간 `'`는 따옴표가 아니다) |
| `requires:` + `- a`(키와 같은 들여쓰기) | `Err("not a key: value line")` | 수락, `list = ["a"]` |
| `description: "a # b"` | `"a # b"` | `"a # b"`(같음) |

- (b)의 블록 목록 수락은 YAML상 옳지만, 예전엔 index `conflicts`에 `frontmatter`로 잡히고 export가 W-S6로 거부하던 SKILL.md가 이제 통과한다. 의도라면 설계에 기록하고 guard를 둘 것. (a)는 회귀다: 따옴표 인식은 "토큰 시작의 따옴표가 **닫히는** 경우"로 좁혀야 한다(닫히지 않으면 평문으로 보고 ` #`에서 자른다).

**F6 (nit).** `requires:\n  - name: x` → `list() = ["name: x"]` → W-S8이 `requires [name: x]`를 말한다. 매핑 항목(`:` 포함)은 목록이 아님으로 처리하면 된다.

확인했지만 결함 아님:
- 원자성(B1): `finish`는 `errors`가 비어 있지 않으면 `Change` 계획 전에 rc 2로 돌아간다 — `team.yaml`·사본·기록·journal 쓰기 0. git source fetch는 오류 전에 일어날 수 있다(설계상 skill cache 잔류 허용).
- B2: `listings`를 source id로 캐시해 fetch ≤ 1, 읽기 실패는 `contains` 검사로 한 번만 보고.
- B3: 선언·attach 편집은 `picked` 순서 = 인자 순서.
- W-S2(`skillset.rs:778-793`): 경고만 더하고 `shadows`는 그대로. start 배너는 stdout 보고(`report.banners`)에만 가고 원장·pin에는 들어가지 않음을 확인(`start.rs:3366`, `:3848`).
- 경고 규칙(after − before, code+message)은 staging·설치 등급이 같다. 바꾸지 않은 넘은 노드의 V24는 같은 메시지라 다시 나오지 않는다.
- parse: subject 먼저/옵션 뒤, 형태 섞임·같은 이름·`--path`+여러 subject는 usage. 단위 시험 `add_takes_several_subjects_of_one_form`이 고정한다.

### B2. e318ddb — verify 실행 중 표시 (§33.14)

계약 1–5와 대조했다. 결함 없음, nit 하나(F7).
- 조건 1: `running_note`는 `stacks`가 모두 `busy`(다른 pid의 live owner)일 때만 `Some`(`busy.get(id)?`). 일부만 busy면 `None` — 계약대로.
- 자기 프로세스 제외: `in_flight(…, Some(std::process::id()))`. starter 경로는 `None`으로 예전 동작 그대로(`verify.rs:2997`). 단위 시험 `in_flight_can_leave_out_the_callers_own_job`.
- 불변 3: `mark_verify_running`은 `status_json`의 `reason`·`detail`만 바꾼다. 원장·Decision·exit code·render 경로에 닿지 않는다. 읽기는 owner 파일뿐(`state_root()`는 디렉터리를 만들지 않는다).
- 경로 일치: `running_note`의 루트(`state_root/verify/<repo_id>/<run>`)는 starter의 `run_root`와 같은 구성이다.
- 4(stale owner): `still_running(pid, start)`가 거짓이면 busy가 아니므로 `None`.
- 5(stop-gate): `due()`가 참일 때만, `StopBlock`/`StopNote` 구분 유지.
- F7: `running_note`는 `run_root`와 달리 `start::unsafe_dir`를 확인하지 않는다. 다른 사용자가 쓸 수 있는 상태 루트에 가짜 `ctl/owner`를 두면 문구가 거짓으로 나올 수 있다(표시 전용, 결정 불변). 같은 stack에 live job이 둘이면 ts는 `read_dir` 순서를 따른다.

### B3. 25cf6c8 — reviewer `provider.error` 분류 발췌 (§35 18)

원장 불변(새 record·필드 없음), `provider.error`가 없으면 파일 없음, 쓰기 실패 무시(`let _ =`), 같은 run lock 아래 `write_in`, `<seq>` = `append_held`가 돌려준 그 `provider.error`의 seq, leaked면 `request_id`·메시지 null, 4 KiB 상한(메시지를 null로 하면 나머지는 ≤ ~1 KiB)을 확인했다. `af export`는 `review/` 아래 파일로 이것을 포함하며, `--redact-free-text`에서는 digest만 낸다(진단 사본과 같은 규칙).

**F3 (should-fix) — Codex 줄 선택이 분류기 순서와 다름.** `codex_outage`(`af-review/src/launch.rs:246`)는 먼저 `unexpected status <n>`의 **숫자**로 판정하고(429 → rate_limit, 5xx → server_error), 그 밖의 숫자면 `too many requests` → `overloaded` 순으로 넘어간다. 발췌(`review_excerpt.rs:121-129`)는 숫자와 상관없이 `unexpected status <숫자>` 줄이 있으면 그것을 고른다.
- 예: stderr `ERROR: unexpected status 400 Bad Request` + `… Too Many Requests …` → `provider.error.category = rate_limit`, 발췌 `line_class: "unexpected_status"`, `line_excerpt` = 400 줄. 분류표 개선이라는 이 파일의 목적에 반대되는 증거다.
- 고치는 방향: 발췌가 `codex_outage`와 같은 판정(숫자 429/5xx일 때만 그 줄)을 쓰거나, `codex_outage`가 고른 줄을 함께 돌려주게 한다. guard: 위 stderr 한 건.

**F4 (should-fix) — Claude 이벤트 파싱 불일치.** 분류기는 `input::parse_object`(`replace_lone_surrogates` 뒤 serde)로 줄을 읽는데, 발췌는 `serde_json::from_slice`를 바로 쓴다. serde_json은 짝 없는 `\uD8xx` 이스케이프를 거부한다(그래서 input.rs에 수선 단계가 있다). 잘린 출력이 든 `{"type":"result","is_error":true,"subtype":"success","result":"…\ud83d"}`는 `provider.error{category: unknown, observed_from: result}`를 만들지만 발췌의 `rfind`는 이벤트를 찾지 못해 `subtype`·`is_error`·`error_status`·`error_type`·`message_excerpt`가 전부 null이 된다. 하필 이 기능이 겨냥한 `unknown` 사례다. 고치는 방향: `af_host::input::parse_object`를 쓴다. 실행 검증은 하지 않았다(독립 serde_json 링크에 실패). 판단 근거는 코드다.

**F8 (nit).** 위 표 참조.

그 밖: `provider_observation`은 `provider_errors.pop()`(마지막 오류)를 쓰고 발췌는 그 종류의 **마지막** 이벤트를 쓴다. result 이벤트가 둘 이상이고 마지막 것이 오류가 아니면 둘이 어긋날 수 있다(드묾, 보고만).

### B4. 6453c9d — composition 그래프 편집기용 JSON Schema (§10.4)

- **비정본·로드되지 않음: 충족.** `start::kit_compositions`(`start.rs:439-452`)는 `compositions/<id>/<n>.yaml` 세 구성요소 경로만 받는다. `compositions/_schema.json`은 두 구성요소라 제외된다. `routing.rs`는 `compositions/routing.yaml`만, 설치 `asset_set`은 `profiles/`·`skills/`·`templates/`만 푼다. kit pin(`install.rs:2483`)은 `pricing.json`·`schemas/`만 잡고 `compositions/_schema.json`은 `schemas/` 접두가 아니다. `prompt_protocol_digest`는 `skills/agent-flow/SKILL.md`·`templates/`만 쓴다. 그래서 treatment·prompt digest가 바뀌지 않는다. 남는 효과는 `af kit assets --list`에 한 줄과 바이너리 크기(+~4 KB, `check-release-binary.sh` 통과)뿐이다.
- 스키마는 설명(`description`)에 "NOT authoritative"를 적었고, YAML에 modeline을 넣지 않았다(출하 YAML 바이트 불변).
- **F1 (blocking).** `tests/test_composition_schema.py:20 import jsonschema`. 파일의 docstring도 "tests/pyproject.toml 선언 밖 — 의존성 결정은 별도"라고 인정한다. 그런데 module 수준 import라서, 잠긴 환경에서는 **전체 수집이 중단된다**:
  `AF_BIN=… uv run --project tests --locked pytest --collect-only -q` → `ERROR tests/test_composition_schema.py … ModuleNotFoundError: No module named 'jsonschema'` / `Interrupted: 1 error during collection` / `2324 tests collected, 1 error`.
  `tools/local-ci.sh pytest`와 `.github/workflows/ci.yml`(pytest-3.11/3.12/3.13)는 모두 `pytest -q` 한 번이므로 **시험 0개로 fail**한다. `install-smoke` 잡의 단일 node 선택은 영향이 없다.
  고치는 방향(택1, 결정은 사용자): (a) `tests/pyproject.toml`에 `jsonschema`를 넣고 `uv.lock`을 갱신한다(의존성 결정). (b) `jsonschema = pytest.importorskip("jsonschema")`로 바꾼다(정책상 skip은 실패를 숨기므로 이유를 기록해야 함). (c) 시험을 표시(`-m schema`) 뒤로 옮긴다.

## 재현 메모

- F1: `AF_BIN=$PWD/target/x86_64-unknown-linux-musl/release/af uv run --project tests --locked pytest --collect-only -q` → `ERROR tests/test_composition_schema.py`, `Interrupted: 1 error during collection`.
- F2: 출하 시험 `tests/test_skill_bundle_add.py`의 `_upstream`·`_repo`·`_skill` 도우미로 file:// git source `s`(스킬 `aa`·`bb`)를 만든 뒤 `af skill add aa@s --node work --composition core-stage1@99` → rc 2, `errors`에 같은 V25 `no composition "core-stage1@99"`가 두 개.
- F5·F6: `git show 7e1c37c^1:crates/af-install/src/frontmatter.rs`와 `7e1c37c` 판을 한 rustc 프로그램에 `include!`해 같은 입력을 비교(위 F5 표).

## 수정 계획 (2026-11-14, 사용자 지시 "전체 수정"으로 아래 추천안 채택)

원칙: 결함마다 먼저 실패하는 guard(red)를 쓰고 고친다. 코드는 Sonnet-medium이 쓰고 Opus가 검토·검증한다. 모두 `claude/parallel-suite-review`에서 진행하며, PR 132·main 병합은 별도 사용자 승인 뒤에 한다.

| 순서 | 항목 | 추천 수정 | 이유 |
|---|---|---|---|
| 1 | F1 (blocking) | `tests/pyproject.toml`에 `jsonschema`를 추가하고 `tests/uv.lock`을 갱신한다(skip·마커 격리는 택하지 않음) | 이 시험의 가치는 스키마와 제어기 판정의 일치를 매번 확인하는 데 있다. skip하면 CI에서 조용히 사라진다. `conftest.py` 원칙("없으면 skip하지 않고 실패")과 맞고, 시험 전용 순수 Python 패키지라 배포물에 영향이 없다 |
| 2 | F2 | `Job::finish`의 V25 push에 `!self.errors.contains(&f)` 확인을 둔다. guard: 단일 subject + 없는 `--composition` → V25 정확히 1개 | 같은 함수의 다른 push들과 같은 규칙이다. 판정 위치를 옮기는 것보다 변경 범위가 가장 작다 |
| 3 | F4 | 발췌의 줄 파싱을 `af_host::input::parse_object`로 바꾼다. guard: lone surrogate가 든 result 줄 | 분류기와 같은 파서를 써야 같은 이벤트를 본다. 지금은 겨냥한 `unknown` 사례에서 발췌가 비어 버린다 |
| 4 | F3 | `af_review::launch`에 판정 근거 줄과 종류를 돌려주는 함수를 두고 `codex_outage`와 발췌가 함께 쓴다. guard: `unexpected status 400` 줄과 `Too Many Requests` 줄이 함께 있는 stderr | 판정 규칙을 한 곳에 둬야 다시 어긋나지 않는다 |
| 5 | F5(a) | `strip_comment`를 이전 동작으로 되돌린다(목록 항목 따옴표 보호 시험은 조정) | 스킬 이름 `[a-z0-9-]`에는 `#`·`,`가 없어 W-S8 이득이 없다. description 파싱 회귀만 생긴다 |
| 6 | F5(b) | 키와 같은 들여쓰기의 블록 목록 수락은 유지한다. 설계 §16에 동작 변화로 기록하고, 설치 index·export guard를 둔다 | 올바른 YAML이고 W-S8에 필요하다. 다만 index `conflicts`·W-S6 export 판정이 바뀌므로 기록해야 한다 |
| 7 | F6 | W-S8의 빠진 이름에서 `is_name`에 맞지 않는 항목을 제외한다 | 붙일 수 없는 값을 "빠진 스킬"로 말하지 않는다 |
| 8 | F7 | `running_note`에 `start::unsafe_dir` 확인을 두고, 같은 stack의 ts는 가장 이른 것을 쓴다 | starter의 `run_root`와 신뢰 경계를 같게 한다 |
| 9 | F8 | `request_id`도 `clean()`을 거친다 | 설계 §35 18 문장("모든 문자열")과 코드를 일치시킨다 |
| 10 | E1(환경) | `af-git` `task_git.rs` mode-000 시험은 euid 0이면 사유를 남기고 skip한다 | cloud 컨테이너는 root로 돈다. 이 실패가 local-ci `rust` 잡을 늘 실패시키고, 뒤쪽 crate 시험을 가린다 |

## 수정 결과 (2026-11-14)

코드는 Sonnet(high)이 썼고 Opus가 diff를 검토했다. 검토에서 고친 것은 F6 주석의 설계 인용(`§16.5 13` → `skill-sources §16.3 A2`) 하나다. 항목마다 guard를 먼저 쓰고 red를 확인했다. F5(b)는 이미 있던 동작이라 HEAD에서 green이고, 이전 파서로 바꿔 red를 확인했다. E1은 위 A1의 실패가 red다.

| 항목 | 수정 | guard |
|---|---|---|
| F1 | `tests/pyproject.toml` `jsonschema>=4.23,<5`, `tests/uv.lock` 갱신(jsonschema 4.26.0과 의존 4개 추가, 기존 줄 변경 없음), 시험 docstring 갱신 | `uv run --locked pytest --collect-only` → 2,337 collected, 오류 0 |
| F2 | `Job::finish`의 V25 push에 중복 검사 | `test_skill_bundle_add.py::test_a_missing_composition_is_refused_with_one_v25_whatever_the_number_of_subjects` |
| F3 | `af_review::launch::codex_outage_line`(판정 근거 줄·종류)을 두고 `codex_outage`와 발췌가 함께 쓴다. 판정 규칙이 한 곳이 되었다 | `launch::tests::the_outage_line_is_the_line_the_category_was_decided_from`, `review_excerpt::tests::a_codex_excerpt_keeps_the_line_the_category_was_decided_from` |
| F4 | 발췌 줄 파싱을 `af_host::input::parse_object`로 | `review_excerpt::tests::a_claude_excerpt_reads_a_line_with_a_lone_surrogate_like_the_classifier` |
| F5(a) | `strip_comment`를 `7e1c37c^1`의 바이트 그대로 복원(목록 시험은 `#` 사례를 빼고 `quotes_protect_commas_in_list_items`로 이름 변경) | `frontmatter::tests::a_comment_ends_a_scalar_even_after_an_unpaired_quote` |
| F5(b) | 수락 유지, `skill-sources.md` §16.5 13에 동작 변화 기록 | `skills::tests::an_unindented_block_list_in_frontmatter_is_no_conflict`, `skill_export::tests::an_unindented_block_list_in_frontmatter_derives` |
| F6 | W-S8 빠진 이름에서 `is_name`에 맞지 않는 항목 제외 | `test_skill_bundle_add.py::test_w_s8_names_only_skill_names_never_a_mapping_item` |
| F7 | `running_note`가 verify 루트 각 구성요소에 `unsafe_dir` 검사(읽기 전용). `in_flight`는 같은 stack의 가장 이른 ts | `test_verify_running.py::test_a_verify_root_others_can_write_is_not_read_for_the_note`, `verify::tests::in_flight_keeps_the_earliest_ts_of_a_stack_whatever_the_listing_order`(이 시험의 red는 디렉터리 나열 순서에 달려 우연 통과 확률 약 1/8. green은 결정적) |
| F8 | `request_id`도 `clean()`을 거친다(없거나 leaked면 null) | `review_excerpt::tests::a_secret_shaped_request_id_is_redacted_and_an_absent_one_stays_null` |
| E1 | euid 0이면 mode-000 사례만 사유 출력 후 건너뜀(기존 의존성 rustix 사용) | `task_git.rs::object_info_is_bounded_and_unreadable_info_fails_closed` green |

계획과 다른 점: F3 이후 Codex 발췌는 분류기가 판정하지 않은 stderr에서 `line_class`·`line_excerpt`가 null이다. 발췌는 `provider.error`가 있을 때만 쓰이고, Codex의 `provider.error`는 `codex_outage`가 판정했을 때만 생기므로 실제 출력에는 차이가 없다.

재검증(Opus, root 환경):
- `cargo fmt --all --check` 통과, `cargo clippy --workspace --all-targets --locked -- -D warnings` 경고 0.
- `cargo test --workspace --locked --no-fail-fast`: 505 통과 / 0 실패 / 5 ignored(이전 496 / 1).
- release musl 빌드 + `check-release-binary.sh` 통과.
- pytest 28개 파일(`test_skill*`·`test_verify*`·`test_review*`·`test_reviewer*`·`test_composition*`·`test_codex_omp_adapters`·`test_install`·`test_export`): 모두 rc 0, skip은 `test_verify_jvm`의 android-sdk 1건뿐.

### 수정 후 pytest 102개 파일 전체 재실행 (HEAD `e68dcf4`)

방식은 A3와 같다(release musl 바이너리, 파일 단위, 파일별 basetemp는 끝나면 삭제, `-P 2`).

**합계: 102개 파일, 2,332 pass / 1 fail / 4 skip / 수집 오류 0**(수정 전 2,319 / 1 / 4 / 수집 오류 1. 늘어난 13건 = 수집이 복구된 `test_composition_schema` 10건 + 새 guard 3건)

- 실패 1건은 알려진 환경 실패다: `test_sandbox_hardening.py::test_unix_socket_by_pathname_is_not_mediated` — `OSError: AF_UNIX path too long`(긴 basetemp).
- skip 4건은 수정 전과 같다(root·android-sdk 사유).
- 그 밖의 101개 파일은 rc 0이다.
