# ADR-0033 구현 계획(개정판): 조각 순서, 남은 틈, 사람이 할 일

- **상태**: 설계(구현 전). 이 문서는 코드, 계약, 모델, CI를 고치지 않는다.
- **날짜**: 2026-12-08
- **기준**: 브랜치 `feat/adr-0033-impl`, `origin/main@aa8a52f4d` 위의 작업 트리(HEAD `a2a868ff5`). 줄 번호는 이 트리의 것이다.
- **대상 결정**: `docs/adr/0033-agent-shapes-measurement-first-adoption.md`의 §4.1(D1), §4.2(D4), §4.3(D5), §4.5(P14), §5(H1–H3·H5는 (가), H4는 (나)), §5.6, §6.
- **이전 판**: `adr-0026-implementation-plan.md`(기준 `c42087221`). 그 판의 조각 번호는 §2의 대조표로만 쓴다.
- **재검증 자료**: 새 트리에서의 사실 재확인은 Main이 준 재검증 노트(`adr0033-reverify.md`)를 먼저 읽고, 설계를 좌우하는 줄은 이 문서를 쓰면서 다시 열었다. 다시 열지 않고 노트만 따른 값은 "노트"라고 적는다.
- **표기**: `[추정]`은 확인하지 못한 판단, `[미확인]`은 §8에 모았다. 경로 약어는 `DS`=`server-rs/crates/af-desk-server/src`, `DB`=`server-rs/crates/af-desk-db/src`, `GP`=`experiments/desk-gpui/crates/desk-gpui`, `DP`=`experiments/desk-gpui/crates/desk-protocol`, `C`=`design/SPEC/CONTRACTS.md`, `A33`=`docs/adr/0033-agent-shapes-measurement-first-adoption.md`, `A29`=`docs/adr/0029-end-to-end-wiring-gates.md`.

## 0. 결론

1. 조각은 열다섯이다(§3). **먼저 할 조각은 WP-1(봇 쓰기 범위 계약을 `af-protocol`에 두기)이다.** WP-8(D1 집계기), WP-9(위임 모델), WP-15(ADR-0033 개정문)는 겹치는 파일이 없어 나란히 시작한다.
2. 이전 판의 "화면 연결 검사"(응답 파일, 키 소비 검사, 대장, 검사기)와 새 workflow 넷은 뺐다. ADR-0029의 G1·G2와 GPUI 실서버 여정 시험이 같은 일을 이미 한다(§2). 남은 틈은 하나다. 봇 응답은 `af-protocol`에 없고, `effectiveWriteScope`는 트리에 0건이다.
3. 집행(H4·H5·D5)은 화면 표시보다 뒤에 둔다. 순서는 계약(WP-1) → 권한 단일 입구와 응답 필드(WP-2, 동작 불변) → GPUI·Web 표시(WP-3, WP-4) → 집행(WP-6)이다. 화면이 서버 값보다 먼저 준비돼 있어, 집행이 켜지는 순간에도 화면이 틀린 말을 하지 않는다.
4. 저장소 트리의 봇 턴에는 한 규칙을 쓴다. **읽기 전용을 집행한다고 알린 프로바이더에만 읽기 전용 턴을 준다.** Claude와 Codex는 읽기 전용으로 내린다. AGY는 읽기 전용을 집행하지 못하므로 사람 결정 (가)대로 `capability_unavailable`로 거절하고 이유를 보인다. 지금 코드에서 이 거절은 표지를 읽는 규칙이 아니다. 검사는 프로바이더 이름으로 분기하고(`DS/providers/mod.rs:145-148`), 표지 `providers.agy_read_only`는 스냅숏과 오류 응답에 실리는 표시용 값이다(`DS/capability/misc.rs:136-140`). WP-6이 그 검사를 표지 판정으로 바꾼다. 그 뒤에야 "알린 프로바이더에만"이 코드의 규칙이 된다.
5. 새 CI는 전부 `tools/check-adr-ci.sh`의 단계로 넣고, PR #578이 병합된 뒤에만 그 파일을 고친다(WP-5). `.github/workflows/`는 고치지 않는다. GPUI 시험과 Playwright는 동결 기간에 CI로 올릴 길이 없어 로컬 실행 증거로 낸다(`A29:99-103`).
6. 사람이 정할 일은 §6의 아홉이다.

## 1. 새 트리에서 설계를 바꾼 사실

| 번호 | 사실 | 근거 |
|---|---|---|
| N1 | `for_bot_turn`의 운영 호출처는 여덟이다. 인자는 여전히 `profile`, `write_mode`, `context` 셋이고 cwd가 없다 | `DS/providers/mod.rs:852-856`. 호출: `DS/bot_chat_runner.rs:924,2301,2759,3801,5998`, `DS/room_runner.rs:1736,2382`, `DS/session_runner.rs:5518` |
| N2 | AGY는 읽기 전용·무인 권한을 집행하지 못해 거절한다. 오류 코드는 `capability_unavailable`, 표지는 `providers.agy_read_only`(`disabled`)다 | `DS/providers/mod.rs:116-151`, `DS/capability/misc.rs:136-140`, 시험 `server-rs/crates/af-desk-server/tests/s8_bundle_1/agy_ro_failclosed_e2e.rs:209-210` |
| N3 | 그 거절은 두 길로 보인다. 요청을 받을 때의 사전 검사(HTTP 응답)와 턴 실행 직전의 검사(턴 오류)다. 문구는 영어 상수 하나다 | 사전: `DS/bot_chat_runner.rs:910-952`, `DS/routes_batch3/bots_platform.rs:1814-1819`, `DS/providers/mod.rs:297-309`. 실행: `DS/bot_chat_runner.rs:2306-2310,2760-2769`, `DS/room_runner.rs:1741-1750`. 문구 `DS/providers/mod.rs:118` |
| N4 | failover 후보는 같은 검사로 걸러진다 | `DS/bot_chat_runner.rs:3793-3818` |
| N5 | 조상 방향 git 표지 판정이 이미 있다. `.git`이 디렉터리면 `HEAD` 파일이나 `objects` 디렉터리가 있어야 하고, 파일이면 `gitdir:` 한 줄이어야 한다. 쓰기 잠금의 키가 이 판정으로 git 루트에 맞춰진다. `.agent-flow`는 보지 않는다 | `DS/workspace_isolation.rs:236-273,275-279`, 시험 `:830-879` |
| N6 | 봇 응답의 `writeMode`는 설정값 그대로이고 목록 라우트는 DB 결과를 그대로 낸다 | `DB/read_bots.rs:295,366,816`, `DS/routes_batch3/bots_platform.rs:3664` |
| N7 | `af-protocol`에는 `capabilities`, `host_mode`, `settings` 셋만 있다. 봇 타입은 없다. `desk-protocol`의 `BotSummary`는 자체 구조체이고 `write_mode`는 `Option<String>`이다 | `server-rs/crates/af-protocol/src/lib.rs:3-5`, `DP/src/bots.rs:62,81` |
| N8 | Web이 읽는 생성 계약은 `capabilities`, `constants`, `host-mode`, `settings`다. 생성 대상은 등록 함수에 타입을 한 줄씩 올려 정한다. Stage 10이 어긋남을 잡는다 | `app/apps/web/src/generated/contracts/`, `server-rs/crates/af-desk-tools/src/ts_contracts.rs:210-225`, 노트 §3.1 |
| N9 | GPUI에 실서버를 띄우는 여정 시험이 있고 `workspace_write` 봇을 만든다. 응답→화면 모델 변환 함수는 `main.rs`에 있고 시험 파일 둘이 복사본을 따로 갖는다 | `GP/tests/composer_real_server_journey.rs:310-373,421,494-515`, `GP/tests/bot_genui_skills_g66_g67_real_server.rs:269-283`, `GP/src/main.rs:11727` |
| N10 | GPUI 권한 카드와 진단 줄은 `write_mode`만 읽는다. 갤러리에 봇 화면이 올라 있고 픽스처는 `write_mode: None`이다 | `GP/src/bots_pane.rs:14795,15341,1091-1104,284-296`, `GP/src/gallery/registry.rs:53-55,704-731`, `GP/src/gallery/fixtures/bots_chat.rs:171` |
| N11 | Web의 봇 타입은 손으로 쓴 인터페이스다. "작업 폴더 수정" 설명은 "연결된 프로젝트나 전용 작업 폴더 안에서 파일을 만들고 수정합니다"다 | `app/apps/web/src/components/bots/bots-api.ts:152-160,407-416`, `bot-workspace.tsx:573-586,4686-4718` |
| N12 | 완료 정의가 바뀌었다. 사용자에게 보이는 동작을 바꾸는 PR은 실서버 여정 시험이 필수다. Web은 실서버 대상 Playwright, GPUI는 실서버 여정 시험이다. 우리 서버를 흉내 낸 시험은 수락 근거가 아니다 | `REVIEW.md:122-141`, `A29:66-70` |
| N13 | workflow 동결. 관문은 로컬 명령으로 먼저 내고, 동결이 풀리면 같은 명령을 CI와 `check-adr-ci.sh` 단계에 붙인다 | `A29:99-103` |
| N14 | `check-adr-ci.sh`는 단계 선언표와 그 선언표를 대조하는 시험을 갖는다. PR #578(OPEN, 2026-12-08 `gh pr view`)이 Stage 11을 더한다. workflow 제한 시간은 20분이고 최근 실행은 5분 반에서 12분이다 | `tools/check-adr-ci.sh:120-134`, `tools/test-check-adr-ci-ssot.sh:24-34`, `git show b7abbfbd4:tools/check-adr-ci.sh`의 `run_stage_11`, `.github/workflows/adr-dev-guide-ci.yml:22-23`, `gh run list`(2026-12-06의 12건) |
| N15 | `design/model/coverage.tsv`가 모델마다 덮는 파일과 맞춘 커밋을 적고, `check_model_drift`가 그 뒤의 변경을 "verification drift"로 낸다. `bot_chat_runner.rs`는 세 모델, `session_runner.rs`는 한 모델, `features/af_cli/cli.rs`는 두 모델이 덮는다. 이 점검은 어떤 CI 단계에도 없다 | `design/model/coverage.tsv`의 `failover_model`·`resume_reseed_model`·`stream_fanout_model`·`session_failover_model`·`abort_model`·`gates_model` 행, `design/model/README.md:255-262,281-284`, `design/model/src/bin/check_model_drift.rs:548-560`, 노트 §3.3 |
| N16 | 위임 제출은 일부가 계약에 맞춰졌다. `--origin`은 `bot:af_delegate_<uuid>`, `af start`에 `--host`가 붙는다. request-id는 여전히 UUIDv4다 | `DS/features/af_cli/delegation.rs:166-173,690,852`, `DB/write.rs:95`, `server-rs/crates/af-desk-server/Cargo.toml:44` |
| N17 | 완료 판정의 어긋남은 그대로다. `--project` 없음, 계약에 없는 `run_done_event_sha256` 의존, 변조 판정 없음 | `delegation.rs:1331-1336,1416-1421,356-359,455,1480-1490,1644`, 노트 §1.1의 5a–5e |
| N18 | `CONTRACTS.md`의 §26.2는 `C:1359-1372`로 옮겼고 TS 파일 표기는 대부분 Rust 경로로 바뀌었다. `test-tamper-gate.ts`만 "Rust 판정기 [미확인]"으로 남았다 | `C:1362-1366`, 노트 §1.6 |
| N19 | 사용량을 읽는 라우트가 있다. `GET /api/usage/export.csv`가 턴마다 한 줄을 낸다. 열에 `inputTokens`, `cacheReadTokens`, `cacheWriteTokens`, `turnKind`, `lastContextTokens`, `peakContextTokens`, `prefixSha256`, `threadId`가 있다 | `DS/features/read_api/usage.rs:67-104`, `DB/read.rs:1852` |
| N20 | `af-adr-lint`는 `proc-macro2`와 `syn`에 의존한다. ADR-0033 D4의 "의존 0개라 크레이트 하나만 새로 짓는다"는 지금 틀리다 | `server-rs/crates/af-adr-lint/Cargo.toml`의 `[dependencies]`, `A33:170` |
| N21 | `af-desk-tools`의 명령은 별도 bin이 아니라 한 bin의 부명령이다 | `server-rs/crates/af-desk-tools/src/main.rs:7-47` |
| N22 | ADR-0033의 줄 번호는 개명 전과 같다(518줄, 절 위치 동일) | `rg '^#{1,4} ' A33` |

## 2. 이전 판에서 뺀 것과 남긴 것

| 이전 조각 | 판정 | 이유 | 새 조각 |
|---|---|---|---|
| WP-1 화면 연결 검사 1단(응답 파일, 키 소비 검사, 대장, `af-wire-parity-check`, 새 workflow) | **뺌** | G1이 클라이언트 호출을 소스에서 뽑아 실제 서버에 보내 404·405·501·503과 디코더 실패를 잡는다(`A29:40-50`, `server-rs/crates/af-desk-server/tests/g1_wiring_gate.rs:374-375`). G2가 응답 타입을 `af-protocol` 한 곳에 두고 Web 계약을 거기서 생성한다(`A29:52-58`). 응답 파일 방식은 G2와 같은 문제를 다른 수단으로 한 번 더 푸는 것이다 | 남은 틈만 WP-1 |
| WP-2 화면 연결 검사 2단(GPUI 차이 렌더 시험, macOS job) | **뺌** | GPUI 실서버 여정 시험과 갤러리가 있다(N9, N10). 새 시험 틀을 만들지 않고 그 둘에 사례를 더한다 | WP-3에 흡수 |
| WP-3 집행과 GPUI 표시 | **가름** | 한 PR이 너무 커졌다(호출처 여덟, AGY 거절, 모델 드리프트). 표시를 먼저 내야 화면이 틀린 말을 하지 않는다 | WP-2, WP-3, WP-6 |
| WP-4 Web 표시(contracts에 손으로 쓴 Zod 스키마) | **고침** | 손으로 쓴 스키마는 G2 방향과 어긋난다. 생성된 타입을 쓴다 | WP-4 |
| WP-5 D1 집계기 | **넓힘** | 문맥 효율 지표를 더한다. 부명령 관례를 따른다(N21) | WP-8 |
| WP-6 위임 모델 | **보강** | coverage 행과 드리프트 점검을 더한다(N15) | WP-9 |
| WP-7 §26.2 개정문 | **줄임** | 파일 표기는 대부분 끝났다(N18) | WP-10 |
| WP-8 H1 제출 경로 | **줄임** | origin과 `stepId` 형식, `--host`는 닫혔다(N16) | WP-11 |
| WP-9, WP-10 H1 완료 조건 | 유지 | N17 | WP-12, WP-13 |
| WP-11 ADR-0024 개정문 | 유지(AGY 처리 추가) | | WP-7 |
| WP-12–WP-14 새 workflow 셋 | **뺌** | 동결(N13). 단계 추가로 바꾼다. macOS 러너는 동결이 풀릴 때까지 없다 | WP-5, WP-14 |
| (없음) | **새로** | 사람 요청 | WP-15 |

