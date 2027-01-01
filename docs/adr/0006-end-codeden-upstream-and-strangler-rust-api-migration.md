---
status: accepted
date: 2026-11-27
scope: agentflow-desk, server-rs, desk-gpui, docs/adr
---

# ADR-0006: CodeDen 업스트림 동기화 종료 및 Strangler Fig 기반 격리 Rust API(`server-rs/`) 단계적 이관

**결정 한 줄:** `leonvanzyl/codeden` 추적을 끝내고, TypeScript 서버를 Rust 서버(`server-rs/`)로 조금씩 옮긴다. 이관은 2026-12-05에 끝났고 TypeScript 서버는 없다.

> 이관 중의 포트 치환, 잠금 폴더 가드, 단계별 시험 목록은 2027-01-01에 덜어 냈다. 전문은 `git show da6736179f:docs/adr/0006-end-codeden-upstream-and-strangler-rust-api-migration.md`로 본다.

## 1. 결정 사항 (Decisions)

### 1.1 CodeDen 업스트림 동기화 종료 (`ADR-0004 §2.5` 및 `IMPLEMENTER-GUIDE.md §2.2` 대체)

- 업스트림 PR을 정기적으로 따라가지 않는다. 기준 커밋은 `b0b2a5a8a5e938efe1675dad2889507155fc2b3a`에서 멈춘다.
- 필요한 수정은 근거를 적고 하나씩 가져오거나 새로 구현한다.
- 포크 의무에 따라 `app/LICENSE`(MIT)와 저작권 고지는 그대로 둔다.

### 1.2 Rust 워크스페이스(`server-rs/`)의 경계 (`ADR-0002 §3` 부분 대체)

- 서버 코드와 그 의존성은 `server-rs/` 워크스페이스에 둔다. `ADR-0002` §3이 막은 "두 번째 Rust 크레이트"는 이 워크스페이스에서만 허용한다.
- 모든 크레이트는 `edition = "2024"`를 쓰고 `unsafe`를 금지한다. clippy 경고 0건과 `ADR-0001`을 지킨다.
- 비밀 가리기는 `server-rs/crates/af-redact` 하나만 쓴다. 민감 키, URL 자격 증명, 토큰을 가린다. 해석할 수 없는 JSON은 일부만 살리지 않고 전체를 `[REDACTED sha256:...]`로 바꾼다.
- HTTP는 표준 `hyper`와 `url`·`idna`로 처리한다. 잘못된 입력은 `400`이나 `431`로 답하거나 연결을 끊는다. 다른 런타임의 문서에 없는 동작을 흉내 내지 않는다.
- 기본으로 허용하는 `Origin`은 이 컴퓨터의 주소(`127.0.0.1`, `localhost`, `[::1]`)와 서버가 뜰 때 만드는 화면 주소뿐이다. Android 에뮬레이터 주소 `10.0.2.2`는 `Host`로는 받지만 `Origin`으로는 따로 적어야 한다. `*`는 받지 않는다(`server-rs/crates/af-desk-server/src/auth.rs`의 `AuthConfig::new`, `is_loopback_host`).
- 코딩 상태는 `af`만 바꾼다. 서버는 `af`를 자식 프로세스로 부르고 `.agent-flow/` 원장을 직접 쓰지 않는다. 호출하는 곳은 `server-rs/crates/af-desk-server/src/af_exec.rs`다. `af`의 원본은 이제 같은 저장소의 `core/`에 있다(`ADR-0045`).
- 루트 `Cargo.toml`과 `crates/af-provider-exec`는 `#360`에서 지웠다. 크기와 속도 기준은 `server-rs/crates/af-desk-tools`의 `size-speed-gate`가 잰다.

### 1.3 옮길 때의 관문 (Hard Cutover Gates)

이관은 끝났다. 서버를 다시 바꿔 끼울 일이 생기면 같은 관문을 쓴다. 네 관문을 모두 통과하기 전에는 요청을 새 서버로 옮기지 않는다.

