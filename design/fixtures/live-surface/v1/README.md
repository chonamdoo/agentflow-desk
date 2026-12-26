# 통합 앱 내 실시간 미러링 공용 fixture (`v1`)

`CONTRACTS.md` `§7.6` · `§27.8` · `§28`의 D21 S0 계약을 서버·Web·Mac GPUI·iOS·Android가 같은 기준으로 검증하는 공용 데이터다.

## 공통 불변식

- 네 앱(Web·Mac GPUI·iOS·Android)은 동일한 `/ws/live-surface` 바이너리 프레임 및 JSON 제어·입력 계약을 사용한다. 전환 기간 동안 기존 `/ws/browser` 경로는 하위 호환을 유지한다.
- 대상 장치·브라우저당 캡처 파이프라인은 하나만 두고, 뷰어별 최신 1장(`frame.ack`) 페이싱으로 중간 프레임을 버린다. 활성 뷰어가 0이면 2초 안에 캡처를 중단한다.
- 제어권은 단일 배타 임대(`controlEpoch`)로 관리하며, `controlEpoch`가 없거나 현재 값과 다르면 입력을 fail-closed로 거절한다.
- `/ws/live-surface`는 전용 단기 티켓(`ticketScope: "live_surface"`)만 받으며 일반 `/ws` 티켓 재사용을 금지한다.
- `mobile:readonly`는 원격 조작·입력 요청 시 항상 `403 forbidden`이다.
- 모바일 화면에서는 한 번에 활성 실행 화면 1개(`mobile_single`)만 연다(`One device open`). 다른 프로젝트의 로컬 서버 줄은 기존처럼 기본 시스템 브라우저에서 연다.
- 정규화 좌표는 유한한 `0.0..=1.0` 범위만 허용하며, UTF-8 텍스트 입력은 최대 `4096`바이트다. IME 조합 중(`isComposing: true` / `composing: true`) 입력은 거절한다.
- fixture에는 실제 비밀·토큰·계정·외부 경쟁 제품명을 넣지 않고 합성 ID만 사용한다.

## 파일 목록

| 파일 | 검증 대상 |
|---|---|
| `01-rest-and-ticket.json` | 세션별 live-surface 목록·생성·조회·삭제·티켓 발급(`POST /api/live-surfaces/:id/ticket`) REST DTO, 전용 WS 쿼리 전달(`GET /ws/live-surface?surfaceId=:id&ticket=<ticket>`, `ticketScope: "live_surface"`), `/ws/browser` 하위 호환, 다른 프로젝트 서버 브라우저 열기 정책 |
| `02-ws-control-and-input.json` | C→S 메시지(`hello`, `watch`, `configure`, `pause`, `resume`, `frame.ack`, `control.claim`, `control.release`, `input`, `close`), S→C 이벤트(`ready`, `state`, `control.changed`, `geometry`, `input.ack`, `error`, `ended`), 잘못된 좌표·조합 중·초과 텍스트 거절 |
| `03-states-and-fencing.json` | 표면 종류(`android`, `ios`, `chrome`), 뷰어 모드(`pip`, `docked`, `expanded`, `mobile_single`), 상태 전이, `controlEpoch` 펜싱(`None` 거절 포함), `frame.ack` 백프레셔 시퀀스 |
| `04-access-control-and-capabilities.json` | 기능 표지 5종(`live.surface`, `live.android`, `live.ios`, `live.chrome`, `live.remote_control`), 호출자 권한 표(`mobile:readonly` `403 forbidden`), 티켓 비재사용, 모바일 단일 화면 제한, 민감 화면 차단 |
| `05-binary-frame-header.json` | 36바이트 빅엔디언 바이너리 프레임 헤더(`AFLS`, 버전 `1`, JPEG/PNG 코덱, 회전, `generation`, `frameSeq`, `timestampMs`, 폭·높이) 정상·오류 벡터 |