G1·G2가 덮지 못해 이 계획이 맡는 틈:

1. 봇 응답 타입이 `af-protocol`에 없다(N7). 새 필드만이라도 공유 타입으로 둔다(WP-1).
2. 공유 타입은 필드의 모양이 어긋나는 것을 막지만, 클라이언트가 그 필드를 받아 화면에 쓰는지는 막지 못한다. 그것은 실서버 여정 시험이 본다(WP-3, WP-4, WP-6).
3. GPUI 여정 시험이 변환 함수의 복사본을 쓴다(N9). 실제 함수가 필드를 빠뜨려도 시험이 통과한다. 함수를 시험이 부를 수 있는 자리로 옮기고 복사본을 지운다(WP-3).
4. `contract-parity-gate`의 실행과 `check_model_drift`는 #578 뒤에도 어떤 단계에도 없다(노트 §3.1, N15). WP-5가 붙인다.

## 3. 조각 순서

| 순서 | 조각 | 범위 | 분류 | 모델 의무 | 첫 수락 명령 | 선행 |
|---|---|---|---|---|---|---|
| 1 | WP-1 봇 쓰기 범위 계약(`af-protocol`) | `af-protocol/src/bots.rs`, `ts_contracts.rs` 등록, 생성 파일 | Class A(G2의 일부) | 없음 | `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- gen-ts-contracts --out app/apps/web/src/generated/contracts --check` | 없음 |
| 2 | WP-2 권한 단일 입구와 응답 필드(동작 불변) | `providers/mod.rs`, 호출처 여덟, `bots_platform.rs`, `DP/src/bots.rs` | Class A | 새 모델 없음. 드리프트 점검 넷 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --lib -- resolve_bot_turn_permission` | WP-1 |
| 3 | WP-3 유효 권한 표시(GPUI) | `bots_pane.rs`, `main.rs`, 갤러리 픽스처, 여정 시험 | Class A 변경의 표시 쪽 | 없음 | `cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui --features desk-gpui/test-support --test bot_write_scope_real_server_journey` | WP-2 |
| 3과 나란히 | WP-4 유효 권한 표시(Web) | `bots-api.ts`, `bot-workspace.tsx`, Playwright 명세 | 같음 | 없음 | `pnpm --dir app run e2e -- bot-write-scope.spec.ts` | WP-2 |
| 4 | WP-5 CI 단계 배선(#578 병합 뒤) | `tools/check-adr-ci.sh`, `tools/test-check-adr-ci-ssot.sh` | 영구(결정적 강제) | 없음 | `sh tools/test-check-adr-ci-ssot.sh` | PR #578 병합, WP-2 |
| 5 | WP-6 H4·H5·D5 집행 | `workspace_isolation.rs`, `providers/mod.rs`, 호출처 여덟, `agy_acp.rs`, 시험 | Class A | 새 모델 없음(예외 사유 기록). 드리프트 점검 넷 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --lib -- resolved_permission_for_bot_turn` | WP-3, WP-4, WP-5 |
| 6 | WP-7 ADR-0024 개정문 | `docs/adr/0024-scoped-bot-workspace-write.md` | 문서 | 없음 | `sh tools/lint-diff.sh --staged` | WP-6 |
| 나란히 | WP-8 D1 집계기와 문맥 효율 지표 | `af-desk-tools`의 새 부명령과 시험 자료 | Class B | 없음 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --test run_outcomes_cli` | 없음 |
| 나란히 | WP-9 위임 종결 모델 | `design/model/src/bin/delegation_model.rs`, 출력, `coverage.tsv`, README | Class A의 설계 근거 | **이 조각이 모델이다** | `cargo run --release --manifest-path design/model/Cargo.toml --bin delegation_model` | 없음 |
| 7 | WP-10 계약의 남은 표기와 변조 규칙 원전 | `CONTRACTS.md`, `P4-BOT-PLATFORM.md`, `M1.md`, 규칙 명세 노트 | 계약 문서 | WP-9가 반례 0을 낸 뒤 | `sh tools/lint-diff.sh --staged` | WP-9 |
| 8 | WP-11 H1 제출 경로의 남은 것 | `delegation.rs`, `DB/write.rs`, 승인 CAS 호출 | Class A | WP-9 선행. 드리프트 점검 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test s8_bundle_3 -- af_delegation_and_room_reply_target_e2e::` | WP-9, WP-10, WP-5 |
| 9 | WP-12 H1 완료 조건 1·2 | `delegation.rs`의 폴링·종결, 가짜 `af` | Class A | 같음 | 위와 같은 시험 대상 | WP-11 |
| 10 | WP-13 H1 조건 3, 영수증, 봉인 | 변조 판정 모듈, `af_delegations`, 완료 알림 문구 | Class A | 같음 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --lib -- tamper_verdict` | WP-12 |
| 11 | WP-14 CI에서 돌지 않는 시험의 축소 전용 목록 | `af-adr-lint` 규칙, 목록 파일 | 규칙은 영구, 목록은 이행기 | 없음 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-adr-lint` | WP-5 |
| 나란히 | WP-15 ADR-0033 개정문(P14 재개 조건, D4 정정, H1 표 갱신) | `A33` | 문서 | 없음 | `sh tools/lint-diff.sh --staged` | 없음 |
| 별도 | H-D4 관찰 게이트 등록 | 로컬 프로필 파일 | 프로필 값 | 없음 | §6의 5번 절차 | 없음 |

## 4. 조각 상세

### 4.0 모든 조각에 적용하는 규칙