1. **차이 0건:** 같은 녹화 요청을 두 서버에 보내 상태 코드, 주요 헤더, JSON, 오류 코드, WebSocket 프레임을 비교한다(`af-shadow-verifier`). 값이 매번 바뀌는 칸은 빼지 않고 형식을 검사한다. 실패하는 단언을 지우거나 건너뛰지 않는다.
2. **테이블마다 쓰는 쪽은 하나:** 두 서버가 같은 SQLite 테이블에 쓰지 않는다. 아직 옮기지 않은 요청은 옛 서버로 넘긴다(`--legacy-upstream`).
3. **잠금과 보안 경계 유지:** 서버가 사는 동안 `<home>/desk.server.lock`을 혼자 쥔다. 두 서버를 함께 돌릴 때 새 서버는 전용 `--lock-home`을 쓴다. 옛 서버의 홈과 같으면 시작을 거부한다. 인증 거부와 기동 보류(`409 host_boot_hold`)는 옮긴 뒤에도 같아야 한다.
4. **품질과 용어 유지:** `ADR-0001`, `ADR-0003`, `ADR-0005`를 그대로 지킨다.

2번과 3번의 옛 서버 연결 인자는 아직 `server-rs/crates/af-desk-server/src/config.rs`에 남아 있다.

### 1.4 Electron 데스크톱 셸 제거와 Mac 앱 일원화

- 데스크톱 앱은 `experiments/desk-gpui` 하나다. 앱이 `af-desk-server`를 직접 띄우거나 연결한다.
- `app/scripts/lint-electron-boundaries.mjs`는 `app/apps/web/src`가 브라우저에서 안전한 코드만 쓰는지 계속 검사한다.
- `1c2b7368e`(2026-12-05)가 옛 서버와 명령줄 도구를 지웠다. SQL 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`에 있다.
- 지운 TypeScript 서버 경로에 코드를 더하면 `af-adr-lint`의 `ADR-0006-LEGACY-TS-FREEZE`가 막는다.

## 2. Wave 0–4 단계적 이관 (완료)

| 단계 | 범위 | SQLite에 쓰는 쪽 |
|---|---|---|
| Wave 0 | 로컬 접속, 상태 확인, 옛 서버로 넘기기 | 옛 서버 |
| Wave 1 | 원격 접속과 읽기 전용 조회 | 옛 서버 |
| Wave 2 | 프로젝트·설정 같은 관리 기능과 `af` 호출 | 기능별로 한쪽씩 이동 |
| Wave 3 | 세션, 봇, 채널, 스튜디오 | Rust |
| Wave 4 | 실시간 연결과 MCP, 옛 서버 삭제 | Rust |

경로별 목록은 [`design/SPEC/notes/rust-api-migration-route-inventory.md`](../../design/SPEC/notes/rust-api-migration-route-inventory.md)에 있다.

## 3. 버린 대안 (Rejected Alternatives)

1. **한 번에 다시 쓰기:** 오랫동안 되돌림 문제를 볼 수 없어서 버렸다.
2. **서버 의존성을 루트 워크스페이스에 넣기:** 작은 실행기의 크기 기준을 깨서 버렸다.
3. **같은 테이블에 두 서버가 쓰기:** 값이 갈라지고 잠금 오류가 나서 버렸다.
4. **비교 단언 약하게 하기:** 거짓 통과를 만들어서 버렸다.
5. **이관하면서 업스트림도 따라가기:** 목표가 계속 움직여서 버렸다.

## 4. 결과 및 확인 기준 (Consequences)

- 이 ADR은 `ADR-0002` §3을 `server-rs/`에 한해 대체하고, `ADR-0004` §2.5를 대체한다.
- 검사는 `tools/check-adr-ci.sh`로 로컬에서 돌린다. GitHub Actions는 지금 꺼져 있다. 유료 모델을 부르거나 비밀을 쓰는 워크플로는 켜져 있을 때도 금지한다.
