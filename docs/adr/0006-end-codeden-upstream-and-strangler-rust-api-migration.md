---
status: accepted
date: 2026-11-27
scope: agentflow-desk, server-rs, desk-gpui, docs/adr
---

# ADR-0006: CodeDen 업스트림 동기화 종료 및 Strangler Fig 기반 격리 Rust API(`server-rs/`) 단계적 이관

> `1c2b7368e` 이후 TS 서버 경로는 삭제됨. 현재 위치는 `af` 호출기 `server-rs/crates/af-desk-server/src/features/af_cli/cli.rs`(`invoke_af_with_env`)와 `server-rs/crates/af-desk-server/src/` 아래 라우트 모듈(`routes_batch1`~`routes_batch4`, `features/`)이다. `security.ts`와 CLI `commands.ts`의 Rust 대응은 [미확인]. 레거시 TS 서버 은퇴(Wave 4)는 끝났다(아래 1.4 끝 문장, 2절 표). 또한 `#360` Stage 1–2(`ADR-0023 §2.6`)에 따라 루트 `Cargo.toml`·`Cargo.lock`과 `crates/af-provider-exec/`는 `360-unship-s2`에서 삭제(Unship)되었으며, 현재 저장소의 Cargo 워크스페이스는 `server-rs/`와 `experiments/desk-gpui/` 2개다. 아래 본문의 경로는 결정 당시 근거로 둔다.

본 ADR은 `leonvanzyl/codeden` 업스트림 추적·동기화를 공식 종료하고, TypeScript/Hono 서버(`app/apps/server`)를 Strangler Fig 패턴과 차등 재생 검증(Shadow Differential Replay)으로 격리된 Rust 워크스페이스(`server-rs/`)에 단계적으로 이관하기 위한 아키텍처 결정을 고정한다. 기존 절대 규칙(`AGENTS.md`), 코드 품질·`no-comments` 원칙(`docs/adr/0001-coding-and-design-principles.md`), 삭제 가능 하네스·순수 Rust 코어(`docs/adr/0002-deletable-harness-working-bots-and-rust-core.md`), UI 문구 기준(`docs/adr/0003-ui-copy-and-naming.md`), 봇 플랫폼·위임 경화(`docs/adr/0004-bot-templates-routing-coding-delegation-and-channels.md`), 단일 제품 IA·한글 UI 용어 정본(`docs/adr/0005-unified-product-ia-conversational-bots-and-invisible-core.md`), 인터페이스 계약(`design/SPEC/CONTRACTS.md`)과 함께 적용한다.

---

## 1. 결정 사항 (Decisions)

### 1.1 CodeDen 업스트림 동기화 종료 (`ADR-0004 §2.5` 및 `IMPLEMENTER-GUIDE.md §2.2` 대체)

- **정기 추적·동기화 중단:** `leonvanzyl/codeden` 업스트림 PR 목록 추적, `design/SPEC/notes/codeden-upstream-issues-guard.md` 워터마크 상향, `app/UPSTREAM`의 정기 `upstream-unmerged` 동기화 운영을 종료한다(현 기준 커밋 `b0b2a5a8a5e938efe1675dad2889507155fc2b3a` 및 기존 `app/UPSTREAM` 기록 `#576`·`#604`·`#676`·`#677`에서 동결).
- **선별적 도입:** 향후 업스트림에서 필요한 수정·기능은 정기 추종 없이 필요 시에만 명시적 근거를 붙여 개별 체리픽하거나 클린룸 재구현한다.
- **라이선스 보존:** 포크 의무에 따라 `app/LICENSE`(MIT) 및 기존 저작권 고지는 그대로 유지한다.
- **대체 범위:** 본 결정은 `docs/adr/0004-bot-templates-routing-coding-delegation-and-channels.md` §2.5(CodeDen 업스트림 동기화 정책)와 `design/SPEC/IMPLEMENTER-GUIDE.md` §2.2의 업스트림 PR 추종·`app/UPSTREAM` 갱신 규칙을 공식 대체(supersede)한다.

### 1.2 격리된 Rust API 워크스페이스(`server-rs/`) 승인 및 경계 불변식 (`ADR-0002 §3` 부분 대체)

