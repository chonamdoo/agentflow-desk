# AgentFlow Bot Platform — Phase 4 규범 명세 (`P4-BOT-PLATFORM`)

> 상태: 완료·대체됨 (`1c2b7368e` TS 서버 은퇴). 수락 명령의 TS 경로는 실행되지 않는다. 현재 검증은 `server-rs/crates/af-desk-server/tests/` 아래 `af_delegation_and_room_reply_target_e2e.rs::room_card_commit_delegates_to_af_core_and_posts_run_done_summary`, `bot_runtime_4axis_routes.rs::bot_runtime_4axis_http_routes_enforced`, `batch3_sessions_bots.rs::batch3_sessions_bots_channels_studios_factory_and_negative_guards`가 일부를 맡는다(2026-12-05 통과 확인). Wave별 수락 명령 전체의 Rust 대응은 [미확인].

- **상태:** Wave 0.2 정본 (`2026-11-25`) · `ADR-0005` `DC1`–`DC3` 반영 (`2026-11-27`). 인터페이스의 유일한 정본은 `CONTRACTS.md`(특히 `§2.1`, `§7.1`, `§9`, `§10`, `§20.2`, `§25.1`, `§26`)이며, 본 문서와 `CONTRACTS.md`가 다르면 `CONTRACTS.md`가 우선한다.
- **경로 표기:** 모든 Desk 소스 경로는 모노레포 `app/` 기준 상대 경로(`apps/server/...`, `apps/desktop/...`, `apps/web/...`, `packages/contracts/...`, `scripts/...`)로 통일한다. 호스트 상태 디렉터리는 `CONTRACTS.md` §20.1과 동일한 `<home>`으로 통일한다(서버 DB = `<home>/desk.db`, 투영 DB = `<home>/projection.db`).
- **범위:** AgentFlow Desk + Core(`af`) + Mobile 위에서 동작하는 범용 자율 봇 운영 플랫폼(비코딩 일상·비즈니스·미디어·운영 작업 + 코딩 Outer-Loop 위임).
- **라이선스 원칙:** 외부 공개 프로젝트의 코드·식별자·문구는 가져오지 않으며, 독립 설계 패턴만 반영한다.

---

## 0. 저장소 실사 정정표 (`A-1`–`A-9`) 및 전역 불변식 (`I1`–`I10`)

### 0.1 초기 설계 가정 `A-1`–`A-9`의 저장소 실사 확정