- ADR-0001: 기본 점검 10항목과 8원칙(`docs/adr/0001-coding-and-design-principles.md:11,24`), 주석 금지(`:44`), 레이아웃 실측(`:57`), 한국어 문구는 `write-for-work` 검토(`:75`), 기능·린트·CI 규칙은 서로 다른 PR(`:95-97`).
- ADR-0002: Class A/B와 삭제 조건(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md:36`), Class A는 Lane 1(형식 모델, 차등 동치성, 적대적 리뷰, 부정 시험, `:47`).
- ADR-0008: 새 화면 요소는 `theme.rs`와 Web SSOT의 토큰만 쓴다(`docs/adr/0008-design-system-ssot-and-shared-components.md:30,62`). 코드와 화면 문구에 외부 제품 이름 0건.
- ADR-0029: 새 기능 표지 체계를 만들지 않는다(`A29:47`). 요청 DTO는 모르는 필드를 거절한다(`A29:56`). 관문을 들이는 PR은 결함을 주입해 실패를 보인다(`A29:107-119`).
- 완료 정의: 사용자에게 보이는 동작을 바꾸는 PR은 실서버 여정 시험을 붙인다. 돌지 못한 검사는 `미실행(<사유>)`로 적는다(`REVIEW.md:126-141`).
- 리뷰는 3라운드까지다(`REVIEW.md:5`).
- 작업 순서와 금지: 시험 먼저, 끄면 실패 확인, 유료 호출 시험 금지, 계약을 혼자 바꾸지 않음(`design/SPEC/IMPLEMENTER-GUIDE.md:58,59,65,66,74`).
- 공통 수락: `sh tools/lint-diff.sh --staged` 위반 0, `sh tools/check-adr-ci.sh` 종료 코드 0.

### WP-1 봇 쓰기 범위 계약(`af-protocol`)

- **범위.** `server-rs/crates/af-protocol/src/bots.rs`(새 파일)에 타입 셋을 둔다. `BotWriteScopeReason`(`as_configured`, `repo_tree`, `workspace_unverified`), `mode`로 구분하는 열거형 `BotDirectWriteScope`(`read_only { reason }`, `workspace_write`, `unavailable { reason, blockedBy: string }`), `BotEffectiveWriteScope { direct }`. 유효한 상태만 표현되고 TS에서는 판별 유니온이 된다(선례 `CapabilityState`). 필드 이름은 컨테이너 수준 camelCase(`rename_all_fields`)로 정한다. `blockedBy`는 전송 형식만 기능 id 문자열이고(`capabilities.rs:119`와 같은 열린 id 규칙, `CONTRACTS.md` §28) 서버는 `CapabilityId`를 받는 생성 함수 `BotDirectWriteScope::unavailable`로만 만든다. 설정값 열거형은 이 조각에서 공유 타입으로 옮기지 않는다(서버 `providers/mod.rs:780`, GPUI `bots_pane.rs:266`, Web `bots-api.ts:150`이 각자 선언한 그대로 둔다, 안 (가)의 범위). `ts_contracts.rs`의 등록에 세 타입을 `bots.ts`로 올리고 생성 파일을 커밋한다. 왕복 시험과 불변식(`unavailable`은 `blockedBy` 필수, `read_only`는 `reason` 필수) 시험을 둔다.
- **넣지 않는 것.** `BotSummary` 전체를 옮기지 않는다. 새 필드의 타입만 공유한다.
- **대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 새 필드의 타입만 `af-protocol`에 둔다 `[권고]`** | `af-protocol` 파일 하나, 생성 파일 하나 | 작다. 새 필드는 처음부터 중복 선언이 없다. G2 방향과 같다 | `BotSummary`의 나머지 키는 여전히 클라이언트마다 따로 선언돼 있다 |
| (나) `BotSummary` 전체를 `af-protocol`로 옮긴다 | DB의 봇 JSON 조립(`DB/read_bots.rs:366` 일대), `DP/src/bots.rs`, GPUI, Web, 모바일 DTO | G2의 "중복 클라이언트 구조체 0건"(`A29:54`)에 봇이 들어간다 | ADR-0033의 범위를 넘는다. 봇 응답의 키 전부를 한 PR에서 맞춰야 한다. G2의 후속 작업으로 남기는 편이 맞다 |
| (다) 이전 판의 응답 파일과 키 소비 검사 | 서버 시험, 클라이언트 시험 셋, 도구 | 타입을 옮기지 않고도 어긋남을 잡는다 | G2와 중복이다(§2) |

- **계약·ADR.** `CONTRACTS.md` 변경 없음. ADR-0029 G2를 따른다.
- **분류.** Class A. G2 관문의 일부다(`A29:94`). 삭제 조건 없음.
- **모델 의무.** 없다. 타입 선언이다.
- **수락 명령.** 표의 `gen-ts-contracts --check`, `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-protocol`, `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools`(생성 파일 목록을 고정한 시험 포함), `cargo run --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-desk-tools -- contract-parity-gate --repo-root .`.
- **끄면 실패.** Rust 타입의 값 하나의 이름을 바꾸고 생성 파일을 그대로 두면 `--check`가 실패한다(G2의 변이 증명, `A29:114`). 생성 파일을 손으로 고쳐도 같다.
- **화면.** GPUI, Web, iOS, Android 모두 변화 없음. 이 조각은 서버 응답을 바꾸지 않는다.

### WP-2 권한 단일 입구와 응답 필드(동작 불변)

봇 턴 권한을 정하는 길을 하나로 모으고, 그 결과를 봇 응답에 싣는다. 권한 규칙은 바꾸지 않는다.

- **범위.**
  1. `DS/providers/mod.rs`에 `resolve_bot_turn_permission(BotTurnPermissionInput) -> BotTurnPermission`을 둔다. 입력은 `{ profile, write_mode, context }`, 출력은 `{ permission, write_scope }`다. 안에서 기존 `for_bot_turn`의 표(`:852-908`)를 그대로 부른다. `for_bot_turn`은 모듈 밖에서 부를 수 없게 내린다.
  2. 운영 호출처 여덟(N1)과 시험 호출(`DS/bot_chat_runner.rs:8508,10007`, `DS/providers/claude.rs:2382`, 통합 시험 셋, 노트 §1.9의 F4)을 새 입구로 옮긴다.
  3. 프로바이더 지원 검사를 묶는다. `ensure_provider_supports_bot_turn(provider, &BotTurnPermission)`이 기존 `ensure_provider_supports_permission`(`:141-151`)을 부른다. 지금은 결과가 같다.
  4. `DS/routes_batch3/bots_platform.rs`에 봇 JSON에 `effectiveWriteScope`를 더하는 함수 하나를 두고, 봇을 돌려주는 응답(목록 `:3664`, 상세, 생성, 수정)이 모두 거친다. 값은 1:1 메시지 관문이 쓰는 것과 같은 맥락(봇의 기본 본문, `bot_turn_context_for_direct_body(bot, null)`)으로 1번을 부른 결과에 3번의 판정을 얹은 것이다. 직렬화는 WP-1의 타입으로 한다. `af-desk-db`는 고치지 않는다.
  5. `DP/src/bots.rs`의 `BotSummary`와 `BotDetail`에 `effective_write_scope`를 더한다. 타입은 클라이언트 쪽 감싸기 열거형 `Known(af_protocol::bots::BotEffectiveWriteScope)`/`Unrecognized(serde_json::Value)`의 `Option`이다. `#[serde(default, deserialize_with = …)]`로 관대하게 읽는다: 필드가 없으면(옛 서버) `None`, 아는 모양이면 `Known`, 모르는 `mode`·`reason`이나 모양이 틀린 값이면 원문을 담은 `Unrecognized`다. 그냥 `Option`으로 두면 봇 하나의 모르는 값이 목록 전체 디코딩을 실패시킨다(`DP/src/bots.rs:1686-1690`). 시험: 모르는 `mode`인 봇과 모르는 `reason`만 가진 봇이 섞인 목록이 디코딩되고 두 봇만 `Unrecognized`다. 관대한 읽기를 끄면 실패한다. 서버 응답은 `BotDirectWriteScope::unavailable`로 만든다(4번).
- **이 시점에 필드가 내는 값.** Claude·Codex 봇은 `read_only`(사유 `as_configured`) 또는 `workspace_write`. AGY 봇은 `workspace_write`이거나, 읽기 전용 설정이면 `unavailable`(사유 `as_configured`, `blockedBy: "providers.agy_read_only"`)다. 뒤쪽은 오늘도 실제로 거절되는 조합이다(N2).
- **`direct`만 두는 이유.** 세션 `@봇`과 그룹 룸의 유효 권한은 그 턴의 맥락과 cwd에 달려 있어 봇 단위 값으로 낼 수 없다. 파일 경로는 싣지 않는다.
- **계약·ADR.** 계약 변경 없음. 응답에 키 하나가 는다.
- **분류.** Class A. 삭제 조건 없음.
- **모델 의무.** 새 모델 없음. `bot_chat_runner.rs`와 `session_runner.rs`를 고치므로 `failover_model`, `resume_reseed_model`, `stream_fanout_model`, `session_failover_model` 넷에 드리프트 표시가 뜬다(N15). 절차는 `design/model/README.md:284`다. diff가 전이를 바꾸지 않았음을 확인하고, 네 모델을 다시 돌려 저장된 출력과 같음을 보이고, `coverage.tsv`의 `sync_commit`을 올린다. `room_runner.rs`는 어느 모델도 덮지 않는다.
- **수락 명령.**

```sh
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --lib -- resolve_bot_turn_permission resolved_permission_for_bot_turn
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test s8_bundle_3 -- bot_write_scope_e2e::
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test s8_bundle_4 -- provider_conformance:: bot_resume_reseed_e2e::
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test s8_bundle_1 -- agy_ro_failclosed_e2e::
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-protocol --test bots_write_scope_real_server_e2e
cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict
```

  - `bot_write_scope_e2e`(새 통합 시험): 실제 서버에 봇을 만들고 목록·상세·수정 응답의 `effectiveWriteScope`가 같은 봇의 턴 시작 권한과 같은지 본다. 프로바이더는 오프라인 가짜 CLI다.
  - `bots_write_scope_real_server_e2e`(새 `desk-protocol` 시험): 기존 실서버 시험처럼 서버 바이너리를 띄우고(`DP/tests/project_add_real_server_e2e.rs:80-198`, 노트) 응답을 `BotSummary`로 읽어 필드가 `Some`이고 값이 맞는지 본다.
- **끄면 실패.**
  1. 응답에 필드를 더하는 함수가 설정값을 그대로 내게 하면 AGY 읽기 전용 봇 사례에서 `unavailable`이 나오지 않아 `bot_write_scope_e2e`가 실패한다.
  2. `BotSummary`에서 새 필드를 지우면 `desk-protocol` 실서버 시험이 컴파일되지 않는다.
  3. 호출처 하나를 옛 함수로 되돌리면 컴파일되지 않는다(가시성).
- **화면.** 네 표면 모두 변화 없음. 클라이언트는 모르는 키를 무시한다 `[미확인: iOS, §8]`.

### WP-3 유효 권한 표시(GPUI)

- **범위.**
  1. `bot_summary_to_view`를 `GP/src/main.rs:11727`에서 `bots_pane.rs`의 `BotListItemView::from_summary`로 옮긴다. 시험 파일 둘의 복사본(`GP/tests/composer_real_server_journey.rs:494`, `bot_genui_skills_g66_g67_real_server.rs:269`)을 지우고 옮긴 함수를 부르게 한다.
  2. `BotListItemView`(`bots_pane.rs:1091-1104`)에 `effective_write_scope`를 싣는다.
  3. `render_write_mode_card`(`:14795`)는 선택 칸을 설정값으로 그리고, 그 아래에 "지금 적용되는 권한"을 새 필드로 그린다. `mode`가 설정과 다르거나 `unavailable`일 때 안내 줄 `bots-write-scope-notice`를 낸다. `Unrecognized`는 기존 설정값 정규화(`bots_pane.rs:271-276`, Web `bots-api.ts:379-381`)와 WP-4처럼 읽기 전용으로 보고 안내 줄을 낸다. 필드가 없으면(`None`, 옛 서버) 안내 줄을 내지 않는다. 문구는 상수다. 초안 둘: `repo_tree`+`read_only`는 "프로젝트 저장소에 연결된 봇은 1:1 대화에서 읽기 전용으로 동작합니다. 저장소를 바꾸려면 코딩 작업으로 맡기세요." `unavailable`은 "이 프로바이더는 읽기 전용 실행을 지원하지 않아 이 봇의 1:1 대화를 시작할 수 없습니다. Claude나 Codex를 고르세요."
  4. "작업 폴더 수정"의 설명(`:296` 일대)을 "전용 작업 폴더 안에서 파일을 만들고 수정합니다. 프로젝트 저장소 안에서는 읽기 전용입니다."로 바꾼다. 이 문장은 WP-6 전에는 앞 절반만 참이므로, **이 문구 변경만은 WP-6의 PR에 넣는다.**
  5. 진단 줄(`:15341`)에 `effectiveWriteScope`의 원문 값을 더한다. `Unrecognized`면 담아 둔 원문을 그대로 보인다.
  6. 갤러리에 상태 둘을 더한다. 저장소 강등과 `unavailable`이다. 봇 화면의 갤러리 픽스처(`GP/src/gallery/fixtures/bots_chat.rs`)가 권한 카드까지 그리는지는 `[미확인]`이고, 그리지 않으면 권한 카드가 보이는 상태를 등록부에 더한다.
- **분류.** Class A 변경의 표시 쪽. 삭제 조건 없음. 갤러리 자체는 Class B다(ADR-0026 §3).
- **모델 의무.** 없다.
- **수락 명령.**

```sh
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui --features desk-gpui/test-support --test bot_write_scope_real_server_journey
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui --features desk-gpui/test-support --test composer_real_server_journey --test bot_genui_skills_g66_g67_real_server
sh tools/gallery-gate.sh
```

  - 새 여정 시험은 기존 틀(서버 바이너리를 띄우고 `AF_DESK_HOME`을 임시 폴더로, `composer_real_server_journey.rs:310-373`)을 따른다. 이 조각에서는 AGY 읽기 전용 봇의 `unavailable` 안내와 Claude 봇의 안내 없음을 본다. 저장소 강등 사례는 서버가 아직 내지 않으므로 WP-6에서 더한다.
  - 세 명령 모두 macOS에서만 돈다(`tools/gallery-gate.sh:63-66`). CI에 올릴 길이 없다. 출력을 PR에 붙인다.
- **끄면 실패.**
  1. `from_summary`가 새 필드를 넘기지 않게 하면 여정 시험의 `unavailable` 사례에서 안내가 나오지 않는다.
  2. 안내의 조건을 `write_mode`로 바꾸면, 설정이 같은 두 봇(Claude 읽기 전용, AGY 읽기 전용)의 화면이 같아져 실패한다.
- **레이아웃 실측.** 갤러리 게이트가 창 크기 다섯과 다크·라이트에서 잰다. 수정 전·후 표를 PR에 붙인다(`docs/adr/0001-coding-and-design-principles.md:57`).
- **화면.** GPUI: 위. Web: WP-4. iOS, Android: 권한을 그리는 화면이 없다(이전 판에서 확인, 새 트리에서는 `writeMode`가 DTO·모델·매퍼·시험 파일에만 있는 것까지 다시 봤다).

### WP-4 유효 권한 표시(Web)

- **범위.** `bots-api.ts`의 `BotApiSummaryRow`(`:152-160`)에 `effectiveWriteScope`를 생성된 타입으로 더한다. `mapApiBotToRosterItem`(`:407-416`)이 넘긴다. 모르는 값은 읽기 전용 쪽으로 읽는다(기존 `normalizeBotWriteMode`와 같은 자리). 권한 탭(`bot-workspace.tsx:4686-4718`)에 안내 `data-testid="bot-write-scope-notice"`를 더한다. 권한을 바꾼 뒤에는 수정 응답의 값을 반영한다. 설명 문구(`:586`) 변경은 WP-3과 같은 이유로 WP-6의 PR에 넣는다. contracts 패키지에 손으로 쓴 스키마를 더하지 않는다.
- **분류.** WP-3과 같다.
- **모델 의무.** 없다.
- **수락 명령.** `pnpm --dir app run e2e -- bot-write-scope.spec.ts`(실서버 대상 Playwright, `REVIEW.md:128`), 보조로 `pnpm --dir app --filter ./apps/web exec vitest run test/bot-write-scope.test.tsx`, `pnpm --dir app typecheck`. Playwright 명세가 실서버를 어떻게 띄우는지는 기존 명세를 따른다 `[미확인: 기동 방식]`.
- **끄면 실패.** `mapApiBotToRosterItem`이 필드를 버리게 하면 Playwright의 `unavailable` 사례에서 안내가 없다. 수정 응답 반영을 지우면 "프로바이더를 AGY로 바꾼 읽기 전용 봇" 사례에서 안내가 뜨지 않는다.
- **화면.** Web: 위. GPUI, iOS, Android: 변화 없음.
- **레이아웃 실측.** 권한 탭의 안내와 선택기의 경계 상자를 좁은 폭과 넓은 폭에서 재서 전·후 표를 붙인다.

### WP-5 CI 단계 배선(#578 병합 뒤)

**PR #578이 병합되기 전에는 `tools/check-adr-ci.sh`를 고치지 않는다.** 그 PR이 같은 파일에 Stage 11을 더하고 선언표 시험을 고친다(N14).

- **범위.** 아래 실행을 단계에 붙이고 `tools/test-check-adr-ci-ssot.sh`의 선언표를 같이 고친다.

| 붙이는 실행 | 왜 지금 안 도는가 |
|---|---|
| `af-desk-server`의 시험 대상: `agy_ro_failclosed_e2e`, `bot_resume_reseed_e2e`, `bot_write_scope_e2e`, `af_delegation_and_room_reply_target_e2e` | Stage 8이 `provider_conformance` 하나만 돌린다(`tools/check-adr-ci.sh:129`) |
| `af-desk-server`의 단위 시험 가운데 권한 표와 cwd 판정(`--lib -- resolve_bot_turn_permission resolved_permission_for_bot_turn classify_bot_cwd bot_workspace_write`) | Stage 4가 컴파일만 한다 |
| `cargo test -p af-protocol` | 어떤 단계에도 없다(노트 §3.3) |
| `desk-protocol`의 `bots_write_scope_real_server_e2e` | Stage 5가 clippy만 한다 |
| `af-desk-tools contract-parity-gate --repo-root .` | #578 뒤에도 어떤 단계에도 없다(노트 §3.1) |
| `cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict` | 어떤 단계에도 없다(N15) |

- **어디에 붙일지: 대안 비교.**

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) 기존 단계의 대상 목록을 늘린다 `[권고]`**: Stage 8의 시험 대상을 목록으로, Stage 5에 `desk-protocol` 시험 대상을, Stage 10에 `af-protocol`과 두 점검을 | `check-adr-ci.sh`, 선언표 시험 | 단계 수가 11로 남는다. workflow의 단계 이름("11-stage", #578이 고친 줄)과 "N단계"를 적은 문서를 고치지 않아도 된다. 동결된 workflow와 어긋나는 곳이 생기지 않는다 | 단계의 이름과 하는 일이 조금 넓어진다(Stage 5는 clippy에 시험이 더해진다) |
| (나) Stage 12를 새로 둔다 | 위에 더해 "N단계" 문서들, 그리고 workflow의 단계 이름 | 하는 일이 한 단계에 모인다 | workflow의 "11-stage" 표기가 틀린 채 남는다. 동결이라 고칠 수 없다 |

- **시간.** workflow 제한은 20분이고 고칠 수 없다(동결). 최근 실행은 5분 반에서 12분이고 #578이 실서버 관문 하나를 더한다(N14). 구현자는 붙이는 실행마다 로컬 시간을 재서 PR에 적는다. 합이 남은 여유를 넘으면 멈추고 묻는다(§6의 2번). 그때 뺄 수 있는 것은 실서버를 띄우는 `desk-protocol` 시험이고, 뺀 것은 로컬 증거로 남긴다.
- **넣지 않는 것.** `server-rs` 전체 시험, `app`의 vitest 전체, GPUI 시험, Playwright. 앞의 둘은 시간을 재지 않았고 20분 안에 든다는 근거가 없다 `[미확인]`. 뒤의 둘은 macOS와 브라우저가 필요하다. 전부 돌리는 일은 동결이 풀린 뒤의 과제로 WP-14의 목록에 남긴다.
- **분류.** 영구. 결정적 CI 검사는 호스트가 계속 갖는다(`docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md:65-67`). 삭제 조건 없음.
- **모델 의무.** 없다.
- **수락 명령.** `sh tools/test-check-adr-ci-ssot.sh`, `sh tools/check-adr-ci.sh`. `tools/check-adr-ci.sh`는 정책 경로라 사람 검토 대상이다(`server-rs/crates/af-review-gate/src/policy.rs:49-61`).
- **끄면 실패.** 버리는 가지에서 권한 표 시험의 기대값 하나를 틀리게 바꿔 CI가 실패하는 실행을 만들고 링크를 PR에 붙인다. 그 커밋은 병합하지 않는다. 선언표와 실제 단계가 어긋나면 선언표 시험이 실패한다(기존 장치).
- **화면.** 없음.

### WP-6 H4·H5·D5 집행

`A33:454-466`의 H5 1·2·3번, H4 1·2·4번, `A33:211-226`의 D5 1·2번을 닫는다. 사람 결정 (가)(AGY는 거절)를 반영한다.

- **범위.**
  1. **cwd 종류 판정.** `DS/workspace_isolation.rs`에 `classify_bot_cwd(cwd) -> BotCwdKind`를 둔다. 값은 `Isolated`, `RepoTree`, `Unverified`다. 같은 파일의 `has_git_worktree_marker`(`:236-261`)를 그대로 쓴다. 쓰기 잠금이 git 루트를 찾는 판정과 권한 판정이 같은 함수를 보게 된다.

| 경우 | `has_git_worktree_marker` | ADR의 규칙(`A33:463`) | 이 계획의 판정 | 봇 쓰기 |
|---|---|---|---|---|
| cwd나 조상에 `.git` 디렉터리(`HEAD`나 `objects` 있음) | 참 | 저장소 | `RepoTree` | 닫음 |
| cwd나 조상에 `.git` 파일(`gitdir:` 줄) | 참 | 저장소 | `RepoTree` | 닫음 |
| 이름이 `.git`인 항목이 있으나 위 둘이 아님(빈 디렉터리, 다른 내용의 파일, 너무 큰 파일) | 거짓 | 저장소 | `Unverified` | 닫음 |
| `.git`의 메타데이터를 읽다 오류(없음 말고) | 거짓 | — | `Unverified` | 닫음 |
| cwd에 `.agent-flow` 항목 | 보지 않음 | 저장소 | `RepoTree` | 닫음 |
| 위 어느 것도 아님 | 거짓 | 저장소 아님 | `Isolated` | 설정대로 |

     쓰기가 열리는 집합은 ADR의 규칙과 같다. 기존 함수만으로는 셋째·넷째·다섯째 줄이 열리므로, 판정 함수가 "이름이 `.git`인 항목이 있는가"와 `.agent-flow`를 따로 본다. 글자 그대로의 경로와 `canonicalize`한 경로 둘 다에서 조상을 훑는다. 보호 이름 둘은 이 파일의 상수 한 곳에만 둔다.
  2. **단일 입구에 규칙을 넣는다.** `BotTurnPermissionInput`에 `cwd_kind`를 더한다. 구조체 필드라 호출처 여덟이 값을 주지 않으면 컴파일되지 않는다. 결과가 `BotWorkspaceWrite`이고 `cwd_kind`가 `Isolated`가 아니면 `for_bot(profile)`로 내리고 `write_scope.reason`을 `repo_tree` 또는 `workspace_unverified`로 적는다.
  3. **cwd를 한 번만 본다.** cwd가 정해지는 자리에서 한 번 판정해 턴 구조체에 싣는다.

| 호출처 | cwd를 얻는 곳 |
|---|---|
| `bot_chat_runner.rs:924`(요청 시점의 AGY 사전 검사. 라우트 `bots_platform.rs:1801,1847,1861,6055`, `schedule.rs:2912`가 부른다) | Direct는 1:1 cwd를 폴더를 만들지 않고 계산하는 함수(`turn_cwd` `:4861`에서 경로 계산을 갈라 냄). Room은 룸 작업 폴더. Routine은 항상 읽기 전용이라 무관 |
| `:2301`(`resolve_with_spec`) | `spec.cwd` |
| `:2759`(패스 실행), `:3801`(failover 후보 거름), `:5998`(재개 결속 해시) | `BotCliTurn`에 실린 값(`cli.cli.cwd`, `:6004`) |
| `room_runner.rs:1736,2382` | 룸 작업 폴더 `[미확인: 두 자리에서 쓰는 변수 이름]` |
| `session_runner.rs:5518` | 세션 cwd. 지금은 권한을 먼저 정하고 cwd를 뒤에 구한다(`:5555-5558`). 순서를 바꾼다 |

  4. **읽기 전용을 집행하지 못하는 프로바이더는 거절한다.** 새 코드에 프로바이더 이름 분기를 두지 않는다. 규칙으로 내려간 권한을 기존 `ensure_provider_supports_permission`(`DS/providers/mod.rs:141-151`)에 그대로 넘기고 그 함수가 낸 오류를 받는다. 지금 그 함수는 표지를 읽지 않는다. `provider == SupportedProvider::Agy`로 분기하고(`:145-148`), 표지 행(`DS/capability/misc.rs:136-140`)은 경로가 없는 고정값이다. 표지 판정으로 바꾸는 일은 아래 9번이다. 지금 이 검사에 걸리는 프로바이더는 AGY 하나다. 오류 코드(`capability_unavailable`), 표지, 사유(`disabled`)는 기존 그대로이고 새 표지나 새 오류 코드는 만들지 않는다(`A29:47`). 달라지는 것은 문구다. 강등 사유가 `repo_tree`나 `workspace_unverified`일 때 저장소용 문구를 쓴다. 기존 상수(`DS/providers/mod.rs:118`)의 말투를 따르는 새 상수이고, 프로바이더 표시 이름은 호출 인자에서, 표지 id는 받은 오류에서 끼운다. 초안: "Bot turns inside a project repository run read-only, and {provider} does not enforce read-only permission locks yet ({capability}). Select a provider that supports read-only, or delegate the change as a coding task." 같은 구조의 다른 제품도 "읽기 전용은 그 능력을 알린 프로바이더에만 주고 나머지는 서버가 거절한다"로 적는다(§11의 1번). 내려간 권한을 넘겨야 하는 자리는 봇 턴에서 이 검사가 도는 여섯이다(ADR-0033 §5.6 H4의 6번과 같다). 앞의 다섯은 지금 cwd 없이 `for_bot_turn`으로 권한을 다시 계산하고, 여섯째는 요청에 실린 권한을 본다. 하나라도 내리기 전 권한을 보면 저장소 트리의 AGY 턴이 `BotWorkspaceWrite`로 통과한다. 여섯 자리가 모두 2번의 입구가 낸 권한을 쓰면 요청 시점에는 HTTP 응답으로, 실행 시점에는 턴 오류로 같은 문구가 나가고, 저장소 턴의 failover 후보에서 그 프로바이더가 빠진다. 프로세스는 띄우지 않는다.
     - 요청 시점의 사전 검사(`DS/bot_chat_runner.rs:924-929`). 라우트가 이 결과로 HTTP 거절을 바로 돌려준다(`DS/routes_batch3/bots_platform.rs:4300,6125`).
     - `resolve_with_spec`(`DS/bot_chat_runner.rs:2301-2310`).
     - 패스 실행(`DS/bot_chat_runner.rs:2758-2765`).
     - failover 후보 거름(`DS/bot_chat_runner.rs:3801-3806`).
     - 그룹 룸의 패스 실행(`DS/room_runner.rs:1736-1743`).
     - `try_launch`(`DS/providers/mod.rs:65-66`). 검사가 어댑터의 `launch`보다 먼저 돈다. 요청을 채우는 자리가 내린 권한을 실어야 한다. 봇 쪽에서 확인한 호출처는 `DS/bot_chat_runner.rs:1991,2854`와 `DS/room_runner.rs:1822`다. `DS/routes_batch3/bot_genui_skills.rs:445`의 호출은 이 의무의 대상이 아니다. 봇 턴의 권한 계산(`for_bot_turn`, `DS/providers/mod.rs:852`)을 거치지 않고 `ResolvedPermission::from_parts(NoTools, UnattendedReject, true)`로 값을 고정해 싣는다(`DS/routes_batch3/bot_genui_skills.rs:439-443`).
  5. **재개 결속 해시.** `build_binding_hash_for_cli`(`:5988-6004`)가 같은 입구를 쓴다. 저장소에 연결된 `workspace_write` 봇은 해시의 권한 줄이 바뀌어 CLI 세션이 한 번 재시드된다. `af-resume-binding/2`의 필드 구성은 그대로다(`:1492`).
  6. **AGY 경로 규칙(D5 1·2번).** `DS/agy_acp.rs:948-994`의 편집 종류 분기에 "대상 경로의 구성 요소에 보호 이름이 있으면 거부"를 더한다. 글자 그대로의 경로와 푼 경로 둘 다에 적용한다. 4번 뒤에는 AGY가 저장소 트리에서 돌지 않으므로, 이 규칙은 격리 폴더 안에 생긴 중첩 저장소와 심볼릭 링크 우회를 막는 바닥이다(`A33:224`).
     - **적어 두는 후보(이 조각의 범위 아님).** 에이전트가 자기 CLI의 허용 목록 파일을 고쳐 호스트의 승인을 끌 수 있다는 지적이 있다(§11의 2번). AGY가 cwd에서 읽는 설정·정책 파일이 무엇인지는 `[미확인]`이다. 확인되면 그 경로를 같은 보호 이름 상수에 더하는 것이 한 줄 변경이다. 확인 전에는 넣지 않는다. 근거 없이 경로를 막으면 시험이 "끄면 실패"를 보일 대상이 없다.
  7. **응답 필드.** WP-2의 함수가 1:1 cwd의 종류를 넣어 부른다. 저장소에 연결된 Claude·Codex 봇은 `read_only`/`repo_tree`, AGY 봇은 `unavailable`/`repo_tree`/`blockedBy`가 된다.
  8. **화면 문구.** WP-3과 WP-4에서 미뤄 둔 "작업 폴더 수정" 설명 두 줄을 이 PR에서 바꾼다. GPUI 여정 시험과 Playwright 명세에 저장소 강등 사례를 더한다.
  9. **프로바이더 지원 검사를 표지 판정으로 바꾼다(ADR-0033 §5.6 H4의 7번).** `ensure_provider_supports_permission`이 프로바이더 이름 대신 표지 행의 상태를 읽게 한다. 프로바이더에 읽기 전용 표지 행이 있고 그 상태가 `available`이 아니면 읽기 전용·무인 권한의 턴을 거절한다. `af.worker.agy`가 핸들러에서 행의 상태를 읽는 것과 같은 배선이다(`docs/adr/0027-desk-capability-flags-and-fail-closed-gate.md:68`). 새 표지는 만들지 않고 기존 행 `providers.agy_read_only`를 읽는다(`A29:47`). 지금 그 행의 상태가 `disabled`라 동작은 바뀌지 않는다. 표지 행의 상태를 시험에서 바꿔 볼 수단이 지금 있는지는 `[미확인]`이다. 없으면 검사를 둘로 나눈다. 상태를 인자로 받는 순수 판정과, 행에서 상태를 읽어 그 판정을 부르는 얇은 층이다. 시험은 앞의 것을 본다.
- **계약·ADR.** `C:1351`, `C:1407`을 구현 쪽에서 맞춘다. 계약 문구는 바꾸지 않는다. ADR-0024와 달라지고 개정은 WP-7이다(`A33:457,465`).
- **분류.** Class A(권한·격리). 삭제 조건 없음. 프로바이더 CLI가 같은 차단을 기본으로 내고 그 집행을 유료 호출 없이 확인할 수단이 생기면 집행을 넘기되 거부 시험은 남긴다(`A33:228`). AGY 거절은 두 겹이다. 첫 겹은 `ensure_provider_supports_permission`이고 9번이 표지 판정으로 바꾼다. 둘째 겹은 AGY 전송 첫머리의 검사다(`DS/agy_acp.rs:3447-3455`, 들어가는 자리는 `DS/providers/drivers.rs:524-525`). 둘째 겹은 표지를 읽지 않고 권한 값만 본다. 그래서 9번을 끝내고 `providers.agy_read_only`를 `available`로 바꾸는 것만으로는 실제 턴이 풀리지 않는다. 다시 여는 데는 둘이 다 있어야 한다: (1) 9번이 들어가 있고 표지가 `available`이 된다. (2) AGY 어댑터가 읽기 전용·무인 권한을 집행하게 하는 변경이 들어오고, 그 같은 변경이 둘째 겹을 지우거나 같은 표지로 판정하게 바꾼다. 이 조각(WP-6)은 둘째 겹을 건드리지 않는다. 집행이 생기기 전에 표지가 잘못 켜져도 한 겹이 남게 하려는 것이다. 9번 전에는 `DS/providers/mod.rs:145-148`의 이름 분기도 남아 있어 표지만 바꿔서는 첫 겹도 풀리지 않는다.
- **모델 의무.** 새 모델 없음. 상태 전이가 없는 경로 판정과 권한 강등이다(`A33:232,494`). 예외 사유를 이슈에 적는다(`IMPLEMENTER-GUIDE.md:167`). 드리프트 점검은 WP-2와 같은 네 모델이다. `resume_reseed_model`은 다시 돌려, 권한 줄이 바뀐 해시가 기존의 "결속이 바뀌면 재시드" 전이로 들어가는지 확인한 사실을 PR에 적는다.
- **수락 명령과 끄면 실패.**

| 시험 | 명령 | 끄면 실패 |
|---|---|---|
| 권한 표: 저장소 cwd × (Direct, 쓰기 가능 Session, 단일 타깃 Room) × (Claude, Codex, AGY). Claude·Codex는 읽기 전용, AGY는 `capability_unavailable`. 격리 cwd에서는 아홉 칸 모두 기존대로 쓰기 | `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --lib -- resolved_permission_for_bot_turn`(기존 시험 `DS/providers/mod.rs:1728`을 넓힘) | 강등 분기를 지우면 저장소 cwd의 아홉 칸이 전부 `BotWorkspaceWrite`로 나와 실패한다 |
| cwd 판정: 위 표의 여섯 경우와 심볼릭 링크 cwd | `... --lib -- classify_bot_cwd` | 이름 검사를 지우면 셋째 줄이 `Isolated`가 된다. `.agent-flow` 검사를 지우면 다섯째 줄이 `Isolated`가 된다 |
| AGY 경로 거부: 경로 5종(`.git/hooks/x`, `.agent-flow/profiles/x`, `sub/.git/config`, `.git`을 가리키는 심볼릭 링크, worktree의 `.git` 파일) × 맥락 2. 보통 파일은 허용 | `... --lib -- bot_workspace_write`(기존 시험 `DS/agy_acp.rs:7340`을 넓힘) | 제외를 끄면 열 사례가 허용이 된다 |
| 실서버: 저장소 연결 봇의 AGY 턴이 프로세스 0개, 대체 실행 0개로 거절되고 문구가 저장소용이다. Claude·Codex 가짜 CLI가 받은 인자가 읽기 전용이다 | `... --test s8_bundle_4 -- provider_conformance::` 및 `... --test s8_bundle_3 -- bot_write_scope_e2e::` 및 `... --test s8_bundle_1 -- agy_ro_failclosed_e2e::` | 강등을 끄면 가짜 CLI가 `sandbox_mode="workspace-write"`와 쓰기 규칙을 받는다. 이 시험이 보는 장치는 Desk 안의 강등이다. CLI의 집행을 본다고 적지 않는다(`A33:480`) |
| 검사 자리: 저장소 cwd의 AGY 턴이 4번의 여섯 자리 각각에서 걸린다. 요청 시점에는 HTTP 거절이 돌아오고, failover 후보에서는 AGY가 빠지고, 그룹 룸 패스에서는 턴 오류가 난다 | `... --test s8_bundle_3 -- bot_write_scope_e2e::` 및 `... --test s8_bundle_1 -- agy_ro_failclosed_e2e::` | 자리 하나가 cwd 종류 없이 권한을 다시 계산하게 되돌리면 그 자리의 사례에서 AGY 턴이 통과한다 |
| 표지 판정(9번, 단위 수준): 표지 행의 상태가 `available`인 구성에서는 검사 함수가 같은 AGY 권한을 거절하지 않고, `disabled`에서는 거절한다. 이 시험은 첫 겹만 본다. 실제 턴이 풀리는지는 아래 줄이 본다 | `... --lib -- ensure_provider_supports_permission` | 검사를 이름 분기로 되돌리면 `available` 구성에서도 거절돼 실패한다 |
| 다시 열 때의 실서버 시험(이 조각이 아니라 AGY 집행을 구현하는 변경이 더한다): 표지가 `available`인 서버에서 저장소 cwd의 AGY 봇 턴이 `capability_unavailable` 없이 AGY 전송 시작까지 가고, 전송이 받은 권한이 읽기 전용이다 | `... --test s8_bundle_1 -- agy_ro_failclosed_e2e::` | 둘째 겹(`DS/agy_acp.rs:3447-3455`)을 남겨 두면 턴이 거절돼 실패한다. 9번을 이름 분기로 되돌려도 실패한다. 표지가 `disabled`인 같은 서버에서는 지금처럼 거절돼야 한다 |
| 재개 결속: 같은 봇이 격리 cwd와 저장소 cwd에서 해시가 다르다 | `... --test s8_bundle_4 -- bot_resume_reseed_e2e::` | 해시 계산이 cwd 종류를 넘기지 않으면 두 해시가 같다 |
| GPUI, Web | WP-3·WP-4의 명령에 저장소 강등 사례 | 서버가 `repo_tree`를 내지 않으면 두 여정 시험이 실패한다 |
| 모델 | `cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict` | `sync_commit`을 올리지 않으면 실패한다 |

- **화면.** GPUI와 Web: 설명 문구 두 줄, 저장소 강등 안내가 실제로 뜬다. iOS, Android: 그리는 화면이 없다. AGY 거절 문구는 서버가 만든 오류라 네 표면 모두 기존 오류 표시 경로로 보인다 `[미확인: 모바일에서 이 오류가 보이는 모양]`.
- **회귀 시나리오.** `docs/qa/regression-scenarios.md` §8(`:143`)에 줄을 더한다: 저장소 연결 Claude 봇의 1:1 턴이 읽기 전용으로 돌고 안내가 보인다, 저장소 연결 AGY 봇의 1:1 턴이 이유와 함께 거절된다, 쓰기 가능 세션의 `@봇` 턴이 읽기 전용으로 돈다, 그룹 룸의 단일 타깃 턴은 룸 작업 폴더에 쓴다, 격리 폴더 안의 `.git/…` 쓰기를 AGY가 거부한다(`A33:458,466`).
- **크기와 멈춤 조건.** 시험을 빼고 600줄을 넘으면 `[추정: 임의 기준]` 멈추고 묻는다(`IMPLEMENTER-GUIDE.md:90`). 가를 수 있는 선은 6번(AGY 경로 규칙)을 먼저 내는 것뿐이다. 권한을 좁히기만 하고 화면에 닿지 않는다.
- **병합 조건.** WP-5가 먼저 병합돼 이 조각의 서버 시험이 CI에서 돈다. #578이 늦어지면 §6의 3번으로 묻는다.

### WP-7 ADR-0024 개정문

- **범위.** `docs/adr/0024-scoped-bot-workspace-write.md`의 `:38`(1:1 표), `:52`(허용 목록), `:57-60`(Claude·Codex 줄과 재개 해시)에 "cwd가 저장소 트리면 Claude·Codex는 읽기 전용, AGY는 거절"을 반영하고 `A33` §5.6을 가리킨다. 다시 여는 조건 둘을 적는다. `bot_worktrees`에 격리 worktree가 실제로 들어올 때(`A33:410`), 그리고 `providers.agy_read_only` 표지가 풀릴 때다.
- **누가.** 설계 담당이 쓰고 사람이 승인한다.
- **수락.** `sh tools/lint-diff.sh --staged` 위반 0. WP-6 병합 뒤에 낸다.

### WP-8 D1 집계기와 문맥 효율 지표

- **범위.** `af-desk-tools`에 부명령 `run-outcomes`를 더한다(N21). 입력은 파일뿐이다. `af`를 실행하지 않고, 원장과 Desk DB를 열지 않고, 서버를 부르지 않는다(`A33:107-113`, `docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md:52`).

| 입력 파일 | 어디서 얻는가 | 내는 것 |
|---|---|---|
| `af status --all --board`(`--board`), run별 `af status --project <id> --run <run> --summary`(`--summary <project>/<run>=<파일>`), run별 `--watch --events`(`--events <project>/<run>=<파일>`, 1,000건을 넘으면 같은 키로 이어 받은 쪽을 순서대로 반복, 첫 쪽이 1이 아닌 `--after-seq <n>`에서 시작하면 `--after-seq <project>/<run>=<n>`), run별 `af cost --run <run>`(`--cost <project>/<run>=<파일>`) | 사람이 `af` 읽기 동사로 저장 | ADR-0033 §4.1의 분류 여섯과 지표. 입력 모양은 af 원본(`af-board/1`, `af-events/1`, `af status --summary`의 `{"summary":{…}}`, `af-cost/1`)을 그대로 읽는다 |
| 사용량 CSV | 사람이 `GET /api/usage/export.csv`의 응답을 저장(N19) | 아래 문맥 효율 지표 |

  문맥 효율 지표. 단위는 CSV의 `threadId` 하나다.

| 지표 | 정의(CSV 열) |
|---|---|
| 턴당 입력 토큰 | `inputTokens + cacheReadTokens + cacheWriteTokens`의 중앙값과 90분위 (백분위는 정렬한 값의 nearest-rank, 순위는 올림(`n×p/100`)이라 짝수 개의 중앙값은 아래쪽 값이다) |
| 캐시 적중 비율 | `cacheReadTokens`의 합 ÷ 위 세 열의 합 |
| 컴팩션 횟수 | `turnKind`가 `compaction`인 줄의 수(기본값은 `normal`, `DB/write_usage.rs:484-485`) |
| 문맥 급감 횟수 | 같은 `threadId`의 이웃한 두 줄에서 직전 값이 10,000 이상이고 현재 값이 0보다 크며 현재 값이 직전의 65% 이하인 횟수. ADR-0022가 CLI 자동 컴팩션을 알아채는 감지기(`af-desk-server/src/work_items.rs`의 `detect_context_token_drop`, `AUTO_COMPACT_MIN_PREV_TOKENS`, `AUTO_COMPACT_DROP_PERCENT_CEILING`)와 같은 규칙이다. `lastContextTokens`가 0인 줄은 미측정(`DB/write_usage.rs:487`)이라 건너뛰고 직전 값을 덮어쓰지 않는다 |
| 프리픽스 교체 횟수 | 이웃한 두 줄에서 `prefixSha256`이 바뀐 횟수 둘 다 비어 있지 않은 이웃 값만 비교하고 빈 값은 건너뛴다 |
| 문맥 정점 | `peakContextTokens`의 최댓값 |
| 유휴 뒤 캐시 재기록 | `idleGapMs`가 있는 줄에서, 유휴 간격 구간별 `cacheWriteTokens`의 합. 캐시가 식은 뒤 다시 쓰는 비용을 본다(§11의 4번이 이 값을 쓴다) 구간은 `<5m`, `5m-<1h`, `>=1h`이고 경계는 아래 구간에 넣지 않는다(5분은 둘째 구간, 1시간은 셋째 구간) |

  재시드를 직접 세는 열은 CSV에 없다(`turnKind`의 값은 코드에서 `normal`과 `compaction` 둘만 찾았다). 그래서 "재시드 횟수"를 따로 내지 않고 문맥 급감 횟수와 프리픽스 교체 횟수로 대신 본다. 사용량 CSV에는 run id가 없다. H2 (가)라 결합 키를 더하지 않으므로(`A33:441-444`) 문맥 지표는 run별이 아니라 스레드별 표로 따로 낸다.
- **입력 모양과 사람 중단 비율(사람 결정, 2026-12-08).** 이벤트는 `af-events/1`(`schema`, `name`, `attributes["agent_flow.seq"]`, `attributes["agent_flow.run_id"]`)만 읽고 원장은 읽지 않는다. 세 입력(이벤트, `summary.run`, `af cost`의 `run`·`runs[]`·`calls[].run`)의 run id가 키의 run과 다르면 입력 불완전이다. 이 출력에는 `run.aborted`의 `cause`·`via`, `run.blocked.reason`, `attempt.reserved.cause`가 없다. `run.aborted`의 `actor.kind`는 실제로 `controller`만 나오므로(af `lifecycle.rs:4186`, `scope.rs:3455`) 사람 중단과 보류 중단을 가를 수 없다. 그래서 사람 중단 비율은 내지 않고 보고서에 `사람 중단 비율: - (af-events/1에 중단 원인 없음)`로 적는다(측정 불가). 중단은 모두 분류 3이고 나누지 않는다. 다시 여는 조건: `af-events/1`에 중단 원인 `cause` enum이 생기면 다시 연다. `run.blocked.reason`과 `attempt.reserved.cause` 분포도 내지 않는다. Desk 밖 워커 비율은 `af cost --run`의 `calls[].kind`가 전부 `host`인 run의 비율이고, 비용 파일이 없거나 `calls[]`가 비어 있는 끝 상태 run은 0이 아니라 `-`로 두고 분모에서 뺀다. 규칙 위반 잔존은 `summary.observed[]`에 `fail`인 게이트가 하나라도 있는 경우다(스택별 최신 verify를 펼친 배열이라 마지막 원소만 보지 않는다). `prs[].merged`가 참인데 `desired`가 `done`이 아닌 run(`aborted` 포함)은 끝 상태 분류보다 먼저 분류 1에 두고 따로 센다. 이벤트의 첫 `seq`는 1(또는 `--after-seq`의 다음 값)이어야 하고 쪽 사이에 빈틈이 없어야 하며, 이벤트가 0줄이거나 `desired`가 `done`인데 `run.done`이 없으면 입력 불완전이다.
- **계약·ADR.** 계약 변경 없음. H3 (가): 서버 DB에 표나 열을 더하지 않는다(`A33:446-449`). 사용량 CSV의 열 이름에 기대므로, 머리줄이 기대와 다르면 그 표를 "입력 불완전"으로 내고 종료 코드를 0이 아니게 한다.
- **분류.** Class B. 런타임에 연결되지 않아 `AFDESK_B_OFF=1` 분기는 필요 없다(`A33:145`). **삭제 조건**: `af`가 끝 상태 분포를 읽기 동사로 직접 내면 run 쪽을 지운다. 사용량 화면이나 라우트가 같은 문맥 지표를 직접 내면 문맥 쪽을 지운다.
- **모델 의무.** 없다(`A33:149`).
- **수락 명령.** `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-tools --test run_outcomes_cli`. 합성 입력의 보고서를 기대 파일과 바이트로 비교한다. Stage 10이 `af-desk-tools` 전체 시험을 이미 돌리므로 이 시험은 CI에서 돈다(노트 §3.1).
- **끄면 실패.** `A33:477`의 여섯(분류 순서, `intent_pending` 검사, seq 연속 검사, `requests[]` 분리, `prs[]` 읽기)과 다음을 더한다: 규칙 위반(4)과 미검증 병합(5)의 순서, 규칙 위반의 "하나라도 fail", `merged`이면서 `aborted`인 run, 첫 `seq`가 1이 아닌 입력, 쪽 경계의 `seq` 빈틈, 빈 이벤트 파일, `run.done` 없는 끝 상태 run, 입력 파일의 run id가 키의 run과 다른 경우(이벤트 `agent_flow.run_id`, `summary.run`, `af-cost/1`의 `run`과 `runs[]`), `--since`로 낸 다중 run 비용 파일에서 키의 run만 고르는 경우, `calls[]`가 비었거나 `kind`가 없는 비용 파일(빈 것은 `-`, 깨진 것은 입력 불완전), `seq`와 `--after-seq`의 `u64` 한계, 급감 기준 65%의 경계(정확히 35% 감소는 세고 그보다 조금 덜 줄면 세지 않음)와 직전이 정확히 10,000인 경계와 9,999, 0 토큰 줄(직전 값을 덮어쓰지 않음), 캐시 비율의 분모에서 `cacheWriteTokens`를 빼는 경우, 스레드를 섞어 이웃을 잡는 경우, 머리줄이 다른 CSV를 통과시키는 경우. 그리고 "관찰 게이트가 전부 `pass`인데 `desired`가 `done`이 아닌 run은 완료로 세지 않는다"(이전 판 §9의 1a).
- **표본 관문.** 끝난 run 30건 또는 14일 가운데 늦은 쪽을 채우기 전에는 어떤 차단·승격의 근거로도 쓰지 않는다(`A33:483-487`). 문맥 지표의 기준값은 WP-15가 정한 절차로 사람이 정한다.
- **화면.** 없음.
- **정본.** 지표 정의와 표본 관문의 정본은 ADR-0033 §4.1·§6이다. 이 절에 없는 것은 둘이고 ADR을 따른다. 문맥 지표의 표본 관문은 run 단위와 따로 스레드 단위로 있다(§6: 내보낸 범위 안에서 턴이 20개 이상이고 문맥이 측정된 스레드가 30개 이상, `from`과 `to`를 명시, 문맥 미측정 스레드와 입력 불완전은 표본에서 뺀다). 문맥 급감 횟수는 호스트 감지기의 신호 셋 가운데 이웃한 턴 사이의 급감 하나만 센다. `compact_boundary`와 한 턴 안의 정점 대비 급감은 세지 않는다(§4.1).

### WP-9 위임 종결 모델

H1의 코드 조각(WP-11–WP-13)보다 먼저다(`A33:349,435`).

- **범위.** `design/model/src/bin/delegation_model.rs`, `design/model/delegation_output.txt`, `design/model/README.md`의 표, **`design/model/coverage.tsv`의 새 행**. 행의 `covered_files`는 `DS/features/af_cli/delegation.rs`, `DB/af_delegations.rs`, `DB/write_bots.rs`(승인 CAS), E2E 시험 파일이고 `covered_symbols`는 제출·폴링·종결·승인 소비 함수다. `sync_commit`은 모델을 코드와 맞춰 본 커밋이다.
- **모델의 내용.** 이전 판의 설계를 그대로 쓴다. 성질 아홉: V1(완료면 세 조건이 모두 참), V2(`run.done` 해시 있음), T1(변조가 있으면 완료 아님, 예외는 lockfile 규칙 둘에 1회), A1(승인 1회 소비와 결속), S1(같은 `(botRunId, stepId)`에 `af` run 하나), E1(estop 뒤 제출 없음), E2(estop이 `af`를 중단시키지 않음), R1(봉인 1회, 끝 상태 불변), L1(수렴). 변이 열하나: `drop_cond_board`, `drop_cond_run_done`, `drop_cond_tamper`, `done_without_run_done_hash`, `approval_reuse`, `submit_after_estop`(여기까지가 `A33:349`가 요구한 넷), `fresh_request_id_on_retry`, `reseal_terminal`, `estop_aborts_af`, `reconcile_unchecked`, `override_any_rule`. 계약 줄은 `C:1362-1372,1377`이다. 새 트리에서 달라진 것 하나를 모델에 넣는다: 호스트 id를 얻지 못하면 제출하지 않고 실패로 끝난다(`delegation.rs:852`, `C:1362`).
- **수락 명령.**

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin delegation_model > /tmp/dm.txt; echo "rc=$?"
diff /tmp/dm.txt design/model/delegation_output.txt && echo SAME
cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict
cargo test --manifest-path design/model/Cargo.toml --bin check_model_drift
```

- **끄면 실패.** 설계 설정에서 반례 0, 변이 스물셋에서 모두 지정 반례, 성질 열일곱이 각각 하나 이상의 설정에서 반례를 낸다(`design/model/README.md`의 `delegation_model` 절, 1·2라운드 리뷰 뒤 판). coverage 행을 빼면 이후 `delegation.rs`를 고쳐도 드리프트가 뜨지 않으므로, 행이 있는지를 README의 표와 함께 리뷰에서 본다.
- **멈춤 조건.** 설계에서 반례가 나오면 코드로 막지 않고 `design-change` 이슈로 올린다(`IMPLEMENTER-GUIDE.md:159-171`).
- **화면.** 없음.

### WP-10 계약의 남은 표기와 변조 규칙 원전

- **범위.** 파일 표기는 대부분 끝났다(N18). 남은 것: `C:1366,1369`의 `test-tamper-gate.ts`, `design/SPEC/P4-BOT-PLATFORM.md:105,108`, `design/SPEC/M1.md:37,191`(뒤의 둘은 노트). 변조 규칙의 세부와 `ruleVersion`은 지워진 TS 파일에만 있었다. `git show 80de8e98a:app/apps/server/src/security/test-tamper-gate.ts`를 원전으로 규칙 명세를 `design/SPEC/notes/`에 옮기고 계약이 그 노트를 가리키게 한다. 조건, 필드, 해시 정의는 바꾸지 않는다(`A33:436`). 예외는 사람이 승인한 하나다(2026-12-08, WP-9의 E3, ADR-0033 §5 H1의 후속 결정과 §5.6 H1의 7번). `C:1362`의 위임 제출 문장에 조건을 더한다: 승인 CAS 때의 `estop_epoch`와 `af start` 직전의 `estop_epoch`가 다르면 제출하지 않고 사유 `estop`으로 실패 처리한다. 같은 줄에 이미 있는 `desk_flags.estop` 재확인(WP-9의 E1)은 지우지 않고 그 옆에 더한다. `estop_epoch`가 긴급 정지 때 오른다는 것은 `C:1377`에 이미 있다.
- **누가.** 설계 담당이 쓰고 사람이 승인한다(§6의 6번).
- **수락.** `sh tools/lint-diff.sh --staged` 위반 0. WP-9가 반례 0을 낸 뒤다.

### WP-11 H1 제출 경로의 남은 것

origin, `stepId` 형식, `--host`는 닫혔다(N16). 남은 것은 넷이다.

- **범위.**
  1. `--request-id`를 고정 네임스페이스와 `botRunId + ":" + stepId`의 UUIDv5로 만든다(`C:1362`). 지금은 `new_uuid()`다(`delegation.rs:690`, `DB/write.rs:95`). 네임스페이스 상수는 contracts 패키지에 있다(`app/packages/contracts/src/bots/schemas.ts:10`). Rust 쪽 상수를 `af-protocol`에 두고 생성 계약으로 내보내 두 쪽이 같은 값을 보게 한다. `uuid`의 `v5` 기능을 켠다(`Cargo.toml:44`).
  2. 지금 `stepId`는 request-id에서 파생된다(`delegation.rs:166-170`). request-id가 `stepId`에서 나오도록 방향을 뒤집어야 하므로 `stepId`를 먼저 정한다. run 키(`run_id`)도 두 갈래에서 request-id를 품는다: 카드가 없는 룸 위임(`delegation.rs:701`)과 봇 출처(`:705-707`). 계약의 `botRunId`가 이 값이므로 두 갈래 모두 request-id 없이 먼저 정하도록 순서를 바꾼다. 그 자리에 넣을 값은 이 조각이 정하되 request-id에서 나온 값은 쓰지 않는다. 후보는 먼저 정한 `stepId`다. 카드가 있는 룸 위임(`:700`)은 이미 request-id를 쓰지 않는다.
  3. `af start`를 부르기 직전에 둘을 본다. 하나는 `desk_flags.estop` 깃발 재확인이다(WP-9의 E1, `C:1362`에 이미 있다). 다른 하나는 `estop_epoch` 비교다(WP-9의 E3, 사람 승인 2026-12-08, 계약 반영은 WP-10): 승인 CAS 때 읽은 `estop_epoch`를 `af start` 직전의 값과 견준다. 깃발이 켜져 있거나 두 값이 다르면 `af start`를 부르지 않고 사유 `estop`으로 실패 처리한다. 깃발만 보면 승인과 제출 사이에 긴급 정지가 걸렸다 풀린 경우를 놓친다. 지금은 맨 앞에서 깃발을 한 번 본다(`delegation.rs:642-648`). `estop_epoch`를 읽는 함수는 이미 있다(`DB/write_bots.rs:228`). 재기동 뒤 다시 제출하는 경로에서도 견주려면 승인 때의 값을 위임 행과 같은 트랜잭션에서 영속해야 한다 `[추정: 지금 위임 저장에는 이 값이 없다. 저장 자리는 이 조각이 정한다]`.
  4. `af_delegate` 승인 소비를 현재 위임의 run과 step에 묶어 검증한다. CAS는 있으나 위임 제출이 부르지 않는다(`DB/write_bots.rs:2867`, 노트 §1.2).
- **분류.** Class A.
- **모델 의무.** WP-9의 A1(결속·선행 소비 포함), S1, P1, P2, E1, E2, E3(사람 승인(2026-12-08), 계약 반영은 WP-10), E4, H1, O1, O2, L1(승인만 소비된 상태 포함). 승인 CAS 소비·위임 행·request-id 영속은 한 SQLite 트랜잭션이고, `af start` 직전에 start-attempted 표지를 별도 영속 단계로 쓴다. `README` 위임 종결 모델 절의 "WP-11 의무"가 정본이다. `delegation.rs`를 고치므로 `delegation_model` 행의 `sync_commit`을 올린다. `features/af_cli/cli.rs`를 고치게 되면 `abort_model`과 `gates_model`에도 드리프트가 뜬다(N15). 인자 조립(`cli.rs`)을 건드리지 않고 값만 바꾸는 쪽으로 구현해 이를 피한다 `[추정: 가능]`.
- **수락 명령.** `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test s8_bundle_3 -- af_delegation_and_room_reply_target_e2e::`, `cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict`.
- **끄면 실패.** UUIDv4로 되돌리면 "영속 뒤 죽고 재기동해 다시 제출"한 사례에서 가짜 `af`가 request-id 둘을 받는다. 이 사례는 봇 출처와 카드 없는 룸 위임 둘 다에 둔다. run 키를 다시 request-id에서 만들면 그 갈래에서 같은 실패가 난다. estop 깃발 재확인을 지우면 "영속과 제출 사이에 estop을 켜 둔" 사례에서 `af start`가 나간다(E1). `estop_epoch` 비교를 지우면 "영속과 제출 사이에 estop을 켰다가 끈" 사례에서 `af start`가 나간다(E3). 이 둘째 사례는 깃발만 다시 읽는 구현으로는 통과하지 못해야 한다. 승인 결속 검증을 지우면 다른 위임의 승인으로 제출이 통과한다. 승인 CAS 직후에 서버를 죽여 재기동했을 때 위임 행이 없고 승인만 소진돼 있으면 실패한다(CAS와 행 영속을 한 트랜잭션에서 나누면 걸린다). start-attempted 표지를 `af start` 뒤에 쓰게 하면 "`af start` 뒤 죽고 재기동한" 사례에서 가짜 `af`에 run이 있는데 사유가 "부르지 않음"으로 남아 실패한다. 호스트 id가 없는 가짜 `af` 사례에서 `af start`가 불리면 실패한다. 같은 승인을 동시에 두 소비자가 소비하게 하면(가짜 `af`로 두 위임 제출을 겹침) 두 번째가 거절돼야 하고, CAS의 1회 소비 가드를 지우면 `af` run이 둘 생겨 실패한다. 가짜 `af`가 `busy`·`on_hold`·`queued`로 거절하면 위임은 실패로 끝나고, 재기동 재제출 때는 "부르지 않음"이 아니라 `unknown` 사유가 남아야 한다. estop이 사용자 취소 경로로 `af abort`를 보내면 실패한다(E2). 폴러와 부팅 재개가 estop 중에 상태를 바꾸면 실패한다.
- **화면.** 새 요소 없음.

### WP-12 H1 완료 조건 1·2

- **범위.** 두 읽기에 `--project <repoId>`를 붙인다(`delegation.rs:1331-1336,1416-1421`, `C:1300,1364`). 조건 1: `project.id`와 run 일치, `desired == "done"`, `.summary.sha`, `.summary.verify`. 조건 2: 끝난 run에 `--watch --events`를 부르고 `run.done` 줄 원문을 해시한다(`C:1365`). 계약에 없는 `run_done_event_sha256` 의존(`:356-359,455`)과 그 실패 사유(`:1480-1490`)를 지운다. 가짜 `af`를 계약 모양으로 고친다. **"그 필드가 없으면 실패"를 고정한 시험(`tests/s8_bundle_3/af_delegation_and_room_reply_target_e2e.rs:1345-1442`, 노트)은 기대를 바꾼다.** 계약에 맞는 새 기대는 "`run.done` 줄을 얻지 못하면 실패"다. 시험을 지우거나 약하게 하는 것이 아니라 계약에 없는 필드를 고정하던 기대를 계약의 조건으로 옮기는 것이고, 그 사실을 PR에 적는다.
- **분류.** Class A. **모델 의무.** WP-9의 V1, V2, L1과 `sync_commit`. 조건 1·2가 영구 거짓인지 아직 아닌지 가르는 규칙(재시도·기한·읽기 오류)을 이 조각이 정하고 시험한다(`README` "모델이 말하지 않는 것").
- **수락 명령.** WP-11과 같다.
- **끄면 실패.** `--project`를 지우면 가짜 `af`의 인자 기록에서 걸린다. `.summary.verify` 확인을 지우면 그 배열이 없는 사례가 통과한다. 원문 대신 다시 직렬화한 JSON을 해시하면 키 순서가 다른 사례에서 어긋난다.
- **화면.** 완료 알림은 서버가 만든다(`delegation.rs:466`). 이 조각에서는 문구를 바꾸지 않는다.

### WP-13 H1 조건 3, 영수증, 봉인

- **범위.** 변조 판정을 Rust로 옮긴다(삭제된 테스트 파일을 직접 본다. `af-adr-lint`는 삭제 파일의 내용 규칙을 건너뛴다, 노트 §1.7). 영수증 8필드와 `tamper_verdict_sha256`(지금은 항상 `None`, `delegation.rs:1644` 등 아홉 곳), `type = 'af_run'` 산출물의 1회 봉인(`C:1367-1372`), lockfile 규칙 둘의 1회용 예외, 완료 알림 문구.
- **분류.** Class A. **모델 의무.** WP-9의 V1, T1, R1, R2, O1. `DONE_VERIFIED`와 `bot_deliverables`(`type = 'af_run'`) 봉인은 한 트랜잭션이다(R2).
- **차등 시험.** 지워진 TS 시험의 입력과 기대값을 Rust 시험 자료로 옮겨 같은 판정과 같은 해시가 나오는지 본다(Lane 1의 차등 동치성).
- **수락 명령.** 표의 `tamper_verdict`, WP-11의 E2E, `check_model_drift`.
- **끄면 실패.** 판정 호출을 지우면 테스트 파일을 지운 diff가 완료가 된다. 예외의 규칙 한정을 지우면 `deleted_test_file`이 예외로 통과한다. 봉인의 1회 검사를 지우면 재기동 사례에서 산출물이 둘 생긴다. 끝 상태 행을 폴러가 다시 쓰게 하면 취소된 행이 완료로 바뀐다(R1). `DONE_VERIFIED` 기록과 산출물 봉인을 두 트랜잭션으로 나누면 그 사이에서 죽인 사례에서 완료인데 산출물이 없다(R2). 사용자 취소 뒤 `af abort`가 실패하면 그 사실이 기록돼야 한다(O1).
- **2026-12-09 변조 판정 diff.** 서버는 `git diff --text --no-renames`로 계산한다. 이름 변경은 삭제와 추가로 보여, 테스트 파일 이동은 같은 테스트 경로 안에서도 `deleted_test_file`이 된다(규칙 노트의 `renamedPairs`보다 엄격, 보수적 오탐을 받아들임). 기준 커밋은 `af status --summary`의 `summary.base_oid`다.
- **2026-12-09 결정.** 봉인 저장소는 `af_run_seals`다(`bot_deliverables`의 외래 키·`NOT NULL`·합성 `run_id` 때문, CONTRACTS 변경 기록 참조). lockfile 1회용 소유자 예외의 연결(소유자가 쓴 사유를 받는 승인 화면, 저장, CAS)은 별도 후속 조각이며, 그때까지 예외 가능 규칙도 실패로 닫힌다.
- **화면.** 네 표면 모두 서버가 만든 알림 문구만 바뀐다. 위임 영수증을 직접 읽는 클라이언트가 있는지 구현 전에 확인한다 `[미확인]`.

### WP-14 CI에서 돌지 않는 시험의 축소 전용 목록

동결과 20분 제한 때문에 전부 돌릴 수 없다(WP-5). 그래서 "돌지 않는 시험이 무엇인지"를 파일로 고정하고 줄어들게만 한다. ADR-0029 §3의 축소 전용 허용목록과 같은 꼴이다(`A29:79-86`).

- **범위.** `tools/ci-unrun-tests-pending.txt`에 `server-rs` 워크스페이스와 `desk-protocol`의 시험 대상 가운데 CI 단계가 돌리지 않는 것을 한 줄씩 적는다. `af-adr-lint`에 규칙 하나를 더한다(`gallery_pending` 규칙의 꼴, `A29:81`). 시험 대상 파일이 CI 선언표에도 목록에도 없으면 실패, 목록에 줄이 늘면 실패, CI가 이미 돌리는 대상이 목록에 남아 있으면 실패다. 시작 크기는 `af-desk-server` 통합 시험 약 130개를 포함한다(노트 §3.3).
- **넣지 않는 것.** GPUI, Web, 모바일 시험. CI에 올릴 수단이 생기기 전에는 목록이 줄 수 없어 뜻이 없다.
- **분류.** "새 시험은 CI에 붙이거나 목록에 올린다"는 규칙은 영구다. 목록의 내용은 이행기 자료이고 0줄이 목표다(`A29:97`의 분류와 같다).
- **모델 의무.** 없다.
- **수락 명령.** `cargo test --locked --manifest-path server-rs/Cargo.toml -p af-adr-lint`(Stage 1이 이미 돌린다).
- **끄면 실패.** 목록에 없는 새 시험 파일을 더한 diff, 목록에 한 줄을 더한 diff, 목록 파일을 지운 diff가 각각 실패하는 시험을 규칙과 함께 낸다.
- **사람.** 린트 정책을 넓히는 일이라 도입 여부를 사람이 정한다(§6의 8번).

### WP-15 ADR-0033 개정문

- **범위 1(P14의 재개 조건).** `A33:269-317`의 §4.5에 재개 조건 하나를 더한다. "D1의 문맥 효율 지표가 긴 세션의 낭비를 보인다." 정의 초안: 턴이 20개 이상인 스레드가 30개 이상 모였을 때, 문맥 급감이 두 번 이상 난 스레드에 쓰인 입력 토큰이 전체 입력 토큰에서 차지하는 비율을 본다. 수치 기준은 표본을 본 뒤 사람이 정한다. 지금의 재개 조건 1번(대형 diff 리뷰)과 달리 프로바이더 CLI의 루프 안에서 쌓인 문맥이 대상이다.
- **범위 2(재개할 때의 모양).** 지금의 "저장소 밖에서 공개 구현을 돌린다"(`A33:309`) 옆에 둘째 모양을 적는다. Lane 2 실험으로, 읽기 전용 "문맥 저장소" 도구를 Rust로 만든다. 큰 입력을 호스트가 한 번 싣고, 모델에는 손잡이만 주고, 도구는 셋만 낸다: 구간 보기, 정규식 찾기, id로 조각 꺼내기. 재귀 호출은 도구가 하지 않는다. 이미 있는 프로바이더 CLI의 서브에이전트에게 조각 id를 나눠 주는 방식으로 한다. Desk가 모델 API를 직접 부르지 않는다는 제약(`A33:284`)과 부딪히지 않는다. 들어온다면 `afdesk_ro` 뒤의 단일 도구로 둔다(`docs/adr/0016-pm-readonly-briefing-mcp-and-codemode-experiments.md:65,84`). 유료 호출이 필요한 효과 측정은 사람이 손으로 한다.

| 참고 | 무엇을 봤나 | 판정 |
|---|---|---|
| `github.com/zircote/rlm-rs`(MIT) | README를 직접 읽음(2026-12-08): Rust CLI, id로 조각 꺼내기, 정규식 찾기, 구간 보기, 서브에이전트용 나눠 주기 명령, SQLite 보관, 임베딩 모델을 내려받는 의미 검색 | 도구의 모양(세 동사와 나눠 주기)만 참고한다. 임베딩 검색은 넣지 않는다. 모델 파일을 내려받고 의존이 는다. 코드를 들여오지 않는다 |
| `github.com/NarendraPatwardhan/lua-rlm` | README를 직접 읽음: Luau 샌드박스를 바이너리에 넣고 모델이 쓴 코드를 돌린다. 안에서 `llm_query`로 모델을 다시 부른다 | 맞지 않는다. 도구가 모델을 직접 부르는 구조다. Desk에는 그 호출 자리가 없다 |
| `github.com/stable-release/rlm-rs` | 열지 못함(README가 비어 있었다) | 판단 보류 `[미확인]` |
| `github.com/kubet/azdaja` | README를 직접 읽음: 같은 과제에서 205단계·3,940만 토큰이 71단계·570만 토큰이 됐다고 적는다. 스스로 낸 시연 한 건이다. 평가기는 Python 계열이다 | 효과의 근거로 쓰지 않는다(승격 규칙 1). CLI에 붙이는 방식이 가능하다는 참고로만 적는다 |

- **범위 3(분류).** 실험은 Lane 2, 들어온다면 Class B, `AFDESK_B_OFF=1`로 끈다(`A33:313`). 삭제 조건에 "프로바이더 CLI가 같은 기제를 기본으로 내면 지운다"가 이미 있다(`A33:315`). 그대로 둔다.
- **범위 3-1(P2의 재개 후보).** ADR-0033 §3의 P2 행에 한 줄로 가리키고, 내용은 §4.4의 P2 문단에 적는다. 호스트가 CLI 자체의 컴팩션을 언제 걸지 정하는 방식이다(§11의 4번: 문맥 창의 일정 비율에서, 그리고 큰 스레드는 프롬프트 캐시가 식기 직전에, 효과 없는 컴팩션의 횟수 상한과 함께). 새 항목이 아니라 ADR-0022 `R1-B`의 구체안이다. Desk가 부르는 one-shot CLI에는 필요할 때 거는 압축이 없다(`docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md:174`의 `G6`). 우리 쪽에 지금 있는 것은 CLI 컴팩션이 아니라 호스트 재시드다. 1:1 봇은 마지막 입력 토큰이 min(90,000, 모델 창의 50%) 이상이면 체크포인트로 다시 시드한다(`DS/bot_chat_runner.rs:1396,1536-1545,1549`). 이 문단의 첫 판이 그 상수를 "대응 자리"라고 적은 것은 틀렸고, 재시드는 후보가 들어올 때 견줄 기준선이다. 재개 조건은 둘을 모두 채우는 것이다: `R1-B`의 재개 조건 셋(`:135`), 그리고 D1의 문맥 효율 지표(문맥 급감 횟수, 유휴 뒤 캐시 재기록)가 ADR-0033 §6의 스레드 단위 표본 관문을 채운 뒤 낭비를 보이는 것. 컴팩션 횟수는 운영 경로가 `turnKind`에 `compaction`을 적지 않아 0으로 나올 것이므로 `[추정]` 조건에서 뺀다. 조각이 아니다. ADR-0022의 `R1-B`·`R1-C` 재개 조건은 그대로 둔다.
- **범위 4(낡은 사실 정정).**
  1. D4의 빌드 비용 문장(`A33:170`): `af-adr-lint`는 의존이 0개가 아니다(N20). "두 크레이트와 그 의존을 더 짓는다. 콜드 실행 시간을 잰 값으로 `timeout_s`를 정한다"로 고친다.
  2. §1.1의 "워커를 `af scope exec`로 붙이는 호출이 없다": 지금은 있다(노트 §1.1의 4c). `sessions.af_*`를 채우는 경로가 없다는 결론은 그대로다.
  3. §5 H1 표: origin 줄은 "일치"로 고친다. request-id 줄은 "`stepId`의 글자 형식만 일치"로 고친다. 남은 일은 UUIDv5 하나가 아니다. `stepId`와 run 키(봇 출처, 카드 없는 룸 위임)가 request-id에서 만들어지므로(`DS/features/af_cli/delegation.rs:690-691,701,705-707`) 그 값들을 request-id보다 먼저 정하도록 만드는 순서도 바꿔야 한다(N16).
  4. 머리말의 기준 커밋과 본문의 `path:line`을 새 트리의 값으로 바꾼다. `CONTRACTS.md` 인용은 노트 §1.6의 대조표를 쓴다.
- **누가.** 설계 담당이 쓰고 사람이 승인한다. §4.5는 "리뷰를 거치지 않았다"고 적혀 있다(`A33:271`). 이 개정으로 그 절이 리뷰를 한 번 거친다.
- **수락.** `sh tools/lint-diff.sh --staged` 위반 0.
- **화면.** 없음. 이 조각은 실험을 시작하지 않는다. 조건만 적는다.

### H-D4 관찰 게이트 등록(사람)

코드 조각이 아니다. `.agent-flow/profiles/*`는 추적되지 않는 로컬 파일이고(`git ls-files .agent-flow`에 `profiles` 없음, 노트) `.agent-flow/**`는 정책 경로다. 절차는 §6의 5번이다.

## 5. CI에 대해 이 계획이 하는 것과 하지 않는 것

| 대상 | 지금 | 이 계획 | 동결이 풀린 뒤 |
|---|---|---|---|
| 이 계획이 더하거나 기대는 서버 시험 | 로컬만 | WP-5가 단계에 붙인다(#578 뒤) | — |
| `af-protocol` 시험, `contract-parity-gate`, `check_model_drift` | 어디에도 없음 | WP-5 | — |
| `desk-protocol` 실서버 시험 | 로컬만 | WP-5가 새 시험 하나를 붙인다. 시간이 넘으면 로컬로 남긴다 | 전체 |
| `server-rs` 나머지 시험(`af-desk-server` 통합 약 130개 등) | 로컬만 | WP-14가 목록으로 고정하고 줄어들게만 한다 | 전체 실행을 따로 설계한다 |
| GPUI 여정 시험, 갤러리 게이트 | 로컬만(macOS) | 로컬 증거를 PR에 붙인다 | macOS job |
| Web vitest, 타입 검사, Playwright | 로컬만 | 로컬 증거 | 따로 설계한다 |
| 모바일 시험 | 로컬만 | 다루지 않는다 | 사람 결정 |

## 6. 사람이 정할 일

이미 정해진 것(이 계획에 반영): 저장소 트리의 AGY 봇 턴은 이유와 함께 거절한다. 새 CI는 `check-adr-ci.sh` 단계로, #578 뒤에 넣는다. G1·G2와 겹치는 조각은 뺀다.

| 번호 | 무엇을 | 왜 사람인가 | 고를 수 있는 길과 영향 |
|---|---|---|---|
| 1 | `af-protocol`에 무엇까지 옮길지(WP-1) | G2의 범위를 정하는 일이다 | (가) 새 필드의 타입만: 작고 지금 할 수 있다. 권고. (나) `BotSummary` 전체: ADR-0029의 후속으로 따로 연다. WP-1의 대안 표 |
| 2 | `check-adr-ci.sh` 변경 검토와 붙이는 자리(WP-5) | 정책 경로다. 20분 제한을 넘으면 뺄 것을 정해야 한다 | (가) 기존 단계의 목록을 늘림: workflow 표기와 어긋나지 않는다. 권고. (나) Stage 12: workflow의 "11-stage"가 틀린 채 남는다. 시간이 넘으면 `desk-protocol` 실서버 시험을 로컬로 돌린다 |
| 3 | #578이 늦어질 때 WP-6을 기다릴지 | Class A 변경의 시험이 CI에서 돌지 않은 채 병합되는 것을 받아들일지의 문제다 | (가) 기다린다: 집행이 늦어진다. 권고. (나) 로컬 증거로 병합한다: ADR-0029 §4가 허용하는 길이지만 이후 회귀를 CI가 잡지 못한다 |
| 4 | 화면 문구와 AGY 거절 문구 승인 | 사용자에게 보이는 말이다 | WP-3의 한국어 초안 둘과 설명 문구, WP-6의 영어 초안 하나. `write-for-work` 검토 뒤 올린다. AGY 문구는 기존 상수가 영어라 영어로 맞췄다. 한국어로 바꾸려면 기존 문구도 같이 바꿔야 한다 |
| 5 | D4: 관찰 게이트 등록 | 프로필 변경은 사람이 한다(`C:1246`). 로컬 파일이다 | ① 버리는 checkout이 `<target_ref>`를 푸는지 본다. 못 풀면 D4를 보류로 내린다(`A33:169`). ② 새 checkout에서 `sh tools/lint-diff.sh --base <target_ref>`의 콜드 실행 시간을 잰다. 지금은 `proc-macro2`와 `syn`도 지으므로 이전 추정보다 길다(N20). 그 값으로 `timeout_s`를 정한다. ③ `.agent-flow/profiles/generic.local.yaml`에 `mode: observe`로 적는다(`C:1230-1246`). ④ 다음 run의 `--summary`에 `observed[]`가 나오는지 본다. ⑤ 측정값과 출력을 이슈에 붙인다. `enforce`로 올리지 않는다 |
| 6 | 계약의 남은 표기 승인과 변조 규칙 원전 확정(WP-10) | 계약은 혼자 바꾸지 않는다(`IMPLEMENTER-GUIDE.md:66`) | 지워진 TS 구현(`80de8e98a`)을 원전으로 삼을지, `ruleVersion`을 그대로 쓸지 정한다. 아니라면 규칙 명세를 새로 써야 하고 WP-13이 늦어진다 |
| 7 | ADR-0024 개정 승인(WP-7), ADR-0033 개정 승인(WP-15) | 채택된 ADR을 고친다 | WP-15의 긴 세션 낭비 정의는 초안이다. 수치 기준은 표본을 본 뒤 정한다 |
| 8 | 미실행 시험 목록 규칙을 들일지(WP-14) | 린트 정책을 넓힌다 | (가) 들인다: 돌지 않는 시험이 보이고 줄어들게만 된다. 새 시험을 더하는 PR마다 한 줄의 부담이 생긴다. (나) 들이지 않는다: 동결이 풀릴 때까지 지금 상태로 둔다 |
| 9 | `uuid`의 `v5` 기능(WP-11) | 의존 변경이다 | 켠다: `Cargo.lock`이 바뀐다. 안 켠다: UUIDv5를 직접 구현해야 한다. 권고는 켜는 쪽 |

그 밖에 사람 손이 가는 곳: Class A 조각(WP-2, WP-6, WP-11–WP-13)의 듀얼 리뷰가 3라운드에서 수렴하지 않으면 사람에게 올린다. 유료 모델을 실제로 부르는 확인은 저장소 시험이 아니다(`IMPLEMENTER-GUIDE.md:65`).

## 7. 위험

| 위험 | 영향 | 대응 |
|---|---|---|
| 홈 폴더나 그 조상이 git 저장소인 기기에서는 격리 폴더(`DS/workspace_isolation.rs:164-175`)도 조상에 `.git`이 있어 전부 저장소 트리로 판정된다 | 그 기기에서 Claude·Codex 봇 쓰기가 전부 꺼지고 AGY 봇의 1:1 턴이 전부 거절된다. 닫히는 방향이지만 AGY 쪽은 쓰지 못하게 된다 | 화면 안내와 진단 줄의 `repo_tree`로 원인이 보인다. 회귀 시나리오에 넣는다. 쓰기 잠금은 이미 같은 판정으로 그 기기의 모든 봇을 한 잠금에 묶고 있다(N5). 규칙을 좁히려면 사람 결정이 필요하다 |
| AGY 봇을 저장소에 연결해 쓰던 사용자는 WP-6 뒤 1:1 턴을 쓸 수 없다 | 기능이 닫힌다 | 사람 결정 (가)의 결과다. 거절 문구가 다른 프로바이더와 코딩 위임을 안내한다. WP-3·WP-4가 먼저 들어가 있어 화면이 턴을 보내기 전에 알려 준다 |
| WP-2와 WP-6이 `bot_chat_runner.rs`와 `session_runner.rs`를 고친다. ADR-0031·0032의 작업이 같은 함수 근처를 고치고 있다(노트 §2) | 충돌, 모델 드리프트 재확인 | WP-2를 작게 유지하고 빨리 병합한다. `sync_commit`은 병합 직전에 다시 맞춘다 |
| WP-6 후속 뒤 Claude는 `--disallowedTools` 거부 규칙으로 닫혔고(대소문자 처리는 [미확인], 문자 클래스 규칙 병행) AGY는 요청 시점 검사로 닫혔다. Codex가 격리 폴더 안의 중첩 `.git`에 쓰는 것은 호스트가 막지 못한다(`C:1407`에 잔여 위험으로 적음) | Codex에만 계약과의 차이가 남는다 | 저장소 트리에서는 닫혔다. Codex 잔여 위험을 WP-7의 개정문에 적는다 |
| 강등으로 CLI 세션이 한 번 재시드된다 | 저장소 연결 봇의 대화가 첫 턴에 새 세션으로 이어진다 | 기존 재시드 경로다. `bot_resume_reseed_e2e`로 본다 |
| GPUI와 Web의 수락 시험이 CI에서 돌지 않는다 | 이후 변경이 표시를 깨도 CI가 잡지 못한다 | 동결의 결과다. 갤러리의 대기 목록 린트와 여정 시험 파일은 남고, 동결이 풀리면 붙인다(§5) |
| WP-12가 "필드가 없으면 실패"를 고정한 시험의 기대를 바꾼다 | 리뷰에서 시험 약화로 읽힐 수 있다 | 계약에 없는 필드를 고정하던 기대를 계약의 조건으로 옮기는 것임을 PR에 적고, 바꾼 기대가 끄면 실패하는 것을 보인다 |
| 사용량 CSV의 열이 바뀌면 WP-8의 문맥 지표가 깨진다 | 보고서가 틀린 값을 낸다 | 머리줄을 대조해 다르면 실패한다. 값을 추측하지 않는다 |
| H1이 닫히기 전에는 위임 완료가 계약의 세 조건을 뜻하지 않는다 | 저장소 변경의 유일한 봇 경로가 위임인데 그 완료 표시가 약하다 | ADR의 결정이다(`A33:348,406-408`). WP-9를 첫날 시작한다. WP-13 전에는 알림 문구를 "검증됨"으로 바꾸지 않는다 |

## 8. 미확인

1. `room_runner.rs`의 두 호출처에서 룸 작업 폴더를 가리키는 변수와 `RoomCliRunParams`의 cwd 필드.
2. 봇 화면의 갤러리 상태가 권한 카드까지 그리는지.
3. 기존 Playwright 명세가 실서버를 띄우는 방식.
4. iOS DTO가 모르는 키를 무시하는지, 모바일에서 `capability_unavailable` 오류가 보이는 모양.
5. `desk-protocol`의 실서버 시험이 ubuntu CI에서 도는지와 걸리는 시간. WP-5에 붙이는 실행 전부의 시간.
6. `app`의 vitest·타입 검사와 `server-rs` 전체 시험이 지금 상태로 통과하는지, 걸리는 시간.
7. `GP/src/main.rs:7439,8378`의 호출 말고 변환 함수를 부르는 자리가 더 있는지(`realtime_sync_regressions.rs:404`, 노트).
8. 계약대로 동작하는 `af`의 출력에 `run_done_event_sha256`이 실제로 없는지(`A33:515`). WP-12 전에 사람이 로컬 run 하나로 확인한다.
9. 지워진 `test-tamper-gate.ts`의 규칙 세부. 파일이 있다는 것만 확인했다.
10. 위임 영수증을 직접 읽는 클라이언트가 있는지.
11. verify가 게이트에 넘기는 환경 변수와 기준 커밋(H-D4의 선결, `A33:169-170`).
12. 프로바이더 CLI가 `.git`·`.agent-flow` 쓰기를 자체로 막는지(`A33:514`). 다른 제품의 문서는 Codex의 workspace-write 샌드박스가 `.git`을 읽기 전용으로 둔다고 적는다(§11의 3번). 우리가 쓰는 Codex 판에서 그런지는 확인하지 않았다. 맞다면 §7의 "격리 폴더 안 중첩 `.git`" 차이는 Codex에서 닫혀 있고 Claude에만 남는다. (WP-6 후속: Claude 쪽은 `--disallowedTools` 거부 규칙으로 닫았고, Codex 쪽은 이 확인이 끝나기 전까지 `C:1407`에 잔여 위험으로 적어 둔다.)
13. 사용량 CSV에서 재시드를 가려낼 수 있는 값이 `turnKind` 말고 있는지. `turnKind`의 값은 코드에서 글자 그대로 찾은 둘뿐이다.
14. `stable-release/rlm-rs`의 내용.
15. PR #578이 언제 병합되는지. 2026-12-08에 OPEN이다.
16. 노트만 따르고 다시 열지 않은 줄: `P4-BOT-PLATFORM.md:105,108`, `M1.md:37,191`, `bots_platform.rs:1801,1847,1861,6055`의 정확한 줄, `schedule.rs:2912`, `tests/...e2e.rs:1345-1442`, `DP/tests/project_add_real_server_e2e.rs:80-198`.
17. AGY가 cwd에서 읽는 자체 설정·정책 파일의 경로(WP-6의 6번에 적은 후보). Claude와 Codex가 봇 턴에서 cwd의 프로젝트 설정 파일을 읽어 허용 규칙을 넓힐 수 있는지도 같은 질문이다. 이 계획은 둘 다 다루지 않는다.
18. §11의 4번과 5번은 Main이 확인해 전한 내용이고 이 문서는 원문을 열지 않았다.

## 9. 첫 조각 권고

**WP-1을 먼저 한다.**

1. WP-2부터 WP-6까지가 모두 이 타입에 기댄다.
2. 작다. 타입 넷과 등록 네 줄, 생성 파일 하나다.
3. 지금 CI가 이미 지킨다. Stage 10의 `gen-ts-contracts --check`가 어긋남을 잡으므로 #578을 기다리지 않는다.
4. 사람 결정이 하나(§6의 1번)만 걸린다.

**같은 날 WP-9(위임 모델)를 시작한다.** H1의 코드 조각 셋과 계약 개정이 모두 그 뒤에 있다. WP-8(D1 집계기)과 WP-15(ADR-0033 개정문)도 겹치는 파일이 없다. `tools/check-adr-ci.sh`는 #578이 병합될 때까지 누구도 건드리지 않는다.

## 10. 외부 참고(Prime Agent)

이전 판의 판정을 그대로 둔다. 직접 읽은 것은 그 저장소의 README와 소스 둘(`crates/pa-core/src/autonomous/gates.rs:150-250`, `crates/pa-core/src/refinement/mod.rs:70-86,365-412`, 2026-12-08)이다. 코드를 들여오지 않는다.

| 참고한 내용 | 판정 | 이 계획에 남은 것 |
|---|---|---|
| 통과한 게이트는 그 게이트가 본 것만 말한다. 상한에 닿은 것은 성공이 아니다 | 채택 | WP-8의 시험 사례 하나 |
| 실패한 게이트는 작업 트리가 그 실패 때와 같으면 다시 돌리지 않는다 | 보류 | D4의 콜드 실행 시간(§6의 5번)이 `timeout_s`에 걸릴 만큼 크면 `af` 코어의 설계 변경 후보로 올린다. 들여온다면 다시 쓰는 결과는 실패뿐이어야 한다 |
| 자기 개선 기록(계기, 근거, 결과, 전후 사본, 되돌린 대상) | 보류 | 자기 개선의 승격 상한은 그대로다(`C:44`) |
| 프롬프트 규칙이 있어도 개선 루프가 편법을 익혔다(Main 전달) | 채택(근거 보강) | WP-6은 권한을 프롬프트가 아니라 서버의 해석 함수와 AGY 판정에 둔다(`docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md:132`) |
| 에이전트 사이 메시지 제한, 주기 작업 보호(Main 전달) | 범위 밖 | 이 계획의 조각은 룸의 홉 상한과 예약 실행을 고치지 않는다 |
| 워커와 커널은 보안 샌드박스가 아니다 | 채택(근거 보강) | H4·H5의 전제와 같다(`A33:206-209`) |

## 11. 외부 참고(같은 구조의 제품 조사)

Main이 전한 조사다. 프로바이더 CLI를 띄우는 같은 구조의 제품 셋이다. 1–3번은 그 문서(`leonvanzyl/codeden`의 `docs/security.md`, 2026-12-08 열람)를 직접 읽어 확인했다. 4번과 5번은 전달받은 대로 적는다. 코드를 들여오지 않는다.

| 번호 | 참고한 내용 | 등급 | 이 계획에 반영한 것 |
|---|---|---|---|
| 1 | 읽기 전용은 그 능력을 알린 프로바이더에만 주고, 나머지는 서버가 거절한다 | 직접 확인("Read-only is offered only on providers that report the `readOnly` capability … the server refuses it elsewhere") | WP-6의 4번을 AGY 예외가 아니라 표지 규칙으로 적었다. 새 코드에 프로바이더 이름 분기를 두지 않는다 |
| 2 | 에이전트가 자기 CLI의 허용 목록 파일을 써서 호스트의 승인을 끌 수 있다. 그 파일에 대한 쓰기는 모든 권한 수준에서 묻고, 작업 트리에 이미 그런 규칙이 있으면 세션 시작 때 경고한다. Codex가 샌드박스 안에서 쓰는 것은 호스트에 닿지 않는다는 알려진 틈도 적혀 있다 | 직접 확인(같은 문서의 "Agents' own allow-lists" 절) | WP-6의 6번에 후보로 한 줄만 적었다. AGY가 읽는 경로가 확인되기 전에는 범위에 넣지 않는다(§8의 17번). Codex의 틈은 우리 쪽 남은 차이(§7)와 같은 종류다 |
| 3 | Codex의 workspace-write 샌드박스는 `.git`을 읽기 전용으로 둔다 | 직접 확인(같은 문서의 "How Codex's requests are decided"). 우리가 쓰는 Codex 판에서는 미확인 | 설계를 바꾸지 않는다. H5의 전제는 "유료 호출 없이 집행을 확인할 수 없다"이고(`A33:209`) 이 문장은 그 확인이 아니다. §8의 12번에 적었다 |
| 4 | 호스트가 CLI의 컴팩션을 거는 때를 정한다. 문맥 창의 80%에서, 그리고 10만 토큰이 넘는 스레드는 프롬프트 캐시가 식기 직전에. 효과 없거나 실패한 컴팩션에는 횟수 상한을 둔다(`nightly-labs/openbot`의 `context-compaction.ts`, `cache-expiry-compaction.ts`) | 전달 | 조각으로 만들지 않는다. WP-15의 범위 3-1에 P2의 재개 후보로 적고, 판단에 쓸 지표 하나(유휴 뒤 캐시 재기록)를 WP-8에 더했다 |
| 5 | 또 다른 제품도 Antigravity를 쓰기 쪽 모드 넷에만 대응시키고 읽기 전용 모드를 두지 않는다 | 전달 | 우리의 AGY 읽기 전용 거절(N2)과 같은 관찰이다. 설계는 바뀌지 않는다 |