Anthropic `migrating-api-to-rust` 방법론에 따라 Strangler Fig + Shadow Differential Replay 기반 Rust API 이관을 승인하되, 기존 순수 Rust 핫패스 코어와 코딩 상태 코어를 엄격히 분리한다.

- **루트 `Cargo.toml` 및 `crates/af-provider-exec` 격리 후 Stage 2 Unship 완료 (`#360`):**
  - Wave 0–4 이관 기간 동안 루트 `Cargo.toml`(`members = ["crates/af-provider-exec"]`)과 `crates/af-provider-exec`의 외부 크레이트 0개·`< 1 MiB` 불변식을 유지해 `server-rs/` 비대화를 격리했고, Wave 4 완료 및 Gate G1 벤치 이관(`360-unship-s1`) 뒤 `#360` Stage 2(`360-unship-s2`, 2026-12-08)에서 루트 `Cargo.toml`·`Cargo.lock`·`crates/af-provider-exec/`와 `ADR-0006-PROVIDER-EXEC-ZERO-DEPS` 린트 규칙을 제거했다.
  - 현재 Gate G1 크기·지연·SHA-256 벤치(`af-desk-server`, `af-leader-mcp`, `desk-gpui`)는 `server-rs/crates/af-desk-tools`(`size-speed-gate`)가 전담한다.
- **독립 워크스페이스 `server-rs/`:**
  - HTTP/WS/SQLite/비동기 런타임·URL/비식별화 의존성(`tokio`, `hyper`, `hyper-util`, `http`, `http-body-util`, `bytes`, `tokio-tungstenite`, `futures-util`, `serde`, `serde_json`, `sha2`, `thiserror`, `url`, `idna` 등)은 전부 별도 Cargo 워크스페이스 `server-rs/`(`server-rs/Cargo.toml`, `server-rs/crates/af-redact`, `server-rs/crates/af-shadow-verifier`, `server-rs/crates/af-desk-server` 등)에만 격리한다.
  - `server-rs/`의 모든 크레이트도 Rust `edition = "2024"`, `#![forbid(unsafe_code)]`, `cargo clippy --all-targets -- -D warnings` 통과, `ADR-0001`의 `no-comments`·8가지 설계 원칙을 준수한다.
- **공유 fail-closed 비식별화 크레이트 (`server-rs/crates/af-redact`):**
  - `af-desk-server`(`--shadow-log`, 기동 오류)와 `af-shadow-verifier`(차등 미리보기, CLI 오류)는 중복 비식별화 구현 없이 단일 `O(N)` 선형 크레이트 `server-rs/crates/af-redact`를 공유한다.
  - 정상 JSON·URL 페이로드에서는 민감 키, URL 자격 증명(userinfo), Bearer/쿠키 토큰, `remote-image` grant를 마스킹하고, 구문 오류·잘림·깊이 초과·lone surrogate 등으로 파싱할 수 없는 JSON 유사 페이로드는 부분 꼬리(tail) 복구 없이 페이로드 전체를 `[REDACTED sha256:...]`로 fail-closed 치환한다.
- **표준 `hyper` HTTP/1.1 + `url`/`idna` 서버 아키텍처:**
  - `af-desk-server`는 수제 TCP HTTP/1.1 파서 대신 표준 `hyper::server::conn::http1`과 `url`/`idna` 크레이트를 사용해 HTTP/1.1 프레이밍과 URL/도메인 파싱을 처리한다. 비표준·비정상 와이어 입력(예: 잘못된 HTTP/1.1 프레이밍, 비-ASCII `Host`, 미지원 `Upgrade` hang)은 Node `llhttp`/`@hono/node-server`의 비문서화 내부 특이 동작을 흉내 내지 않고 RFC 준수 `400`/`431` 응답 또는 연결 종료로 정리한다.
- **`ADR-0002 §3` 부분 대체:**
  - `docs/adr/0002-deletable-harness-working-bots-and-rust-core.md` §3의 "두 번째 Rust 크레이트 신설 또는 Rust 내 SQLite 상태 기계 폐기" 결정은 **격리된 `server-rs/` 워크스페이스에 한해 부분 대체**한다(당시 루트 `Cargo.toml`/`crates/af-provider-exec` 보존 경계는 `#360` Stage 2에서 Unship 완료).
