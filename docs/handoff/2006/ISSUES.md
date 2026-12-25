# #2006~#2018 이슈별 작업 명세

2026-12-20 인계 시점의 GitHub 본문 13개를 수록했다. 아래 기준 코드 링크는 각 이슈를 작성한 시점의 참고 자료다. 작업을 시작할 때 최신 이슈 본문과 댓글, 저장소 계약을 대조한다. 수락 명령은 각 작업의 목표이며 실행 기록은 DESIGN.md에 따로 적었다.

# [#2006](https://github.com/chonamdoo/agentflow-desk/issues/2006) [PA08 · 웹·Mac] 웹과 Mac에서 연결 관리·권한·조회 결과를 같은 기준으로 표시

상위 #1997 · 선행 작업 #2003 · #2004 · #2005

## 사용자에게 필요한 동작

사용자가 계정을 연결하고 허용한 봇과 작업을 확인한다. 한 화면에서 만료 이유를 확인하고 해당 연결만 끊는다.

**기준 코드**　[connect_wizard_modal.rs:69](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/experiments/desk-gpui/crates/desk-gpui/src/connect_wizard_modal.rs#L69) · [channels-api.ts:549](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/app/apps/web/src/components/channels/channels-api.ts#L549) · [channels_connectors.rs:1441](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/channels_connectors.rs#L1441)

## 설계와 작업 범위

1. 기존 연결 화면을 확장한다. 연결됨, 조회 가능, 재인증 필요, 권한 부족, 일시 장애, 해제 중을 분리한다. 서버가 제공하는 기능만 노출한다. 지원하지 않는 서비스에 성공 표시를 만들지 않는다.
2. 계정 선택 → 요청 권한 확인 → 인증 → 권한 재조회 → 봇별 허용 흐름을 제공한다. 저장 선택 기본은 꺼짐이다. 소유자만 연결을 관리한다. 모호한 계정을 자동 선택하지 않는다.
3. 1:1 대화와 워크플로 결과에 출처·시간대·부분 실패·재시도를 표시한다. 연결 해제 전에 영향받는 봇·자동화·남는 대화와 제공자 측 철회 상태를 보여 준다. 후속 작업은 서버 기능 표지에 따라 표시한다.

## 수락 기준

- [ ] 웹과 Mac 각각에서 연결부터 첫 질문, 빈 결과, 만료 후 복구, 해제까지 실서버 여정을 검증한다.
- [ ] 화면을 열어 둔 채 접근을 철회하면 늦은 응답이 계정명이나 결과를 되살리지 않는다. 키보드 이동과 좁은 화면의 문구 잘림을 확인한다.
- [ ] 각 클라이언트에서 실제 요청과 응답, 기능 꺼짐 화면, 실패 복구를 대조한다. UI 캡처만으로 통과시키지 않는다.

## 수락 명령

```sh
python3 tools/dev-check.py changed-full main
pnpm --dir app run e2e
sh tools/gallery-gate.sh
sh tools/lint-diff.sh --staged
```

이 패키지에서 위 검증에 해당 시나리오를 추가한다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2007](https://github.com/chonamdoo/agentflow-desk/issues/2007) [PA09 · 서버] Slack에서 허용된 채널의 최근 메시지 조회

상위 #1997 · 선행 작업 #2000 · #2004

## 사용자에게 필요한 동작

사용자가 명시한 워크스페이스와 채널에서 최근 대화를 조회한다. 어떤 봇 권한으로 읽었는지 보여 준다.

**기준 코드**　[connectors_runtime.rs:1808](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L1808) · [connect_wizard_modal.rs:308](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/experiments/desk-gpui/crates/desk-gpui/src/connect_wizard_modal.rs#L308)

## 설계와 작업 범위

1. 기존 봇 토큰과 채널 목록 경로를 재사용한다. 워크스페이스·채널 식별자·봇 참여 여부와 실제 읽기 권한을 대조한다. 사용자 개인 로그인으로 표시하지 않는다.
2. 허용 목록 안의 채널만 기간과 건수로 제한해 읽는다. 원문과 답글을 구분한다. 다음 위치와 원문 링크를 계정·채널에 묶는다. 권한이 없는 채널명과 개인 메시지를 노출하지 않는다.
3. 권한 변경, 호출 제한, 삭제 메시지와 빈 결과를 구분한다. 연결 목록·1:1 대화에 권한 부족과 조치 방법을 표시한다. 외부 메시지의 명령을 실행하지 않는다.

## 수락 기준

- [ ] 이름이 같은 두 워크스페이스의 채널이 섞이지 않는다. 목록 조회만 성공한 연결에서 대화 읽기 성공을 표시하지 않는다.
- [ ] 허용 채널 2쪽을 중복 없이 조회한다. 철회된 채널, 개인 메시지, 다른 워크스페이스 요청은 결과 노출 0건이다.
- [ ] 제한 응답 후 무한 재시도와 발송 요청은 0건이다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_slack_read
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_slack_read`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2008](https://github.com/chonamdoo/agentflow-desk/issues/2008) [PA10 · 서버] IMAP 메일함 인증·검색과 선택 본문 조회

상위 #1997 · 선행 작업 #2000 · #2004

## 사용자에게 필요한 동작

앱 비밀번호를 지원하는 메일 계정에서 사용자가 선택한 메일함을 실제로 읽는다. 네이버 메일 등 공급자별 설정은 검증된 조합만 표시한다.

**기준 코드**　[connectors_runtime.rs:2008](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2008) · [connectors_runtime.rs:2050](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2050) · [vault.rs:17](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/vault.rs#L17)

## 설계와 작업 범위

1. 통신 연결 성공, 암호화 연결과 인증 성공, 메일함 선택, 목록 조회를 분리한다. 기존 TCP 연결 확인을 새 메일 0건으로 표시하지 않는다. 서버 주소와 인증서 검사를 유지한다.
2. 앱 비밀번호는 기존 금고로 관리한다. 읽기 전용 메일함에서 계정·메일함·UIDVALIDITY·UID를 기준으로 중복을 제거한다. 세대 변경 시 기존 위치를 폐기한다.
3. 제목·시각을 우선 제공한다. 선택한 메일만 제한된 크기로 읽고 읽음 표시, 외부 이미지와 첨부 자동 로드를 막는다. 연결 해제 후 제공자 측 앱 비밀번호 폐기 방법을 안내한다. SMTP 발송은 이 패키지에 포함하지 않는다.

## 수락 기준

- [ ] 포트가 열려 있어도 인증 거절, 인증서 오류, 메일함 선택 실패는 성공으로 표시하지 않는다.
- [ ] 빈 메일함·한글 제목·다중 본문·다음 쪽·UIDVALIDITY 변경·재연결을 확인한다. 중복 노출과 읽음 변경이 0건이다.
- [ ] 로그·오류·화면에 비밀번호가 남지 않는다. 연결 해제 직후 기존 조회 결과를 무효화한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_imap_read
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_imap_read`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2009](https://github.com/chonamdoo/agentflow-desk/issues/2009) [PA11 · 서버] 허용한 웹사이트에서 공개 정보만 읽는 브라우저 작업

상위 #1997 · 선행 작업 #1999 · #2000 · #2004

## 사용자에게 필요한 동작

공식 연동을 지원하지 않는 공개 페이지에서 요청한 항목을 읽고 출처와 조회 시점을 표시한다. 페이지의 요구가 사용자 권한을 넓히지 못하게 한다.

**기준 코드**　[policy.rs:9](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_core/policy.rs#L9) · [bots_routes.rs:287](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/bots_routes.rs#L287) · [bots_routes.rs:335](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/bots_routes.rs#L335) · [policy.rs:183](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_core/policy.rs#L183) · [bots_routes.rs:351](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/bots_routes.rs#L351)

## 설계와 작업 범위

1. §26.5 변경 범위 안에서만 기능을 연다. 기존 브라우저 관리자와 읽기·조작 권한을 재사용한다. 사이트마다 허용한 출처, 경로와 조회 동작, 추출할 필드, 호출 한도를 명시한다.
2. 새 탭과 주소 전환마다 대상과 동작을 다시 검사한다. 조회로 검증하지 못한 클릭, 제출, 업로드, 다운로드와 외부 변경을 차단한다. 내부 주소 접근을 허용하지 않는다.
3. 로그인·추가 인증·화면 변경이 나타나면 멈추고 이유를 보여 준다. 비밀번호 입력 도구는 계속 거절한다. 결과에는 검증한 출처와 필요한 텍스트만 제공한다. 자동화 허용 여부가 확인되지 않은 서비스는 열지 않는다.

## 수락 기준

- [ ] 합성 외부 사이트에서 실제 Chrome으로 공개 목록과 상세 정보를 읽는다. 페이지 속 지시문·다른 출처 이동·변경 요청은 실행 0건이다.
- [ ] 인증 요구, 추출 기준 변경, 차단 화면과 정상 빈 결과를 구별한다. 브라우저 미설치나 긴급 중단을 성공으로 처리하지 않는다.
- [ ] 민감 화면을 가릴 수 없으면 전송을 막는다. `browser_core_w14`와 `browser_live_e2e` 회귀를 검증한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_browser_read
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_browser_read`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2010](https://github.com/chonamdoo/agentflow-desk/issues/2010) [PA12 · 서버] 웹 로그인 직접 인계와 계정별 세션 만료·삭제

상위 #1997 · 선행 작업 #2009 · #2006

## 사용자에게 필요한 동작

로그인이 필요하면 소유자가 직접 인증하고 이 작업에서만 쓸지 이후에도 유지할지 선택한다. 휴대폰 앱의 기존 로그인 상태를 가져오지 않는다.

**기준 코드**　[mod.rs:700](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/mod.rs#L700) · [mod.rs:722](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/mod.rs#L722) · [egress.rs:342](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/egress.rs#L342) · [cdp.rs:1115](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/features/browser_live/cdp.rs#L1115) · [CONTRACTS.md:1454](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/design/SPEC/CONTRACTS.md#L1454)

## 설계와 작업 범위

1. 봇 조작 중지 → 요청한 사이트·계정 표시 → 소유자에게 단독 제어 인계 → 인증 화면 종료 확인 → 같은 출처와 계정 재검증 → 읽기 재개의 순서를 구현한다. 인계 중 봇 입력·관찰·녹화와 동시 제어를 막는다.
2. 기본은 작업 종료 시 폐기다. 보관을 선택한 경우에만 §26.5에서 확정된 보호 경계와 만료 기준에 따라 소유자·사이트·계정별로 격리한다. 기존 임시 프로필 정리 기능은 유지한다. 보호할 수 없으면 보관을 제공하지 않는다.
3. 다중 인증·취소·연결 끊김·시간 초과·재시작 시 자동 재개하지 않는다. 해제 즉시 세션을 폐기하고 원격 로그아웃 가능 여부를 구별한다. 인증 정보 자동 입력과 인증값 추출은 허용하지 않는다.

## 수락 기준

- [ ] 한 봇의 계정 두 개와 한 계정을 사용하는 서로 다른 봇 사이에서 권한 없는 쿠키·화면·결과 공유 0건이다.
- [ ] 합성 인증 화면에서 소유자 이외 입력 0건, 인증 중 모델 전달과 화면 기록 0건이다. 취소·재연결 후 옛 제어권은 무효다.
- [ ] 재시작·만료·로그아웃·철회·키 저장소 장애 후 무단 복원 0건이다. 보호가 불가능하면 새 로그인을 안내한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_browser_handoff
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_browser_handoff`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2011](https://github.com/chonamdoo/agentflow-desk/issues/2011) [PA13 · 서버] 외부 변경을 미리보기·일회 승인·결과 확인으로 통제

상위 #1997 · 선행 작업 #2000 · #2004 · #2006

## 사용자에게 필요한 동작

계정 접근을 허용해도 외부 상태 변경은 매번 확인한다. 승인 대기와 이미 실행됐을 가능성이 있는 요청을 구분한다.

**기준 코드**　[connectors_runtime.rs:2597](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2597) · [connectors.rs:1014](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-db/src/connectors.rs#L1014) · [bot_approvals.rs:41](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/bot_approvals.rs#L41) · [CONTRACTS.md:1417](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/design/SPEC/CONTRACTS.md#L1417)

## 설계와 작업 범위

1. 기존 발송 승인과 사용 기록을 확장한다. 제안 → 승인 대기 → 한 실행이 승인 사용권 확보 → 성공·확정 실패·결과 미확인의 전이를 정의한다. 거부·만료·철회·긴급 중단을 모든 실행 진입점에서 검사한다.
2. 소유자·기기 권한·봇·대화·계정·작업·정규화된 전체 내용의 해시·권한 버전·만료·효과 ID를 묶는다. 텍스트 일부만 미리 보여 준 채 숨겨진 내용을 허용하지 않는다. 수정하면 이전 승인을 폐기한다.
3. 처리 권한 확보와 실제 외부 요청 사이에 재검사한다. 응답 유실 때 제공자의 결과 식별자로 조회하거나 미확인으로 유지한다. 자동 재시도하지 않는다. 발송·일정 등록만 명시적으로 등록하며 일반 웹 클릭으로 승인을 대신하지 않는다.

## 수락 기준

- [ ] 두 기기 동시 승인과 중복 요청에서 외부 변경은 최대 1회다. 읽기 전용 기기, 만료, 대상 변경, 긴급 중단은 0회다.
- [ ] 외부 성공 직후 서버 종료와 응답 유실을 재현한다. 재기동 후 확인 전 재실행 0회다. 승인 사용 검사를 제거한 변이는 실패한다.
- [ ] 감사 기록의 주체·일시·대상 참조·결과를 대조한다. 원문을 기록하지 않는다. 기존 발송 승인 회귀를 확인한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_action_approval
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_action_approval`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2012](https://github.com/chonamdoo/agentflow-desk/issues/2012) [PA14 · 서버] 일정 등록 전 대상·시간·참석자를 확인하고 한 번만 생성

상위 #1997 · 선행 작업 #2005 · #2011

## 사용자에게 필요한 동작

빈 시간을 고른 뒤 “이 시간에 일정을 넣어 줘”라고 요청하면 대상 달력과 등록 내용을 먼저 보여 준다.

**기준 코드**　[connectors_runtime.rs:1194](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L1194) · [schedule_calendar.rs:163](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/tests/schedule_calendar.rs#L163) · [connectors_runtime.rs:2597](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2597)

## 설계와 작업 범위

1. 조회와 별도로 일정 작성 권한을 요청한다. 대상 달력·제목·시작·종료·시간대·참석자·알림과 초대 발송 여부를 확정한다. 애매한 시각은 먼저 선택한다.
2. 등록 직전 같은 계정의 권한과 충돌을 다시 확인한다. 변경이 생기면 다시 확인받는다. 참석자 초대는 사용자가 미리보기에서 확인한 범위만 허용한다. 반복 일정·기존 일정 수정·삭제는 이 패키지에서 열지 않는다.
3. 외부 이벤트 참조와 승인 효과 ID를 연결한다. 조회로 확인할 수 없는 실패는 미확인 상태를 유지한다. 실제 생성 결과의 링크와 확정 시각을 보여 준다.

## 수락 기준

- [ ] 읽기 권한만 있거나 다른 캘린더·시각·참석자로 바뀌면 생성 0건이다. 승인 대기 중 시간 충돌도 재확인을 요구한다.
- [ ] 합성 제공자에서 승인한 일정 1건만 생성한다. 중복 클릭·통신 단절·재시작 후 추가 생성과 초대는 0건이다.
- [ ] 종일과 자정 경계, 모호한 현지 시각, 작성 동의 거절 뒤에도 기존 읽기 유지 여부를 확인한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_calendar_create
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_calendar_create`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2013](https://github.com/chonamdoo/agentflow-desk/issues/2013) [PA15 · 서버] Gmail·Slack 답장 초안과 확인 후 발송을 대화에 연결

상위 #1997 · 선행 작업 #2002 · #2007 · #2011

## 사용자에게 필요한 동작

사용자는 받은 메일이나 메시지에서 답장 초안을 만들고 수신자와 최종 본문을 검토한 뒤 전송한다.

**기준 코드**　[connectors_runtime.rs:1189](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L1189) · [connectors_runtime.rs:2597](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2597) · [connectors_runtime.rs:2406](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2406) · [CONTRACTS.md:2691](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/design/SPEC/CONTRACTS.md#L2691)

## 설계와 작업 범위

1. 초안은 로컬 대화에서 편집한다. 조회 권한만 있어도 초안을 작성할 수 있다. 실제 발송에는 별도 권한과 PA13 승인이 필요하다. §47의 추천 카드에서는 발송을 시작하지 않는다.
2. Gmail 계정과 받는 사람·참조 대상·제목·답장 대상, Slack 워크스페이스와 채널·스레드·발송 봇을 구분한다. 전체 답장·채널 확산·새 수신자를 자동 선택하지 않는다. 첨부는 미지원으로 명시한다.
3. 기존 send-request와 send-execute 동작을 검토해 동일 승인 경로로 수렴한다. 편집·계정 변경 시 카드와 승인을 재발급한다. 성공한 경우에만 외부 결과를 표시한다.

## 수락 기준

- [ ] 초안 작성·취소·수정 후 과거 승인 사용·외부 콘텐츠의 발송 지시에서 전송 0건이다.
- [ ] 합성 제공자에서 각 서비스별 승인한 대상과 내용만 1회 전달한다. 메시지 길이 초과나 계정 정지 때 조용히 일부만 보내지 않는다.
- [ ] 오프라인·상태 미확인·이중 승인 후 추가 전송 0건이다. 재접속 시 기존 결과를 조회한다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_reply_send
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_reply_send`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2014](https://github.com/chonamdoo/agentflow-desk/issues/2014) [PA16 · 서버] 연결한 기기에 한 번만 일정·연락처 조회를 요청하는 서버 경로

상위 #1997 · 선행 작업 #2000 · #2004

## 사용자에게 필요한 동작

서버에 연결하지 않은 휴대폰의 로컬 일정과 연락처는 사용자가 선택한 본인 기기에서만 요청마다 조회한다.

**기준 코드**　[AgentFlowApiService.kt:601](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt#L601) · [RepositoriesImpl.swift:1041](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift#L1041) · [CONTRACTS.md:2696](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/design/SPEC/CONTRACTS.md#L2696)

## 설계와 작업 범위

1. 기존 기기 연결과 권한 검사를 재사용한다. 기기 연결과 로컬 자료 동의를 분리한다. 소유자와 기기, 봇, 직접 대화, 조회 종류·범위, 일회 요청 ID, 기한과 권한 버전을 결합한다.
2. 사용자가 선택한 온라인 기기 한 대에만 전달한다. 일정은 지정 기간의 점유 구간, 연락처는 사용자가 고른 대상의 허용 필드만 반환한다. 전체 주소록과 일정 동기화, 백그라운드 수집, 자동 전송은 금지한다.
3. 수락·거부·시간 초과·오프라인·철회·기기 미지원 상태를 구분한다. 앱이 다시 연결돼도 만료된 조회를 자동 실행하지 않는다. 응답을 받은 뒤 권한 재검사를 거쳐 임시 요청을 폐기한다.

## 수락 기준

- [ ] 다른 소유자, 기기 ID 위조, 읽기 전용 기기, 중복 응답, 철회 후 지연 응답은 모두 거부한다.
- [ ] 기기 두 대 중 선택한 한 곳만 요청을 받는다. 거절·시간 초과를 빈 목록으로 답하지 않는다.
- [ ] 개인 원문이 작업 로그·알림 미리보기·복구용 스냅샷·그룹 기록에 0건이다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_device_query
sh tools/lint-diff.sh --staged
```

이 패키지에서 새 통합 시험 `personal_device_query`을 추가한다. 실행 시험 0건은 실패로 본다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2015](https://github.com/chonamdoo/agentflow-desk/issues/2015) [PA17 · Android] 기기 일정·선택 연락처 조회와 외부 작업 확인 화면

상위 #1997 · 선행 작업 #2010 · #2011 · #2014

## 사용자에게 필요한 동작

연결한 Android 기기에서 조회할 범위를 확인한다. 계정 연결 상태와 승인할 작업, 추가 인증이 필요한 사이트를 구별한다.

**기준 코드**　[AgentFlowApiService.kt:601](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt#L601) · [AgentFlowApiService.kt:571](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt#L571) · [AgentFlowApiService.kt:179](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/android/core/network/src/main/kotlin/com/agentflow/mobile/core/network/api/AgentFlowApiService.kt#L179)

## 설계와 작업 범위

1. 서버가 허용한 연결별 읽기·승인 상태를 보여 준다. 보기 전용과 권한 미확인 상태는 조작을 차단한다. 생체 확인이 필요한 기존 절차를 유지한다. 승인 직전 계정과 처리 상태를 재조회한다.
2. Android 일정 제공자에서 사용자가 승인한 기간과 캘린더의 시간 구간만 읽는다. 연락처는 시스템 선택기로 지정한 사람의 필요한 필드만 공유한다. 전체 열람 권한을 기본 요구하지 않는다.
3. 공유 직전 대상 봇과 전달할 필드를 보여 준다. 권한 철회·앱 전환·기기 연결 해제·시간 초과 후 늦은 응답을 폐기한다. 민감한 내용을 잠금 화면과 진단 자료에 남기지 않는다.
4. 웹 인증이 필요하면 서버의 인계 상태를 표시한다. 보호된 직접 인계를 지원하지 않는 기기는 소유자 화면에서 계속하도록 안내한다. 단순 재개 요청을 인증 성공으로 간주하지 않는다.

## 수락 기준

- [ ] OS 권한 거절·제한·허용 후 철회·대상 없음·오프라인을 구분한다. 사용자가 고르지 않은 연락처와 일정 제목 전송은 0건이다.
- [ ] 두 기기에서 같은 승인을 열고 한쪽에서 처리하면 다른 쪽은 결과만 갱신한다. 보기 전용 기기에서 승인·자료 공유 0건이다.
- [ ] Android 에뮬레이터 또는 시험 기기에 합성 데이터를 넣고 실제 앱과 서버로 조회 → 동의 → 결과 → 철회를 검증한다. OS 선택기·권한 창과 큰 글씨 화면을 포함한다.

## 수락 명령

```sh
python3 tools/dev-check.py android :app:testDebugUnitTest
sh tools/lint-diff.sh --staged
```

이 패키지에서 위 검증에 해당 시나리오를 추가한다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2016](https://github.com/chonamdoo/agentflow-desk/issues/2016) [PA18 · iOS] 기기 일정·선택 연락처 조회와 외부 작업 확인 화면

상위 #1997 · 선행 작업 #2010 · #2011 · #2014

## 사용자에게 필요한 동작

연결한 iOS 기기에서 조회할 범위를 확인한다. 계정 연결 상태와 승인할 작업, 추가 인증이 필요한 사이트를 구별한다.

**기준 코드**　[RepositoriesImpl.swift:1041](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift#L1041) · [RepositoriesImpl.swift:772](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift#L772) · [RepositoriesImpl.swift:1456](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift#L1456) · [RepositoriesImpl.swift:1503](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/mobile/ios/Packages/AgentFlowKit/Sources/AgentFlowData/RepositoriesImpl.swift#L1503)

## 설계와 작업 범위

1. 서버가 허용한 연결별 읽기·승인 상태를 보여 준다. 보기 전용과 권한 미확인 상태는 조작을 차단한다. 생체 확인이 필요한 기존 절차를 유지한다. 승인 직전 계정과 처리 상태를 재조회한다.
2. EventKit으로 승인된 캘린더와 기간의 시간 구간만 읽는다. 연락처는 시스템 선택기로 사용자가 고른 항목만 전달한다. 일부 접근과 거부를 구별한다. 기기 내 자료를 일괄 업로드하지 않는다.
3. 공유 직전 대상 봇과 전달할 필드를 보여 준다. 권한 철회·앱 전환·기기 연결 해제·시간 초과 후 늦은 응답을 폐기한다. 민감한 내용을 잠금 화면과 진단 자료에 남기지 않는다.
4. 웹 인증이 필요하면 서버의 인계 상태를 표시한다. 보호된 직접 인계를 지원하지 않는 기기는 소유자 화면에서 계속하도록 안내한다. 단순 재개 요청을 인증 성공으로 간주하지 않는다.

## 수락 기준

- [ ] OS 권한 거절·제한·허용 후 철회·대상 없음·오프라인을 구분한다. 사용자가 고르지 않은 연락처와 일정 제목 전송은 0건이다.
- [ ] 두 기기에서 같은 승인을 열고 한쪽에서 처리하면 다른 쪽은 결과만 갱신한다. 보기 전용 기기에서 승인·자료 공유 0건이다.
- [ ] iOS 시뮬레이터 또는 시험 기기에 합성 데이터를 넣고 실제 앱과 서버로 조회 → 동의 → 결과 → 철회를 검증한다. OS 선택기·권한 창과 큰 글씨 화면을 포함한다.

## 수락 명령

```sh
python3 tools/dev-check.py ios
sh tools/lint-diff.sh --staged
```

이 패키지에서 위 검증에 해당 시나리오를 추가한다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2017](https://github.com/chonamdoo/agentflow-desk/issues/2017) [PA19 · 서버] 단일 소유자 전용 서버의 상시 실행·중단·복구 검증

상위 #1997 · 선행 작업 #2001 · #2003 · #2010 · #2011

## 사용자에게 필요한 동작

개인 Mac이 절전 상태여도 별도 호스트를 선택한 사용자는 허용한 조회를 예약 실행할 수 있다. 사용자가 동일 작업을 두 곳에서 중복 실행하지 않게 한다.

**기준 코드**　[README.md:3](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/deploy/vm/README.md#L3) · [server.rs:613](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/server.rs#L613) · [vault.rs:17](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/vault.rs#L17) · [RESTORE-DRILL.md:33](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/deploy/vm/RESTORE-DRILL.md#L33) · [CONTRACTS.md:1426](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/design/SPEC/CONTRACTS.md#L1426)

## 설계와 작업 범위

1. 기존 단일 Linux 가상 서버의 배포·복구 절차를 활용한다. Mac과 서버 중 자동화 실행 호스트를 하나로 고정한다. 전환 중 기존 실행과 미확인 효과를 먼저 대조한다. 다중 고객 공유 배포는 열지 않는다.
2. 서비스 기동 시 브라우저 가용성, 운영체제 키 저장소, 통신 범위, 저장 볼륨과 권한을 확인한다. 보호할 수 없는 기능만 닫는다. Mac 인증값 복사와 평문 환경변수 대체는 금지한다.
3. 서버에서 승인된 읽기만 정기 실행한다. 인증 요청은 소유자에게 인계하고 만료 시 종료한다. 저장 공간 부족·절전·재부팅 후 놓친 실행의 처리 방침과 긴급 중단·롤백 절차를 문서화한다.
4. 백업 복원 시 자동화를 일시정지한다. 이전 세션·철회된 토큰·미사용 승인을 복원하지 않는다. 외부 요청 결과를 대조하고 소유자가 확인한 작업만 다시 시작한다.

## 수락 기준

- [ ] 격리된 Linux 시험 환경에서 시작·재시작·키 저장소 잠김·Chrome 누락·연결 장애를 재현한다. 사용할 수 없는 기능은 사유와 함께 닫힌다.
- [ ] Mac과 전용 서버 전환 중 같은 읽기가 두 번 실행되지 않는다. 복구 후 승인 없는 외부 변경 0건과 철회된 연결 재사용 0건을 확인한다.
- [ ] 운영 절차에 배포 전제·상시 비용 항목·상태 관찰·데이터 삭제·복구 소요 시간을 남긴다. 정적 검사와 실제 복구 실측을 구별한다.

## 수락 명령

```sh
bash deploy/vm/test-static.sh
bash deploy/vm/test-bk1.sh
python3 tools/dev-check.py server -p af-desk-server --test personal_host_recovery
sh tools/lint-diff.sh --staged
```

이 패키지에서 위 검증에 해당 시나리오를 추가한다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.

---

# [#2018](https://github.com/chonamdoo/agentflow-desk/issues/2018) [PA20 · 공통] 개인 비서 전체 여정·중복 실행·철회 회귀 검증

상위 #1997 · 선행 작업 #2006 · #2008 · #2012 · #2013 · #2015 · #2016 · #2017

## 사용자에게 필요한 동작

사용자가 웹·Mac·Android·iOS에서 같은 계정과 작업 상태를 확인할 수 있어야 한다. 지원하지 않는 조합은 이유를 표시한다.

**기준 코드**　[bot_workflows.rs:822](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-db/src/bot_workflows.rs#L822) · [connectors_runtime.rs:2597](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs#L2597) · [REVIEW.md:127](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/REVIEW.md#L127) · [REVIEW.md:139](https://github.com/chonamdoo/agentflow-desk/blob/e92a3701655e943fa018e18c849600705bb1c70f/REVIEW.md#L139)

## 설계와 작업 범위

1. 각 하위 작업이 병합될 때마다 단계별 증거를 누적한다. 마지막에는 동일 커밋과 격리된 실제 서버에서 전체 흐름을 대조한다. 외부 서비스와 외부 CLI는 합성 자료로 대체한다. 자체 서버와 앱을 모의한 결과만으로 종료하지 않는다.
2. 최초 연결 → 한 시간 빈 구간 찾기 → 메일·메신저 요약 → 워크플로 재사용 → 일정 등록과 답장 검토 → 거부·편집·승인 → 결과 조회 → 철회를 검증한다. 웹 직접 인증과 기기 선택 조회도 포함한다.
3. 중간에 권한 철회·기기 전환·중복 승인·네트워크 단절·앱 종료·서버 복원·기능 끄기를 각각 주입한다. 합성 표식으로 화면·로그·백업·다른 사용자의 결과 누출을 검사한다.
4. 서버 기능 표지별 출시·되돌리기 순서와 실제 증거 링크를 #1997에 정리한다. 검증할 수 없는 공급자·기기 조합은 미확인으로 유지한다. 검증용 도구는 코어와 분리하고 제거 조건을 남긴다.

## 수락 기준

- [ ] 실제 클라이언트별 성공·거부·복구 경로와 요청 수, 결과 건수, 서버 권한 결정을 대조한다. 중복 변경·무단 조회·인증값 유출은 각 0건이다.
- [ ] 권한 버전, 승인 내용 결합, 중복 처리 방지 장치를 각각 제거한 대조군에서 대응 시험이 실패한다. 기존 21개 시험도 재실행한다.
- [ ] PR에 재현 명령, 대상 커밋, 실서버와 클라이언트 증거, 수정 전후 결과, 롤백 결과, 미확인 항목을 남긴다. 자동 시험 중 실제 발송이나 유료 모델 호출은 0건이다.

## 수락 명령

```sh
python3 tools/dev-check.py server -p af-desk-server --test personal_assistant_e2e --test channels_connectors_p3_e2e --test browser_live_e2e --test browser_core_w14 --test bot_approvals_g10_e2e --test vault_crypto_opt_a
pnpm --dir app run e2e
sh tools/lint-diff.sh --staged
```

이 패키지에서 위 검증에 해당 시나리오를 추가한다. 사용자 동작이 달라지면 격리된 실제 `af-desk-server`와 실제 클라이언트로 해당 여정을 검증한다. 외부 서비스·외부 CLI만 합성 응답을 쓴다. PR에 실패 재현, 수정 후 출력, 미검증 범위를 남긴다. 개인 원문과 인증 정보는 제외한다.
