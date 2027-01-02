# ADR-0044 영지식 E2EE 원격 중계(`encrypted-remote`)와 하이브리드 PM 멀티호스트 병렬 실행

- **상태**: 채택 (Accepted — 계약과 코드 병합, 기능은 꺼짐. §4.3 참고)
- **날짜**: 2026-12-29
- **기준 커밋**: `4308580a76` (`origin/main`)
- **승인 구분**: 소유자 승인 `design-change` ([IMPLEMENTER-GUIDE §8](../../design/SPEC/IMPLEMENTER-GUIDE.md#8-설계-변경-절차))
- **영향 정본**: [`design/SPEC/CONTRACTS.md`](../../design/SPEC/CONTRACTS.md) `§7.6` · `§27` · `§28` (Phase 1+ 후속 개정 대상: `§0` · `§7.3` · `§11` · `§18.4` · `§30` · `§53` · `§54`)

**최종 결정은 서울(`asia-northeast3`) 기반 영지식 종단간 암호화(E2EE) 아웃바운드 중계(`encrypted-remote`)를 옵트인으로 추가하고, 단일 PM(`role: "pm"`)이 클라우드 샌드박스와 로컬 MacBook 실행 노드에 독립 작업을 병렬 배정하는 하이브리드 구조를 Phase 0 정본 계약으로 고정하는 것이다.** 기존 Tailscale Serve 및 `ssh-attach` 경로는 그대로 유지하며, 새 경로는 기본 비활성(`disabled`)이다.

핵심 원칙은 한 줄이다: **로그인은 연결할 호스트를 찾고, 기기 키는 접근을 증명하며, 호스트와 사람의 승인이 최종 권한을 결정한다.**

아래 지연 시간·기간·인주 수치는 설계 목표 또는 추정치이며, 실측 전 항목은 `[미확인]`으로 분리했다.

---

## 1. 배경 및 대안 비교

결정 당시 원격 진입은 `local`(`127.0.0.1:4317`), `ssh-attach`(`127.0.0.1:4327`), `tailscale-remote`(Tailscale Serve → 임시 loopback 포트) 3종뿐이었다. 지금은 `server-rs/crates/af-desk-server/src/auth.rs`의 `IngressMode`에 꺼진 `EncryptedRemote`가 더 있다. GCP `afdesk-vm`은 IPv4/IPv6 공인 인바운드를 모두 차단한다(`deploy/vm/gcp/firewall-zero-ingress.sh:245-269`). 일반 사용자에게는 VPN 설치 없는 로그인 기반 접속과 모바일 Wi-Fi ↔ 5G/LTE 무중단 전환, 그리고 클라우드 코딩과 로컬 MacBook QA/빌드의 병렬 실행이 필요하다.

| 항목 | 기존 Tailscale Serve/SSH | 일반 HTTP 종료 터널 | 채택: 영지식 E2EE 중계(`encrypted-remote`) |
|---|---|---|---|
| 일반 사용자 VPN 설치 | 필요 | 불필요 | 불필요 |
| 개인 PC·GCP 공인 인바운드 | 0개 | 0개 | 0개 |
| 중계 사업자의 업무 데이터 복호화 | 불가 | 가능(중간 TLS 종료) | 불가(애플리케이션 계층 Noise E2EE) |
| 계정 단독 탈취 방어 | 별도 기기 정책 필요 | 추가 설계 필요 | 기기 키 + 호스트 고정 키 필수 |
| 서울 중계 위치 제어 | 제한적(DERP 위치 의존) | 제한적 | 서울(`asia-northeast3`) 고정 가능 |
| 모바일 네트워크 전환 제어 | VPN 데몬에 의존 | 앱 구현 필요 | 앱·프로토콜 직접 제어 |
| 구현·운영 난이도 | 낮음 | 중간 | 높음 |

- **현재 Tailscale 지연 원인에 대한 사실 구분**: 저장소 코드에는 DERP 강제 옵션이 없다. 현재 `tailscale_serve.rs`는 특정 기기의 `direct`/`peer-relay`/`DERP` 경로를 노출하지 않으므로 실제 DERP 사용 비율과 Serve SSE 버퍼링 기여 여부는 **`[미확인]`**이다. `R0-01`·`R0-02`에서 먼저 분리 측정한다.
- **프로토콜 선택(`Noise_IK` vs `Noise_XX`)**: 최초 등록 시 QR 또는 기존 승인 기기 서명으로 호스트 공개키를 먼저 고정하므로, 기본 연결은 2-메시지 교환의 `Noise_IK_25519_AESGCM_SHA256`으로 단일화한다. 호스트 공개키를 사전에 모르는 `Noise_XX`만으로는 사용자 PC 신원을 증명할 수 없다.

---

## 2. 핵심 아키텍처 결정

### 2.1 옵트인 진입 경계 (`encrypted-remote`)

- `encrypted-remote`는 기본 비활성(옵트인)이며 기존 `tailscale-remote` 및 `ssh-attach`를 대체하거나 약화하지 않는다.
- 기존 `af-desk-server`는 loopback 바인딩(`127.0.0.1`)을 유지한다.
- 중계 어댑터는 절대 `127.0.0.1:4317`로 요청을 그대로 포워딩하거나 가짜 loopback IP를 만들지 않으며, 설치 토큰을 호스트 밖으로 내보내거나 내부 요청에 대신 주입하지 않는다.
- 서버 진입 모델에는 `IngressMode::EncryptedRemote { session: VerifiedRemoteSession }`가 있다(`R1-06`). 암호화·기기 서명 검증을 통과한 모듈만 `VerifiedRemoteSession`을 생성하도록 제한한다.
- 호스트 부팅 모드가 `quarantine` 또는 `adopting`이면 중계 등록과 데이터 연결을 모두 거절한다.
- 원격 경로는 기존 거절 목록(`/mcp`, `/runner/*`, `/api/shutdown`, `/api/secrets`, `/api/network` 관리, `/api/files`, `/api/directories`, `/api/fs`, `/api/lsp/*`, `/ws/pty`, 미등록 신규 경로)에 더해 명시적 허용 목록을 적용하고, 클라이언트가 지정한 `Host`, `Origin`, `Cookie`, `Authorization`, `Forwarded`, `X-Forwarded-*`, `Connection`, `Transfer-Encoding`, 절대 URL, `CONNECT` 요청을 차단한다.
- 암호화 협상 실패·키 불일치·무결성 오류 시 평문 또는 무인증 경로로 절대 자동 전환하지 않는다(fail-closed).

### 2.2 제어/검색 평면과 데이터/암호화 평면 분리

| 평면 | 책임 | 보유 금지 정보 |
|---|---|---|
| 제어/검색 평면(OIDC/Passkey) | 로그인·로그아웃, 기기·호스트 목록 검색, 온라인 상태, 단기 중계 접속 자격 발급(DPoP), 철회 요청 전달 | 호스트 데이터 암호화 키, 대화·코드·토큰 평문 |
| 중계 평면(`af-remote-relay`) | 서울 리전 암호문 라우팅, IP·계정·기기·호스트별 연결/전송량 제한, DDoS 대응 | 프롬프트·대화·코드·diff·API 경로·쿼리·bearer·설치 토큰·WS 티켓·프로바이더 자격증명 |
| 호스트 신뢰 평면(`af-desk-server`) | 승인 기기 공개키, 기기별 권한(`mobile:readonly` 기본), 허용 프로젝트, 만료·철회, `af` 호출 | (최종 권한 단독 보유) |

- 로그인은 OIDC Authorization Code Flow + PKCE `S256` + Passkey 우선을 사용하고, 네이티브 앱은 시스템 브라우저를 쓴다.
- 데이터 평면은 Rust 공용 코어에서 **`Noise_IK_25519_AESGCM_SHA256`**(X25519, HKDF-SHA256, AES-256-GCM), ECDSA P-256/SHA-256 신원 서명, TLS 1.3 WSS(`nara-remote-v1`)를 사용하며, 계층별 와이어 형식은 `S2-B0`에서 다음과 같이 단일화한다.
  - **Outer Relay Envelope (`af-remote-relay` · `remote_relay_egress`)**: 고정 `22B` 바이너리 헤더(`version: 1B = 0x01`, `kind: 1B`, `route_id: 16B`, `payload_len: 4B BE`) + 불투명 암호문 또는 제어 UTF-8 JSON. 외곽 프레임 허용 범위는 `[16,442 B, 256 KiB]`(`MIN_RELAY_MAX_FRAME_BYTES = 22 + 20 + 16,384 + 16` .. `REMOTE_OUTER_FRAME_MAX_BYTES = 262,144 B`)이며, 호스트-중계 인증(`RelayChallenge`·`HostAuthOk`)에서 이 범위를 벗어나는(`16,442 B` 미만 또는 `256 KiB` 초과) 중계는 `invalid_max_frame_bytes`로 거절한다. 기존 `af-protocol`의 테스트 전용 `18B` `OuterRelayRecord`와 초기 CBOR 초안 표기는 본 계층형 규격으로 대체한다.
  - **Inner Tunnel Frame (`af-protocol` · `af-remote-secure`)**: 고정 `20B` 바이너리 헤더(`version: 1B = 0x01`, `kind: 1B`, `flags: 2B BE`, `stream_id: 4B BE`, `sequence: 8B BE`, `payload_length: 4B BE`) + 제어·열기·오류 프레임의 UTF-8 JSON 및 `HttpData`/`HttpDataResponse`/`WsText`/`WsBinary`/`SseData`의 원시 바이트(청크 상한 `16 KiB` = `16,384 B`, AEAD 태그 `16 B`, 최대 암호문 `16,420 B`).
  - **비대칭 Ed25519 JWKS(`kid` 로테이션) 및 CRL/`epoch` 관계**: 중계 입장은 정적 호스트 공개키 JSON 1회 로드와 단일 공유 HMAC 비밀키를 폐기하고, 발행자(Control/Host)가 서명한 비대칭 Ed25519 JWKS(`kid` 로테이션 중 구·신 키 겹침 허용, 폐기 `kid` 즉시 거절)로 검증한다. 클라이언트 입장 티켓은 기기 공개키에 결속한다(`ticket_device == auth_device`). 세대 번호는 호스트 전체 `host_crl_epoch`(단조 증가 `>= 1`, `RevokeAllOtherDevices` 및 `host_key_epoch` 교체 시 증가해 전체 구 티켓을 즉시 무효화)와 기기별 `device_key_epoch`·`permission_epoch`(개별 기기 철회·권한 변경 시 해당 기기만 무효화하며 다른 정상 기기 연결은 유지)를 분리하고, 입장 시 `ticket.host_key_epoch == host_key_epoch && ticket.host_crl_epoch >= host_crl_epoch && !device_revoked && ticket.device_key_epoch == device_key_epoch && ticket.permission_epoch == permission_epoch`를 모두 검사한다.
- 키 역할을 분리한다: `HostIdentityKey`, `HostNoiseKey`, `DeviceIdentityKey`(네이티브 iOS Secure Enclave · Android StrongBox/TEE · Mac Keychain Secure Enclave 하드웨어 보호 P-256 키; Web은 비내보내기 `SubtleCrypto`/Passkey 결속 P-256 키로 제한하며 검증 불가·비보호 키는 거절하는 fail-closed 정책), `DeviceNoiseKey`, 연결별 `EphemeralKey`/`TrafficKey`, `RelayAdmissionKey`.
- 기기 서명 키와 Noise 공개키를 승인 기록에 함께 결속해, Noise 키만 유출돼도 접근이 완료되지 않게 한다.
- 최초 기기 등록은 **128비트 이상 1회용 `invite_secret`(만료 2분 이내) QR** 또는 **등록 승인 권한이 있는 기존 승인 기기의 서명**으로만 수행한다. 계정 로그인만으로 새 기기를 자동 승인하지 않는다.
- 기기에는 최초 확인한 호스트 공개키를 고정한다. 검색 서버가 내려준 새 공개키를 자동 신뢰하지 않으며, 정상 키 교체는 기존+새 신원 키 이중 서명과 단조 증가 `host_key_epoch`로만 수락한다.
- 중계 서버가 볼 수 있는 정보는 IP, 연결 시각, 전송량, 패킷 크기, 임시 `route_id` 같은 메타데이터다. 따라서 본 설계의 보증 범위는 **업무 데이터에 대한 영지식 E2EE**이며 모든 메타데이터 은닉은 아니다.
- `af-remote-relay` 크레이트는 배포·권한을 독립시키고 Desk DB, 원장 접근, `af` 실행, 프로바이더 호출 의존성을 두지 않는다.
- 첫 번째 Noise IK 핸드셰이크 메시지에 업무 데이터를 싣지 않는다. `AUTH` 프레임에 `protocol_version`, `host_id`, `host_key_epoch`, `device_id`, `device_key_epoch`, `noise_handshake_hash`, `connection_id`, `session_generation`, `challenge`, `expires_at`을 담아 서명한다.
- 정기 키 교체·새 핸드셰이크 초기 제안값은 연결 `30분` 또는 방향별 `1GiB` 중 먼저 도달하는 시점이다(실측 후 확정).

### 2.3 공인 인바운드 0개 및 서울 아웃바운드 중계

- 개인 PC, GCP Cloud Worker(`afdesk-vm`), Cloud Sandbox, iOS·Android 모두 **공인 인바운드 포트 0개**를 유지한다(`deploy/vm/gcp/firewall-zero-ingress.sh:245-269`).
- 양쪽 호스트가 서울(`asia-northeast3`) `af-remote-relay`로 아웃바운드 연결을 연다. 중계 서버만 `HTTPS/WSS 443`(및 Phase 2 선택적 `QUIC 443/udp`)을 연다.
- GCP VM 생성 옵션의 `--no-service-account`, `--no-scopes`(`deploy/vm/gcp/create-vm.sh:171-172`)는 그대로 유지한다. 해외 리전 자동 우회를 금지하는 `KR-only` 정책 옵션을 둔다.
- 스냅샷 복원 호스트 복제를 막기 위해 `quarantine`·`adopting` 가드를 유지하고, 복원 상태에서는 중계 등록·데이터 연결 차단, 원본 호스트 폐기 확인, 새 호스트 신원 발급, `host_key_epoch` 갱신, 기존 복구 티켓 무효화를 강제한다.

### 2.4 모바일 Wi-Fi ↔ 5G/LTE 전환 및 연속성

네 가지 수명을 엄격히 분리한다: **기기 신뢰**(철회/만료까지), **사용자 작업**(서버 실행 완료까지), **논리 세션**(인증 정책 허용 동안), **물리 소켓**(현재 네트워크 종속).

- 다음 세 상태를 절대 혼동하지 않는다.
  - `transport_lost`: 네트워크 단절. 서버 작업 유지, `disconnect_mobile_devices_and_hold()` 및 `af abort` 호출 금지.
  - `device_revoked`: 기기 권한 철회. 승인 폐기 → `device_epoch` 증가 → 활성 E2EE·WS·SSE·실시간 화면 종료 → 복구 티켓 폐기 → 기존 보류 정책 적용.
  - `user_abort`: 사용자의 명시적 중단. 기존 `af` 중단 절차 수행.
- **세션 복구**: 일회용 **60초 복구 티켓**(기기 키·호스트 키·권한 세대 결속)과 **새 Noise IK 핸드셰이크**로 재페어링 없이 복구한다. 업무 데이터 0-RTT 전송(메시지 전송, 에이전트 실행, 승인, Git 커밋/푸시, 중단, 설정 변경, 기기 등록/철회)은 전면 금지한다.
- **목표 복구 시간**: 새 네트워크가 사용 가능해진 시점부터 인증된 연결 복구까지 **`<200ms` 설계 목표**(`[미확인]`, 통신사 전환·음영 지역·OS 앱 종료 시간 제외).
- **경로 전환(`make-before-break`)**: 기존 경로 생존 시 후보 연결을 먼저 인증한 뒤 호스트에서 `connection_generation`을 원자적으로 교체하고, 이전 세대의 새 쓰기 요청을 거절한다. Wi-Fi 복귀 시에도 SSID를 신뢰하지 않고 고정 호스트 공개키 검증 후 안정 구간(초기 제안 2초)을 거쳐 LAN 직접 경로로 전환한다.
- **중복 실행 방지**: 기존 `clientMessageId` 멱등성(`design/SPEC/CONTRACTS.md:3029-3032`, `server-rs/crates/af-desk-db/src/write_sessions.rs:7581` `409 idempotency_key_conflict`)을 그대로 재사용한다. 중복 방지 계약이 없는 요청은 자동 재전송하지 않는다.
- **이벤트 재생**: 기존 DB 저장 이벤트 커서를 재사용한다.
  - WebSocket `/ws`: `fromSeq` 재구독(`server-rs/crates/af-desk-server/src/features/realtime/ws_hub.rs:494-499`), 보관 기간 초과 시 `resync` 후 스냅샷 재조회.
  - SSE: AG-UI(`/api/ag-ui/bots/:botId/stream`)는 `Last-Event-ID: r:<run>,g:<global>`(`server-rs/crates/af-desk-server/src/features/realtime/sse_streams.rs:37,164`), 컴퓨터(`/api/bots/:botId/computer/stream`)는 `Last-Event-ID: g:<global>`(`server-rs/crates/af-desk-server/src/features/realtime/sse_streams.rs:46,868`).
  - 화면 상태 반영 후 커서를 저장하고, 권한 변경 시 이전 커서 범위도 새 권한으로 재검사한다.
- **OS 연동 및 백그라운드 푸시**: iOS는 상시 `NWPathMonitor`, Android는 VPN 비의존 `ConnectivityManager` 콜백을 사용한다(현재 `TailscaleNetworkMonitor.swift`의 단발 확인과 분리). 장시간 백그라운드에서는 소켓을 닫고 최소 정보만 담은 불투명 푸시(`wakeId`만 포함, 프로젝트명·`sessionId` 미포함)로 깨운다.

### 2.5 하이브리드 PM(`role: "pm"`) 멀티호스트 병렬 실행

- **단일 정본 `af` 원장**: 프로젝트마다 정본 호스트(GCP Cloud Worker 또는 Local MacBook)를 하나만 둔다. 원격 작업자는 결과를 제출할 뿐 `run.done`을 직접 생성하지 않는다.
- **능력 기반 병렬 배정**: 각 실행 노드는 시작 시 도구·환경을 검사해 서명된 `WorkerCapabilities`(예: `macos`, `xcode`, `ios_simulator`, `android_emulator`, `gpui` vs `linux`, `rust`, `web_e2e`)를 등록한다. 이는 Desk 서버 자체 표지(`CONTRACTS.md §28`)와 분리한다. PM(`server-rs/crates/af-desk-server/src/orchestration/pm_runtime.rs:2751`)은 기존 `plan_slices`·`plan_sha`·`estop_epoch`*(전역 E-Stop은 `#5237`·`ADR-0035 §11.1`으로 폐기 결정; 내부 승인·복원 세대 번호 `estop_epoch`는 DB 열·와이어 서명 필드는 유지하고 Rust 내부 접근 함수만 중립 이름으로 분리)* 사람 승인 범위 안에서 독립 작업을 Cloud Sandbox와 MacBook에 동시 배정한다. 노드 오프라인 시 대상 플랫폼·저장소·커밋·권한·모델·샌드박스 수준을 조용히 대체하지 않는다.
- **이중 서명 허가와 고정 실행기**: 클라우드 PM 호스트가 완전히 침해돼도 맥북에서 임의 셸 명령을 실행할 수 없도록, 맥북은 (1) 클라우드 외부 승인 기기가 서명한 `OwnerApprovedPlan`과 (2) 현재 PM 호스트가 서명한 `WorkerTaskLease`를 모두 검증한다. 허용 명령은 사전 등록된 실행기(`macos.gpui.build`, `macos.gpui.test`, `ios.simulator.build`, `ios.simulator.qa`, `android.emulator.build`, `android.emulator.qa`)로 고정한다.
- **역할별 키 분리와 횡적 이동 차단**: 맥북은 개인 서버(`MacHost*`), 빌드 작업자(`MacWorker*`), QA 노드(`MacQaNode*`), 화면 공급자(`MacSurface*`) 키를 분리한다. Cloud Sandbox → MacBook 직접 연결 및 임의 호출은 기본 거절한다. `qa:node`는 `/api/qa-node/*`와 `GET /api/health` 외 접근을 차단한다(`server-rs/crates/af-desk-server/src/auth.rs`의 `is_cds_denied_path_with_flags`).
- **서명된 Git bundle 전달**: 공유 파일시스템 없이 승인된 커밋을 서명된 Git bundle로 E2EE 분할 전송한다. 맥북은 승인 서명·임대 대상·크기·SHA-256·`git bundle verify`·커밋 객체·허용 경로를 모두 검증한 뒤 전용 체크아웃에서만 빌드한다.
- **§27 QA 임대·증거 결속 및 MacBook 잠자기 대응**:
  - 기존 §27.3 5단계 빌드·설치 결속 사슬과 `isAfRunDone: false`를 그대로 유지하고, 아래 하이브리드 임대 검증(`coordinator_host_id`별 저널 분리·활성 임대 재검증·`H0`–`H3` 이중 서명)을 그 사슬과 나란히 추가 적용한다.
  - 기본 주기(`DEFAULT_HEARTBEAT_MS = 5_000`, `DEFAULT_LEASE_TTL_MS = 60_000`, `server-rs/crates/af-qa-node/src/runner.rs:26-27`)와 서버 단조 시계 만료 판정을 유지한다.
  - `queued`는 대기 유지, `leased` 만료는 `queued` 복귀, `running` 만료는 `unknown`(자동 재실행 금지).
  - 정본 호스트 간 요청 ID 충돌을 막기 위해 `af-qa-node` 저널 디렉터리(`server-rs/crates/af-qa-node/src/journal.rs:205-219`)를 `coordinator_host_id`별로 분리한다.
  - E2EE 분할 증거 업로드(논리 조각 `256 KiB`, 내부 `12 KiB`, 중계 레코드 `16 KiB` 제안)는 시작 시 전체 크기를 예약해 기존 한도(파일 `20 MiB`, 작업 `200 MiB`, 전체 `5 GiB`, 최소 여유 `2 GiB`)를 유지하고, 과거 임대 기록이 아닌 **현재 활성 임대·`leaseId`·노드·인증 세션**을 전송 시작과 최종 저장 양쪽에서 검사한다.
  - `NSWorkspace` 잠자기/깨어남 알림 및 로컬 감독자로 잠자기 시 신규 작업 수락을 중지한다. 클라우드 코딩 작업은 MacBook 상태와 무관하게 계속 실행한다.
  - 실시간 Simulator/Emulator 미러링은 `qa:node`에 합치지 않고 별도 화면 공급자 신원으로 **휴대폰 ↔ MacBook 직접 E2EE 채널**(LAN → P2P → 서울 중계)을 구성하며, 기존 `/ws/live-surface`·`AFLS` 헤더·`controlEpoch`·민감 화면 차단을 그대로 적용한다.
- **초기 출시 우선 범위**: 코딩 에이전트는 정본 호스트 감독 아래 Cloud Sandbox에서 실행하고, 맥북은 승인된 빌드·시험·QA 노드로 참여한다. 원격 코딩 워커는 `af` 코어 감독·취소·회수 계약 확장 후 연다.

### 2.6 웹 정적 번들 출처 분리

- 정적 웹 앱, 로그인(identity), 제어/검색(control), 암호문 중계(relay) 도메인을 분리하고 IAM·배포 키·DNS 관리 권한도 분리한다. **중계 서버는 절대 HTML/JS 정적 번들을 서빙하지 않는다.**
- 웹 클라이언트는 Rust WASM 암호화 코어 + Web Crypto API + Dedicated/Shared Worker(Service Worker는 WebSocket을 가로채지 못함) + 엄격한 CSP + SRI + 재현 빌드 + 제3자 스크립트 제거를 적용한다.
- **명시적 한계**: 최초 HTML 제공 출처 자체가 침해되면 SRI 해시·CSP·검증 코드도 함께 변조될 수 있다. 따라서 보안 등급은 서명된 네이티브 앱(iOS·Android·GPUI)을 최상위로 두고, 독립 배포 Web/PWA는 기본 `mobile:readonly`로 시작한다.

### 2.7 경로별 17종 권한(`RemotePermissionBits`), `RevokeAllOtherDevices`, 런타임 E2EE 토글 및 `#4568` 개방 조건 (`S2-B0`)

- **단조 축소 교집합**: 모든 원격 요청의 실효 권한은 `EffectiveBits = DeviceBits ∩ RouteBits ∩ LinkBits`로 계산하며, 어떤 경로·링크·클라이언트도 기기 승인 범위를 초과해 승격할 수 없다.
- **17종 권한 비트 (`RemotePermissionBits`, `u32` 하위 17비트)**:
  1. `sessions.read` (0) · `sessions.write` (1) · `sessions.interrupt` (2) · `sessions.approve` (3)
  2. `projects.read` (4) · `projects.write` (5) · `git.read` (6) · `git.write` (7) · `files.read` (8 — §7.6 영구 차단 경로 `/api/files`·`/api/directories`·`/api/fs`를 해제하지 않으며 허용 목록 내 프로젝트 자료·산출물·소스·diff 읽기만 제어)
  3. `providers.read` (9) · `providers.manage` (10) · `bots.read` (11) · `bots.write` (12)
  4. `qa.dispatch` (13) · `live_surface.view` (14) · `live_surface.control` (15)
  5. `relay.admin_config` (16 — 모든 원격 경로에서 기본 `0`, `local`/`ssh-attach` 소유자 전용)
- **기존 6종 `permission_scope` → 기본 `DeviceBits` 매핑표**:
  | `permission_scope` | 기본 활성 비트 (`relay.admin_config` 항상 `0`) |
  |---|---|
  | `mobile:readonly` | `sessions.read`, `projects.read`, `git.read`, `files.read`, `providers.read`, `bots.read`, `live_surface.view` |
  | `mobile:standard` | `mobile:readonly` + `sessions.write`, `sessions.interrupt`, `sessions.approve`, `projects.write`, `git.write`, `bots.write`, `live_surface.control` (`providers.manage`는 `settings.mobile.allowAccountManagement == true` 조건부, `qa.dispatch`는 `0`) |
  | `desktop:attach` | 비트 0..15 전체(단, `encrypted-remote` 경유 시 `relay.admin_config` 비트 16은 `0`; 로컬 `ssh-attach` 소유자 경계는 §7.6 유지) |
  | `qa:node` | `qa.dispatch` 전용 (`/api/qa-node/*`·`GET /api/health` 외 거부) |
  | `worker:build` | `qa.dispatch` (서명된 `OwnerApprovedPlan` + `WorkerTaskLease` 범위 한정) |
  | `cloud:web_check` | `qa.dispatch` (서명된 `OwnerApprovedCloudPlan` + `CloudWebTaskLease` 범위 한정) |
- **경로별 필요 비트 및 기본 거부·오류 코드 계층 (`S2-B2`)**:
  - 명시적 비트 매핑이 없는 모든 원격 경로와 §7.6 영구 차단 경로는 기본 거부하며, 진입 허용 목록 단계(`encrypted_remote_ingress.rs`)에서 `403 forbidden_remote_route`를 반환한다.
  - 허용 목록 통과 후 필요 비트 검사에서 비관리 비트가 부족하면 `403 forbidden`을 반환한다(예: `GET /api/qa/requests` → `sessions.read`, `/api/qa-node/*` → `qa.dispatch`, `/api/rooms*` 읽기/쓰기 → `bots.read`/`bots.write`, `/api/automations/:id/run` → `bots.write`, 일반 설정 `PATCH /api/settings` → `projects.write`).
  - 관리 전용 작업(`relay.admin_config`: 중계 설정, 런타임 E2EE 토글, 기기 권한 편집, `RevokeAllOtherDevices`, `PATCH /api/settings`의 소유자 전용 키 및 `setup`/`setupCompleted`)은 원격 경로에서 `403 owner_required`로 거절한다.
- **`HostMode` 일관성, `RevokeAllOtherDevices` 및 런타임 E2EE 토글**:
  - `encrypted-remote` 아웃바운드 중계 등록·데이터 연결은 `HostMode::Normal`에서만 허용한다(`quarantine`·`adopting`·`boot-hold` 진입 시 중계 연결을 즉시 닫고 등록을 거절하며, `boot-hold` 읽기 전용 조회는 기존 로컬·Tailscale·`ssh-attach` 경로에서 유지한다).
  - `RevokeAllOtherDevices`는 소유자만 호출할 수 있고, 호출자 자신의 `local`/`ssh-attach` 세션을 보존한 채 모든 원격 승인 기기를 철회하고 `host_crl_epoch`를 증가시켜 활성 E2EE·WS·SSE·실시간 화면 연결과 복구 티켓을 즉시 종료한다.
  - 런타임 E2EE 토글을 끄면 모든 활성 원격 연결을 즉시 끊고 신규 핸드셰이크를 거절하며 `remote.encrypted`를 `Unavailable(Disabled)`로 전환한다. 켜기는 `HostMode::Normal` 소유자만 허용한다.
- **`remote.encrypted` (`#4568`) 동적 개방 조건**: `remote.encrypted` 표지는 `e2ee_enabled && host_mode == Normal && relay_configured && !legacy_upstream && r1_checks_passed` 5개 조건을 모두 충족할 때만 `Available`을 반환하며, 하나라도 거짓이면 fail-closed `Unavailable`을 유지한다.
- **클라우드 프로바이더 계정 정책**: 클라우드 호스트도 로컬 호스트와 동일하게 구독 중인 프로바이더(`claude`·`codex`·`agy`·`grok`)마다 최소 1개 또는 각각 `N`개(`multiAccountLogin`) 계정을 독립 `profile_dir`로 격리 운영하며, 로그인 결속`(host_id, connection_generation, provider_id, account_id, profile_dir)`과 가용 계정 판정 정책을 동일하게 적용한다.

---

## 3. Class A / Class B 경계 및 Unship 조건 (`ADR-0002 §2.3`)

| Class A (영구 코어 — `AFDESK_B_OFF=1`로 약화 금지) | Class B (교체·삭제 가능 어댑터) | Class B Unship 조건 |
|---|---|---|
| 기기 신원·호스트 공개키 고정·이중 서명 검증 | 특정 중계 사업자 연결 어댑터 | 표준 전송 구현이 동등 기능·지연을 충족하거나 해당 사업자 의존성 제거 시 |
| `Noise_IK_25519_AESGCM_SHA256`·프레임·재전송 방지 계약 | GCP 전용 중계 배포 스크립트/대안 호스팅 어댑터 | 공용 배포 어댑터 또는 표준 중계 서비스로 단일화 시 |
| 권한(`mobile:readonly` 기본)·프로젝트 범위·기본 거절 목록 | mDNS/Bonjour/NsdManager LAN 탐색 보조 | 표준 검색 또는 수동 후보 목록으로 동등 UX 충족 시 |
| 기기 철회·세대 펜싱(`connection_generation`)·복구 티켓 폐기 | ICE/WebRTC/QUIC 경로 선택 최적화 및 NAT 진단 화면 | OS/표준 전송 스택이 동등 경로 전환 성능을 기본 제공 시 |
| `clientMessageId` 중복 방지·저장 이벤트 재생 규칙 | 공급자별 Sandbox 생성 어댑터·화면 압축 최적화 | 표준 런타임·코덱으로 대체 시 |
| 프로젝트별 단일 정본 `af` 원장·`run.done`·§27.3 5단계 결속 사슬 | 임시 연결 통계·장비별 자원 예측 휴리스틱 | 코어 관측 API로 대체 시 |
| 기존 `tailscale-remote`·`ssh-attach` 보호 경계 | 신규 실험적 고속 경로 | 안정화·승격 또는 실측 효익 미달 시 |

- **`AFDESK_B_OFF=1` 불변식**: Class B 어댑터를 꺼도 Class A의 암호화 검증, 기기/호스트 키 고정, 권한·프로젝트 스코프, 철회, 재전송 방지, `quarantine`/`adopting` 차단, 평문 전환 금지, §27.3 5단계 결속 사슬은 절대 약화되지 않는다.
- 제안 패키지 경계: `af-protocol`(원격 프레임·오류·작업자 DTO), `af-remote-core`/`af-remote-secure`(Noise·신원·프레임·복구), `af-remote-client`(경로 선택·재연결·커서), `af-remote-relay`(독립 중계 전용, DB/`af`/프로바이더 무의존), `af-worker-node`(맥북 빌드 감독), `af-qa-node`(전송 추상화 `QaNodeTransport`).

---

## 4. 단계별 PR 로드맵 (`R0`–`R3` 및 하이브리드 `H0`–`H7`)

### 4.1 원격 E2EE 중계 로드맵 (추정: 총 `24~38인주`, `[미확인]`)

| 단계 | PR | 작업 | 추정 |
|---|---|---|---:|
| **R0** | `R0-01`–`R0-04` | Tailscale 경로 진단, 지연 분리 측정, **`R0-03` 본 ADR·계약 개정**, 연결·철회·복구 상태 모델 검증 | `1~2인주` `[미확인]` |
| **R1** | `R1-01`–`R1-14` | `af-protocol` 원격 프레임, Rust Noise 코어, 키·QR 승인, OIDC/검색, 서울 `af-remote-relay`, `IngressMode::EncryptedRemote`, REST·WS·SSE 다중화, 철회, 4클라이언트 어댑터(GPUI·iOS·Android·Web WASM+독립 배포), GCP 등록, 모바일 복구 | `12~18인주` `[미확인]` |
| **R2** | `R2-01`–`R2-08` | 네이티브 LAN 검색, 인증된 WebRTC 신호, 동시 연결 시도, 활성 세대 전환, QUIC, 우선순위·흐름 제어, 배터리 최적화, `<50ms` 캐시 연동 | `6~10인주` `[미확인]` |
| **R3** | `R3-01`–`R3-08` | 장기 키 교체·복구, 동시 침해 검증, 웹 공급망 무결성, 분실·복원 검증, DDoS 검증, 실기기 이동/배터리 실측, 독립 보안 감사, 단계적 공개 | `5~8인주` (외부 감사 별도) `[미확인]` |

### 4.2 하이브리드 멀티호스트 추가 단계 (순차 추정: `19~29주`, `[미확인]`)

`H0`(계약·위협·임대 모델) → `H1`(맥북 QA 노드 E2EE 등록) → `H2`(능력 등록·호스트 선택기·통합 화면) → `H3`(PM 병렬 배정·서명 임대) → `H4`(Git bundle·격리 macOS 빌드) → `H5`(증거 분할 전송·원격 미러링) → `H6`(잠자기·네트워크 전환 복구) → `H7`(격리 강화·외부 감사).

### 4.3 구현 상태 (2027-01-03)

| 단계 | 병합·구현된 것 |
|---|---|
| `R0` | 계약(#4158), 중단·임대 모델(#4165) |
| `R1` | 원격 프레임과 암호화 크레이트 `af-remote-secure`(#4164), 중계 크레이트 `af-remote-relay`(#4167), 기기 등록과 키 교체(#4232), 서버 진입(#4248), Mac(#4240)·iOS(#4256)·Android(#4242)·웹(#4239) 연결 부품 |
| `R2`·`R3` | 연결 유지와 등록 보안(#4246) |
| `H0`–`H6` | 이중 서명 임대와 저널 분리(#4229), 실행 노드(#4260), 실행 컴퓨터 화면(#4372) |
| `S1` (선행 경계 강화) | 원격 셋업·전용 프로필 결속 모델 `remote_setup_binding_model.rs`, 모바일 `/api/setup/*` 쓰기 차단(`auth.rs`·`mobile_project_writes.rs` `DeniedForMobile`·`providers_secrets.rs`/`smalls.rs` 소유자/SSH-attach 가드) 및 `PATCH /api/settings` `setupCompleted`/`setup` 비소유자 차단(`projects_settings.rs`), `setup_status.rs` 4종(`claude`·`codex`·`agy`·`grok`) 구독 API 키 env 제거·`disabled_providers` 제외·`GrokAdapter::probe` JSON/`api_key_auth` 거부, `provider_login_sessions.rs`·`mobile_oauth_callback_relay.rs` 정규 `provider_id`·`profile_dir` 결속 및 불일치 시 리스너 즉시 회수(#5328) |
| `S2-A1`–`S2-A3` (기반·성능·스트리밍 완성) | `CallerIdentity` 분리·비-JSON fail-closed·인덱스 집계 분리(#5336/#5339), `SecureTransport` 고정 스크래치 zero-copy(`82.3%` AES-GCM 천장)·`RelayHub` 64-샤드/3계층 WRR/바이트 상한(#5340/#5345), `remote_relay_egress` 64 MiB HTTP 스트리밍·WS/SSE 다중화·`Resume` 커서 검증(`apply_resumed_cursor`)/콜드 재시작 시딩·원자적 자동 `Rekey`·`watch::Receiver<HostMode>`·TLS 1.3 고정·`MIN_RELAY_MAX_FRAME_BYTES` 검증(#5347/#5371) |
| `S2-B0` (계약·모델 선행 확정) | 계층별 와이어 형식(22B Outer / 20B Inner + JSON/원시 바이트), 비대칭 Ed25519 JWKS(`kid`)/CRL/`epoch`, 경로별 17종 권한(`RemotePermissionBits`)·`RevokeAllOtherDevices`·런타임 E2EE 토글·`#4568` 동적 개방 조건 정본화 및 `remote_route_permission_model.rs` 전수 BFS 반례 0건 검증(#5372) |

병합은 출시가 아니다. 기능 표지 `remote.encrypted`는 아직 `unavailable(disabled)`이다. 중계 서버 배포, 외부 감사, §5의 실기기·성능 수락 기준은 통과했다는 기록이 없다(`[미확인]`).

---

## 5. 출시 전 필수 수락 기준 및 형식 검증 게이트

### 5.1 형식 모델 선행 검증 (Phase 1 출시 전 필수)

코드보다 먼저 정형 모델을 갱신하고 반례 `0`건을 확인한다.

- `design/model/src/bin/abort_model.rs`: 연결 단절(`transport_lost`)을 접수 성공이나 중단 완료로 오판하지 않는 불변식 유지 확인.
- `design/model/src/bin/qa_lease_model.rs`: 연결 교체, 중복 임대, 노드 철회, 실행 중 잠자기, 늦은 증거 제출, 현재 활성 임대 재검증 시나리오 추가 및 반례 `0`건 확인.
- `design/model/src/bin/remote_setup_binding_model.rs`: 원격 호스트 연결·세대별 셋업 판정·전용 프로필 결속·모바일 `/api/setup/*` 및 `PATCH /api/settings` 셋업 쓰기 차단·비-`normal` 모드 변이 차단(목표 설계 포함) 10종 가드 전수 BFS 및 1:1 반례 도달 확인(#5328, 반례 `0`건).
- `design/model/src/bin/remote_route_permission_model.rs`: 17종 권한을 대표 3권한(`READ`·`WRITE`·`ADMIN`)으로 추상화한 교집합(`Device ∩ Route ∩ Link`), `relay.admin_config` 원격 기본 거부, 비-`normal` 모드(`boot-hold`·`quarantine`) 차단, 비대칭 Ed25519 JWKS `kid` 로테이션·폐기, `host_crl_epoch` 및 기기별 철회/세대 검사, 티켓-기기 키 결속, 런타임 E2EE 토글·`legacy_upstream` 차단, `remote.encrypted`(#4568) 5조건 동적 개방, `RevokeAllOtherDevices`(소유자 자기 세션 보존 + 타 원격 기기 전체 종료), 외곽 프레임 수치 범위(`16,442 B..=262,144 B`) 10종 가드의 순수 상태·전이 불변식 전수 BFS 및 1:1 반례 도달 확인(#5372, 반례 `0`건).

### 5.2 필수 보안 수락 조건

- [ ] 중계 서버 단독 침해 시 대화·코드·토큰·API 경로 평문을 읽을 수 없다.
- [ ] 로그인 서버 단독 침해 시 새 기기 또는 새 실행 노드를 승인할 수 없다.
- [ ] 로그인 서버 + 중계 서버 동시 침해 시 기존 기기 키 없이 업무 API에 접근할 수 없다.
- [ ] 호스트 공개키가 변경되면 연결을 중단한다.
- [ ] 탈취된 복구 티켓만으로 세션을 복구할 수 없다.
- [ ] 이전 연결 암호문 재전송 및 이전 `connection_generation` 쓰기가 거절된다.
- [ ] 기기 철회 후 활성 E2EE·WS·SSE·실시간 화면 연결이 모두 종료된다.
- [ ] 허용되지 않은 프로젝트가 스냅샷·이벤트·캐시에 노출되지 않는다.
- [ ] 원격 요청이 로컬 설치 토큰 권한으로 실행되지 않는다.
- [ ] 암호화 협상 실패 시 평문 연결을 시도하지 않는다.
- [ ] `quarantine`·`adopting` 상태에서 중계 등록과 데이터 연결이 차단된다.
- [ ] 침해된 GCP PM이 `OwnerApprovedPlan` 범위를 벗어난 명령을 맥북에서 실행할 수 없다.
- [ ] Cloud Sandbox에서 개인 맥북의 임의 API에 접근할 수 없다.
- [ ] 변조된 Git bundle·증거와 개인 SSH/서명 신원 보유 QA 계정을 거절한다.
- [ ] QA PASS만으로 `run.done`이 생성되지 않는다(`isAfRunDone: false`).

### 5.3 성능 설계 목표 (한국 실망 중앙값·p95·p99 실측 전 `[미확인]`)

| 지표 | 설계 목표 |
|---|---|
| 유효 로컬 캐시 화면 표시 | `<= 50ms` `[미확인]` |
| LAN 직접 RTT | `1~5ms` `[미확인]` |
| 국내 P2P RTT | `10~25ms` `[미확인]` |
| 서울 중계 RTT | `15~35ms` `[미확인]` |
| 기존 인증 상태 원격 첫 데이터 | `<= 300ms` `[미확인]` |
| 새 네트워크 확보 후 빠른 연결 복구 | `<= 200ms` `[미확인]` |
| 전환으로 인한 재페어링·중복 턴·잘못된 중단·저장 이벤트 누락 | 각 `0`건 |

### 5.4 필수 모바일 실기기 시나리오 및 통합 게이트

- 홈 Wi-Fi ↔ 5G, 카페 Wi-Fi → LTE, 엘리베이터 30초 단절, 전송 직후 연결 유실, 10분 백그라운드, 앱 강제 종료 후 재실행, 전환 중 기기 철회, 가짜 동일 SSID, 중계 서버 장애, 대용량 diff 수신 중 채팅 지연, 서버 재시작/보관 기간 초과 `resync`, 맥북 덮개 닫기/재부팅/증거 업로드 재개.
- 출시 전 검증은 [`ADR-0029`](0029-end-to-end-wiring-gates.md) `G1`–`G5` 절차에 통합한다.

---

## 6. 미확인(`[미확인]`) 항목

1. 현재 Tailscale 운영 환경의 실제 `direct`/`peer-relay`/`DERP` 비율 및 Serve SSE 버퍼링 기여 여부.
2. `deploy/vm/gcp/create-vm.sh:174`에 `--shielded-vtpm` 플래그가 설정돼 있으나, 실제 런타임 vTPM 키 봉인 구현 가능 여부.
3. Android 기기별 StrongBox 지원율 및 대상 브라우저별 Web Crypto X25519 지원 일관성.
4. Rust 신규 의존성 조합(`snow`, `p256`, `zeroize`, `secrecy`, `wasm-bindgen`, `quinn`, `str0m`)의 전 플랫폼 빌드·보안 감사 이력.
5. Windows 호스트 전체 서버 호환성.
6. macOS VM 내부에서의 iOS Simulator, GPU 기반 GPUI, Android Emulator(가속 제한 포함) 실행 호환성 및 성능.
7. `af` 코어의 실행 범위·취소·회수 계약이 원격 코딩 워커를 감독할 수 있는 확장 방식.
8. 실제 한국 이동통신망·Wi-Fi에서의 RTT, 전환 지연, 배터리 소모, 개발 인주 추정치.

---

## 7. 정본 계약 개정 범위 (`R0-03` 반영 및 후속)

- **이번 PR(`R0-03`) 반영**:
  - `CONTRACTS.md §7.6`: `encrypted-remote` 옵트인 행 및 Fail-Closed·전환 불변식 불릿 추가.
  - `CONTRACTS.md §27.2`: `qa:node`의 옵트인 `encrypted-remote` 아웃바운드 E2EE 전송 선택지 명시(§27.3 5단계 결속 사슬·공인 인바운드 0개·현재 활성 임대 검증·호스트별 저널 분리, 단독 승인 QA와 향후 `H0`–`H3` 하이브리드 이중 서명 구분).
  - `CONTRACTS.md §28`: 예약 기능 표지 `remote.encrypted`(기본 `Unavailable(Disabled)`, `routes: []`, `capabilities.schema: 1`, `<domain>.<feature>` 규약) 및 향후 하이브리드 `workers.*` 표지 노트 추가.
- **후속 PR(`R1`·`H0`+) 반영 대상**: `§0`(고장 모델), `§7.3`(원격 워커 실행·호스트 배정), `§11`(원격 전송 오류 코드), `§18.4`(PM 병렬 계획 노드 결속), `§30`(실행 정책), `§53`(코딩 작업자), `§54`(PM 작업 세션).