- **`../agentFlow` (`af`) 단일 코딩 코어 불변:**
  - `AGENTS.md` §3 및 `IMPLEMENTER-GUIDE.md` §3의 절대 규칙에 따라 `.agent-flow/` 원장(`ledger.jsonl`, `control.jsonl`, `abort.intent`, claim/scope 파일), 워크트리, 게이트, `run.done` 완료 판정은 계속 `../agentFlow`(`af`) CLI 프로세스만 소유한다.
  - `server-rs/`는 `app/apps/server/src/af/invoke.ts`와 동일하게 `af` 서브프로세스 호출로만 코딩 상태를 전이하며 원장 파일을 직접 쓰지 않는다.

### 1.3 하드 컷오버 게이트 (Hard Cutover Gates)

어떤 라우트 Wave도 아래 4가지 하드 게이트를 모두 통과하기 전에는 트래픽을 컷오버할 수 없다.

1. **`af-shadow-verifier` 100% HTTP/WS 차등 동치성 증명 (0 Mismatches):**
   - 레거시 TS 서버(`app/apps/server`)와 후보 Rust 서버(`server-rs`)에 동일 녹화 카세트(HTTP + WebSocket)를 재생해 **불일치 0건(`mismatched == 0`)**을 증명해야 한다.
   - 검증 항목: 정확한 HTTP 상태 코드, 핵심 응답 헤더(`Content-Type` 등), 깊은 JSON 구조 동등성, 타입 검증된 휘발성 필드 규칙(`number_non_negative`, `non_empty_string`, `iso_timestamp` — 단순 필드 제거나 와일드카드 무시 금지), 정확한 `error.code` 및 `error.message`, WebSocket 프레임 동등성.
   - **Wave 0–4 동치성 범위 경계 (Parity Scope Boundary):** 차등 동치성 계약은 유효한 HTTP/WS API 계약, 헤더, JSON/WS 스키마, `boot-hold`, 인증·보안 거부(`401`/`403`/`409`/`413`)를 대상으로 한다. 비표준·비정상 와이어 입력(잘못된 HTTP/1.1 프레이밍, 비-ASCII `Host`, 미지원 `Upgrade` hang 등)은 Node `llhttp`/`@hono/node-server`의 비문서화 내부 특이 동작을 모방하지 않고 `hyper::server::conn::http1` + `url`/`idna` 기반으로 RFC 준수 `400`/`431` 또는 연결 종료로 깔끔하게 거부한다.
   - **단언 약화 금지 (`AGENTS.md` §3, `IMPLEMENTER-GUIDE.md` §3.3):** 실패하는 단언을 삭제·완화·`skip`·`xfail` 처리해 통과시키는 행위를 영구 금지한다.
   - **시크릿 비기록 (`AGENTS.md` §3) 및 `af-redact` fail-closed 경계:** `af-desk-server`(`--shadow-log`, 기동 오류)와 `af-shadow-verifier`(차등 미리보기, CLI 오류)는 단일 `O(N)` 선형 크레이트 `server-rs/crates/af-redact`를 공유해 민감 헤더(`authorization`, `cookie`, `set-cookie`, `x-api-key`, `proxy-authorization`)를 `[REDACTED]`로 치환하고, 정상 JSON·URL에서 민감 키·URL userinfo·Bearer/쿠키 토큰·`remote-image` grant를 마스킹한다. 구문 오류·잘림·깊이 초과·lone surrogate 등으로 파싱이 거부된 JSON 유사 페이로드는 부분 꼬리(tail) 복구 없이 페이로드 전체를 `[REDACTED sha256:...]`로 fail-closed 치환한다.
2. **테이블당 단일 기록자 (Single-Writer-Per-Table) + 투명 프록시:**
   - 이관 중 `<home>/agentflow.db`의 모든 SQLite 테이블은 어느 시점에서든 **TS 또는 Rust 중 정확히 한쪽만 쓰기 권한**을 갖는다(동일 테이블 이중 쓰기 금지).
   - 미이관 라우트는 `af-desk-server`가 `--legacy-upstream`으로 HTTP/1.1 투명 리버스 프록시한다.