| ID | 초기 가정 | 저장소 실사 결과 및 확정 규범 |
|---|---|---|
| **A-1** | 서버 코드는 `apps/server/src/` 하위 | **확정.** Desk 모노레포 `app/` 아래 `apps/server/src/` 하위에 `security/`, `channels/`, `studios/`, `services/`, `mcp/`, `af/`, `bots/`가 배치된다. |
| **A-2** | `control-bridge.ts`가 `af`를 spawn하는 유일한 모듈 | **정정.** 레거시 TS 경로의 단일 `af` 프로세스 호출기는 `apps/server/src/af/invoke.ts`이며(`apps/server/src/af/control-bridge.ts`는 `AfInvokerLike`를 주입받아 `AF_ROUTES`만 호출), `CONTRACTS.md` §7.1·§26.1 및 `ADR-0006`에 따라 §7.1 요건이 배선된 `server-rs`(`af-desk-server`)가 단일 `af` spawner 역할을 승계하고 `invoke.ts`는 Wave 4 은퇴 전까지 레거시 전용으로만 유지한다. |
| **A-3** | `vault-crypto.ts` AAD에 호출자가 per-use 요소를 넘길 수 있음 | **정정 (`F-09`).** `apps/server/src/security/vault-crypto.ts`의 저장 AAD는 정적 배열 `[VAULT_MAGIC, hostId, ownerId, vaultId, origin, purpose]`(`VaultAadBinding`)다. 호출마다 변하는 `useId`를 복호화 AAD에 넣으면 100% `vault_decrypt_failed`가 발생하므로, 복호화는 정적 `VaultAadBinding`만 쓰고 1회성 `(botId, botRunId, origin, urlSha256, elementSha256, policyEpoch, useId)` 결속은 `bot_approvals` CAS + `VaultUses.claim`에서 원자적으로 검증한다. |
| **A-4** | `LoopGuard`/`WakeScheduler`가 키 단위 재진입 제한과 예약 깨우기 제공 | **확정.** `apps/server/src/services/orchestration/{loop-guard,wake-scheduler}.ts`를 사용하며 `E6` 상한을 유지한다. |
| **A-5** | `BrowserBridge`가 Electron `session` partition 기반 | **확정.** `apps/desktop/src/main/browser/partition.ts` 및 `apps/desktop/src/main/bot-computer/jail-profile.ts`의 `persist:bot-<id>` partition에 `proxyBypassRules: "<-loopback>"`, `denyAllPermissions: true`, WebRTC 차단을 실제 `session`에 적용한다(`F-19`). |
| **A-6** | E3의 `377.39 MB`/`272.89 MB`에 서버 포함 여부 미확인 | **정정.** E5 실측(Apple M5 Pro, Electron `v45.2.3`, Node `v24.14.1`)에서 `377.39 MB`(창 열림) / `380.83 MB`(숨김) / `272.89 MB`(창 파괴 트레이 전용, 렌더러 `0 MB`)는 **Electron 프로세스 트리 단독** 합계다. Node `apps/server`는 별도 프로세스(`215.34 MB` cold / `251.78 MB` soak)이므로 soak 기준 합산선은 창 열림 `~629 MB`(`377.39 + 251.78`), 트레이 전용 `~525 MB`(`272.89 + 251.78 = 524.67 MB`)로 계상한다. |
| **A-7** | 테스트 실행이 `npm test -w <workspace>` | **정정.** 저장소는 `pnpm` 모노레포 + Vitest(`pnpm --dir app ...`, `pnpm -r run typecheck`, `pnpm -r --filter=!codeden-monorepo run build`, `biome check .`)다. |
| **A-8** | DB 마이그레이션이 번호 붙은 raw `.sql` 파일 | **정정 (`F-04`).** 기존 `apps/server/src/db/client.ts`는 Drizzle ORM + `drizzle-kit` 마이그레이션을 사용한다(2026-12-05 기준: TS 서버는 `1c2b7368e`에서 삭제됐고, 같은 형식의 SQL 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`에서 `af-desk-db/src/migrate.rs`가 적용한다). 모든 P4 영속 테이블은 `apps/server/src/db/schema.ts`와 Drizzle 마이그레이션으로 통합해 서버 DB(`<home>/desk.db`)에 수용하며, Drizzle 밖의 `CREATE TABLE IF NOT EXISTS` 자동 생성(`init*Schema`/`ensure*Schema`)과 다중 `DatabaseSync` 핸들 중첩 `BEGIN IMMEDIATE`를 금지한다(단일 핸들 + `SAVEPOINT` 코디네이터). |
| **A-9** | `af <verb>`는 자리표시자 | **확정.** 모든 `af` 동사·종료 코드·거부 코드는 `CONTRACTS.md` §3·§11·§16·§25 정본을 그대로 따르며, Desk는 `af-board/1`의 `actions[].argv`를 그대로 사용한다(`§7.2`, `§7.5`). |

### 0.2 전역 불변식 (`I1`–`I10`)

| ID | 불변식 | 집행 수단 |
|---|---|---|
| **I1** | `.agent-flow/` 원장을 바꾸는 것은 `af` 동사뿐이며 코딩 완료는 `run.done`뿐이다. Desk TS는 `invoke.ts` CLI 출력만 소비하고 원장을 직접 파싱하지 않는다. 봇 런타임과 샌드박스는 `.agent-flow/`에 쓰기 fd를 열지 않으며 `af` 관리 저장소 작업 트리를 쓰기 가능으로 마운트하거나 샌드박스 안에서 `af`/`afx`를 실행하지 않는다. Desk 봇 `estop`은 진행 중 코딩 `af` run에 `af abort`를 호출하지 않는다(`M-07`) | `scripts/lint-af-boundaries.mjs`, `scripts/lint-single-core.mjs`(`apps/server/src/af/invoke.ts` 단일 허용), 전 플랫폼 OS 샌드박스 deny(중첩 `.git`/`.agent-flow` 포함, `M-13`), `.agent-flow/` 트리 해시 불변 시험 |
| **I2** | 비코딩 봇 산출물 완료 영수증은 정본 이벤트 **`deliverable.sealed`**(상태 **`SEALED`**)뿐이며, 모델의 완료 문장은 상태 전이 입력이 아니다. `deliverable.sealed` / `bot_runs.state = 'DONE'`은 결코 `af` 게이트 입력이나 코딩 `DONE`이 되지 않는다(`F-01`, `M-01`, `M-02`, `M-03`, `M-06`) | 전이 가드가 `bot_deliverables.receipt_state = 'SEALED'`만 읽음, `af_delegate` `side_effect = 1` 강제, 새 `af` CLI 읽기 `afRunId`/`repoId` 검증, 정본 8필드 `AfRunReceipt` 검증 |
| **I3** | 정책 판정은 순수 함수 `decide(ActionDescriptor, PolicySnapshot)`이다. 모델 출력은 판정 입력이 아니며, 미등록·스키마 변경 도구는 `destructive`로 분류한다. 프로덕션 공개 API에 Class A 우회 스위치(`*ForTest`, `PolicyFaults`, `humanOverride`)를 노출하지 않는다(`F-13`) | 정적 도구 레지스트리, 속성 시험, `VITEST` 전용 테스트 팩토리 격리 |
| **I4** | 평문 비밀은 샌드박스 env/FS, 프롬프트, 로그, 스크린샷, 푸시 알림, Server↔Electron IPC에 들어가지 않는다(`F-09`, `F-18`, `F-22`, `M-12`) | `CredentialBroker`(외부 HTTPS 강제 + 헤더 allowlist), Electron Main 단일 경계 Opaque Fill, 필수 `liveBoxes`/`dpr` 스크린샷 마스킹, `BOT_*` env 스캔, 컴파일 타임 제한 `PushPayload` |
| **I5** | 외부에서 온 내용은 데이터다. 권한 주체가 되지 못하고, 닿은 체인은 단조롭게 `taint = 1`이 되며 `authority_ceiling <= 1`로 제한된다 | `TriggerEnvelope`, 단조 taint 전파, `taint = 1` 시 `send`/`financial`/`destructive`/`af_delegate` 강제 `ask` |
| **I6** | 승인은 UTF-8 문자열 원문 무손실 `payload_sha256`과 `policy_epoch`에 묶이고, 1회용이며, 단일 SQLite 트랜잭션 안에서 CAS로 소비한다(`M-03`, `M-04`, `F-15`) | `bot_approvals` 조건부 `UPDATE`, 원문 `JSON.stringify([repoId, rawTask, rawAcceptance])` 해시, `signOffDeliverable`/`NEEDS_YOU` 복귀 CAS 소비 |
| **I7** | CAPTCHA/Turnstile/anti-bot 게이트를 풀거나 우회하거나 위장하지 않는다 | 솔버·스텔스 도구 부재, `scripts/lint-bot-walls.mjs`, `egress-gate` 솔버 도메인 차단, wall 상태 `InputArbiter` 잠금 |
| **I8** | 상주 메모리 예산을 넘으면 병합하지 않는다(`F-20`, `F-21`, `M-10`) | E1/E2 린트 0건, E3 `await flushState()` → `destroy()` 및 성공 후 참조 해제, E5 `bots-10-idle`·`bots-3-active-fake`·`tray-only` 게이트 |
| **I9** | 판정 불가, 검증 실패, 타임아웃, 크래시, 재기동, 복원은 전부 거부/잠금 쪽으로 닫는다(`F-05`, `F-17`, `M-05`, `M-09`). *(2027-01-02 `#5237` 개정: 전역 `desk_flags.estop` 재수화는 폐기하고 독립 `host_boot_hold`·복원 세대 증가·봇 `paused`/방 `HALTED_LOOP` 정화로 대체 — `CONTRACTS.md` §26.3·§26.4)* | `uncertain` 상태, 부팅 시 `InputArbiter="none"` 및 `estop_epoch` 세대 보존, 트랜잭션 outbox, 복원 시 스테이징 원자적 정화 |
| **I10** | Desk가 만들지 않은 프로세스에 신호를 보내거나 cgroup/Job에 넣지 않는다(`F-22`) | 단일 jail/box spawner + `(pid, start_time)` / OS JobObject 핸들 기반 자기 spawn만 회수 |

---

## 1. Bot-as-Teammate 코어 모델, Rooms & Memory (`P4-1`, `P4-3`)

### 1.1 Roster, Provider Bindings & Shared Contracts (`F-16`)
- **계층과 수명:** `primary`(부분 유니크 인덱스로 정확히 1개), `specialist`(권장 경고 7 / 상한 12, capability 80% 이상 겹침 시 Skill·임시 세션 제안), `ephemeral`(동시 4, 기본 TTL 24h, 부모 capability 부분집합, 산출물은 부모 `library/` 승격 시에만 보존).
- **구독 기반 무중계 실행 및 원격 HTTPS API 키 프로바이더:** 사용자는 자신의 로그인 하네스 CLI(`claude-code`, `codex`, `agy`, `gemini`, `grok`, `acp`), 로컬 엔드포인트(`ollama`, `lmstudio`, loopback/허용 호스트), 원격 HTTPS API 키 프로바이더(`openai-compat`, `http-media`), 또는 CLI 없이 공급사 공개 API를 직접 호출하는 직접 API 런타임(`anthropic-messages`, `openai-responses`, `google-generate-content`, `CONTRACTS.md` §26.6)을 `provider_bindings`에 등록한다(`opencode`·`omp`·`pi`는 Phase 1 봇 바인딩에서 제외하며 OpenCode·Orca는 설계 참조 전용이고, 코딩 위임 `--provider`는 계속 `claude | codex`로 제한한다). Desk는 로그인 비밀 파일을 읽거나 옮기지 않는다(`AGENTS.md` §3).
  - `openai-compat`·`http-media`는 비어 있지 않은 `endpoint`가 필수이며 `authMode: "host_cli_login"`을 금지한다. `http-media`는 `adapter`(`^[a-z0-9][a-z0-9-]{0,62}$`)가 필수이고 그 외 하네스는 `adapter` 지정을 금지한다.
  - 직접 API 런타임 바인딩은 `accountId`와 명시 `model`(`default` 금지)이 필수이고 `endpoint`·`adapter`·클라이언트 지정 `vaultRef`를 금지하며, 키 참조는 서버가 계정에서 채운다. 목적지는 런타임별 고정 공급사 HTTPS 호스트와 소유자 `httpEndpointHosts`를 모두 만족해야 하고 키는 `ServerVault`에만 둔다. 직접 API 바인딩 생성은 봇을 받지 않으므로 제한이 없고, 봇에 묶이는 모든 변경(검사 지점 목록은 `CONTRACTS.md` §26.6)은 그 봇의 모든 채널 바인딩이 owner-only일 때만 허용하며, 직접 API 턴은 소유자가 시작한 요청에서만 실행하며 허용 목록에 자동 편입하지 않고 예비 계정·다른 런타임으로 바꿔 실행하지 않는다. 선호 설정과 바인딩이 다르면 실행을 시작하지 않고, 런타임 표지(`CONTRACTS.md` §28)는 기본 `disabled`다. 정본은 `CONTRACTS.md` §26.6·§26.7·§30이다.
  - 비-loopback `endpoint`는 `https://`와 소유자가 `settings.providers.httpEndpointHosts`에 등록한 정확한 소문자 DNS 호스트명(스킴·포트·경로·와일드카드 금지)의 공인 HTTPS만 허용하며, LAN·사설 IP·mDNS(`.local`)·Tailscale(`*.ts.net`)은 제외한다(loopback + 공인 HTTPS 전용). 원격 인증은 OS 키체인 시크릿을 가리키는 `authMode: "vault_ref"`(`^vault:provider\.[a-z0-9][a-z0-9-]{0,62}\.apiKey$`)만 허용한다.
  - 비코딩 미디어 실행(`RouteLane: "bot_media"`, `RouteSlot` 불변)은 봇 누적 예산 상한(bot-cumulative budget cap) 안에서만 동작한다. 동기 이미지 생성 스텝은 파이프라인 중간에 배치할 수 있으나, 큐 기반 비동기 영상 생성 스텝은 파이프라인 꼬리(마지막 스텝)로 제한한다. 원격 비동기 작업의 `poll failed`는 자동 재제출·완료로 전환하지 않고 fail-closed `uncertain`(사람 승인 대기)을 유지하며, 미디어 다운로드 최대 크기는 `256 MiB`(`268,435,456` B), 비동기 작업 최대 기한은 `30분`(`1,800,000` ms)으로 제한한다(`CONTRACTS.md` §26.6).
- **계약 노출 경로 (`F-16`):** 기존 `@codeden/contracts` 루트(`packages/contracts/src/common.ts`)의 문자열 `AutonomyLevel`과 정수 `AutonomyLevel(0..3)`이 `TS2308`로 충돌하지 않도록 봇 계약은 **`@codeden/contracts/bots`** 서브패스로 단일 노출하며, `ActionClass`, `AutonomyLevel`, `ActionTicketSchema`, `AmbientStatusSchema`, `AfRunReceiptPayloadSchema`의 사본 정의를 모든 서버·데스크톱 슬라이스에서 제거하고 `@codeden/contracts/bots` 단일 원천으로 통일한다.

### 1.2 Multi-Bot Room & 결정적 라우터 (`P4-3`, `F-17`)
- **모드:** `pipeline`(owner `@slug` 순차), `coordinator`(비-coordinator는 coordinator에게만 `handoff`), `standup`(ordinal 순 1회, `handoff` 없음). 턴당 handoff 대상은 1개(순차).
- **턴 소유권 CAS 및 Anti-Loop:** 서버는 파이프라인 전달 때 체인의 전달 횟수와 봇별 방문 횟수를 검사한다. 같은 방향으로 다시 전달하거나 같은 수신자에게 정규화한 동일 내용을 다시 보내도 `HALTED_LOOP`로 전이한다(`server-rs/crates/af-desk-db/src/rooms.rs:1349-1375`).
- **권한 연쇄 차단:** 유효 권한은 `min(bot.autonomy_level, chain.authority_ceiling)`이며 수신 bot은 송신 bot의 capability를 상속하지 않는다. `taint = 1`은 단조 증가(1→0 전이 없음)하며 ceiling을 `<= 1`로 고정한다. owner 승인은 해당 `payload_sha256` 1건만 허용하며 taint를 해제하지 않는다.
- **영속성 (`F-17`):** `rooms`, `room_members`, `room_chains`, `room_messages`, `room_handoffs`, `bot_memory_notes`는 휘발성 메모리 `Map`이 아니라 Drizzle 마이그레이션 테이블(`<home>/desk.db`)에 영속해 재기동 뒤에도 taint·ceiling·체인이 유지된다.

### 1.3 편집 가능한 Memory Notes & Git 고정 Skills
- **Provenance 규칙:** `owner`(UI 직접 편집 → `active`), `bot_proposed`(`taint=0` → `pending`, `taint=1` → `quarantined` + `source_ref` 필수; `CHECK (NOT (provenance='bot_proposed' AND status='active'))`), `verified`(owner가 `body_sha256` 결속 승인 → `active`, 90일 TTL).
- **결정적 주입 팩:** `status='active' AND provenance IN ('owner','verified')`를 `pinned DESC, (provenance='owner') DESC, priority DESC, updated_at DESC, note_id ASC`로 정렬해 UTF-8 `6,144 B` / `24`건 상한 안에 통째로 포함(중간 절단 금지)하고 `memory_pack_sha256`을 스텝에 기록한다.
- **Skills 분리:** 절차·스크립트는 Git 저장소의 `40`-hex `git_commit` + `tree_sha256`으로 `pinned_by='owner'` 고정하며 로드 시 트리 해시 불일치를 fail-closed 거부한다.
- **다중 프로젝트 봇·스킬 핀 및 호스트 읽기 전용 도구 (`ADR-0005` `DC3`):** 봇과 기본 스킬 핀은 여러 프로젝트에서 재사용하며 `bots`와 `bot_skills`에 `project_id`를 추가하지 않는다. 요청 대상 프로젝트는 호출별로 해석한다. 호스트는 인증된 대화에 최소 등록 카탈로그(`list_registered_projects`)와 별도 열람권 범위 안의 읽기 전용 상태·파일 조회(`inspect_project_status`, `read_project_file`)를 제공하며, `read_project_file`은 열람권이 부여된 등록 프로젝트 루트 밖의 절대경로·`..`·심볼릭 링크 탈출·`.git`·`.agent-flow`·시크릿 파일을 차단하고 읽은 내용은 출처 있는 데이터(`I4`·`I5`)로 취급한다. 목록 조회·파일 열람·코딩 위임(`af_delegate`)은 독립 권한 3축이며, 카탈로그나 `PolicySnapshot.allowedRepos`는 설치 capability·파일 열람권·위임권을 부여하지 않는다.

### 1.4 순수 정책 엔진(`decide`), 직교 Guard & 승인 CAS (`F-13`, `F-14`, `F-15`)
- **닫힌 `ActionClass` 12종:** `read_local`, `read_remote_verified`, `read_remote`, `draft_local`, `write_scoped`, `write_external`, `send`, `financial`, `destructive`, `bot_contact`, `credential_fill`, `af_delegate`.
- **레벨 행렬 (`L0`–`L3`) 및 직교 Guard:** `financial`과 `destructive`는 DB CHECK와 `policy-engine` 양쪽에서 `daily_allowance` 설정이 금지되며 레벨과 무관하게 항상 `ask` 또는 `deny`다. 최종 판정은 `mostRestrictive(levelMatrix, guard, chainCeiling, taintRule, estop)`(`deny > ask > allow`)다.
- **L0 행동 단위 게이팅 및 승인 재개 (`ADR-0005` `DC2`):** L0는 모델 호출 전체를 선차단하지 않는다. 활성 봇의 일반 대화와 허용된 읽기(`read_local`, `read_remote_verified`)는 즉시 수행하며, 호스트는 제안된 도구 호출마다 닫힌 `ActionClass`와 현재 정책(`decide()`)을 적용한다(L0의 `read_remote`·`draft_local` 및 부작용 행동은 확인 요청). 행동 확인은 해당 행동만 `WAITING_APPROVAL`에 두며(확인 대기 중 독립 대화 턴 허용, 대기 중 run의 새 스텝 실행 금지), 1회용 SQLite 트랜잭션 CAS 소비(`bot_approvals`) 후 실제 실행을 재개한다. 긴급 정지(`estop`)·일시정지·`policy_epoch`·출처/taint 제약은 턴과 도구 양쪽에 적용하고, 팩 설치 불변식(`L0`, 미바인딩, 활성 기능 0, 루틴 일시정지, `scriptsInert: true`, 내장 검증 스킬 한정 자동 핀, 스타터 자동 제출 금지)은 보존한다.
- **엄격한 스키마 경계 (`F-14`, `F-15`):** `authority_ceiling BETWEEN 0 AND 3`, `policy_epoch >= 1`, `taint IN (0, 1)`, `bots(bot_id)` FK를 Zod와 SQLite DDL 양쪽에서 동일하게 강제한다. `ActionTicketSchema`는 `policyEpoch >= 1`과 고정 64자 소문자 hex MAC 규칙으로 `P4-1`·`P4-8`·`ChannelGateway`를 단일화한다.
- **테스트 장애점 격리 (`F-13`):** `PolicyFaults`, `disableTaintPropagation`, `guardDisabledForTest`, `disableRouteFenceForTest`, `disableSecretSwapForTest`, `allowSelfReportDoneForTest`, `humanOverride`는 프로덕션 공개 옵션에서 제거하고 `VITEST` 전용 헬퍼로만 격리한다.

---

## 2. 비코딩 Bot Runtime, Receipts 및 Outer-Loop `af` 위임 (`P4-2`, `P4-6`)

### 2.1 정본 Run FSM, 영수증 FSM & `deliverable.sealed` (`F-01`, `M-03`, `M-06`, `F-14`, `ADR-0005` `DC1`)
- **지속 대화 메시지와 공식 산출물 분리 (`ADR-0005` `DC1`):** `<home>/agentflow.db`(레거시 계약 명칭 `desk.db`) 단일 Drizzle 스키마에 지속 대화 식별자, 메시지, 재전송 방지 키 및 원본 작업 참조를 보존할 수 있으며 기존 세션 기록은 참조로 재사용한다. 평문 응답은 메시지로 종결하며 `bot_run`, 산출물 행, `deliverable.sealed`를 생성하지 않는다(`required = 0` 가짜 보고서 및 프롬프트 기반 `research_report` 자동 봉인 금지). 코딩 상태·승인 답·완료의 사본을 두지 않는다.
- **도메인 분리:** `bot_runs.domain`은 `('research','browser_ops','studio','inbox','calendar','finance','crm','hardware','custom')`만 허용하며 `coding`을 금지한다. `browser_ops`는 저장 값으로만 허용하고, 실행 요청(`POST /api/bots/:id/runs`의 `domain: "browser_ops"`)은 501 `capability_unavailable`(`bots.browser`, `not_built`)로 거절한다(#225, `server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs`의 `browser_ops_unavailable_response`).
- **해시 체인 이벤트 로그:** `bot_run_events`는 `<home>/agentflow.db`(레거시 명칭 `desk.db`) 전용 `bot.*`/`deliverable.*` 이름 공간의 append-only 체인(`GENESIS_EVENT_SHA256 = "0".repeat(64)`, 신규 정본 해시 `sha256 = SHA-256(UTF-8(JSON.stringify([prevSha256, seq, type, payloadJson, at])))`, `payload_json <= 8192 B`)이며 런타임 내부에서만 기록한다(가변 `eventLog` 필드는 비공개, 읽기 전용 조회자만 노출, `F-14`). 컷오버 이전에 기록된 레거시 `run.state_changed`(TS 5-튜플 해시) 및 `run.started`(Rust `write_bots.rs`가 기록한 `seq = 1`, `prev_sha256 = GENESIS_EVENT_SHA256`, payload-only `SHA-256(UTF-8(payloadJson))` 해시) 행은 기존 행을 재작성하지 않고 읽기 전용 호환으로 검증·조회한다.
- **정본 `bot_runs.state` 전이표 (`ALLOWED_RUN_TRANSITIONS`):**
  - `QUEUED → PRECHECK | RUNNING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `PRECHECK → QUIET_SKIP | RUNNING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `RUNNING → WAITING_APPROVAL | WAITING_HUMAN_WALL | WAITING_DELEGATION | VERIFYING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `WAITING_APPROVAL | WAITING_HUMAN_WALL | WAITING_DELEGATION → RUNNING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `VERIFYING → AWAITING_SIGNOFF | DONE | RUNNING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `AWAITING_SIGNOFF → DONE | RUNNING | NEEDS_YOU | FAILED | CANCELLED | ESTOPPED`
  - `NEEDS_YOU → RUNNING | AWAITING_SIGNOFF | FAILED | CANCELLED | ESTOPPED`
  - 종결 상태: `QUIET_SKIP`, `DONE`, `FAILED`, `CANCELLED`, `ESTOPPED`. (`estop` 발동 시 모든 비종결 봇 run은 `ESTOPPED`로 종결되며, 복원 시 `executing` 부작용 스텝이 있던 비종결 run은 `NEEDS_YOU`로 전이한다.)
- **정본 `bot_deliverables.receipt_state` 전이표:**
  - `DRAFT → VALIDATED | INVALID`
  - `VALIDATED → SIGNED_OFF`(`signoff_required = 1`, CAS 승인 소비 필수) `| SEALED`(`signoff_required = 0`)
  - `SIGNED_OFF → SEALED`
  - 봉인 해시: `sealed_sha256 = SHA-256(UTF-8(JSON.stringify([artifactSha256, validatorsSha256, signoffApprovalId ?? "", externalEffectRef ?? ""])))`. 봉인 완료 시 정본 이벤트 **`deliverable.sealed`**를 기록한다.
- **스텝·완료·크래시 가드 (`M-03`, `M-06`):**
  - `planStep`: `kind === 'af_delegate'` 또는 부작용 8종 `ActionClass`(`write_scoped`, `write_external`, `send`, `financial`, `destructive`, `bot_contact`, `credential_fill`, `af_delegate`)는 호출자 값과 무관하게 `side_effect = 1`을 강제한다.
  - `startStep`: `kind = 'precheck'`는 `PRECHECK`, `kind = 'validate'`는 `VERIFYING`, 실행 스텝(`llm_turn`, `tool`, `af_delegate`, `wait`)은 `RUNNING`일 때만 허용하며 대기·종결 상태에서는 거부한다.
  - `signOffDeliverable` 및 `NEEDS_YOU` 복귀: 단일 SQLite 트랜잭션 안에서 `BotApprovalsStore`의 `(botId, botRunId, actionClass, payloadSha256, policyEpoch)` 조건부 CAS 소비(변경 행 1)가 성공한 경우에만 전이를 커밋한다.
  - `DONE` 전이: 모든 `required = 1` 산출물이 `receipt_state = 'SEALED'`이고 `deliverable.sealed`가 기록되었을 때만 허용한다.
  - 크래시 복구: `executing` 상태의 `side_effect = 1` 스텝은 `uncertain`으로 표시하고 `bot_runs.state`를 `NEEDS_YOU`로 전이한다(자동 재실행 금지). 단, `kind = 'af_delegate'` 스텝이면서 `af_delegations`에 `(run_id, step_id)`의 비-null `af_run_id`가 기록된 위임은 `uncertain`/`NEEDS_YOU`로 전환하지 않고 `WAITING_DELEGATION` 상태를 유지해 다음 폴링에서 새 `af status` 읽기로 재확인한다(`af abort` 절대 호출 금지). `af_run_id IS NULL`인 `PENDING` 위임 스텝은 기존대로 `uncertain`/`NEEDS_YOU`로 격리한다.

### 2.2 Outer-Loop `af` 코딩 위임 (`M-01`, `M-02`, `M-04`, `M-07`, `M-08`, `F-07`, `F-12`)
- **승인 결속과 멱등 제출 (`M-04`, `M-08`):** 승인 `payloadSha256`은 UTF-8 문자열 3-튜플 `JSON.stringify([repoId, rawTask, rawAcceptance])`의 무손실 SHA-256으로 계산하고, 정규화 해시는 반복 실패 감지 전용으로 분리한다. `stepId`는 모든 봇과 봇 run에 걸쳐 **전역 고유**(UUID/ULID 등 `^[A-Za-z0-9_-]{1,64}$`, `<= 64`자)다. `submitRun` 전에 `@codeden/contracts/bots`의 `AF_DELEGATION_REQUEST_ID_NAMESPACE`와 UTF-8 `botRunId + ":" + stepId`로 생성한 결정적 RFC 9562 UUIDv5 `requestId`를 `<home>/desk.db`에 영속하고 직후 `desk_flags.estop`을 재확인한다. 승인 CAS 때의 `estop_epoch`가 바뀌었거나 깃발이 켜져 있으면 `af start`를 부르지 않고 실패시킨다(사유 `estop_active`. 이번 시도가 start-attempted 표지를 쓰기 전에 표지가 이미 있었으면 `unknown`; `CONTRACTS.md` §26.2). 그렇지 않으면 `apps/server/src/af/invoke.ts`를 통해 기존 `af start --project <repoId> --request-id <uuid> --origin bot:<stepId>` 경로(§1, §3.4, §15.2, §16.7, §25.2 적용; 전역 고유 `stepId` 기반 `origin`으로 `conflict_state` 방지)로 제출한다.
- **완료 검증 (`M-01`, `M-02`, `F-07`, `F-12`):** `verifyCompletion`은 `invoke.ts`를 통해 §3.7·§19·§25.2의 `af status --project <repoId> --board --run <afRunId>` 및 `af status --project <repoId> --run <afRunId> --summary`, 그리고 종결된 run에 대한 기존 단일 run watch `af status --project <repoId> --run <afRunId> --watch --events`(§10: `watch_seq` 미부착; 1,000건 상한으로 종료 코드 `1`이면 stderr의 `--after-seq <seq>`로 종료 코드 `0`까지 이어 호출)를 조합한 어댑터(`F-12`)로 새 `af` CLI 읽기를 수행해:
  1. 반환 최상위 `project.id === record.repoId` 및 `runs[0].run === record.afRunId` 일치(`M-01`, 불일치 시 `FAILED`),
  2. `runs[0].desired === "done"`, `runDoneEventSha256`(개행 제외 `run.done` JSON 줄 UTF-8 SHA-256), `headCommitSha`(`.summary.sha`, 40자 소문자 hex), `scopeExecOutputSha256`(`JSON.stringify(summary.verify)` UTF-8 SHA-256) 확보,
  3. `design/SPEC/notes/test-tamper-rules.md`의 규칙에 따른 판정이 **`passed === true`**이고 결정적 `resultSha256`(고정 키 순서 `{ ruleVersion, baseCommit, headCommit, passed, inspectedFiles, violations, ownerOverride }` UTF-8 SHA-256 = `tamperVerdictSha256`; `null` 정규화·`ownerOverride` 고정 키 순서·`line` 숫자 오름차순 포함 결정적 정렬)이 일치함(`humanOverride` 불리언 제거; `CONTRACTS.md` §26.2의 lockfile 전용 8필드 CAS 예외 외 차단, Rust Core `evidence.integrity`는 결코 우회 불가, `F-07`, `F-13`)
  를 모두 확인한다.
- **정본 `AfRunReceipt` (`M-02`):** `@codeden/contracts/bots`에 단일 정의되는 필수 8필드(식별자 3필드 `stepId`, `afRunId`, `repoId`; 40자 소문자 hex `headCommitSha`; 64자 소문자 hex `runDoneEventSha256`, `tamperVerdictSha256`, `scopeExecOutputSha256`, `compositeArtifactSha256`)를 사용하며, `compositeArtifactSha256 = SHA-256(UTF-8(JSON.stringify([afRunId, headCommitSha, runDoneEventSha256, scopeExecOutputSha256])))`로 생산자(`P4-6`)와 검증기(`P4-2`)가 100% 일치한다. `bot_deliverables.artifact_sha256`은 8필드 고정 배열 튜플 `JSON.stringify([stepId, afRunId, repoId, headCommitSha, runDoneEventSha256, tamperVerdictSha256, scopeExecOutputSha256, compositeArtifactSha256])`의 UTF-8 SHA-256으로 계산한다.
- **`estop` 비침범 (`M-07`):** `AfDelegationManager.estop()` 및 `cancelWaiting()`은 Desk 위임 폴링·대기만 멈추고 봇 run을 `ESTOPPED`로 종결하며 `af abort` / `cancelRun`을 호출하지 않는다. 실행 중인 위임 `af` run은 UI에 읽기 전용 링크로 노출해 사람이 §7.2 경로로 직접 조회·중단할 수 있게 하며, `estop` 해제 뒤 후속 확인은 새 `af` CLI 읽기로 조회한다.
- **일반 워크플로 `delegate_af` 경계 (`#2328`, B10):** 일반 워크플로의 코딩 위임 승인과 완료 분리, 정의·상태 무결성, `state_json.botRunId` 우회 차단, 동일 실행 `DONE_VERIFIED`·`af_run_seals` 검증 후 완료 전이, `bots.workflow_handoff_steps` 조건부 검사는 `CONTRACTS.md` §26.2·§28을 따른다.

---

## 3. Tier-1 컴퓨터, Takeover, Opaque Fill 및 Tier-2 Bot Box (`P4-4`, `P4-5`)

### 3.1 Tier-1 격리 및 OS Jail (`M-13`, `F-19`, `F-22`)
- **브라우저 Partition:** 봇별 `session.fromPartition('persist:bot-<id>')`에 `SafeEgressGuard` 프록시, `proxyBypassRules: "<-loopback>"`, `denyAllPermissions: true`, WebRTC 차단, `webSecurity: true`, `nodeIntegration: false`를 실제 Electron `session`에 바인딩한다. 기존 `apps/server/src/routes/browser.ts`·`apps/server/src/routes/remote-image.ts`·`apps/desktop/src/main/browser/policy.ts`에도 `SafeEgressGuard`를 배선한다(`F-19`).
- **OS 프로세스 Jail (`M-13`, `F-22`):** macOS Seatbelt(`sandbox-exec`, 정규식 재귀 차단, 릴리스별 프로브 시험), Linux `bwrap --unshare-all --die-with-parent --new-session --clearenv`(워크스페이스 하위 중첩 `.git`·`.agent-flow` 재귀 탐색 마스킹, 안전 마운트 불가 시 fail-closed 거부, `M-13`), Windows AppContainer + Job Object(`KILL_ON_JOB_CLOSE`, 거부 ACL 또는 `D5` Tier 2 전용). `af` 관리 저장소 작업 트리의 쓰기 마운트 및 샌드박스 내 `af`/`afx` 실행을 금지한다. `BOT_*` 환경변수 값은 비밀 패턴 스캔을 거쳐 토큰·키 혼입을 차단하며, 단일 spawner가 `(pid, start_time)`/Job 핸들로 자기 spawn만 회수한다(`F-22`, `I10`).

### 3.2 Live Watch, Takeover & Bot-Wall 준수 (`I7`, `F-17`)
- **`InputArbiter` fail-closed 부팅 (`F-17`):** 부팅 기본 소유자는 `"none"`, `TakeoverController` 부팅 기본은 잠금/복구 대기 상태로 시작해 크래시 재기동 직후 봇이 무잠금 입력권을 갖는 일을 막는다.
- **Bot-Wall 사다리 (`W0`–`W5`):** `wall-signatures.json`(버전·해시 고정)으로 탐지 즉시 입력 잠금 → 15s settle → interstitial 30s 대기 → 등록 커넥터 대체 → `TakeoverCard`(`UNIQUE(bot_run_id, site_etld1)`) → 30m 만료 시 `blocked_wall` + `NEEDS_YOU`. 솔버·스텔스·UA 위장 금지(`scripts/lint-bot-walls.mjs` 0건).

개인 계정의 웹 로그인은 [계약 §26.10](CONTRACTS.md)을 따른다. 사용자가 직접 인증할 동안 봇의 입력과 관찰을 모두 중단한다. 보호된 인계가 불가능하면 작업을 멈춘다. 아래 자동 입력 절차는 계속 보류한다.

### 3.3 15단계 Opaque Credential Fill (`F-09`, `M-12`)
- **Vault 키 보관·정적 AAD·Electron Main 단일 신뢰 경계 (`F-09`):** (보류, 2026-12-05: Electron 셸은 `c23a631e8`에서 제거됐다. 봇 브라우저와 Opaque Fill은 1차에 기능 표지로 닫고 `credential_fill`은 계속 거절하며, 경계는 옮길 때 설계 변경 절차로 다시 정한다. `CONTRACTS.md` §26.5, `design/SPEC/notes/ts-retirement-gap-closure.md` U6.) AES-256-GCM 암호·복호 순수 라이브러리(`vault-crypto.ts`; 초기 P3-2 경로는 `apps/server/src/security/vault-crypto.ts`이며 Wave 7 배선 시 `lint-electron-boundaries` 준수를 위해 공유 워크스페이스 패키지 `packages/security/src/vault-crypto.ts`로 승격)의 저장 시점 복호화 AAD는 정적 `VaultAadBinding`만 사용한다. 1회성 `(botId, botRunId, origin, urlSha256, elementSha256, policyEpoch, useId)` 결속은 `bot_approvals` CAS와 `VaultUses.claim(useId, ctx)`로 원자적 검증한다. `PolicyPort.getPolicyEpoch(botId)`는 `botId`를 명시 전달한다. Vault 마스터 키 보관(OS 키체인 언래핑)·암호화/복호화·CDP `Input.insertText` 및 직후 평문 `Buffer` 0-초기화는 Electron Main 단일 신뢰 실행기가 전담하며, Server는 암호문과 `VaultAadBinding` 메타데이터만 넘긴다(IPC 평문·키 직렬화 0; Electron Main 부재 시 fail-closed 거부).
- **필수 프레임별 마스킹 (`M-12`):** 민감 필드가 활성화된 페이지에서 `redactScreenshot()`은 프레임별 `liveBoxes`와 `dpr`을 필수 요구하며, 둘 중 하나라도 누락되면 프레임을 전달하지 않고 fail-closed 차단한다.

### 3.4 Tier-2 Bot Box, `HarnessGate` & `CredentialBroker` (`F-05`, `F-18`)
- **재기동 내구화 (`F-05`):** `HarnessGate`와 `CredentialBroker`는 생성 시 영속 `PersistedEstopPort`(`desk_flags.estop`, `estop_epoch`)를 필수 재수화하며 읽기 실패 시 `estopped = true`로 닫는다. `HarnessGate`는 외부 고정 서명 키 주입을 금지하고 프로세스당 `randomBytes(32)` 임시 키만 사용하며, `CredentialBroker`도 재기동 시 이전 `af_tok_*` 토큰을 전부 무효화한다.
- **전송 보안 (`F-18`):** `CredentialBroker`는 외부 공인 upstream에 `https:`만 허용하며(`http:` 거부), `authHeaderName` 엄격 allowlist로 `Cookie`/`Host`/`Proxy-Authorization` 주입을 막고, 매 요청마다 무관한 비밀 전체를 불변 JS 문자열로 복사하지 않는다. `EgressGate`와 `SafeEgressGuard`는 단일 IP/DNS/솔버 판정 코어로 수렴한다.

---

## 4. Routines, Governance, 24/7 메모리 규율 및 Omnichannel/Backup (`P4-6`, `P4-7`, `P4-8`)

### 4.1 이벤트 우선 파이프라인 & 트랜잭션 Outbox (`M-09`, `F-17`, `W3`)
- Webhook(HMAC `timingSafeEqual`, 256 KiB, 10/min, in-flight 3), MCP Event, `ChannelGateway`, Croner 스케줄을 `TriggerEnvelope`으로 정규화한다. 외부 본문은 난수 경계 토큰으로 감싼 untrusted 데이터 블록으로만 주입하며 `taint = 1`, `authority_ceiling <= 1`을 강제한다.
- **`M-09` 트랜잭션 Outbox:** `trigger-pipeline.ts`는 `onRunQueued()` 저장 성공을 확인한 뒤에만 dedup 키, `lastPrecheckSha256`, `routine_ticks(result='run')`을 커밋해 큐 적재 실패 시 이벤트 영구 유실을 막는다.
- **`PrecheckRunner` (`W3`) + `PowerGate`:** 전체 stdout SHA-256 일치 시 `QUIET_SKIP`(LLM 0회, `tokens_used = 0`, `bot_occurrence_ticks`·`trigger_ticks` `quiet_skip`), 비정상 종료·타임아웃·출력 초과·실행 실패는 fail-closed(연속 3회 시 루틴·실행을 `NEEDS_YOU`로 전환하고 확인함에 `run_failed`를 1회 생성, 이후 성공 시 연속 실패 수를 `0`으로 되돌리고 `enabled`로 복구). 사전 확인이 없는 반복 작업은 기존처럼 바로 모델을 부르며, 사전 확인이 아닌 반복 작업 실행이 `DONE` 없이 3번 `FAILED`로 끝나면 확인함에 `run_failed`를 1회 만드는 동작도 유지한다.

### 4.2 비용·Churn 거버넌스 & 24/7 메모리 예산 (`F-20`, `F-21`, `M-10`)
- `usage-breakdown.ts`의 `(bot_id, routine_id, bot_run_id, chain_id, provider, model)` 귀속으로 Spike/Churn/Polling-Smell/No-Precheck/Runaway 카드를 생성하고 `5m → 15m → 1h → 6h → 24h` 사다리를 제공한다. 대용량 출력(>16 KiB)·CSV(>200행/32 KiB)·PDF(>5쪽)는 프롬프트 밖 blob/SQLite/FTS5로 격리한다.
- **실측 기반 메모리 예산 (`A-6`, `F-20`, `F-21`, `M-10`):**
  - Electron 트리 트레이 전용 `272.89 MB`(렌더러 `0 MB`, 창 열림 시 `+104.50 MB`) + 별도 Node `apps/server`(`215.34 MB` cold / `251.78 MB` soak; soak 합산 `~629 MB` 열림 / `~525 MB` 트레이)를 기준선으로 한다.
  - **`H1` × `E3` (`F-20`, `M-10`):** 창 재활용 시 반드시 `await flushState?.()`를 먼저 완료한 뒤 `target.destroy()`를 호출하고, **`target.destroy()` 성공 후에만** `this.window = null`, 카운터 증가, `onRecycled()`를 수행한다(예외 시 핸들 보존).
  - **E5 다중 봇 게이트 (`F-21`):** `bots-10-idle`(10 bots × 600 quiet ticks, RSS `<= +15 MB`, 기울기 `<= 1 MB/h`), `bots-3-active-fake`(3 브라우저 + 2턴 하이버네이트 후 기준선 `+20 MB` 이내), `tray-only`(렌더러 `0`개) 통과를 Wave 8 수락 게이트로 집행한다.

### 4.3 Omnichannel, `BotRecipeV2` 및 암호화 백업·복원 (`F-15`, `F-26`, `M-05`)
- **채널 등급:** Desktop 로컬 전체 허용; `agentflow-mobile`+생체 인증(`financial`/`destructive`/estop 해제까지, 권한 변경·vault 원문·원시 백업 403·Take control 금지); 모바일 비생체(`send`/`write_external`/signoff); 메신저(`deny`/`skip`/`pause`/estop/L2 이하 가역). 푸시 빌더는 `{ botName, kind, count?, cardId }`만 허용해 평문 비밀을 컴파일 타임에 차단한다.
- **`BotRecipeV2`:** 내보내기 시 vault·토큰·메모리·절대 경로·이력 제거 및 fail-closed 비밀 스캔; 가져오기 시 `.strict()` + `<= 512 KiB` + `40`-hex `gitCommit` & `treeSha256` 일치 필수 + 강제 `L0`/`ask_every_time`/연결 0/루틴 `paused`/코드 실행 0회.
- **암호화 백업·복원 (`M-05`, `F-26`):** `VACUUM INTO` 온라인 스냅샷, `!includeVault` 기본 시 `vault/` 및 Chromium 쿠키·세션·`*-wal`/`*-shm` 제외, 암호문구 `>= 12` Unicode 코드포인트, 1 MiB 청크 AES-256-GCM + 고정 폭 바이너리 AAD(`bundle_id(8B) || chunk_index(4B BE) || is_final(1B)`). Desk 서버는 수명 내내 `<home>/desk.server.lock` 배타 잠금(POSIX `flock`, Windows `LockFileEx`)을 보유하며, 복원은 같은 잠금을 획득해 **서버 종료·열린 연결 0을 증명한 상태**에서 운영 DB 선행 `PRAGMA wal_checkpoint(TRUNCATE)` 후 동일 파일시스템의 스테이징 `<home>/desk.db`에 `CONTRACTS.md` §26.4의 5항목(`estop` 보존·`COALESCE` `policy_epoch` 상향·미결 승인/티켓 `void`·진행 중 credential/부작용 스텝 `uncertain`+`NEEDS_YOU`·루틴 `paused`)을 커밋·`wal_checkpoint(TRUNCATE)`·재열람 검증·스테이징 `-wal`/`-shm` 정리 후 기존 운영 `-wal`/`-shm` 제거 + 원자적 `rename()` + 디렉터리 `fsync`로 교체한다.

---

### 4.4 개인 계정 연동 변경 기록

2026-12-20 · #2031. PA03은 인증 응답을 별도 로컬 수신기로 한 번 받고 시작 세션에서만 완료한다. 다른 연결의 권한까지 취소될 수 있어 제공자 취소 전에 영향과 동의를 확인한다. 계약 §7.6·§26.10·§28을 따른다.

2026-12-20 · #1999. PA01에서 조회·기기 자료·발송의 권한과 철회 조건을 분리했다. PA02~PA20은 계약 §26.10과 §28을 따른다. 기존 연결 성공만으로 봇 조회나 변경을 허용하지 않는다. 소유자 결정에 따라 이전 버전의 철회도 우선 처리하고, 재연결 뒤에도 같은 미확인 효과의 승인을 막는다.

## 5. 패키지 범위, 아키텍처 결정 (`D1`–`D5`) 및 통합 검증 게이트 (`F-10`, `M-11`)

### 5.1 Phase-4 및 연계 기반 패키지 책임 범위

| 패키지 | 담당 범위 | 핵심 경로 (`app/` 기준) |
|---|---|---|
| **기반 P3 / 제어 평면** | Control Bridge(`P3-1`), Vault/SSRF/CommitGate(`P3-2`, Wave 7 `packages/security/src/vault-crypto.ts` 승격), Tamper Gate(`tamper-gate`), 경계 린트(`lint-af-boundaries.mjs`), Desk `control-plane`(`fenced-lease`/`oob-control-queue`, Core epoch 검증 전 배선 보류) | `apps/server/src/af/control-bridge.ts`, `apps/server/src/security/{vault-crypto,vault-uses,ssrf-policy}.ts`(Tamper Gate 규칙은 `design/SPEC/notes/test-tamper-rules.md`로 이전, TS 원전은 삭제), `apps/server/src/control-plane/**`, `scripts/lint-af-boundaries.mjs` |
| **P4-1** | Bot Core, Policy Engine, Approvals CAS, `@codeden/contracts/bots` | `packages/contracts/src/bots/**`, `apps/server/src/bots/{core,policy}/**` |
| **P4-2** | 비코딩 Bot Runtime FSM, Deliverable Receipts, `FakeHarness`, Single-Core 린트 | `apps/server/src/bots/{runtime,receipts,harness}/**`, `scripts/lint-single-core.mjs` |
| **P4-3** | Multi-Bot Rooms/Router, Anti-Loop, Taint, Memory Notes (SQLite) | `apps/server/src/bots/{rooms,memory}/**` |
| **P4-4** | Tier-1 Jail/Partition, InputArbiter, Takeover FSM, Bot-Wall 린트, Opaque Fill | `apps/desktop/src/main/bot-computer/**`, `apps/server/src/bots/computer/**`, `scripts/lint-bot-walls.mjs` |
| **P4-5** | Tier-2 Bot Box (`egress-gate`, `harness-gate`, `credential-broker`) | `apps/server/src/bots/box/**` |
| **P4-6** | Event-First Routines, Context/Cost Governance, `af` Outer-Loop Delegation | `apps/server/src/bots/{routines,governance,af-delegation}/**` |
| **P4-7** | Desktop Bot Workspace/Cards UI, Native Ambient/Notch Controller, E5 봇 게이트 | `apps/web/src/components/bots/**`, `apps/desktop/src/main/ambient/**` |
| **P4-8** | Omnichannel ActionTickets, `BotRecipeV2`, Streaming Encrypted Backup/Restore | `apps/server/src/bots/{omnichannel,backup}/**` |

### 5.2 확정 아키텍처 결정 (`D1`–`D5`)

| # | 결정 항목 | 확정 채택안 | 채택 이유 |
|---|---|---|---|
| **D1** | 하네스 실행 위치 | 두뇌(모델 하네스)는 호스트 jail, 손(셸·브라우저·파일 도구)은 봇 샌드박스 | 하네스를 샌드박스에 넣으면 구독 로그인 자격이 샌드박스로 들어가 `I4`가 깨진다. |
| **D2** | macOS 노치/앰비언트 표시 | 네이티브 헬퍼(`NSPanel` + unix socket `AmbientStatus <= 1 KiB`) | Electron 창으로 만들면 렌더러 1개가 상주해 E3(`-104.50 MB`) 이득이 사라진다. |
| **D3** | 모바일 원격 Take control | Phase 4 제외 (카드 확인·건너뛰기·1-tap 승인만 지원) | 비밀번호 키 입력이 릴레이를 통과하므로 별도 E2E 암호화 설계 선행이 필요하다. |
| **D4** | 백업에 Vault 포함 여부 | 기본 제외(`!includeVault`) | 단일 암호문구에 모든 자격 증명이 집중되는 위험을 차단한다. |
| **D5** | Windows Tier 1 네트워크 격리 | AppContainer + named pipe shim 스파이크 검증 실패 시 Tier 2(WSL2) 전용으로 시작 | Windows AppContainer loopback 기본 차단 제약을 안전하게 우회하지 않고 fail-closed로 수용한다. |

### 5.3 통합·배선 게이트 (`F-10`, `M-11`)

1. **Union 통합 게이트 (`F-10`):** GitHub CI는 켜져 있다(2026-12-05 기준 `.github/workflows`의 워크플로 셋 모두 `active`). 유료 모델을 부르거나 비밀을 쓰는 워크플로는 계속 금지한다. 각 Wave 통합 후보 SHA에서 로컬 `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-db`, `pnpm --dir app typecheck`, `pnpm --dir app test`(P5 §스키마·테스트와 같다. `drizzle-kit check`는 `1c2b7368e`에서 없어졌다), 5종 정적 린트(`scripts/lint-af-boundaries.mjs`, `scripts/lint-single-core.mjs`, `scripts/lint-bot-walls.mjs`, `scripts/lint-electron-boundaries.mjs`, `scripts/lint-renderer-memory.mjs`), `AFDESK_B_OFF=1` Class A 행렬을 전부 통과시켜야 다음 Wave로 넘어간다.
2. **전역 `watch` 커서·백오프 계약 (`M-11`):** Core `watch.rs`의 `--since-seq <u64>` / `--cursor <v1:...>` 영속 위치 기반 단조 커서 인계(`--cursor` 우선, 잘못된 커서 exit 2)와 Desk `projector.ts`의 상호 배타적 회전 규칙(진전·3,600초 만료 시 즉시 재시작; 무진전·3,600초 미만 종료 코드 1이면 첫 회부터 `1,000 ms`→`60,000 ms` 지수 백오프)을 `CONTRACTS.md` §10 기준으로 함께 검증한다.
3. **유료 LLM 호출 0회 & Disable-to-Fail:** 모든 자동화 시험은 `FakeHarness`와 로컬 fixture만 사용하며, 보안·완료 가드를 끄면 반드시 실패하는 guard-off 회귀 시험을 포함한다.
