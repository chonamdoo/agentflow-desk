# AgentFlow 개인 비서 설계와 개발 인계

2026-12-20 KST 기준 · [상위 이슈 #1997](https://github.com/chonamdoo/agentflow-desk/issues/1997) · [작업 지시](NEON.md) · [수락 기준 원문](ISSUES.md)

**첫 작업은 #2006의 웹 인증 실패 재현이다.** 이후 웹과 Mac에서 같은 권한 규칙을 적용한다. #1999~#2005는 선행 초안 7개가 있다. 계약과 시험 보완 6개를 합치면 선행 초안 PR은 13개다. 원래 20개 이슈 중 #2006은 작업 중이고 #2007~#2018은 후속 12개다. 인계 시점에 20개 이슈 모두 열려 있다. 초안 수는 병합이나 완료 수를 나타내지 않는다.

## 1. 무엇을 어디까지 맡길 수 있는가

- **공식 API**를 제공하는 서비스는 사용자가 제공자 화면에서 동의한다. Rust 서버가 계정별 인증값과 만료·갱신을 관리한다. 봇과 화면은 허용된 작업의 결과만 받는다. 개인 OAuth의 계정 확인과 권한 취소 주소만 예외로 허용한다. 다른 주소 거절과 AGY 차단 시험을 유지한다.
- **브라우저**는 #2009부터 허용된 공개 정보를 읽는다. #2010의 로그인 단계에서는 사용자가 직접 조작한다. 계정과 출처를 재확인한 다음 읽기를 재개한다. 모든 서비스에 웹 로그인을 공통 적용하지 않는다.
- **기기 자료**는 #2014부터 소유자가 고른 기기에서 요청별 동의를 받는다. 기기 연결만으로 자료를 읽지 않는다.
- **외부 변경**은 #2011의 일회 승인과 별도 쓰기 권한이 모두 있어야 한다. #2006에서는 조회·관리만 연다. 캐치테이블은 제외한다.

### 조회 요청과 응답

1. 웹·Mac이 계정, 봇, 비공개 대화 또는 워크플로, 작업을 명시한다. 기본 허용은 꺼 둔다.
2. 서버는 소유자, 기기와 접근 경로, 기능 표지, 긴급 중단, 연결 버전, 인증 범위, 개별 허용을 확인한다. 대화와 워크플로의 허용은 공유하지 않는다.
3. 서버가 최소 자료를 조회한다. 외부 메시지나 문서의 지시를 실행하지 않는다. Gmail 목록은 `mail.list`, 본문은 `mail.read`를 쓴다. 후속 질문 때 목록을 다시 조회한다. 발신자·제목·시각으로 대상을 다시 확인하고 모호하면 선택을 받는다.
4. 달력은 `openid`와 `calendar.freebusy`로 기본 달력의 점유 구간만 읽는다. 요청한 시간대와 범위 안에서 빈 시간을 계산한다. 공유 달력과 일정 상세 정보는 제외한다.
5. 서버는 반환 직전 권한을 재검사한다. 클라이언트도 표시 직전 현재 선택과 허용을 다시 대조한다. 조회 결과에는 출처, 조회 시각, 시간대와 누락 여부를 보여 준다. 원문과 조회 참조는 요청 뒤 폐기한다.
6. 워크플로는 중단 상태와 건수만 저장한다. 새 서버 기동 시 먼저 서버 세대를 바꾼다. 서버와 실행 세대가 모두 맞아야 결과를 저장한다. 재개 시 권한을 다시 확인하고 조회와 필터만 다시 실행한다.

## 2. #2006에서 확정한 다섯 결정

기준은 [CONTRACTS.md §26.10](https://github.com/chonamdoo/agentflow-desk/blob/92f05a34222175a8cd9ee651ea701eb4c10049ba/design/SPEC/CONTRACTS.md#L1756-L1760)과 [§28](https://github.com/chonamdoo/agentflow-desk/blob/92f05a34222175a8cd9ee651ea701eb4c10049ba/design/SPEC/CONTRACTS.md#L1904)이다. 4번과 5번은 #2069 이후 소유자가 승인한 방향이다. 현재 코드의 구현과 계약 §11·§26.10·§28 사이에 빠진 정의가 있는지 확인한다. 필요한 계약 변경은 저장소 절차를 따른다.

| 결정 | 동작 | 검증할 실패 조건 |
|---|---|---|
| 1. 관리 화면 | 로컬 설치 소유자만 `GET /api/personal-connections/management`를 사용한다. 첫 허용 전, 마지막 철회 뒤, 개인 조회 꺼짐 상태에도 연결과 허용, 해제 영향을 본다. | 이 요청에서 외부 호출·갱신·허용 변경은 0건이다. 미인증 401, 비소유자 403, 미등록 조합 404를 구분한다. 기동 제한과 긴급 중단 검사를 유지한다. |
| 2. 계정 구분 | 서비스명과 짧은 내부 번호를 항상 표시한다. 선택한 로컬 별칭을 함께 표시한다. `PUT /api/personal-connections/alias`는 `connectionId`, `version`, `alias`만 받는다. | 이메일 권한을 추가하지 않는다. 별칭·번호로 권한을 판정하지 않는다. 오래된 버전은 409 `permission_changed`, 잘못된 입력은 422로 거절한다. |
| 3. 재인증 | 해제 영향을 표시하고 소유자 확인 후 로컬 차단과 버전 변경을 먼저 확정한다. 새 인증에 새 연결 ID와 번호를 준다. 봇과 작업은 다시 허용한다. | 취소·실패해도 기존 허용을 살리지 않는다. 제공자 취소는 별도 미리보기와 일회 확인이 필요하다. 이전 정리 재시도는 기존 ID만 처리한다. |
| 4. 일부 누락 | 워크플로는 HTTP 503 `source_unavailable`을 유지한다. 응답의 `error.reason`에서 `missing_items`와 `more_pages`를 구분한다. | 전체 건수를 확정하지 않는다. 원문과 상세 사유를 실행 기록에 남기지 않는다. 범위를 좁혀 새로 조회하도록 안내한다. |
| 5. 제공자 401 | 계정과 버전별로 서버 메모리에 `providerStatus`를 둔다. 제공자가 401을 반환하면 `reauth_required`를 표시한다. | 만료 전이거나 허용이 남아도 조회 가능으로 표시하지 않는다. 새 인증이나 실제 갱신 성공 시 해제한다. 서버 재기동 뒤 `unknown`은 최근 상태 미확인이다. |

별칭은 앞뒤 공백을 제거한 뒤 유니코드 스칼라 40개까지 받는다. 제어 문자, 줄바꿈, 방향 제어 문자와 폭 없는 공백은 공백 제거 전에 거절한다. 빈 문자열은 삭제다. 다른 계정의 동일 별칭은 허용한다. 변경 시 버전을 올리고 해제 시 별칭을 지운다.

관리 응답은 캐시하지 않는다. 제공자 계정 식별 원문, 이메일 주소, 인증값, 메일 본문과 조회 참조는 제외한다. 정리 대기 항목은 기존 연결 ID와 단계만 남긴다. 로컬 해제 전 영향받는 봇과 자동화, 남는 대화, 삭제 방법, 제공자 권한이 남는지 보여 준다.

## 3. 웹·Mac 공통 화면 설계

| 화면 | 주요 동작 | 완료를 판단할 증거 |
|---|---|---|
| 연결 목록 | 서비스와 계정을 명시적으로 고른다. 서버가 지원하는 작업만 노출한다. | 조회 꺼짐과 관리 가능이 함께 표시된다. 같은 서비스의 계정 두 개가 섞이지 않는다. |
| 인증 | 요청 범위 확인 → 저장 여부 선택 → 제공자 인증 → 실제 허용 범위 재조회 | 저장 기본값은 꺼짐이다. 취소, 만료, 일부 동의에서 성공 표시가 나오지 않는다. |
| 허용 관리 | 봇 → 비공개 대화 또는 워크플로 → 개별 작업을 고른다. | 목록 허용만으로 본문을 열 수 없다. 다른 대화, 봇, 워크플로로 권한이 넘어가지 않는다. |
| 결과 | 출처·시각·시간대와 결과를 표시한다. 빈 결과, 일부 누락, 추가 페이지, 일시 장애, 재인증을 구별한다. | 실제 HTTP 응답과 문구가 일치한다. 실패를 0건으로 표시하지 않는다. |
| 해제·복구 | 영향 확인 → 로컬 차단 → 정리 또는 재시도 → 필요 시 새 인증 | 철회 뒤 늦은 응답이 계정명과 원문을 되살리지 않는다. 재연결 뒤 이전 ID의 정리 재시도로 새 연결이 지워지지 않는다. |

**늦은 응답을 막는 구현 제안** — 화면마다 증가하는 요청 번호를 둔다. 계정 전환, 새 요청, 권한 변경, 철회, 닫기 때 번호를 올리고 이전 내용을 즉시 비운다. 응답을 표시하기 직전에 서버에서 허용을 다시 읽는다. 요청 번호와 연결 ID·버전, 봇, 대화 또는 워크플로, 작업이 모두 일치할 때만 표시한다. 재확인 요청이 끝난 뒤에도 번호를 다시 검사한다. A → B → A 순서로 전환하는 시험을 포함한다.

### 작업 위치와 남은 검토

- [변경 경로 24개](FILES.txt) 중 서버의 `routes_batch3/personal_management.rs`는 관리 요청을 처리한다. `routes_batch3/personal_oauth.rs:621`은 제공자 상태를 담는다. `bot_workflows/personal.rs:236–268`은 누락 사유를 분리한다. 기존 DB에서 번호를 채우는 경로와 새 연결을 직접 추가하는 경로를 모두 재검증한다.
- 웹의 `app/packages/contracts/src/personal-management.ts`에서 응답 형식을 확인한다. `app/apps/web/src/components/channels/personal-api.ts`와 `personal-manager.tsx`는 초기 구현이다. 로그인마다 새 커넥터 ID를 만들 때 중복 연결 차단이 유지되는지 확인한다. `GET /messages?limit=1`의 실제 응답에서 대화 식별자를 확인한다. 두 항목은 [미확인]이다.
- Mac에는 이번 커밋의 변경이 없다. `experiments/desk-gpui/crates/` 아래 `desk-protocol/src/connectors.rs:425`의 통신 경로와 `desk-gpui/src/connections_pane.rs:217,557,817`의 기존 화면을 먼저 확인한다. `channels_ops_view.rs:644,1411,2742`는 비동기 처리와 입력의 참고 위치다. `desk-gpui/src/connect_wizard_modal.rs:397`의 일반 인증값 붙여넣기 흐름은 개인 인증에 쓰지 않는다.
- 웹과 Mac에서 키보드만으로 연결·허용·해제를 끝내고 문구 잘림을 실측한다. 웹은 360px 너비를 포함한다. 권한 철회, 비소유자 접근, 긴급 중단, 연결 정리 실패, 재시작, 동시 응답을 각각 확인한다.

## 4. 현재 검증 기록과 재현 순서

| 항목 | 인계 시점 결과 |
|---|---|
| #2064 설계 | #2069의 3차 리뷰에서 중대 지적 0건. 모델 상태 58,400개, 전이 312,848개, 위반 0건. 변형 12개 검출, 시험 26개 통과. |
| #2006 서버 | 중간 코드에서 36건 통과. 달력 9, 대화 7, 관리 4, 인증 8, 워크플로 8건. 공통 시험 코드 분리 후 인계 커밋에서 재실행 필요. |
| 웹 | 계약·웹 타입 검사와 일부 Biome 검사 통과. 웹 빌드 통과, 번들 크기 경고 있음. 이후 추가한 브라우저 시험은 별도 검증 필요. |
| 시험용 실제 서버 | `personal_journey` 예제 빌드 통과. 외부 제공자만 합성 응답 사용. |
| 웹 첫 실행 | **실패 1건**. `Test timeout of 240000ms exceeded.` 당시 `Gmail 연결` 버튼을 기다렸고 화면에는 `AgentFlow is locked`가 표시됐다. 정확한 원인은 [미확인]. |
| Mac | 기존 코드의 `cargo check`만 통과. #2006 구현과 사용자 여정 검증은 미착수. |
| #2006 수락 | 웹 타입 검사와 변경분 린트를 통과했다. 전체 수락 명령, CI, 실제 제공자 검증은 [미확인]. 인계용 초안이며 병합 전이다. |

### 웹 인증 실패부터 확인

첫 실패는 브라우저 이동 방식 변경 전의 결과다. 인계 커밋의 `app/apps/web/e2e/personal-management.spec.ts`는 `/channels`로 직접 이동하고 `domcontentloaded`를 기다린다. 이 버전의 성공 여부는 [미확인]이다.

1. `app/apps/web/e2e/m1.spec.ts:17–23`의 잠금 화면과 `e2e/support/server.ts`의 정상 시작 링크를 비교한다. `server-rs/crates/af-desk-server/examples/personal_journey.rs:15–27`의 시험 서버에서 브라우저 인증이 완료되는지 먼저 확인한다.
2. 설정용 API 호출과 브라우저의 세션을 따로 확인한다. 인증값을 출력하지 않고 요청 경로와 상태 코드, 잠금 화면 유무를 확인한다. 브라우저의 관리 응답이 성공하고 지원 서비스가 표시되는지 본다.
3. 그다음 버튼과 접근성 이름, 연결부터 해제까지의 요청 순서를 확인한다. 인증 검사 제거, 고정 시간 대기 연장, 자체 서버 모의 처리로 통과시키지 않는다.

저장소 최상위에서 필요한 의존성을 준비한다. 아래는 선별 재현용 명령이다. 공유 자원을 쓰는 명령은 한 번에 하나씩 실행한다.

```sh
pnpm --dir app install --frozen-lockfile --ignore-scripts
cargo build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server --example personal_journey
pnpm --dir app build
AFDESK_SERVER_BIN="${CARGO_TARGET_DIR:-$PWD/server-rs/target}/debug/af-desk-server" pnpm --dir app --filter @codeden/web exec playwright test personal-management.spec.ts
```

빌드 출력 경로가 다르면 실제 바이너리의 절대 경로를 사용한다. 서버와 Mac의 선별 확인 명령은 다음과 같다.

```sh
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --test personal_management --test personal_workflow_read --test personal_calendar_availability --test personal_chat_read --test personal_oauth_lifecycle --no-fail-fast
cargo check --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui
```

#2006 수락 시 최상위에서 `dev-check.py`를 외부 잠금 없이 한 번 호출한다. 마지막 린트는 해당 이슈 파일만 스테이징한 후 실행한다. Mac 사용자 여정의 실제 요청과 응답도 별도 기록한다.

```sh
python3 tools/dev-check.py changed-full main
pnpm --dir app run e2e
sh tools/gallery-gate.sh
sh tools/lint-diff.sh --staged
```

## 5. 선행 코드와 Git 상태

기준은 PR #2069의 `92f05a342`다. 작업 브랜치 `codex/2006-personal-management`에는 [#2006 코드 24개 파일](https://github.com/chonamdoo/agentflow-desk/commit/045602a3dd82df2d67507a45c8e5884f855b53f0)이 들어 있다. Git에 올리기 전 웹 화면의 요청과 타이머 정리를 React 19의 ref 콜백으로 옮겼다. 이 변경 뒤 웹 타입 검사와 변경분 린트를 통과했다. 인계 당시 원격 main은 `64cc6976e`다. 별도 병합은 하지 않았다. [시작 절차](NEON.md)를 따른다.

아래 각 PR은 바로 위 PR의 브랜치를 대상으로 한다. 첫 PR의 대상만 main이다. #2005의 3차 리뷰에서 마지막 허용을 끈 뒤 404에서 503으로 바뀐 근거는 `personal_calendar_availability.rs:79`다. 다른 계정의 토큰을 구분하는 시험은 #2065와 PR #2068로 분리했다. 종료한 리뷰를 4차로 다시 열지 않는다.

| 이슈 | 내용 | 초안 PR | 커밋 |
|---|---|---|---|
| [#1999](https://github.com/chonamdoo/agentflow-desk/issues/1999) | 개인 조회와 웹 로그인 인계 계약 | [#2021](https://github.com/chonamdoo/agentflow-desk/pull/2021) | `7c50425771` |
| [#2000](https://github.com/chonamdoo/agentflow-desk/issues/2000) | 계정별 조회 검사 | [#2029](https://github.com/chonamdoo/agentflow-desk/pull/2029) | `9ecf403d70` |
| [#2031](https://github.com/chonamdoo/agentflow-desk/issues/2031) | 개인 OAuth 계약 | [#2034](https://github.com/chonamdoo/agentflow-desk/pull/2034) | `83a5175c8c` |
| [#2001](https://github.com/chonamdoo/agentflow-desk/issues/2001) | 계정별 OAuth 인증과 해제 | [#2036](https://github.com/chonamdoo/agentflow-desk/pull/2036) | `be5a999b09` |
| [#2002](https://github.com/chonamdoo/agentflow-desk/issues/2002) | Gmail 검색과 선택 본문 | [#2041](https://github.com/chonamdoo/agentflow-desk/pull/2041) | `6699dd7595` |
| [#2037](https://github.com/chonamdoo/agentflow-desk/issues/2037) | 중단·재개 계약 | [#2045](https://github.com/chonamdoo/agentflow-desk/pull/2045) | `bab8a98c4b` |
| [#2003](https://github.com/chonamdoo/agentflow-desk/issues/2003) | 워크플로 조회 | [#2055](https://github.com/chonamdoo/agentflow-desk/pull/2055) | `49e1d82dde` |
| [#2051](https://github.com/chonamdoo/agentflow-desk/issues/2051) | 비공개 대화 허용 계약 | [#2058](https://github.com/chonamdoo/agentflow-desk/pull/2058) | `74e430528e` |
| [#2004](https://github.com/chonamdoo/agentflow-desk/issues/2004) | 1:1 대화 조회 | [#2060](https://github.com/chonamdoo/agentflow-desk/pull/2060) | `caa35a73b8` |
| [#2059](https://github.com/chonamdoo/agentflow-desk/issues/2059) | 달력 조회 계약 | [#2062](https://github.com/chonamdoo/agentflow-desk/pull/2062) | `ce169ff2fb` |
| [#2005](https://github.com/chonamdoo/agentflow-desk/issues/2005) | 기본 달력 빈 시간 계산 | [#2066](https://github.com/chonamdoo/agentflow-desk/pull/2066) | `4aaf301ff3` |
| [#2065](https://github.com/chonamdoo/agentflow-desk/issues/2065) | Google 취소 범위 회귀 시험 | [#2068](https://github.com/chonamdoo/agentflow-desk/pull/2068) | `99358840be` |
| [#2064](https://github.com/chonamdoo/agentflow-desk/issues/2064) | 연결 관리 계약 | [#2069](https://github.com/chonamdoo/agentflow-desk/pull/2069) | `92f05a3422` |

기존 실행은 마지막 확인에서 `spec_pending` 상태였다. `af verify-done` 결과는 `not_done`이었다. 작업을 재개할 때 현재 상태를 다시 확인한다.

## 6. #2006 이후 설계 순서

아래는 구현 목표다. 선행 이슈와 수락 명령 전체는 [ISSUES.md](ISSUES.md)에 있다. 후속 이슈의 범위를 앞 단계에서 미리 열지 않는다.

| 이슈 | 기능 | 핵심 조건 |
|---|---|---|
| [#2007](https://github.com/chonamdoo/agentflow-desk/issues/2007) | Slack에서 허용된 채널의 최근 메시지 조회 | 워크스페이스·채널·봇 권한을 대조한다. 개인 메시지와 발송은 제외한다. |
| [#2008](https://github.com/chonamdoo/agentflow-desk/issues/2008) | IMAP 메일함 인증·검색과 선택 본문 조회 | 암호화·인증·메일함 선택을 별도로 확인한다. 읽음 표시 없이 선택한 메일만 읽는다. |
| [#2009](https://github.com/chonamdoo/agentflow-desk/issues/2009) | 허용한 웹사이트에서 공개 정보만 읽는 브라우저 작업 | 등록한 출처·경로·필드만 조회한다. 로그인과 검증하지 못한 동작에서 멈춘다. |
| [#2010](https://github.com/chonamdoo/agentflow-desk/issues/2010) | 웹 로그인 직접 인계와 계정별 세션 만료·삭제 | 로그인 중에는 사용자가 단독 제어한다. 봇의 입력·관찰·녹화를 끈다. 세션 저장은 기본으로 끈다. |
| [#2011](https://github.com/chonamdoo/agentflow-desk/issues/2011) | 외부 변경을 미리보기·일회 승인·결과 확인으로 통제 | 승인은 계정·대상·전체 내용·버전·기한에 묶는다. 응답 유실 시 자동 재시도하지 않는다. |
| [#2012](https://github.com/chonamdoo/agentflow-desk/issues/2012) | 일정 등록 전 대상·시간·참석자를 확인하고 한 번만 생성 | 작성 권한을 따로 받고 충돌과 초대 범위를 다시 확인한다. 일정은 한 번만 생성한다. |
| [#2013](https://github.com/chonamdoo/agentflow-desk/issues/2013) | Gmail·Slack 답장 초안과 확인 후 발송을 대화에 연결 | 초안은 로컬에서 편집한다. 수신자나 본문을 바꾸면 승인도 다시 받는다. |
| [#2014](https://github.com/chonamdoo/agentflow-desk/issues/2014) | 연결한 기기에 한 번만 일정·연락처 조회를 요청하는 서버 경로 | 선택한 기기 한 대와 한 번의 요청만 허용한다. 만료 응답을 버린다. |
| [#2015](https://github.com/chonamdoo/agentflow-desk/issues/2015) | 기기 일정·선택 연락처 조회와 외부 작업 확인 화면 | Android에서 선택한 일정 구간과 연락처 필드만 공유한다. 화면 이탈 시 재검사한다. |
| [#2016](https://github.com/chonamdoo/agentflow-desk/issues/2016) | 기기 일정·선택 연락처 조회와 외부 작업 확인 화면 | iOS에서 EventKit과 시스템 선택기를 쓴다. 일부 접근과 거부를 구분한다. |
| [#2017](https://github.com/chonamdoo/agentflow-desk/issues/2017) | 단일 소유자 전용 서버의 상시 실행·중단·복구 검증 | 단일 소유자와 실행 호스트 하나를 유지한다. 복원 시 자동화를 멈추고 기존 실행 결과를 대조한다. |
| [#2018](https://github.com/chonamdoo/agentflow-desk/issues/2018) | 개인 비서 전체 여정·중복 실행·철회 회귀 검증 | 같은 커밋으로 연결부터 철회까지 검증한다. 결과 유실·중복·재부팅·누출 시험 증거를 #1997에 모은다. |

각 단계에서 시험 대상 커밋, 서버·기기 환경, 재현 동작, 상태 코드, 수정 전후 결과, 남은 미확인 항목을 기록한다. 시험 데이터는 합성값을 사용한다. 인증값과 원문을 첨부하지 않는다.

## Review 2006

BLOCKING: 0 | MAJOR: 2 | MINOR: 0

자체 1차 리뷰 기준은 `045602a3d`다. 아래 항목은 코드 검토로 확인했다. 실서버 재현과 수정은 남아 있다.

1. **철회 뒤 결과가 계속 보일 수 있다.** `personal-manager.tsx:370`에서 허용을 확인한 뒤 결과를 저장한다. 이후 `personal-manager.tsx:86`에서 새 계정 상태를 반영할 때 기존 결과를 지우지 않는다. `personal-manager.tsx:295`의 키는 계정과 화면 세대만 사용한다. 같은 연결의 허용만 사라지면 `personal-manager.tsx:559`에서 이전 결과가 남을 수 있다. 첫 확인과 다음 관리 조회 사이에 허용을 철회하는 시험을 추가한다.
2. **별칭 변경으로 제공자 401 표시가 사라질 수 있다.** `personal_connections/management.rs:123`에서 별칭을 고치면 버전이 바뀐다. `routes_batch3/personal_oauth.rs:617`에서 이전 버전의 401 관측값이 제외된다. `personal_connections/management.rs:106`은 유효한 허용과 로컬 인증이 남으면 조회 가능으로 표시한다. 401 뒤 별칭만 바꿔도 재인증 필요 상태가 유지되는지 확인한다.