3. **프로세스·보안·잠금 계약 보존:**
   - 서버 생존 기간 `<home>/desk.server.lock` 커널/PID 배타 잠금(`ADR-0002` §1 C-1)을 보존한다. **Wave 0–3 `--lock-home` 3중 방어 경계:** TS와 Rust가 Strangler 모드로 병행 실행되는 Wave 0–3 동안 `af-desk-server`는 반드시 TS의 `<home>`과 분리된 전용 `--lock-home`을 사용해야 하며, Wave 4 컷오버로 TS가 은퇴하기 전까지는 TS가 `<home>/desk.server.lock`의 단독 소유권을 유지한다. `--legacy-upstream` 지정 시 다음 3계층 가드를 적용한다: ① 명시적 `--lock-home` 또는 `AFDESK_LOCK_HOME` 필수(`AFDESK_HOME`/`CODEDEN_HOME` 폴백 거부 `MissingStranglerLockHome`, Unix에서는 끝 `/` 및 `/.` 세그먼트를 정규화해 심볼릭 링크 `--lock-home`을 `SymlinkRejected`로 fail-closed 거부), ② `AFDESK_HOME`·`CODEDEN_HOME`·`--legacy-home`·`AFDESK_LEGACY_HOME`(`--legacy-home`과 `AFDESK_LEGACY_HOME`을 상호 배타 대신 모두 검사) 및 기본 `$HOME/.agentflow-desk`·`$HOME/.codeden`(`HOME=""`이면 `cwd`와 OS 계정 홈을 모두 검사하고, `HOME` 미설정 시 NSS `getent passwd`·`/etc/passwd`·macOS `dscl /Search`로 OS 홈을 조회하며, 홈 확인 불가 시에는 끝 디렉터리명이 `.agentflow-desk`·`.codeden`인 경우를 fail-closed 거부)과의 정적·어휘적 선행(`path.resolve`) 및 끊어진 심볼릭 링크(dangling symlink) 확장·`(dev, ino)` 바인드 마운트 동일성 평가(macOS/Windows에서는 미존재 suffix 대소문자 폴딩 포함)로 충돌 차단(`StranglerLockHomeSharesTsHome`), ③ 잠금 획득 시점 TS 홈 표지 파일(`server.json`, `agentflow.db`, `codeden.db`, `install-token`, `remote-access.json`) 존재 시 `DeskServerLock::acquire_dedicated` 거부(`SharesLegacyTsHome`). Rust는 동시 기동 직렬화를 위해 Unix에서는 `home_dir` 자체에 직접 advisory directory `flock`을 걸어(`home_dir` 및 `/tmp` 어디에도 `.mutex` 파일을 생성하지 않아 `TMPDIR` 분리를 피하고 TS `backup-restore.ts:118` 빈 디렉터리 검사를 보존하며, 비-Unix는 임시 디렉터리 뮤텍스 파일 사용), 무변경 TS `backup-path-guards.ts:268`이 비보호 `unlink(.reclaim)`을 수행하므로 공유 `<home>`에서의 TS+Rust 동시 stale-lock `.reclaim` 복구는 Wave 0–3 범위 밖으로 둔다.
   - `app/apps/server/src/security.ts` 및 `server-network.ts`의 인증·인가 경계(`publicPaths`: `/api/health`, `/mcp`, `/.well-known/afdesk/environment`; `loopbackOnlyPaths`; 루프백 토큰·쿠키·Bearer; `401`/`403`/`404` JSON·HTML 본문)와 `host-mode.ts`의 `boot-hold` 14개 시작 차단 패턴(`409 host_boot_hold`)을 바이트 단위로 일치시킨다.
   - **Wave 0 vs Wave 1 인그레스·재개·프록시 경계:** Wave 0은 **루프백 인그레스(`127.0.0.1`)**를 대상으로 하며 비루프백 피어는 fail-closed(`403 Network access is off`)로 차단한다(`cds_` 모바일 Bearer 요청은 레거시 TS로 프록시한다). Wave 0 Strangler 모드(`--legacy-upstream`)에서 Rust는 루프백 `Host`(`127.0.0.1`, `localhost`, `[::1]`, `10.0.2.2`)와 `Origin` 포트를 `<rust_port>`에서 `<upstream_port>`로 치환(포트 `80` 리스너의 포트 생략 bare 루프백 `Host`/`Origin`도 `<upstream_port>`로 정규화)해 TS(`app/apps/server/src/` 무변경)에 전달함으로써 새로 페어링된 TS 루프백 `cds_` 세션과 WS 티켓이 그대로 일치하도록 하며, 응답의 루프백 `Access-Control-Allow-Origin` 포트도 `<upstream_port>`에서 `<rust_port>`로 복원한다. 단, `Host`는 4개 루프백 별칭(`127.0.0.1`, `localhost`, `[::1]`, `10.0.2.2`)을 모두 허용하는 반면, Rust(`auth.rs:50`)와 TS(`security.ts:189`)의 기본 `Origin` 허용 목록은 **`127.0.0.1`, `localhost`, `[::1]`만 포함**하므로 `Origin: http://10.0.2.2:<port>`는 Rust(`--allowed-origin http://10.0.2.2:<rust_port>`)와 TS(`startServer({ allowedOrigins: ["http://10.0.2.2:<upstream_port>"] })`, `server.ts:937` — 기본 TS CLI `app/apps/cli/src/commands.ts:128`은 `allowedOrigins`를 전달하지 않음) 양쪽에 명시적으로 허용하지 않는 한 기본 `403`을 반환한다. 또한 Wave 0은 `app/apps/server/src/`를 변경하지 않고 JSON 응답 본문을 그대로 전달하므로, **루프백 전용 페어링**(`GET`/`POST /api/network/mobile-pair`에서 TS가 루프백 `local` 후보를 선택할 때: `network.ts:166,325,344`, `tailscale.ts:553,579,607,622`)의 `recommendedBaseUrl`/`pairUri`에는 `<upstream_port>`가 담긴다. Wave 0에서는 페어링 JSON 본문을 재작성하지 않으므로 새로 페어링된 루프백 `cds_` 토큰을 Wave 0 Rust 프록시로 쓰는 클라이언트는 공개 Rust 루프백 URL `http://<loopback>:<rust_port>`를 유지해야 한다. 반대로 TS가 Tailscale 또는 LAN 후보(`resolvePairingBoundHost`)를 우선 선택하면 `cds_` 토큰이 해당 Tailscale/LAN 호스트에 결속되므로 URL을 공개 Rust 루프백으로 바꿔도 동작하지 않는다(전체 원격 인그레스 및 `network.ts` 페어링 이관은 Wave 1–2 대상). 컷오버 이전 옛 공개 포트에 결속된 루프백 `cds_` 토큰은 `<upstream_port>`로 프록시될 때 `401`로 거부되어 Wave 0 컷오버 시 1회 재페어링이 필요하며, `ProxyOnly` `cds_` 요청 본문이 Rust의 `64 MiB`(`ATTACHMENT_API_BODY_LIMIT_BYTES`) 안전 상한을 초과하면 업스트림 전달 전 `413`을 반환한다. 프록시된 `POST /api/shutdown`이 업스트림에서 `200 OK`를 반환하면 Rust도 정상 종료(exit `0`)를 예약한다(단, `host_state`는 변경하지 않음). `POST /api/host/resume`은 **Strangler 프록시 모드(`--legacy-upstream`)**에서 레거시 TS 업스트림으로 투명 프록시되어 TS가 `afdesk-hostctl` 실행·SQLite `host.mode_changed` 영속 기록·`currentHostMode` 전환 후 exit `0`을 수행하고, 업스트림 `200 OK` 수신 시 Rust도 `host_state`를 `normal`로 전환한 뒤 exit `0`한다(기동 시 `--resume-cmd`와 `--legacy-upstream` 동시 지정은 fail-fast 거부). 반면 **단독 모드(`--legacy-upstream` 미지정)**에서는 Rust가 `--resume-cmd`를 직접 실행(`200`/`502`, 미지정 시 `500 host_resume_unavailable`)하고 `200` 시 systemd 재시작을 위해 exit `0`한다. **Tailscale, SSH-attach 및 `remoteGate` 원격 인그레스**는 **Wave 1** 범위로 명시적으로 이관한다(Wave 0에서는 fail-closed `403`).
4. **코드 품질 및 제품 용어 불변식 보존:**
   - `ADR-0001`(`no-comments`·8원칙·10점검), `ADR-0003`, `ADR-0005` 부록의 확정 한글 UI 용어 정본(서버는 `statusCode`/`reasonCode`와 구조화 근거를 반환하고, 기본 UI에 내부 프로토콜 식별자를 노출하지 않음)을 보존한다.

### 1.4 Electron 데스크톱 셸(`app/apps/desktop`) 제거 및 `desk-gpui` 단독 Rust 서버 기동

- **Electron 셸 제거:** `app/apps/desktop` 패키지와 Electron 빌드/E2E 의존 설정(`app/vitest.config.ts`, `app/pnpm-workspace.yaml`, `app/biome.json`, `app/scripts/release/bump-version.mjs`, `app/packages/contracts/src/version.ts` 등)을 제거하고, `app/package.json`의 `desktop:dev`·`desktop:build`·`desktop:dist` 스크립트를 `experiments/desk-gpui/scripts/`(`launch-real-desk.sh`, `bundle-macos-app.sh`)로 전환한다. `app/scripts/lint-electron-boundaries.mjs`는 `app/apps/desktop` 부재 상태에서도 `apps/web/src`의 브라우저 안전/백엔드 비참조 경계를 계속 검사한다.
- **GPUI 네이티브 데스크톱 및 단독 `af-desk-server` 기동:** 데스크톱 클라이언트는 Rust/GPUI 기반 `experiments/desk-gpui`로 일원화하며, 내장/로컬 서버 기동 경로는 `server-rs`의 단독 Rust 서버(`af-desk-server`)를 직접 실행·연결하는 구조로 전환한다.
- **`@codeden/server` 보존 경계:** `app/apps/cli`와 Wave 0 Vitest(`rust-api-shadow-wave0.test.ts`)가 여전히 `@codeden/server`를 참조하므로 `app/apps/server` 패키지는 Wave 4 레거시 서버 은퇴 및 CLI 전환이 끝날 때까지 유지한다. 2026-12-05 `1c2b7368e`가 `app/apps/server` 런타임·시험(`rust-api-shadow-wave0.test.ts` 포함)과 `app/apps/cli`를 지웠다. 남은 SQL 마이그레이션 폴더 `app/apps/server/drizzle/`도 #219(`a7d4e1584`)가 `server-rs/crates/af-desk-db/migrations/`로 옮겨 `app/apps/server`는 없어졌다.

---

## 2. Wave 0–4 단계적 이관 계획

전수 라우트 목록(모든 `app/apps/server/src/routes/*.ts`, `studio-routes.ts`, `server.ts` 최상위 마운트)과 테이블·부작용 분류는 [`design/SPEC/notes/rust-api-migration-route-inventory.md`](../../design/SPEC/notes/rust-api-migration-route-inventory.md)를 정본 인벤토리로 삼는다.

| Wave | 범위 | SQLite 쓰기 소유권 | 컷오버 게이트 |
|---|---|---|---|
| **Wave 0** | 루프백 인그레스(`127.0.0.1`, 비루프백 피어 `403 Network access is off` fail-closed), `af-redact`(단일 `O(N)` fail-closed 비식별화 크레이트), `af-desk-server`(`hyper::server::conn::http1` + `url`/`idna` 표준 HTTP/1.1 서버; 비표준 프레이밍·비-ASCII `Host`·미지원 `Upgrade` hang은 Node `llhttp`/`@hono/node-server` 내부 특이 동작 모방 없이 RFC `400`/`431`/연결 종료 거부), `af-shadow-verifier`, `--legacy-upstream` 투명 HTTP/SSE/WS 리버스 프록시(루프백 `Host` 4종·`Origin` 포트 치환[`10.0.2.2` `Origin`은 기본 `403`이며 Rust `--allowed-origin http://10.0.2.2:<rust_port>` + TS `startServer({ allowedOrigins: ["http://10.0.2.2:<upstream_port>"] })` 필요], 응답 루프백 `Access-Control-Allow-Origin` 포트 복원, 루프백 `mobile-pair` JSON 본문 무재작성 및 Tailscale/LAN 후보 비중계, `ProxyOnly` `cds_` `64 MiB` 안전 상한, 유효 `?token=` 위조 `Authorization: Bearer` 주입 없는 그대로 전달, 프록시 `POST /api/shutdown` `200 OK` 시 Rust 정상 종료 예약), `--shadow-log`·기동/CLI 오류·차등 미리보기 `af-redact` 일원화, `boot-hold` 14패턴 `409` 가드, 네이티브 `GET /api/health`, `GET /api/host/status`, `POST /api/host/resume`(Strangler 프록시 시 TS로 프록시 후 업스트림 `200`에 Rust도 `normal` 전환·exit `0`, `--resume-cmd`+`--legacy-upstream` 동시 지정 fail-fast; 단독 모드 시 `--resume-cmd` `200`/`502`·미지정 `500 host_resume_unavailable`) | **Rust 쓰기 0개** (전 테이블 TS 단독 소유) | (1) `af-shadow-verifier`: 유효 HTTP/WS 계약·헤더·JSON/WS 스키마·`boot-hold`·보안 거부(`401`/`403`/`409`/`413`) 기준 0 불일치(`/api/health`, `/api/host/status`, `POST /api/host/resume` [프록시 모드 `normal` TS 대상 `409 host_resume_forbidden` 및 단독 `--resume-cmd` `200`/`502`], `401`/`403` 루프백 인증 오류, 14종 `boot-hold` `409`, HTTP/WS 프록시 패스스루; 비표준 와이어 입력은 RFC `400`/`431`/연결 종료로 처리); (2) 라이브 Vitest(`rust-api-shadow-wave0.test.ts`): `assertStranglerHostResumeParity`로 Strangler 프록시 `POST /api/host/resume`(`200`, 주입 `resumeHelper` 마커, SQLite `host.mode_changed`, 양측 exit `0`) 검증 및 Test 5로 `POST /api/sessions` + `Bearer cds_unverified`가 로컬 `409 host_boot_hold` 대신 `401 unauthorized`를 반환함(로컬 boot-hold 가드 우회 확인; 업스트림 `ProxyOnly` 전달은 `wave0_integration`에서 검증)과 `POST /api/network/mobile-pair?token=` 양측 `401` (`Local owner authentication is required.`) 동치 검증; (3) Rust 단위·통합 시험(`af-redact` `O(N)` 선형 스캔 및 파싱 불가 JSON 유사 페이로드 전체 `[REDACTED sha256:...]` fail-closed 검증 + `wave0_integration` 단독 `409`/`500`, `--resume-cmd`+`--legacy-upstream` fail-fast, 스텁 업스트림 `cds_` `ProxyOnly` 전달(`>1 MiB` 본문 한도 유예 → 스텁 `403`, `cds_` `200` resume → Rust 모드 전환·종료), 프록시 `POST /api/shutdown` `200 OK` 시 정상 exit `0`, 루프백 `Host`/`Origin`/CSP/`Access-Control-Allow-Origin`/WS 치환, 다중 헤더 동치성, 비표준 프레이밍·비-ASCII `Host`·미지원 `Upgrade` `400`/`431`/연결 종료 검증); `cargo test --offline --locked` 및 `clippy --all-targets --locked -- -D warnings` 통과 |
| **Wave 1** | Tailscale·SSH-attach·`remoteGate` 원격 인그레스 및 순수 읽기 전용 조회·투영·진단·정적 웹 셸 (`/api/snapshot`, `/api/activity`, `/api/af/state`, `GET` 전용 `projects`·`sessions`·`inbox`·`usage`·`search`·`af/diagnostics`·`af/retro`·`execution/backends`·`artifacts`·`settings` GET, `/.well-known/afdesk/environment`, 정적 UI `static.ts` 등) | **Rust 읽기 전용** (전 테이블 TS 단독 쓰기 유지) | TS가 유일한 기록자인 상태에서 `af-shadow-verifier`로 Wave 1 원격 인그레스·전 GET 라우트·SQLite/projection.db 읽기 스냅샷 동치성 100% 증명 |
| **Wave 2** | 제어 평면 CRUD 및 `af` CLI 패스스루 (`POST /api/af/:op`, `projects`·`settings` PATCH·`secrets`·`provider-accounts`·`providers`·`setup`·`updates`·`network`/`auth`/`mobile`·`agent-config`·`mcp-marketplace`·`automations` CRUD·`github`/`prs`·`qa`/`qa-node`·`af-incidents`·`af-retro`·`usage` 설정·`shutdown`) | **도메인 테이블별 단독 기록자 이관** (이관 완료 도메인은 TS 쓰기 경로 차단) | 도메인별 Single-Writer-Per-Table 전환 검증, `af` E-1–E-12 적합성 시험 동등성, `af-shadow-verifier` 0 불일치 |
| **Wave 3** | 핵심 세션·오케스트레이션·봇 플랫폼·채널·커넥터·스튜디오·브라우저·음성·워크벤치·팩토리 변이 (`sessions` 실행/큐, `orchestration`/`conflicts`, `bots`/`bots-templates`/`bots-p45`/`bots-genui`, `channels`/`webhooks`, `connectors`, `studios`, `browser`, `voice`/`speech`, `workbench`, `harness-progress`, `factory`) | **`sessions`/`threads`/`turns`/`schema-p4*`/`schema-p5` 등 Rust 단독 기록자 전환** | L0 행동 단위 승인·CAS 단건 소비·SSRF/DNS 리바인딩·이메일 `403` 등 가드 해제 부정 시험 통과, `af-shadow-verifier` 0 불일치 |
| **Wave 4** (레거시 TS 서버 은퇴 완료, `1c2b7368e`) | 실시간 WebSocket·SSE·AG-UI·MCP·러너 브리지 (`/ws`, `/ws/pty`, `/ws/browser`, `/ws/browser-host`, `/api/ag-ui/bots/:botId/stream`, `/api/bots/:botId/computer/stream`, `/mcp`, `/runner`) 및 레거시 TS HTTP 서버(`app/apps/server`) 은퇴 (트랙 B 배치 1–4 완료: `af-desk-server` 단독 기동 시 `<home>/desk.server.lock` 단독 점유 및 SQLite·WebSocket·SSE·MCP·Runner 직접 처리) | **Rust 단독 기록자 100%** (단독 모드 프록시 업스트림 미사용) | `af-desk-db` + `af-desk-server` 배치 1–4 전수 통합·보안 부정·실시간 시험 통과, `<home>/desk.server.lock` 단독 점유·해제 검증, 6개 검증 게이트 100% 통과 |

---

## 3. 버린 대안 (Rejected Alternatives)

1. **빅뱅 일괄 재작성 (Big-Bang Rewrite):** 전 엔드포인트를 한 번에 Rust로 교체하는 안은 장기간 회귀 블라인드 스팟과 계약 이탈을 유발하므로 폐기하고 Wave 0–4 Strangler Fig를 채택한다.
2. **`crates/af-provider-exec` 또는 루트 `Cargo.toml` 비대화:** `tokio`/`hyper`/`serde`/`tungstenite`를 루트 워크스페이스에 넣으면 `ADR-0002` §2.6의 외부 크레이트 0개·`< 1 MiB` 불변식을 파괴하므로 당시 `server-rs/`로 물리 격리했고, 이후 `#360` Stage 2에서 루트 워크스페이스 자체를 Unship했다.
3. **동일 SQLite 테이블 이중 쓰기 (Dual-Write):** 이관 중 TS와 Rust가 같은 테이블에 동시 기록하면 스플릿 브레인, CAS 경합, WAL 잠금 오류를 일으키므로 폐기하고 Single-Writer-Per-Table을 강제한다.
4. **차등 검증 단언 약화 또는 단순 필드 무시:** 휘발성 필드를 타입 검증 없이 통째로 제외하거나 실패 테스트를 `skip`해 통과시키는 안은 `AGENTS.md` §3 위반이자 거짓 양성(false pass)을 만들므로 영구 폐기한다.
5. **Rust 이관 중 CodeDen 업스트림 동기화 병행:** 두 런타임에 업스트림 변경을 중복 추적하면 이동 표적이 되어 수렴을 막으므로 본 ADR로 업스트림 동기화를 종료한다.

---

## 4. 결과 및 확인 기준 (Consequences)

- **문서·코드 경계:** 본 ADR은 `ADR-0002` §3(격리 `server-rs/` 허용으로 부분 대체)과 `ADR-0004` §2.5(CodeDen 업스트림 동기화 종료로 대체)에 상호 참조를 남긴다.
- **Wave별 컷오버 규율:** 모든 Wave PR은 해당 Wave의 `af-shadow-verifier` 0 불일치 실행 출력, 부정 시험(가드 해제 시 실패), `cargo test --offline`, `cargo clippy --all-targets -- -D warnings`, `ADR-0001` `no-comments` 검증을 PR에 첨부해야 한다.
- **GitHub CI 사용 기준:** CI는 켜져 있다(2026-12-05 기준 `.github/workflows`의 워크플로 셋 모두 `active`). 유료 모델을 부르거나 비밀을 쓰는 워크플로는 계속 금지한다.
