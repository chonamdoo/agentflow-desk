<!-- model: claude-fable-5-2 (high) · 2026-11-26 · 입력: 이슈 #135 본문과 댓글 3개, 이슈 #67(UD7), 시안 design/SPEC/notes/cloud-desk-fable52.md, 교차검증 design/SPEC/notes/cloud-desk-gap-review-astra62.md(22건 + 누락 7 + 잘라낼 것 3), 이 문서의 검토 design/SPEC/notes/cloud-desk-final-review-opus55.md(17건), AGENTS.md, design/SPEC/{IMPLEMENTER-GUIDE.md,CONTRACTS.md,M0.md,M1.md,M4.md}, design/DESIGN.md, design/model/{abort_model.py,gates_model.py,README.md,output.txt,gates_output.txt}, app/docs/{remote-access.md,remote-runners.md}, app/apps/server/src/{server.ts,server-network.ts,security.ts,afdesk-flags.ts,paths.ts,af/*,network/*,runner/*,routes/*,qa-evidence/store.ts,push/push-dispatcher.ts,bots/backup/backup-restore.ts,bots/p45-wiring/{adapters.ts,run-driver.ts},services/sessions/{lifecycle.ts,unwatched-approvals.ts,generated-images.ts},services/projects/redetector.ts,services/usage/usage-service.ts,services/search/backfill.ts,execution/sandboxes.ts,extensions/host.ts}, app/packages/{contracts,providers}/src, app/apps/{desktop,cli,web}의 설정과 진입 코드, app/vitest.config.ts와 설치된 vitest의 JSON 리포터 소스, app/scripts/lint-af-boundaries.{mjs,test.mjs}, mobile/{ios,android}의 QA 조회 코드와 빌드 설정, core 저장소(agentflow-core, 로컬 4f9bf4e5)의 af-cli/src/{principal.rs,board.rs,host.rs,lifecycle.rs,registry.rs,publish.rs,scope.rs,control.rs,reconcile.rs,doctor.rs}·af-sandbox/src/cgroup.rs·af-install/src/state_root.rs·assets/systemd/afdesk-root.service, app-qa 저장소(86d5685). 기준 커밋: Desk 266d97ae. Opus 검토를 반영하며 다시 읽은 곳(§0의 둘째 표, §6.3, §7.4, §11)은 Desk d7186524. 계산: 모델 12·13을 저장소 밖(/tmp)에서 abort_model.py의 탐색기로 돌림(부록 A·B. 모델 13은 Opus D1을 반영해 고친 뒤 다시 돌림), 모델 12를 abort_model.py의 사본에 합쳐 돌려 기존 출력이 그대로임을 확인(부록 A), AWS 공개 요금표 산수. 하지 않은 것: 제품 코드 구현, 빌드·테스트·lint, 수락 명령과 `vt`·`ct` 틀의 실행, 유료 모델 호출, AWS·Tailscale 계정 조작, VM·Lima·systemd 기동, 기기·에뮬레이터 실행, app-qa 실행, af 실행, GitHub CI, 비밀 파일 열람, 이 파일 밖의 수정(시안·검증문·검토문·CONTRACTS.md·DESIGN.md·모델 파일 포함), git 상태 변경. -->

# 클라우드 VM에서 Desk 돌리기와 모바일 QA 분리 — 최종 설계 (#135)

이 문서 하나로 읽혀요. 시안과 검증문을 안 봐도 돼요. 이 문서대로 하위 이슈(§11)를 끝내고 §11.4의 증거가 모이면 #135를 닫아요.

근거 표시는 세 가지예요.

- `경로:줄` — 직접 읽은 곳이에요. core는 `agentflow-core` 저장소(로컬 4f9bf4e5), app-qa는 86d5685예요.
- `[추정]` — 읽거나 돌려서 확인하지 못한 것이에요. 전부 §11의 수락 항목으로 걸었어요.
- "확인 안 함" — 외부 사실인데 1차 자료를 가져오지 않은 것이에요.

## 0. 검증 반영표

Astra 6.2의 22건을 코드에서 하나씩 다시 확인했어요. 19건 수용, 3건 부분 수용(09, 11, 17), 전면 반박 0건이에요.

| ID | 판정 | 다시 확인한 근거 | 반영 위치 |
|---|---|---|---|
| 01 | 수용 | 종료 코드 4에 `pending: intent_durability`가 들어요(`CONTRACTS.md:114,493`). 보드의 `intent_pending`은 끝난 뒤 거짓이에요(core `board.rs:746`). `card_state`는 core의 순수 함수예요(`CONTRACTS.md:604-614`) | §6.2. 카드는 `card_state` 그대로, 띠는 "응답·효력·내구 접수"를 가름 |
| 02 | 수용 | `af abort --origin`은 "가장 최근 `start.requested`"를 찾아요(`CONTRACTS.md:213`). Desk의 abort에는 `card` 형태가 있어요(`app/apps/server/src/af/control-bridge.ts:84-90`) | §4.3, §6.2. 대상을 `run`이나 `request_id`로 고정. 모델 12의 R8 |
| 03 | 수용 | 시안 모델에서 `요청 도착 → 기한 만료 → 표지 없음 → 미접수`가 실제로 나와요. #135 본문도 `abort_model.py`에 더하라고 했어요(착수 순서 3) | §6.2, 부록 A. "미접수(확인됨)" 상태를 없앰. 모델 12를 `abort_model.py`에 둠 |
| 04 | 수용 | 시안의 `MAXGEN`이 다음 claim과 Q4를 함께 껐어요. RPC마다 서버 기록과 응답 수신이 한 전이였어요 | §8.6, 부록 B. 세대 상한 제거, RPC를 기록·응답·저널·기기 시작으로 가름 |
| 05 | 수용 | run 원장은 `<common>/agent-flow/runs/<run>/ledger.jsonl`이고 제어 원장이 둘 더 있어요(`CONTRACTS.md:59-63`). §26.4의 Desk 백업은 `VACUUM INTO` 방식이에요(`CONTRACTS.md:1162`) | §7.1–7.3. 복구 목록, EBS 사본과 Desk 백업의 구분, `adopt`의 잠금·스테이징·원자 교체 |
| 06 | 수용 | `af.start()`는 host와 projector만 켜요(`server-wiring.ts:316-321`). 붙이기·큐 루프는 `server.ts:652` → `runtime.ts:89-95`, 러너는 `server.ts:650`, 봇 복구·자동 재시도·드라이버는 `server.ts:328,448,452`예요. `af host id`는 파일을 만들 수 있어요(core `host.rs:153-182`) | §7.4. 격리는 데이터 볼륨 읽기 전용 마운트 + 서버 미기동. 결속은 볼륨 id. 시작점 전부를 표로 |
| 07 | 수용 | loopback 인증은 설치 토큰 그 자체를 쿠키로 써요(`security.ts:262-284`). 기존 attach는 `version`이 필요해요(`connection.ts:23-28`) | §3.3, §4.4. 설치 토큰은 VM을 떠나지 않음. 전용 진입 + 일회용 코드 → 기기 세션. Electron은 af를 부르지 않음 |
| 08 | 수용 | `af scope exec`는 자식의 종료 코드를 그대로 내요(`CONTRACTS.md:166`). 주체 판정에 `session_host()`가 있어요(core `principal.rs:710-721`). 대상 지정은 `--project`예요(`CONTRACTS.md:1083-1085`) | §4.1–4.2. `exec`가 아니라 자식으로 띄움, 동사 허용 목록, 로컬 주체를 먼저 판정 |
| 09 | 부분 수용 | #135의 D3 제목이 "T9·G9 해제"예요. `/mcp`는 공개 경로이면서 loopback 전용이에요(`server-network.ts:81-82`). 그래서 주 리스너로 포워드하면 Mac에서 닿아요 | §3. D3를 **G9 부분 개정**으로 승인받음. 진입별 접근표. `/mcp`는 attach 진입에서 404. **수용하지 않은 부분:** 비밀번호 방식 유지. 이유는 §3.5 |
| 10 | 수용 | 플래그는 허용만 해요(`tailscale-mobile.ts:208,315-318`). 정상 종료가 Serve를 꺼요(`:750-756`). 켜는 것은 로컬 조작이에요(`routes/network.ts:380`) | §3.4, §6.1. 모드별 Serve 재설정, sshd·tailscaled·무응답·재부팅 각각, 기대 소켓 목록 |
| 11 | 부분 수용 | §9.2 A안은 "작업마다 중개"이고 홈 러너에는 자격을 보내지 않아요(`remote-runners.md:282-293`). `af publish`가 `gh pr create`를 불러요(core `publish.rs:1454-1458`). 환경 필터가 `_KEY`·`_TOKEN`을 걸러요(`agent-env.ts:102-117`) | §5.2–5.4. Git 자격은 `publish` 한 호출에만 주입. 러너는 별도 유닛. **범위에서 뺀 부분:** 프로바이더 키와 리뷰어 자격을 워커에 넘기는 **설계와 배선**, 유료 run(EV-5)은 #135 밖(후속 AUTH-1). 이 축소는 사람의 승인이 필요해요(§12의 7번) |
| 12 | 수용 | M7의 검증 VM은 "원장은 VM 밖, VM은 지워도 된다, 취소는 호스트에서"예요(`DESIGN.md:262`). K16은 "일반 사용자의 등급 A"예요(`DESIGN.md:1376`) | §1 D5. "상시 운영 VM"을 새 항목으로 승인받음. M7 두 줄은 그대로. K16은 맨 앞의 사전 확인(PF-0) |
| 13 | 수용 | `RunSummary`에 커밋·바이너리 결속이 없어요(app-qa `src/report/types.ts:79-93`). app-qa는 설치된 앱을 패키지 이름으로 몰 뿐이에요(app-qa `README.md:33-34`) | §8.3–8.4. 카드 + core run id + 커밋, 빌드 기록, 설치본 해시 대조 |
| 14 | 수용 | 교환 경로는 `/api/auth/pair/exchange`예요(`routes/api.ts:489`, `routes/network.ts:496`). 기존 판정은 `mobile:readonly`가 아니면 소유자로 봐요(`routes/harness-progress.ts:31-40`) | §8.5. 노드 id는 세션에서만. 모르는 범위는 거절. 음성 대조군 |
| 15 | 수용 | `RunStore`는 `ensureDir`이라 기존 디렉터리를 거부하지 않아요(app-qa `src/runner/store.ts:16-17`) | §8.6. 만료는 서버의 단조 시계, 노드 저널의 배타 예약, 자식 종료 뒤 ack, 플랫폼별 작업 |
| 16 | 수용 | 검증은 루트가 있고 배열이 비지 않을 때만 돌고 실패는 400이에요(`qa-evidence/store.ts:51-56`) | §8.7. 업로드 절차, 한도, `ENOSPC`, 상태별 증거 요건 |
| 17 | 부분 수용 | 폰은 네이티브 앱이에요. Tailscale 진입은 bearer 세션만 받아요(`security.ts:380-384`). 푸시는 `bot.approval_created`만 봐요(`push/push-dispatcher.ts:37-39`) | §8.8, §11. `mobile/ios`·`mobile/android` 패키지를 더함. **뒤로 미룬 부분:** 봇으로 결과 돌려주기는 P0 뒤 |
| 18 | 수용 | 러너는 서버 환경을 물려받은 detached 자식이에요(`runner/launcher.ts:53-63`). `AccuracySec`의 기본값은 1분이에요(부록 C) | §6.3, §11.3. Desk 없이 자연 완료, 접수 전·후 단절, 타이머만 끈 대조군, 러너 별도 유닛 |
| 19 | 수용 | `--all`은 `--board`나 `--watch --events`와만 돼요(core `lifecycle.rs:3452-3454`). 웹 시험은 `test/**`예요(`app/apps/web/vitest.config.ts:8`). lint의 허용 파일은 호출기 하나뿐이에요(`lint-af-boundaries.mjs:33`) | §11.2. 명령을 실제 파서와 설정에 맞춤. 시험마다 "끄면 실패" |
| 20 | 수용 | CI 금지와 사전 검사 명령이 `AGENTS.md:11-14`에 있어요 | §11.1–11.2. 백업 담당 BK-1, 의존 그래프, PR 전 사전 검사, SHA 고정 |
| 21 | 수용 | 증분 스냅숏은 바뀐 블록만큼 과금돼요(부록 C) | §5.5. 스냅숏 비용을 식으로. 월 합계를 상한이라 부르지 않음 |
| 22 | 수용 | 프로젝트 id는 common dir의 정규 경로 해시예요(core `registry.rs:298-306`). 역할 플래그 `orchestrator`는 기본 `true`예요(`afdesk-flags.ts:38-40`). 읽기 전용 폰에는 예외가 있어요(`security.ts:174-194`) | 해당 문장을 전부 고침(§2, §3.1, §8.5, §8.9) |

**누락된 하위 이슈 7건**: 전부 수용했어요. 1 → QA-0과 §8.9(탭·입력 회귀의 분리), 2 → EV-1, 3 → EV-3, 4 → EV-4, 5 → §8.9와 QA-7(전용 계정 검사)과 EV-2(실기기 수동 증거), 6 → 부록 A·B의 변이별 기대 성질, 7 → §8.2.

**잘라낼 것 3건**: 전부 반영했어요. (가) 유료 실모델 run은 #135를 닫는 조건이 아니에요. (나) P0에는 임대·claim·heartbeat가 없어요. (다) "홈 전체 검색"과 "고정 포트"는 보안 증거가 아니에요. 합성 토큰을 넣은 격리 프로필과 접속 대상의 신원 확인으로 바꿨어요.

### Opus 5.5 검토 반영

Opus 5.5의 검토(`design/SPEC/notes/cloud-desk-final-review-opus55.md`, 판정 "수정 후 게시") 17건을 코드에서 다시 확인했어요. 17건 모두 수용했어요. 줄 번호는 Desk d7186524, core 4f9bf4e5 기준이에요.

| ID | 판정 | 다시 확인한 근거 | 고친 곳 |
|---|---|---|---|
| A1 | 수용 | `SessionLifecycle.start()`가 `scheduleDrain()`을 부르고 `drainQueue()`가 `sessions.startQueued()`를 불러요(`app/apps/server/src/services/sessions/lifecycle.ts:62-91`) | §7.4. lifecycle을 "막음"으로. 표를 줄 단위로. `boot-hold`의 기본을 "막음"으로 뒤집음. CD-3에 대기 세션 미시작 시험 |
| A2 | 수용 | `server.ts:325,392-420,426,431-440,444,446,627-629,633,644-647,655`에 표에 없던 시작점이 있어요 | §7.4의 표(기동 때 부르는 것 전부). 재개는 서버 재시작. CD-3에 줄마다의 시험과 "켬 목록과 정확히 같음" 검사 |
| A3 | 수용 | core는 위임된 뿌리를 `user@<uid>.service` 아래의 `afdesk-root.service/afdesk`로만 받아요(core `af-sandbox/src/cgroup.rs:2648-2685`). 그 유닛은 `af scope init --delegate`가 사용자 유닛으로 깔아요(core `af-cli/src/scope.rs:4786-4872`) | §6.3. 서버·러너·상시 타이머는 afdesk의 **user 유닛**(linger), 부팅 가드만 시스템 유닛. PF-0과 CD-2는 user 유닛 안과 SSH 세션 양쪽에서 `af doctor`를 봄. §5.2의 자격 파일도 그에 맞춰 고침 |
| A4 | 수용 | 홈이 `/data` 아래면 `authorized_keys`가 스냅숏에 들어요 | §7.1. 홈은 루트 볼륨. 공개키 목록은 root 소유의 `/etc/ssh/authorized_keys.d/afdesk`(§3.3) |
| B1 | 수용 | 루트 설정이 `passWithNoTests: true`예요(`app/vitest.config.ts:269`) | §11의 `vt`·`ct` 틀. 틀린 문장 삭제. 모든 수락 명령이 고른 시험의 수를 단언 |
| B2 | 수용 | 그 시험 파일은 vitest예요(`app/scripts/lint-af-boundaries.test.mjs:5`). vitest의 `scripts` 프로젝트가 돌려요(`app/vitest.config.ts:153`). `src/qa`를 막는 규칙은 지금 없어요 | 새 패키지 LN-1(규칙과 위반 fixture). §8.5의 sha는 투영에서 |
| B3 | 수용 | `gh api`나 `git diff`가 실패하면 출력이 비어 검사가 통과해요 | §11의 사전 검사와 DS-0의 넷째 명령을 "먼저 받고, 실패면 1"로 |
| B4 | 수용 | `mobile/android/gradlew`, 모듈 `:core:model`·`:data`(`mobile/android/settings.gradle.kts`), `mobile/ios/Packages/AgentFlowKit`(XCTest, macOS 14 지원)이 있어요 | QA-4·QA-5의 명령을 확정 |
| B5 | 수용 | 가짜 `ssh`가 인자를 그대로 `exec`하면 원격 셸의 해석이 빠져요 | CD-1. 가짜 `ssh`는 받은 명령을 한 문자열로 `sh -c`에. 실제 sshd는 EV-1 |
| B6 | 수용 | `AF_TEST_DISABLE`의 주체 이름(`CONTRACTS.md:703`), 장애점 `abort.intent_synced`(`CONTRACTS.md:493`) | EV-1의 명령을 확정값으로 |
| C1 | 수용 | 이슈 댓글 3의 작업 순서 2(탭·입력은 Jev 게이트를 풀지 않고 분리), 댓글 2의 마지막 체크박스(생체·PIN·실제 푸시) | §8.9, QA-0, QA-7, EV-2 |
| C2 | 수용 | 미룬 것에 자격 전달의 설계도 들어 있었어요 | §0의 11번 줄, §5.1, §12의 7번(범위 축소 승인) |
| C3 | 수용 | 인터럽트는 130이에요(core `af-cli/src/scope.rs:7873,7887`, `lifecycle.rs:744`) | §4.1 |
| C4 | 수용 | CD-7의 모드 배너는 CD-3의 호스트 모드가 있어야 해요 | §11.1의 간선 |
| D1 | 수용 | 옛 변이는 상태를 바꾸지 않고 위반 문자열을 바로 냈어요 | 부록 B. 그림자 변수 `res0`과 상태 술어. 다시 돌림: `qa_overwrite`는 274 상태·888 전이에서 Q2. 설계의 수치는 그대로(202·632) |
| D2 | 수용 | `remote_no_vm_timer`의 반례는 전원 장애 없이 나와요 | §6.3과 EV-1을 모델에 맞춤. 모델 12는 그대로 |
| D3 | 수용 | `abort_model.py`는 `sys.exit(main())`으로 끝나요(`design/model/abort_model.py:979-980`) | 부록 A의 넣는 절차. `/tmp`에서 실제로 합쳐 돌려 확인 |

## 1. 결론

**구조 A로 가요.** Linux VM 한 대에 core `af`, 원장, 저장소, Desk 서버, 러너, 프로바이더 CLI를 모두 두고, Mac은 화면을 붙이는 클라이언트이자 모바일 QA만 하는 노드로 남겨요. Desk 서버는 VM 안에서도 `127.0.0.1`에만 묶여요.

| # | 결정 필요 항목 | 결정 | 이유 |
|---|---|---|---|
| D1 | 구조 | **A: VM 한 대에 전부.** | "저장소마다 상태 뿌리 하나"(P5, `CONTRACTS.md` §7.5)와 "코어는 af 하나"를 그대로 지켜요. 원장과 워커가 같은 기계라서 중단 절차(§6.4)에 네트워크 분리가 들어오지 않아요. 끊겨서 깨지는 것은 화면이 **아는 것**뿐이에요 |
| D2 | 인증(UD2 재결정) | **VM의 워커는 API 키.** 구독 토큰은 사람이 약관을 확인한 뒤의 선택지. 인증 파일 복사는 금지. 키 배선과 첫 유료 run은 #135 밖(AUTH-1)이에요 | UD2 원문이 "무인·원격·공유 실행이 필요해지면 API 키(종량제)나 Codex 프로바이더로 바꾼다"예요(`DESIGN.md:201`). 비용 천장(`DESIGN.md:265`)이 아직 없어요 |
| D3 | 원격 접속(T9·G9 해제) | **G9를 부분 개정해요(승인 필요).** 바인딩 규칙(`127.0.0.1`만)은 유지. `remoteAccess`(LAN 비밀번호 방식)는 계속 끔. 헤드리스 호스트에서만 tailnet 안의 두 길을 켜요: SSH 포워드(데스크톱·터미널)와 Tailscale Serve(폰·QA 노드). Funnel과 공인 인바운드는 없어요 | G9는 "끈다. 127.0.0.1에만 바인딩한다"예요(`DESIGN.md:1221`). `tailscaleMobile`을 켜는 것은 그 "끈다"를 바꾸는 일이라 각주가 아니라 개정이에요. `remoteAccess` 플래그는 `0.0.0.0` 바인딩의 전제 조건이고(`network/access.ts:52-59`. 스위치와 비밀번호도 있어야 해요), 채널 게이트웨이의 바인딩(`channels/gateway.ts:190-192`)과 control bridge의 기능 검사(`af/control-bridge.ts:433-441`)도 같은 플래그를 봐요 |
| D4 | 어디서 | **리허설은 로컬 Lima(vz), 운영은 AWS 서울 EC2 Ubuntu 24.04 VM 한 대.** 컨테이너는 쓰지 않아요 | "컨테이너보다 VM을 먼저 한다"(`DESIGN.md:266`). Apple Silicon의 Lima 게스트와 Graviton 인스턴스는 둘 다 arm64예요 |
| D5 | 순서 | **M7의 줄을 당기지 않아요. "상시 운영 VM(헤드리스 호스트)"을 새 항목으로 승인받아요.** M7의 "VM 검증 환경"과 "원격 러너" 두 줄은 조건까지 그대로 둬요 | M7의 검증 VM은 원장이 VM 밖에 있고 VM을 지워도 되는 **일회용**이에요(`DESIGN.md:262`). 이 설계의 VM은 원장을 가진 **영구** 기계라 다른 물건이에요. 새 항목의 착수 조건은 둘이에요: UD2 재결정(이 문서 §5)과 일반 사용자의 등급 A(K16). K16의 코드는 core에 있어요(`af scope init --delegate`, core `af-cli/src/scope.rs:4786-4872`, `assets/systemd/afdesk-root.service`, `tests/afdesk/test_delegate.py`). 이 VM의 배치(§6.3)에서 실제로 등급 A가 나오는지는 구현 전에 PF-0에서 확인하고, 안 나오면 멈추고 물어요. **root로 돌리지 않아요** |

이 문서가 새로 만드는 것이에요.

1. core의 `af --remote <별칭> <argv…>` (§4)
2. 서버의 헤드리스 호스트 모드: 전용 attach 진입, 기기 세션, 부팅 가드, Serve 자동 복구 (§3, §7.4)
3. VM의 유닛들: afdesk 사용자 매니저의 user 유닛 셋(서버, **별도 유닛인 러너**, 상시 조정 타이머)과 시스템 유닛인 부팅 가드 (§6.3, §7.4)
4. 데스크톱의 "원격 서버에 붙기"와 화면의 요청 띠 (§4.4, §6.2)
5. Desk DB의 `qa_*` 표, QA 요청·승인·실행·결과, Mac의 QA 노드 (§8)
6. 모델 둘. 모델 12(원격 표면)는 4,588 상태에서 반례 0, 변이 10/10. 모델 13(QA 임대)은 202 상태에서 반례 0, 변이 9/9. 변이마다 깨져야 할 성질을 지정해 확인했어요 (부록 A·B)

`af`의 중단 절차(§5, §6)와 `abort_model.py`의 모델 1–4의 전이는 **바꾸지 않아요.**

## 2. 목표 구조

```mermaid
flowchart LR
  subgraph TN["tailnet (사설. 공인 인바운드 0)"]
    subgraph MAC["Mac — 클라이언트 + 모바일 QA 노드"]
      APP["데스크톱 앱<br/>원격 서버에 붙기"]
      TERM["터미널<br/>af --remote vm …"]
      NODE["codeden qa-node<br/>(전용 macOS 계정)"]
      APPQA["app-qa CLI"]
      DEV["Android AVD · iOS Simulator"]
      NODE --> APPQA --> DEV
    end
    PHONE["폰 네이티브 앱 (LTE)"]
    subgraph VM["Linux VM (EC2 또는 Lima) — core가 도는 곳"]
      SSHD["sshd<br/>(방화벽: tailscale0 만)"]
      TSS["tailscale serve :443"]
      subgraph LO["127.0.0.1 만"]
        MAIN["주 리스너 :4317<br/>설치 토큰, /mcp"]
        ATT["attach 리스너 :4327<br/>기기 세션만, /mcp 404"]
        TSL["tailscale-remote 리스너<br/>모바일 세션 · qa:node 세션"]
      end
      SRV["Desk 서버 유닛<br/>(Git 자격은 메모리에만)"]
      RUN["러너 유닛 (자격 없음)"]
      AF["af (유일한 core)"]
      TMR["상시 조정 타이머<br/>af reconcile --all --timeout 5"]
      BG["부팅 가드"]
      subgraph DATA["데이터 볼륨 /data (암호화 EBS)"]
        LED["저장소 · run 원장 · 제어 원장<br/>af 상태 뿌리"]
        DB["Desk home<br/>agentflow.db · qa-evidence"]
      end
      MAIN --- SRV
      ATT --- SRV
      TSL --- SRV
      SRV -->|"단일 호출기"| AF
      SRV --- RUN
      RUN -->|"af scope exec"| W["워커 (claude / codex CLI)"]
      AF --> LED
      TMR --> AF
      SRV --> DB
      TSS --> TSL
      BG -.->|"모드"| SRV
    end
    APP -->|"ssh -L (포워드 전용 키)"| SSHD
    TERM -->|"ssh (argv 그대로)"| SSHD
    SSHD --> ATT
    SSHD --> AF
    PHONE -->|HTTPS| TSS
    NODE -->|"HTTPS, 나가는 연결만"| TSS
  end
  W -->|아웃바운드| API["모델 API"]
  AF -->|"publish: push, gh pr create"| GH["GitHub"]
  NODE -->|"git fetch (읽기 전용)"| GH
```

| 기계 | 가진 것 | 없는 것 |
|---|---|---|
| VM | af, 원장 전부, 저장소·worktree, af 상태 뿌리, Desk 서버·DB, 러너, 프로바이더 CLI, GitHub 쓰기 자격(서버 메모리) | 모바일 기기, 서명 키, 스토어 자격 |
| Mac | 화면(Electron), `af --remote`, QA 노드, app-qa, AVD·Simulator, 후보 커밋의 읽기 전용 체크아웃 | 원장, VM의 설치 토큰, 모델 키, VM의 GitHub 쓰기 자격, VM이 들어올 수 있는 포트 |
| 폰 | 페어링 세션(`mobile:standard` 또는 `mobile:readonly`) | 프로젝트 추가·제거·설치(`security.ts:22-26`), 파일·비밀·네트워크 설정(`security.ts:143-172`) |

Mac이 꺼져도 VM의 워커는 계속 돌고, 폰으로 조회·접수가 돼요. 모바일 QA만 "대기"로 쌓여요.

**기존 Mac의 run은 옮기지 않아요.** 프로젝트 id는 git common 디렉터리의 정규 경로에서 계산되므로(core `registry.rs:298-306`) 경로가 바뀌면 id가 바뀌어요. 옮긴 저장소를 다시 묶는 계약(`af project add --rebind`, `CONTRACTS.md:1077,1092`)은 있지만, 도는 run을 기계 사이로 옮기는 일은 이 설계의 범위가 아니에요. Mac의 run은 Mac에서 끝내거나 취소하고, VM에는 새로 clone해서 등록해요.

## 3. 원격 접근 — G9의 부분 개정

### 3.1 바뀌지 않는 것

| 규칙 | 코드 | VM에서 |
|---|---|---|
| 서버는 loopback에만 | `BindHost`는 `"127.0.0.1" \| "0.0.0.0"`(`network/listener.ts:7`). `remoteAccess`가 꺼져 있으면 `assertHostAllowed`가 던져요(`listener.ts:30-34`) | 그대로. `remoteAccess`는 `false` |
| 기능 플래그 기본값 | `AfdeskFlags`는 전부 `false`(`afdesk-flags.ts:28-36`). 역할 플래그 `orchestrator`만 기본 `true`예요(`:38-40`) | `tailscaleMobile`과 새 `headlessHost`만 켜요. `automations`·`factory`는 끔 |
| `/mcp`는 VM 밖에서 안 보임 | loopback 전용 경로(`server-network.ts:81-82`) | 주 리스너에서만. attach 진입과 tailnet 진입에서는 404 |
| 러너는 loopback | `ws://127.0.0.1:${lock.port}/runner`(`runner/transport-loopback.ts:94`) | 그대로 |
| 피어 주소는 소켓에서만 | `security.ts:100-107`. 금지 헤더는 `:13-20` | 그대로 |

### 3.2 진입 넷과 접근표

지금 진입 종류는 `local`과 `tailscale-remote` 둘이에요(`network/ingress.ts`, `new HttpListener(…, false, "tailscale-remote")`는 `network/tailscale-mobile.ts:237`). 여기에 **`ssh-attach`** 하나를 같은 방식으로 더해요. `headlessHost`일 때만 열려요.

| 진입 | 바인딩 | 누가 | 인증 | 되는 것 | 안 되는 것 |
|---|---|---|---|---|---|
| `local` (주 리스너) | `127.0.0.1:4317` | VM 안의 프로세스(CLI, 러너의 MCP) | 설치 토큰(`security.ts:262-284`) | 전부 | — |
| `ssh-attach` (새로) | `127.0.0.1:4327` | SSH 포워드로 들어온 데스크톱 | **기기 세션 쿠키**(범위 `desktop:attach`). 설치 토큰은 **거절** | 웹 UI, API, 이벤트 WebSocket, Tailscale 진입 켜기와 페어링 | `/mcp`, 러너, `/api/shutdown`, `/api/secrets`, LAN 접속 설정(`PUT /api/network`, 비밀번호), `/api/files`·`/api/directories`(VM의 파일을 Mac에서 고르는 길은 프로젝트 추가의 경로 입력 하나뿐) |
| `tailscale-remote` + 모바일 세션 | `127.0.0.1:임시포트` ← `tailscale serve` | 폰 네이티브 앱 | bearer 세션, `Host`가 세션의 `boundHost`와 같아야 함(`tailscale-mobile.ts:667-684`) | 지금 그대로 + QA 요청 조회·승인(§8.5) | 지금의 거절 목록(`security.ts:143-172`) + `/api/qa-node/*` |
| `tailscale-remote` + `qa:node` 세션 (새로) | 같은 리스너 | Mac의 QA 노드 | bearer 세션 | `/api/qa-node/*`, `GET /api/health` | 그 밖 전부. WebSocket ticket도 못 받음 |

`/mcp`, 러너, 네트워크 설정은 진입마다 시험을 따로 둬요(§11.2의 CD-4).

### 3.3 데스크톱 길 — 설치 토큰을 옮기지 않아요

1. 데스크톱 앱은 **포워드 전용 SSH 키**를 써요. VM의 공개키 목록은 사용자 홈이 아니라 **root 소유의 `/etc/ssh/authorized_keys.d/afdesk`**예요(sshd의 `AuthorizedKeysFile`, [sshd_config(5)](https://man.openbsd.org/sshd_config#AuthorizedKeysFile)). 워커는 `afdesk`와 같은 uid라서, 홈의 `~/.ssh/authorized_keys`를 썼다면 워커가 키를 더하거나 아래 제한을 지울 수 있어요. 그 파일에서 포워드 전용 키는 `restrict,port-forwarding,permitopen="127.0.0.1:4327",command="codeden session issue --scope desktop:attach --json"`으로 묶여요([sshd(8)](https://man.openbsd.org/sshd#AUTHORIZED_KEYS_FILE_FORMAT)). 이 키로는 셸이 안 열리고, 4327 밖으로는 포워드가 안 돼요.
2. 앱은 같은 키로 `ssh <목적지>`를 한 번 실행해요. 강제 명령 `codeden session issue`가 VM 안에서 주 리스너에 설치 토큰으로 말해 **일회용 코드**(120초, 한 번)를 받아 `{code, instanceId, version}`을 출력해요. 설치 토큰은 VM의 프로세스 사이에서만 쓰여요.
3. 앱은 `ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=5 -o ServerAliveCountMax=3 -L 127.0.0.1:<lp>:127.0.0.1:4327 <목적지>`를 띄워요. `<lp>`는 앱이 고른 빈 포트예요. 바인딩에 실패하면 SSH가 끝나고 앱은 **오류를 보여요. 로컬 서버를 대신 띄우지 않아요.**
4. 앱은 포워드 너머의 `GET /api/health`가 낸 `instanceId`와 `version`이 2번에서 받은 값과 같은지 본 뒤에만 코드를 `POST /api/auth/device/exchange`로 보내요. 서버는 세션을 만들고 `HttpOnly`·`SameSite=Strict` 쿠키를 줘요. 세션은 그 요청의 `Origin`(`http://127.0.0.1:<lp>`)에 묶여요(모바일 세션의 `boundHost`와 같은 방식).
5. 세션은 12시간이고 "로그인한 기기" 목록에서 지울 수 있어요. 앱은 메모리 전용 세션 파티션을 써서 쿠키를 디스크에 남기지 않고, 켤 때마다 2–4를 다시 해요.
6. SSH 프로세스가 죽으면 Electron main이 그 파티션의 요청을 전부 막아요. 포트를 다른 프로세스가 차지해도 쿠키가 가지 않아요. 다시 붙을 때는 2–4를 처음부터 해요.

`/api/health`가 지금 내는 것은 `ok, name, version, uptimeSec`이에요(`routes/api.ts:268-276`). `instanceId`(서버가 뜰 때 만든 난수)를 더해요.

**Electron은 af를 부르지 않아요.** af를 실행하는 곳은 호출기 한 파일이에요(`CONTRACTS.md:551`). SSH 목적지는 앱 설정에 두고, `af remote`의 설정을 읽지 않아요.

### 3.4 폰·QA 노드 길과 Serve의 수명

`tailscaleMobile` 플래그는 기능을 **허용**할 뿐이에요. 실제로 여는 것은 로컬 조작 `POST /api/network/tailscale/enable`이고(`routes/network.ts:380`), 서버가 정상 종료하면 Serve를 꺼요(`tailscale-mobile.ts:750-756`). 지금은 서버를 다시 켜도 Serve가 돌아오지 않아서, 재시작 뒤 폰과 QA 노드의 세션이 전부 거절돼요(`verifyBearerSession`이 `enabled`를 봐요, `:671`).

- 헤드리스 호스트에서는 "Serve를 원함"을 `<home>`에 적어 두고, 서버가 뜰 때 모드에 따라 다시 맞춰요.

| 모드(§7.4) | Serve | 이전 매핑 |
|---|---|---|
| `normal`, `boot-hold` | 원함이 켜져 있으면 다시 설정 | 남은 것은 `recoverPendingCleanup`(`tailscale-mobile.ts:491-498`)이 먼저 치움 |
| `quarantine`, `adopting` | 서버가 뜨지 않으므로 없음. 부팅 가드가 `tailscale serve reset`을 실행 | — |

- Tailscale Serve는 tailnet 안에서만 보이고 `http://127.0.0.1` 대상만 프록시해요([serve 문서](https://tailscale.com/docs/reference/tailscale-cli/serve)). Funnel은 켜지 않아요.
- tailnet 정책의 뜻이에요. 문법은 CD-2에서 정책 편집기의 검증을 통과한 것을 저장소에 넣어요.

| 출발 | 도착 | 허용 |
|---|---|---|
| 소유자 계정의 기기 | `tag:afdesk-vm` | tcp 22, 443 |
| `tag:qa-node` | `tag:afdesk-vm` | tcp 443 만 |
| `tag:afdesk-vm` | 어디든 | **없음** |

- SSH는 OpenSSH예요. Tailscale SSH는 쓰지 않아요. `check` 모드의 재인증이 자동 재연결과 스크립트를 끊고 tailscaled 재시작이 세션을 끊어요([Tailscale SSH 문서](https://tailscale.com/docs/features/tailscale-ssh)).

### 3.5 #135가 말한 "업스트림 보안 모델"과의 대응

#135 본문은 "비밀번호 필수, 기기별 토큰, 실패 지연, `/mcp`와 러너는 127.0.0.1"을 그대로 쓴다고 적었어요. 그 넷 가운데 **비밀번호만 바꿔요.**

| 업스트림(`app/docs/remote-access.md:68-76`) | 이 설계 | 이유 |
|---|---|---|
| 비밀번호(scrypt 해시) | **SSH 공개키 + tailnet ACL** | 비밀번호는 `0.0.0.0` 바인딩의 짝이에요. 바인딩을 loopback에 둔 채로는 쓸 곳이 없어요. 추측 공격의 표면도 없어져요 |
| 기기별 세션 토큰(해시만 저장) | 유지. 데스크톱은 `desktop:attach` 세션, 폰과 노드는 페어링 세션 | 같은 저장소(`network/store.ts:97-111`) |
| 실패 지연 | 유지. 코드 교환에 기존 제한(`tailscale-mobile.ts:554-558`)을 써요 | — |
| `/mcp`와 러너는 127.0.0.1 | 유지. attach 진입에서도 404 | §3.2 |

### 3.6 VM에서 듣는 소켓의 기대 목록

수락 검사는 아래 목록과 **정확히 같은지**를 봐요. 시안의 "loopback과 `tailscale0`뿐"은 sshd의 기본 바인딩과 맞지 않았어요.

| 소켓 | 로컬 주소 | 바깥에서 |
|---|---|---|
| Desk 주 리스너, attach 리스너, tailscale-remote 리스너, 러너 | `127.0.0.1` | 닿지 않음 |
| sshd | `0.0.0.0:22`, `[::]:22` | 호스트 방화벽이 `lo`와 `tailscale0`만 통과. 공인 IP로는 닫힘 |
| tailscaled | tailnet 주소의 443, UDP | tailnet 기기만 |

EC2 보안 그룹의 인바운드 규칙은 0개예요.

## 4. 원격 af 호출 — UD7

UD7: "원격 af 호출은 core 저장소에 둔다. af 동사의 `argv`를 그대로 나르는 얇은 길 하나다. desk나 서버 쪽에 해석 층을 만들면 두 번째 코어가 된다"(이슈 #67).

### 4.1 `af --remote`

```
af remote add <별칭> --ssh <user@host> [--af <원격 af 의 절대 경로>]    # ~/.config/af/remotes.json. 비밀 없음
af remote list
af remote remove <별칭>
af --remote <별칭> <동사> [인자…]
```

- 구현은 core의 `crates/af-cli`예요. 지금 `--remote`는 없어요.
- **상태 뿌리 탐색·relay·sweep보다 먼저** 갈라져요. 로컬 af 상태를 쓰지 않아요.
- `ssh`를 **자식으로 띄우고 기다려요**(`exec`로 바꾸지 않아요). 그래야 종료 상태를 옮겨 적을 수 있어요.
- **argv 보존.** 각 인자를 POSIX 작은따옴표로 감싸(`'` → `'\''`) 한 줄로 만들어요. 원격에서 도는 것은 `<원격 af 경로> <감싼 argv…>`뿐이에요.
- **지원 동사를 고정해요.** `status`, `doctor`, `replay`, `state-root`, `start`, `abort`, `pause`, `resume`, `hold`, `reconcile`, `publish`, `merge`, `project`, `host`, `gc`예요. 자식의 종료 코드를 그대로 내는 `scope`·`work`(`CONTRACTS.md:166-167`)와 `tools`는 로컬에서 2(`remote_verb_unsupported`)로 거절해요. 지원 동사가 계약대로 내는 코드는 0, 1, 2, 3, 4, 78이에요(`CONTRACTS.md` §3.1). 다만 인터럽트를 받으면 130으로 끝나는 경로가 있어요(core `af-cli/src/scope.rs:7873,7887`, `lifecycle.rs:744`).
- **종료 상태.** 원격 af가 0, 1, 2, 3, 4, 78로 끝나면 그대로 내요. **그 밖의 값은 전부 75로 옮겨요**: `ssh`의 255([ssh(1)](https://man.openbsd.org/ssh#EXIT_STATUS): 오류일 때 255), 인터럽트의 130, 신호로 죽은 원격 명령의 값. 이때 표준 오류에 `{"error":"remote_unreachable","accepted":"unknown"}`을 써요. 75는 "실패"가 아니라 **"접수 여부 미확인"**이에요. 130을 그대로 내지 않는 이유: 원격 af가 "기록한 것 없음"으로 끝난 130과 연결이 끊기며 생긴 종료를 호출자가 가를 수 없어요. 모르는 쪽으로 모아요.
- **스트림.** 표준 출력과 표준 오류는 원격의 것을 그대로 흘려요. pty가 없을 때는 둘이 섞이지 않아요.
- **대상 저장소.** SSH의 작업 디렉터리는 홈이라서 저장소가 아니에요. 저장소를 대상으로 하는 동사는 `--project <id|경로>`를 받고, `--all`·`--global` 동사는 디렉터리와 무관해요(`CONTRACTS.md:1083-1085`). `af --remote`는 인자를 더하지 않아요. `--project` 없이 부르면 원격 af의 거절이 그대로 와요.
- **같은 상태 뿌리.** 상태 뿌리는 `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow` 순서예요(core `af-install/src/state_root.rs`). VM에서는 이 환경 변수를 **어디에도 두지 않아요.** 세 호출자 모두 `$HOME/.local/state/agent-flow`를 얻고, 그 디렉터리는 데이터 볼륨의 `/data/af-state`를 bind 마운트한 것이에요(§7.1). SSH 호출, 서버(로그인 셸에서 한 번 묻는 값, `CONTRACTS.md:563`), 타이머 유닛이 같은 값을 얻는지를 CD-2가 검사해요.
- **SSH로 온 af와 실행 범위.** SSH 세션의 프로세스는 로그인 세션 scope에 있어서 `afdesk`의 사용자 매니저 밖이에요. 범위에 들어가야 하는 경로에서 core는 자기 cgroup이 사용자 매니저 아래가 아니면 `systemd-run --user --scope`로 **한 번** 다시 실행해요(`M4.md:44`, core `af-cli/src/scope.rs:5396-5470`). 그래서 사용자 매니저가 로그인과 무관하게 떠 있어야 해요(linger, §6.3). PF-0이 SSH 세션에서 시작한 가짜 워커가 같은 뿌리의 잎에 들어가는지를 봐요.
- 자동 재시도는 없어요.

### 4.2 주체가 SSH를 건너며 높아지지 않게

core는 범위 밖 호출의 주체를 이렇게 정해요: `AF_HUMAN_SURFACE`가 있거나 호스트 세션 표지가 있으면 Human, `CI`면 Ci, 표준 입력이 tty면 Human, 그 밖은 Ci(core `principal.rs:710-721`). 범위 안이면 Worker예요(`:724-729`). 워커는 감독자의 제어 터미널을 물려받으므로(`CONTRACTS.md:164`) **tty가 있다는 것만으로는 사람이 아니에요.**

`af --remote`는 **로컬에서 §5.3의 판정을 먼저** 해요.

| 로컬 판정 | 동작 | 원격 af가 보는 것 |
|---|---|---|
| 범위 안(Worker, 역할) | **거절.** 2(`remote_from_scope`) | — |
| Ci(`CI`가 있음, 또는 tty 없음) | `ssh -T` | tty 없음 → Ci |
| Human이고 표준 입력·출력이 **둘 다** tty | `ssh -tt` | tty → Human |
| Human인데 tty가 아님(호스트 세션 표지, 파이프) | `ssh -T` | Ci. 사람 전용 동사는 원격에서 거절돼요. 내려가는 쪽이라 안전해요 |

- 환경 변수는 넘기지 않아요. `af --remote`는 `ssh`에 `SendEnv`를 주지 않고, VM의 sshd는 `AcceptEnv`를 비워요. `-tt`일 때 `TERM`은 pty 요청에 실려 가요.
- 원장에 "원격으로 왔음" 표지는 없어요. af에게는 VM의 터미널에서 친 것과 같아요.

### 4.3 멱등성 — 대상을 고정해요

`af --remote`는 자기 request-id를 만들지 않아요. 멱등성은 동사의 성질이에요. 다만 **"다시 내도 된다"는 같은 대상에 한해서**예요.

| 동사 | 응답을 못 받았을 때 | 근거 |
|---|---|---|
| `af start --request-id <uuid>` | 같은 uuid로 다시 내요. uuid는 호출한 쪽이 만들어 쥐고 있어요. 응답은 `{"requested":…}` 줄에서 오고(`CONTRACTS.md:565`), 프로세스는 그 뒤에도 돌아요 | §3.4 |
| `af abort --run <run>` | 같은 run으로 다시 내요 | §3.5 |
| `af abort --request <uuid>` | 같은 uuid로 다시 내요. genesis 전이면 접수의 증거는 표지가 아니라 **묘비**예요(`CONTRACTS.md:207`) | §3.5 |
| `af abort --origin <origin>` | **다시 내지 않아요.** 부를 때마다 가장 최근 요청을 찾으므로(`CONTRACTS.md:213`) 그 사이 같은 카드에 새 run이 생기면 그것을 취소해요 | 02 |
| 그 밖의 쓰기 동사 | 다시 내지 않아요. `af status --board`를 읽고 사람이 정해요 | — |

화면도 같아요. 취소 버튼은 누른 순간 화면에 보이던 카드의 `run`(genesis가 없으면 `request_id`)을 요청에 박아요. `card` 형태(`control-bridge.ts:84-90`)는 화면의 취소에서 쓰지 않아요. 다시 누르기는 같은 값으로만 해요.

### 4.4 데스크톱의 "원격 서버에 붙기"

Mac 앱은 VM에서 도는 **같은 Desk 서버**의 화면이에요. Mac에서 서버를 띄우지 않아요. 붙는 절차는 §3.3이에요.

- 화면에서 누른 것은 VM의 서버가 VM 안에서 단일 호출기로 af를 불러요. 응답은 지금의 변환표 그대로예요(`CONTRACTS.md` §7.2).
- 원격 모드에서 끄는 것: Mac의 로컬 파일·화면·키체인에 기대는 기능(봇의 컴퓨터 사용, vault, 네이티브 폴더 선택).
- 끊김 표시: 앱이 5초마다 heartbeat를 보내고 두 번 놓치면 "연결 끊김 — hh:mm:ss 기준" 띠를 띄우고 상태를 바꾸는 버튼을 막아요. SSH keepalive는 5초 × 3이에요. **끊김은 15초 안에 보여요.** SSH 프로세스를 직접 죽인 경우는 즉시예요.

터미널의 `af --remote`와 앱의 길은 같은 VM의 같은 af로 모여요. 섞어 쓰기의 판정(`M1.md` §7의 E-8–E-10, `CONTRACTS.md:597`)에 "터미널 쪽이 `af --remote`"인 경우를 더해요.

## 5. 인증, 비밀의 자리, 비용

### 5.1 UD2 재결정

**VM의 워커는 API 키로 돌아요.**

| 프로바이더 | VM에서 쓰는 것 | 쓰지 않는 것 |
|---|---|---|
| Claude | `ANTHROPIC_API_KEY`([인증 문서](https://code.claude.com/docs/en/authentication)) | Mac의 `~/.claude` 복사 |
| Codex | API 키 로그인([Codex 인증 문서](https://developers.openai.com/codex/auth)가 자동화에 권해요) | Mac의 `~/.codex/auth.json` 복사 |

구독 토큰(`claude setup-token`)을 기본으로 삼지 않은 이유: Anthropic의 [법률·준수 문서](https://code.claude.com/docs/en/legal-and-compliance)는 OAuth 인증이 "ordinary use"를 위한 것이고 한도가 "ordinary, individual usage"를 전제한다고 적어요. 사람 없는 VM에서 종일 도는 워커가 여기에 드는지는 도구로 판정할 수 없어요. 사람이 약관을 확인하고 허용하면 바뀌는 것은 주입하는 변수 하나예요.

**#135는 여기까지예요.** 키와 리뷰어 자격을 워커에 넘기는 **설계와 배선**, 첫 유료 run은 후속 이슈 AUTH-1로 빼요. Astra 11은 그 설계를 #135에서 요구했으므로 이것은 범위 축소이고 사람의 승인이 필요해요(§12의 7번). 이유는 둘이에요. (가) 비용 천장의 착수 조건이 "한 달치 `cost.call` 기록"이에요(`DESIGN.md:265`). (나) 유료 호출은 `M0.md` C10과 `M1.md` M1-6에서만 하게 돼 있어요(`IMPLEMENTER-GUIDE.md:65`). 호출 없이 설계만 정해도 #135 안에는 그것을 검증할 길이 없어요. #135가 AUTH-1에 넘기는 제약은 넷이에요: 인증 파일을 복사하지 않는다. 키는 루트 볼륨에 둔다(스냅숏 밖). 세션 환경은 허용 목록 방식이라 `_KEY`·`_TOKEN` 꼴은 목록에 없으면 빠진다(`app/packages/providers/src/util/agent-env.ts:102-117`). 서버가 user 유닛이므로(§6.3) root만 읽는 파일은 서버에 줄 수 없다.

### 5.2 Git 자격 — `publish` 한 호출에만

GitHub에 쓰는 것은 둘이에요: `af publish`(push 뒤 `gh pr create`, core `publish.rs:1454-1458`)와 Desk 서버의 GitHub 도구. 둘 다 **서버 쪽**이에요. K3의 규칙은 "서버 메모리. 세션 환경 변수로 내보내지 않는다. 에이전트는 MCP 도구로만 PR을 다룬다"예요(`DESIGN.md:1234`).

`app/docs/remote-runners.md` §9.2의 A안은 홈이 아닌 러너에 **작업마다** 토큰을 실어 보내는 방식이고, 홈 러너에는 아무것도 안 보내요(`:282-293`). 구조 A의 러너는 홈 러너라서 A안이 그대로 적용되는 곳이 없어요. 대신 **같은 기법을 `af publish` 호출에** 써요.

1. 토큰은 **루트 볼륨**의 `/etc/afdesk/git-credential`에 있어요(소유자 `afdesk`, 0400). 데이터 볼륨, 저장소, worktree, 홈의 git 설정에는 두지 않아요. 서버 유닛은 그 **경로**만 받아요(`Environment=CODEDEN_GIT_CREDENTIAL_FILE=…`. 값이 아니에요). root 소유 파일과 systemd의 `LoadCredential=`을 쓰지 않는 이유: 서버는 user 유닛이라(§6.3) 사용자 매니저가 `afdesk`의 권한으로 파일을 읽어요. 시스템 유닛이었더라도 systemd가 풀어 놓는 자격 디렉터리는 그 유닛의 사용자에게 열려요 [추정: 실행해 보지 않음]. 어느 쪽도 같은 uid를 가르지 못해요.
2. 서버는 뜰 때 그 파일을 읽어 메모리에만 두고 `process.env`에 넣지 않아요. 러너는 서버 환경을 물려받으므로(`runner/launcher.ts:53-63`) 환경에 넣으면 워커까지 가요.
3. 호출기는 `publish` 호출에만 그 값을 자식 환경에 실어요. 호출별 환경은 이미 있어요(`af/invoke.ts:42,887`). git에는 `credential.helper=`를 비운 뒤 환경에서 읽는 인라인 helper를 주고(러너의 `git/credentials.ts`와 같은 방식), `gh`에는 `GH_TOKEN`을 줘요.
4. 토큰은 원격 URL, `.git/config`, `~/.config/gh`, 자격 저장소, `af-calls.jsonl`(argv만 적어요, `CONTRACTS.md:567`), 로그, 데이터 볼륨에 나타나지 않아요.
5. **러너는 서버와 다른 유닛**이에요(§6.3). 서버의 환경을 물려받지 않아요.

남는 틈은 숨기지 않아요. 워커는 서버와 같은 uid예요. 실행 범위는 격리가 아니에요(`DESIGN.md:1223`). 그래서 같은 uid의 프로세스는 (가) 자격 파일을 직접 읽을 수 있고 (나) `publish`가 도는 몇 초 동안 그 프로세스의 환경을 읽을 수 있어요. #135가 막는 것은 **자격이 저절로 퍼지는 길**이에요: 워커와 러너의 환경, 저장소의 설정, 로그, 스냅숏. 워커가 일부러 읽는 것은 막지 못해요. A안의 문서도 같은 틈을 "나중의 강화"로 적어 뒀어요(`remote-runners.md:286`). 닫는 길은 서버와 워커의 uid 분리나 run 단위 격리(#135가 말한 `G7`·`DC-1b`와 같이 설계)이고 후속 SEC-1이에요. 그때까지 토큰은 그 저장소들에만 쓰는 최소 권한으로 발급해요(사람의 일, §12의 8번).

### 5.3 비밀의 자리

| 비밀 | 자리 | 워커가 닿나 | 스냅숏에 드나 |
|---|---|---|---|
| GitHub 쓰기 토큰 | 루트 볼륨 `/etc/afdesk/git-credential`(`afdesk`, 0400) → 서버 메모리 → `publish` 자식의 환경 | 저절로는 안 가요. **일부러 읽으면 읽혀요**(같은 uid, §5.2) | 아니오 |
| 모델 API 키(AUTH-1 뒤) | 루트 볼륨 → 워커 환경 | 예(워커가 쓰는 키예요). 전용 키 + 선불 한도로 묶어요 | 아니오 |
| Tailscale 노드 키 | 루트 볼륨 `/var/lib/tailscale` | 아니오(root) | 아니오 |
| Desk 설치 토큰, 러너 lock의 토큰 | 데이터 볼륨 `<home>/install-token`, `<home>/runner/runner.json`(`paths.ts:32,40`) | 예(같은 uid). 지금의 Mac과 같아요 | **예.** `adopt`가 다시 발급해요 |
| 세션 해시, 비밀번호 해시 | 데이터 볼륨 `<home>/remote-access.json`(`network/store.ts:32-33`) | 예 | 예. `adopt`가 세션을 지워요 |
| 봇 vault, Chromium 쿠키 | 데이터 볼륨 `<home>` 아래 | 예 | 예. §7.2 |
| Mac | 모델 키 없음, VM의 GitHub 쓰기 자격 없음. QA 노드는 읽기 전용 fetch 자격과 노드 세션만 | — | — |

### 5.4 비용 천장과의 순서

| 단계 | 허용 | #135에 필요한가 |
|---|---|---|
| 리허설과 수락 증거(Lima, EC2) | 가짜 워커 하네스만. 유료 호출 0 | 예 |
| 사람이 지켜보는 실모델 run | AUTH-1 뒤 | **아니오** |
| 무인 실행(예약, routine) | `cost.call` 천장 뒤. VM은 `automations`·`factory`를 끄고, 부팅 가드가 사람의 재개 없이는 자동 실행을 시작하지 않아요 | 아니오 |

`af start --provider`는 `claude`와 `codex`만 받아요(`CONTRACTS.md:176`). 그래서 리허설은 "Fake 프로바이더"가 아니라 **적합성 시험의 가짜 워커**(`app/apps/server/test/af/conformance/`, `M1.md` §7의 E-4가 쓰는 것)로 실제 af를 몰아요.

### 5.5 월 비용(공개 요금표 산수)

서울 리전 온디맨드, 2026-11-24 게시 요금표예요(부록 C). 실제 청구서는 확인하지 않았어요. **상한이 아니라 출발값이에요.**

| 항목 | 식 | 월 |
|---|---|---|
| t4g.xlarge 24시간 | $0.1664 × 730 | $121.47 |
| 루트 gp3 30GB | 30 × $0.0912 | $2.74 |
| 데이터 gp3 100GB | 100 × $0.0912 | $9.12 |
| 스냅숏 | (첫 스냅숏의 사용 블록 + 보관 중인 스냅숏들이 붙든 변경 블록) × $0.05 | 변경량에 달려 있어요 |

스냅숏은 증분이라 "이전 스냅숏 뒤에 쓴 데이터"만큼 커져요([EBS 스냅숏 동작](https://docs.aws.amazon.com/ebs/latest/userguide/how_snapshots_work.html)). 예: 사용 40GB에 하루 2GB가 바뀌고 일간 7개 + 주간 4개를 두면 대략 40 + 2 × (7 + 4 × 7) = 110GB, 월 $5.5 [추정: 겹치는 블록을 안 뺀 위쪽 값]. 공인 IPv4, 전송량, 세금은 확인 안 함. EV-3에서 첫 주의 실제 청구액으로 바꿔 적어요.

## 6. 중단과 고장 모델

### 6.1 무엇이 그대로이고 무엇이 새로운가

| | 구조 A에서 |
|---|---|
| 접수의 정의 | 그대로. commit gate를 쥔 채 표지를 `link()`하고 **디렉터리를 `fsync`하고 돌아온 때**(`CONTRACTS.md:114`) |
| VM 안의 중단 절차 | 그대로. 중단 명령은 0단계에서 SIGHUP·SIGPIPE를 무시해요(`CONTRACTS.md:491`) |
| 끊김이 깨뜨리는 것 | 화면이 아는 것. 요청이 닿았는지, 응답이 왜 안 오는지 |
| 새 장치 | (가) 화면의 정직한 표시(§6.2) (나) 서버도 클라이언트도 없을 때의 후속 호출(§6.3) |

| 고장 | VM | 화면 | 사람이 할 일 |
|---|---|---|---|
| Mac이 꺼짐 | 영향 없음 | — | 폰으로 보거나 나중에 붙어요 |
| 취소를 누른 순간 끊김, **요청이 닿기 전** | 아무 일도 없음 | "접수 여부 미확인". 다시 닿으면 board에 표지가 없고, 다시 누를 수 있어요 | 다시 누르기(같은 대상) |
| 취소를 누른 순간 끊김, **요청이 닿은 뒤** | 접수되고 끝까지 정리돼요 | "접수 여부 미확인" → 다시 닿으면 board가 ABORTING·CANCELLED | 없음 |
| VM의 Desk 서버가 죽음 | af 상태는 무사. 정리는 감시자·일회성 타이머·상시 타이머가 이어요 | 화면 전체가 "연결 끊김" | `af --remote vm status --all --board` |
| sshd만 죽음 | 영향 없음 | 데스크톱·터미널은 끊김. **폰과 QA 노드는 계속 돼요**(Serve는 tailscaled의 것) | 폰으로 보고, 필요하면 콘솔에서 재부팅 |
| tailscaled가 죽음, tailnet 장애 | 영향 없음 | 전부 끊김 | 대역 밖: AWS 콘솔에서 인스턴스 stop |
| 패킷만 사라짐(무응답) | 영향 없음 | 15초 안에 "연결 끊김" | 위와 같음 |
| VM 재부팅·전원 장애 | 접수된(내구화된) 취소는 남아요. 내려가지 않은 표지는 사라질 수 있어요(`CONTRACTS.md:26-27`) | 끊김 → 다시 붙으면 `boot-hold` | 재개를 누르기 |
| Mac의 QA 노드가 끊김 | af와 무관 | QA 줄만 "대기" 또는 "실행 미확인" | 없음 |

대역 밖 정지(콘솔의 stop)는 전원 손실과 같고 고장 모델(§0) 안이에요. 다시 켜면 `boot-hold`로 올라와서 워커가 저절로 살아나지 않아요(§7.4).

### 6.2 화면의 표시(모델 12)

**카드**는 core의 `card_state`를 그대로 그려요(`CONTRACTS.md:604-614`). 화면이 계산하지 않아요.

| `card_state` | 뜻 | 화면 |
|---|---|---|
| `ABORTING` | `desired == aborted`이고 `cleanup.pending`이 비지 않음 | 취소 중 |
| `CANCELLED` | 묘비가 있음, 또는 `desired == aborted`이고 정리가 끝남 | 취소됨 |
| 그 밖 | — | 지금 그대로 |

**요청 띠**는 누른 요청 하나(대상이 고정된)에 대한 것이고, 세 가지를 갈라 말해요: 이번 요청의 응답, 지금의 효력, 전원이 나가도 남는 접수.

| 띠 | 되는 때 | 주장하는 것 |
|---|---|---|
| 요청 중 | 보낸 직후. 기한이 있어요 | 없음 |
| **접수됨** | 응답이 0. 응답이 4이고 표준 출력의 `pending`에 `intent_durability`가 **없음**. board가 그 run을 `CANCELLED`로 보임. 요청 대상이면 board의 `requests[].state == "cancelled"` | 전원이 나가도 남아요 |
| **취소 중 · 저장 확인 대기** | 응답이 4이고 `pending`에 `intent_durability`가 있음. 응답 없이 board가 `ABORTING`을 보임 | 지금 효력이 있어요. 내구 접수는 주장하지 않아요 |
| **이번 요청 거절됨(코드)** | 응답이 1, 3(표지를 공개하지 못함. 바뀐 것 없음), 2, 78(거절) | 이 호출이 접수되지 않았다는 것만. 다른 표면의 취소는 카드가 보여 줘요 |
| **접수 여부 미확인** | 연결 실패, 기한 만료, 종료 코드 없이 닫힘(75 포함) | 아무것도. board를 읽어 풀어요 |
| (띠 없음) | 응답이 0이고 `{"already":"done"}`, 또는 board가 그 run을 완료로 보임 | — |

규칙이에요.

1. **"미접수"를 확정하지 않아요.** 표지가 한 번 안 보였다는 것은 접수되지 않았다는 증거가 아니에요. VM의 명령이 아직 돌고 있을 수 있어요. "미확인"은 board에 표지가 보일 때까지 남고, 그동안 화면은 "지금은 표지가 없어요 · 다시 누르기"를 같이 보여요. 다시 누르기는 같은 대상이라 안전해요.
2. **종료 코드 0으로 카드를 그리지 않아요.** 0은 "수렴"이에요. 이미 완료된 run에도 0이 와요(`CONTRACTS.md:206`).
3. **4를 그대로 믿지 않아요.** `pending`을 읽어요.
4. **board의 `ABORTING`은 효력이지 접수가 아니에요.** 디렉터리 `fsync` 전에도 표지는 보여요.
5. **닿지 않게 되면** "저장 확인 대기"를 "미확인"으로 내려요. 전원 장애로 표지가 사라졌을 수 있어요.
6. 다른 클라이언트가 낸 취소는 띠가 아니라 카드로 보여요.
7. `DESIGN.md:266`의 "닿지 못하면 화면에 미접수를 보이고"는 "접수 여부 미확인을 보이고"로 고쳐요(§10의 6).

**모델.** #135의 착수 순서 3과 AGENTS.md 5번대로 `design/model/abort_model.py`에 **모델 12**를 더해요. 모델 1–4의 전이는 그대로예요(VM 안의 절차가 그대로이므로). 모델 1의 F2 설명(`abort_model.py:22`의 "데스크톱의 주기 호출")에 "헤드리스 호스트의 상시 타이머"를 출처로 더하고, 모델 12의 `remote_no_vm_timer`가 모델 1의 기존 설정 "후속 호출 없음"(`output.txt` 12행: 반례 C, L1, L1e, L2)과 같은 상황임을 적어요. 모델 12가 새로 보는 것은 그 후속 호출을 **누가** 내느냐, 화면이 **무엇을** 주장하느냐, 다시 누르기가 **누구를** 겨누느냐예요.

저장소 밖에서 `abort_model.py`의 탐색기로 돌린 결과예요(소스와 전체 출력은 부록 A).

| 설정 | 상태 | 전이 | 결과 |
|---|---|---|---|
| 설계(모든 장치 켬) | 4,588 | 26,349 | 반례 0, 순환 0 |
| 겹침: SIGHUP 무시 끔 | 4,364 | 24,973 | 반례 0 |
| 겹침: F3 없음(다시 누르지 않음) | 4,588 | 26,345 | 반례 0. R1–R6과 R8은 F3에 기대지 않아요 |
| 겹침: 상시 타이머 끔 + 서버 불사 + 전원 장애 없음 | 1,170 | 5,219 | 반례 0 |

시안에 없던 것: 표지의 효력(`vis`)과 내구화(`dur`)를 가름, 디렉터리 `fsync` 실패, VM 전원 장애 한 번, 화면의 길은 Desk 서버가 살아 있어야 함, 같은 카드의 다음 run.

| 성질 | 뜻 |
|---|---|
| R1 (안전) | 띠가 "접수됨"이면 표지가 있다. 전원 장애 뒤에도 |
| R2 (안전) | 카드가 CANCELLED면 `run.aborted`가, 완료면 `run.done`이 있다 |
| R8 (안전) | 사용자가 누르지 않은 다음 run은 취소되지 않는다 |
| R3 (수렴) | 표지가 있으면 VM은 연결과 무관하게 범위 0 + 끝 상태 + 표지 내구화로 간다 |
| R4 (수렴) | "요청 중"에 머물지 않는다 |
| R5 (수렴) | 화면이 닿는 끝 상태에서 카드는 사실과 같고, 풀 수 있는 띠는 풀려 있다 |
| R6 (수렴) | 화면이 닿지 않는 끝 상태에서 "저장 확인 대기"를 주장하지 않는다 |
| R7 (수렴, F3 전제) | 사용자가 다시 누른다면, 화면이 닿는 끝 상태에서 원한 취소는 접수돼 있다 |

**더할 변이 10개.** 변이마다 **깨져야 할 성질**을 지정했고 전부 그 성질에서 반례가 나왔어요.

| 변이 | 끄는 장치 | 깨져야 할 성질 | 결과 |
|---|---|---|---|
| `remote_optimistic` | 보내자마자 "접수됨" | R1 | R1, R7 |
| `remote_eof_accept` | 종료 코드 없는 종료를 접수로 봄 | R1 | R1, R7 |
| `remote_code4_durable` | 4의 `intent_durability`를 안 봄 | R1 | R1, R7 |
| `remote_aborting_durable` | board의 ABORTING을 접수로 봄 | R1 | R1, R7 |
| `remote_code0_cancelled` | 종료 코드 0을 "취소됨"으로 그림 | R2 | R1, R2 |
| `remote_no_vm_timer` | 후속 호출이 Desk 서버뿐 | R3 | R3 |
| `remote_no_deadline` | 요청에 기한 없음 | R4 | R4 |
| `remote_no_reread` | board를 다시 읽지 않음 | R5 | R5, R7, 순환 |
| `remote_no_demote` | 끊겨도 "저장 확인 대기"를 둠 | R6 | R6 |
| `remote_retry_by_origin` | 대상을 고정하지 않음 | R8 | R1, R8 |

`remote_no_vm_timer`는 화면의 성질이 아니에요. 그 시험은 웹 패키지가 아니라 VM 리허설에 둬요(§11.3의 EV-1).

### 6.3 VM의 유닛 배치와 상시 조정 타이머

**등급 A의 전제가 배치를 정해요.** core는 일반 사용자의 범위 뿌리를 **그 사용자의 systemd 사용자 매니저 아래**에서만 받아요: `/user.slice/user-<uid>.slice/user@<uid>.service/…/afdesk-root.service/afdesk`(core `af-sandbox/src/cgroup.rs:2648-2651,2668-2685`). 그 `afdesk-root.service`는 `af scope init --delegate`가 사용자 유닛으로 깔고 켜요(`Delegate=yes`, `KillMode=control-group`, `Restart=always`, `ExecStart=<af> scope keeper`. core `af-cli/src/scope.rs:4786-4872`, `assets/systemd/afdesk-root.service`, `CONTRACTS.md:1050`). 호출자가 그 뿌리에 들어가려면 호출자의 cgroup과 뿌리의 공통 조상에 쓸 수 있어야 해요(`cgroup.rs:1765-1787`). 그래서 이렇게 둬요.

| 유닛 | 어느 매니저 | 하는 일 | 주의 |
|---|---|---|---|
| `afdesk-bootguard.service` | **시스템**(root, oneshot) | `/data`를 올리고 모드를 정해요(§7.4) | `Before=user@<uid>.service`. `user@<uid>.service`에는 drop-in으로 `Requires=`와 `After=afdesk-bootguard.service`를 줘요. 가드가 실패하면 사용자 매니저가 뜨지 않아요 [추정: 순서가 실제로 그렇게 되는지는 CD-2가 확인] |
| `afdesk-root.service` | `afdesk`의 **user** | core의 keeper. 위임된 cgroup을 쥐고 있어요 | 손으로 쓰지 않아요. `provision.sh`가 사용자 매니저 안에서 `af scope init --delegate`를 불러요. 홈의 `~/.config/systemd/user/`에 깔리므로 홈은 루트 볼륨이에요(§7.1) |
| `afdesk-runner.service` | `afdesk`의 **user** | 러너. **서버와 다른 유닛**이에요 | 지금 러너는 서버의 detached 자식이라(`runner/launcher.ts:53-63`) systemd에서는 서버 유닛의 cgroup에 남고, 서버를 멈추면 `KillMode=control-group`이 함께 죽여요(부록 C). 서버는 살아 있는 러너 lock에 붙는 길(`launcher.ts:6`의 `readLiveRunnerLock`)을 써요 [추정: 외부에서 띄운 러너에 붙는 것은 CD-2·CD-3에서 확인] |
| `afdesk-server.service` | `afdesk`의 **user** | Desk 서버 | `Restart=always`. Git 자격 파일의 경로는 이 유닛에만(§5.2) |
| `afdesk-reconcile-all.timer`와 `.service` | `afdesk`의 **user** | 10초마다 `af reconcile --all --timeout 5` | 아래. core가 run마다 거는 일회성 타이머의 이름이 `afdesk-reconcile-<run>`이라(core `af-cli/src/reconcile.rs:1589`) 겹치지 않게 지었어요 |

- **linger.** `loginctl enable-linger afdesk`를 켜요. 사용자 매니저가 부팅 때 로그인 없이 뜨고 로그아웃 뒤에도 남아요([loginctl(1)](https://man7.org/linux/man-pages/man1/loginctl.1.html)). 이것이 없으면 마지막 SSH 세션이 끝날 때 매니저와 그 아래의 워커가 내려가요.
- **user 유닛의 자리.** `afdesk-root.service`만 홈에 있어요(core가 그렇게 깔아요). 나머지 셋은 루트 볼륨의 `/etc/systemd/user/`에 두고 `ConditionUser=afdesk`, `After=`와 `Wants=afdesk-root.service`를 줘요. 데이터 볼륨에는 유닛 파일이 없어요. 복원한 볼륨이 유닛을 들여오지 못해요.
- **모드와의 연결.** 그 셋에는 `ConditionPathExists=/run/afdesk/start-ok`를 달아요. 이 파일은 부팅 가드가 `normal`과 `boot-hold`에서만 만들어요(§7.4). `afdesk-root.service`는 조건 없이 떠요. keeper는 cgroup 디렉터리만 만들고 `/data`에 쓰지 않아요.
- **왜 시스템 유닛이 아닌가.** 시스템 유닛에서 부른 af와 뿌리의 공통 조상은 cgroup의 루트이고, 일반 사용자는 거기에 쓸 수 없어요. core에는 그 경우의 길(`systemd-run --user --scope`로 한 번 재실행, `M4.md:44`, core `af-cli/src/scope.rs:5396-5470`)이 있지만, 그것도 사용자 매니저가 떠 있어야 하고 호출마다 한 단계가 더 붙어요. user 유닛이면 공통 조상이 `afdesk` 소유의 `app.slice`라서 재실행이 필요 없어요 [추정: 정적 근거예요. PF-0이 실제로 봐요].
- **SSH로 온 af**는 세션 scope에 있어 사용자 매니저 밖이에요. 위의 재실행 길을 타요(§4.1). run마다의 일회성 OS 타이머(`systemd-run --user`, `CONTRACTS.md:530`)도 같은 사용자 매니저에서 돌아요. `XDG_RUNTIME_DIR`이 없는 호출자는 core가 `/run/user/<uid>`로 대신해요(core `af-cli/src/control.rs:5633-5644`).
- **서버를 멈춰도 워커는 남아요.** 범위에 들어간 워커의 cgroup은 `afdesk-root.service` 아래이고, 서버 유닛이나 러너 유닛의 cgroup이 아니에요. CD-2가 워커 pid의 `/proc/<pid>/cgroup`으로 확인해요.
- **keeper가 죽으면 그 아래의 워커가 전부 죽어요**(`KillMode=control-group`). 계약은 이것을 "재부팅과 같은 것"으로 다뤄요(`M4.md:47`). 사용자 매니저의 `daemon-reload`나 메모리 압박이 매니저째 죽일 수 있다는 경고를 `af doctor`가 내요(core `af-cli/src/scope.rs:7456`). 그래서 **유닛을 바꾸는 배포는 끝나지 않은 run이 0일 때만** 해요(CD-2의 운영 문서).

**상시 조정 타이머.** §6.6의 이어받는 주체에는 "데스크톱이 10초마다 `af reconcile --all --timeout 5`"와 run마다의 일회성 OS 타이머가 있어요(`CONTRACTS.md:526-531`). 일회성 타이머와 감시자는 재부팅을 넘지 못해요. 재부팅 뒤에 남는 일(원장 기록과 파일 정리)은 "진행 가정의 호출"이 해요(`CONTRACTS.md:26`). Mac에서는 켜 둔 앱이 그 호출이었어요. VM에서는 서버가 죽어 있거나 막혀 있을 수 있어서 하나를 더해요.

- `OnBootSec=30s`, `OnUnitActiveSec=10s`, **`AccuracySec=1s`**. 기본값 1분으로는 주기를 보장하지 못해요([systemd.timer](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)).
- 범위 밖에서 와요. 워커를 붙이거나 시작하지 않아요. 데스크톱이 이미 하던 호출과 같은 동사라서 `done`과 `live`의 잎을 정리하는 효과(`CONTRACTS.md:453-454`)도 같아요.
- `boot-hold`에서도 돌아요(정리는 안전해요). `quarantine`과 `adopting`에서는 돌지 않아요.
- **이 타이머가 유일한 복구 주체가 되는 조건.** 둘이 겹칠 때예요: (가) Desk 서버가 af를 부르지 않는다(죽었다, 안 떴다) (나) 그 run의 중단 명령과 감시자가 죽었다. **전원 장애가 없어도 생겨요.** 모델 12의 `remote_no_vm_timer`가 내는 반례가 그 경로예요: 다른 표면의 취소 → 서버 죽음 → `link()` → 중단 명령과 감시자 죽음. 전원 장애는 (가)와 (나)를 한꺼번에 만드는 한 가지 길이에요. 겹침 확인 "상시 타이머 끔 + 서버 불사 + 전원 장애 없음"이 반례 0인 것은, (가)가 없으면 서버의 주기 호출이 후속 호출이 되기 때문이에요.
- **모델 12에 없는 것.** run마다의 일회성 OS 타이머와 감독자의 표지 감시(§6.6의 두 주체)는 모델에 넣지 않았어요. 없는 것으로 본 쪽이 보수적이에요: 일회성 타이머는 표지를 공개한 명령이 걸기 전에 죽으면 없고, 감독자는 살아 있고 멈추지 않았을 때만 있어요(`CONTRACTS.md:528,530`의 "있는 조건"). 실제 기계에서는 이 둘이 먼저 치우는 경우가 많고, 상시 타이머는 그 둘도 없을 때의 바닥이에요. 수락 시험은 그 둘을 계약의 시험 훅으로 끄고 봐요(§11.3의 EV-1).

### 6.4 Mac QA 노드의 단절

QA 노드는 af의 실행 범위에 없어요. Mac의 app-qa 프로세스는 어느 run의 cgroup에도 들지 않고, af lock을 잡지 않고, 원장에 쓰지 않아요. 그래서 `af abort`는 Mac 없이 끝나고, 이 단절은 `abort_model.py`의 대상이 아니에요. QA의 임대·결과·취소는 Desk DB의 상태기계이고 모델 13이 봐요(§8.6). 카드를 취소해도 QA 요청은 자동으로 취소되지 않아요.

## 7. 내구성

### 7.1 복구 목록

| 자료 | 경로 | 성격 |
|---|---|---|
| run 원장과 run 디렉터리 | `<common>/agent-flow/runs/<run>/` (`ledger.jsonl`, `abort.intent`, `scope.json`, `commit.gate` …) | **권위** (`CONTRACTS.md:61`) |
| 저장소 제어 원장 | `<common>/agent-flow/control.jsonl` | 권위 (`:62`) |
| 전체 제어 원장 | `<state>/control.jsonl` | 권위 (`:63`) |
| 상태 뿌리의 나머지 | `<state>/host-id`(`:774`), 등록, 설치된 판 | 권위 |
| 저장소와 worktree, 저장소마다의 `project.json`과 kit | `<common>` 아래와 worktree | 권위. 커밋은 GitHub에도 있어요 |
| Desk DB | `<home>/agentflow.db` | 투영은 다시 만들 수 있어요. QA 기록·승인·봇 상태는 여기가 원본이에요 |
| QA 증거 파일 | `<home>/qa-evidence` 또는 `AFDESK_QA_ARTIFACT_ROOT`(`routes/api.ts:187-193`) | 원본 |
| Desk home의 자격성 파일 | `install-token`, `runner/runner.json`, `remote-access.json`, vault, 쿠키 | 복원 뒤 다시 발급하거나 지워요 |

자리는 이렇게 나눠요.

| 볼륨 | 두는 것 |
|---|---|
| 데이터 볼륨 `/data` | 위 표 전부: 저장소와 worktree(`/data/repos`), af 상태 뿌리(`/data/af-state`), Desk home(`/data/desk-home`) |
| 루트 볼륨 | `afdesk`의 홈(`/home/afdesk`. core가 깐 `~/.config/systemd/user/afdesk-root.service`, 프로바이더 CLI의 설정), `/etc/afdesk/`(Git 자격), `/var/lib/afdesk/`(결속), `/etc/ssh/authorized_keys.d/afdesk`, `/etc/systemd/`의 유닛, Tailscale 노드 키 |

- af 상태 뿌리와 Desk home은 **bind 마운트**로 제자리에 놓아요: `/data/af-state` → `/home/afdesk/.local/state/agent-flow`, `/data/desk-home` → `/home/afdesk/.agentflow-desk`(Desk home의 기본 경로, `app/apps/server/src/paths.ts:5-17`). 환경 변수도 심볼릭 링크도 쓰지 않으므로 SSH 호출, user 유닛, 타이머가 같은 경로를 봐요. 마운트는 부팅 가드가 해요. `/data`가 읽기 전용이면 bind도 읽기 전용이에요 [추정: af가 마운트 지점을 상태 뿌리로 받는지는 CD-2의 `check-state-root.sh`가 확인].
- **홈을 루트 볼륨에 두는 이유.** SSH 공개키 목록, 사용자 유닛 파일, 프로바이더 CLI의 로그인 상태가 스냅숏에 들지 않아요. 복원한 볼륨이 옛 키를 되살리거나 유닛을 들여오지 못해요.
- 저장소와 원장은 네트워크 FS에 두지 않아요(§0). Lima에서도 게스트의 로컬 디스크에 둬요([Lima 마운트 문서](https://lima-vm.io/docs/config/mount/)).

### 7.2 사본 두 가지

둘은 다른 물건이에요. 시안은 하나로 뭉쳤어요.

| | (가) 재해 복구 사본 | (나) Desk 백업 |
|---|---|---|
| 무엇 | 데이터 볼륨 전체의 EBS 스냅숏 | `<home>/agentflow.db`의 `VACUUM INTO` 스냅숏을 암호문구로 감싼 묶음(§26.4, `CONTRACTS.md:1162`) |
| 담는 것 | §7.1 전부. **vault, 쿠키, WAL, 설치 토큰도 들어가요** | DB만. 기본값은 vault·쿠키·WAL을 빼요 |
| 일관성 | 볼륨 하나의 시점 스냅숏([EBS 스냅숏](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-snapshots.html)). 그 순간 전원이 나간 디스크와 같고 고장 모델 안이에요 | 온라인 일관 스냅숏 |
| 접근권 | KMS 키로 암호화. 스냅숏을 읽을 수 있는 주체를 계정의 관리자로 좁혀요. **비밀이 든 사본으로 다뤄요** | 암호문구를 아는 사람 |
| 쓰는 때 | VM을 잃었을 때. 원장까지 되살려요 | Desk의 상태만 옮기거나 되돌릴 때. 기존 기능 그대로 |
| #135에서 | 새로 만들어요(BK-1) | 바꾸지 않아요 |

- (가)의 주기는 하루 한 번, 일간 7 + 주간 4예요. AWS 쪽 정책으로 걸어 VM에 AWS 자격을 두지 않아요(정책 서비스의 세부는 확인 안 함. BK-1에서 정해요).
- **RPO는 "마지막으로 성공한 스냅숏의 시각"으로 판정해요.** 24시간은 목표이고, 스냅숏이 실패한 날은 그만큼 늘어나요. BK-1이 마지막 성공 시각을 보는 명령을 둬요.
- 스냅숏 뒤에 push된 브랜치·PR은 GitHub에는 있고 복원한 원장에는 없어요. 복원 훈련에 이 경우를 넣어요.
- "EBS는 stop 뒤에도 남는다"는 백업 검증이 아니에요.

### 7.3 복원

**복원 = 새 루트 + 스냅숏에서 만든 새 볼륨.** 프로비저닝 스크립트가 새 인스턴스를 만들고(새 machine-id, 새 Tailscale 노드, 비밀은 사람이 다시 넣어요) 새 볼륨을 붙여요. 루트를 복제하지 않으므로 노드 키와 GitHub 자격이 두 곳에서 살아나지 않아요. SSH 공개키 목록과 유닛도 루트 볼륨이라 새 인스턴스에는 프로비저닝이 넣은 것만 있어요. 같은 인스턴스에서 볼륨만 옛 스냅숏으로 바꾸는 것도 볼륨 id가 달라지므로 격리로 가요(§7.4).

### 7.4 부팅 가드 — 복원한 VM이 스스로 일을 시작하지 않게

`headlessHost` 플래그(기본 `false`, `AFDESK_HEADLESS_HOST=1`)가 켜진 호스트에서만이에요. Mac의 로컬 Desk는 지금 그대로예요.

**결속.** 루트 볼륨의 `/var/lib/afdesk/binding.json`에 `{machineId, dataVolumeSerial}`을 적어요. `machineId`는 `/etc/machine-id`, `dataVolumeSerial`은 `/data`가 올라간 블록 장치의 serial이에요. EBS의 NVMe 장치는 볼륨 id를 serial로 내요([NVMe EBS 볼륨](https://docs.aws.amazon.com/ebs/latest/userguide/nvme-ebs-volumes.html)). 스냅숏에서 만든 볼륨은 새 볼륨 id를 가지므로, **같은 기계에 같은 기간의 옛 볼륨을 붙여도** 어긋나요. 시안의 epoch 방식은 같은 `normal` 기간의 스냅숏을 가리지 못해서 버렸어요. Lima에서 serial이 구분되는지는 PF-0에서 확인해요 [추정].

**모드.** 부팅 가드가 `/data`를 **읽기 전용으로 먼저** 올리고 결속을 본 뒤에 정해요. 모드는 `/run/afdesk/mode`(root 소유)에 적어요. `/run`은 tmpfs라서 **부팅마다 비어서 시작**해요. 그래서 재부팅 뒤의 기본값이 `normal`일 수 없어요.

| 모드 | 조건 | `/data` | 서버·러너 | 조정 타이머 | Serve | 푸는 법 |
|---|---|---|---|---|---|---|
| `normal` | 결속이 맞고 **이번 부팅에서 사람이 재개했음** | 읽기·쓰기 | 뜸. 전부 | 돎 | 원함대로 | — |
| `boot-hold` | 결속이 맞음. 부팅 직후의 값 | 읽기·쓰기 | 뜸. **줄인 기동 경로만**(아래 표) | 돎 | 원함대로 | 사람이 화면·폰·`codeden host resume`으로 재개 → 서버가 `normal`로 다시 떠요 |
| `quarantine` | 결속이 어긋남. **또는 결속을 읽을 수 없음, serial이 비어 있음** | **읽기 전용** | **안 뜸** | 안 돎 | 지움 | `codeden host adopt` |
| `adopting` | `adopt`가 시작했고 끝나지 않음 | 읽기·쓰기 | 안 뜸 | 안 돎 | 없음 | `adopt`를 다시(멱등) |

- **모르면 격리예요.** 모드 파일이 없거나 읽을 수 없으면 서버는 뜨지 않아요.
- **격리는 마운트로 막아요.** 읽기 전용 파일시스템에서는 Desk 서버도, 타이머도, **SSH로 들어와 직접 친 af도, "읽기"로 분류된 호출이 만드는 파일도**(`af host id`는 `host-id`가 없으면 만들어요, core `host.rs:153-182`) 쓸 수 없어요. 호출기의 종류 구분에 기대지 않아요. 격리 중에 볼 수 있는 것은 SSH의 읽기뿐이에요: 원장 파일, `af status --all --board`(lock을 잡지 않고 읽기만 해요, `CONTRACTS.md` §3.7) [추정: 읽기 전용 FS에서 도는지는 EV-3에서 확인. 안 돌면 원장 파일을 직접 읽어요].
- **재개는 모드를 바꾸고 서버를 다시 띄우는 일이에요.** 사람의 재개 요청(소유자 세션의 화면·폰, 또는 VM의 `codeden host resume`)을 받으면 root 도우미 `afdesk-hostctl resume`이 `boot-hold`일 때만 모드를 `normal`로 바꿔요(sudoers는 `afdesk`에게 이 도우미 하나만 허용해요). 서버는 응답한 뒤 스스로 끝나고 `Restart=always`가 다시 띄워요. 새 프로세스는 `normal`의 기동 경로를 처음부터 타요. **`normal`의 기동 경로는 지금 코드 그대로예요.** 떠 있는 서버에 시작점을 뒤늦게 더하는 길을 만들지 않아요. 대가는 재개 때 화면이 몇 초 끊기는 것이에요. 데스크톱은 `instanceId`가 바뀌므로 §3.3의 2–4를 다시 하고, 폰 세션은 남아요(§3.4).
- `boot-hold`에는 도는 워커가 없어요(부팅 직후이고 아무것도 시작하지 않았어요). 그래서 같은 uid의 프로세스가 도우미를 대신 부를 일이 없어요. 사람이 `boot-hold`에서 터미널로 직접 run을 시작했다면 그 워커는 부를 수 있어요. 사람이 일을 시작한 뒤의 일이고 같은 uid의 한계예요(SEC-1). 도우미는 `quarantine`과 `adopting`에서는 `resume`을 거절해요.

**`boot-hold`의 기동 경로 — 기본은 "막음"이에요.** `boot-hold`의 서버는 **조회와 사람의 조작에 필요한 것만** 켜요. 그 밖의 시작점은 지금 있는 것이든 나중에 더해지는 것이든 `normal`에서만 불려요. 아래는 서버가 기동 때 부르는 것을 `app/apps/server/src/server.ts`에서 읽은 대로 전부 적은 것이에요(Desk d7186524).

| 시작점 | 코드 | `boot-hold`에서 | 이유 |
|---|---|---|---|
| 내장 확장 올리기 `extensionHost.init()` | `server.ts:325` | 켬 | 읽어서 메모리에 올릴 뿐이에요(`extensions/host.ts:272-290`). 부르는 쪽(봇 run, 에이전트)이 막혀 있어요. 시험은 shim 호출 0을 봐요 |
| 봇 플랫폼의 부팅 복구 `recoverBotPlatformOnBoot` | `server.ts:328` | 막음 | 단계를 다시 대기열에 넣고 worktree를 맞춰요. estop 값만 따로 읽어요 |
| estop 때의 미디어 효과 표시 | `server.ts:392-405` | 막음 | 위 복구의 결과에 달려 있어요 |
| 미디어 복구 `MediaRecovery.reconcileInFlightEffects` | `server.ts:406-419` | 막음 | 외부 서비스에 되묻는 호출이에요 |
| `botRunDriver.reconcileUncertainMediaRuns()` | `server.ts:420` | 막음 | 봇 run의 상태를 옮겨요 |
| 봇 트리거 큐의 drain 연결 | `server.ts:421-423` | 막음 | 봇 run을 진행시켜요 |
| host와 projector(읽기 투영) `af.start()` | `server.ts:424` → `af/server-wiring.ts:316-321` | **켬** | 조회의 바탕이에요 |
| 이미지 생성 가능 여부 `images.refresh()` | `server.ts:426` | 막음 | 세션이 안 뜨므로 필요 없어요. 쓸 때 다시 확인해요 |
| **`lifecycle.start()`** | `server.ts:427` → `services/sessions/lifecycle.ts:62-91` | **막음** | **대기 중인 세션을 시작시켜요**(`startQueued`). 첫 메시지의 제목 생성 같은 모델 훅도 여기서 걸려요(`lifecycle.ts:110-135`) |
| `orchestration.start()` | `server.ts:428` | 막음 | 일을 벌여요 |
| GitHub 동기화 `github.start({sync})` | `server.ts:429` | 막음 | 외부 호출 |
| `redetector.start()` | `server.ts:431` | 막음 | 저장소마다 git을 돌리고 프로젝트 기록을 고쳐요(`services/projects/redetector.ts:41-60`). 세션 시작이 없으니 필요 없어요 |
| `usage.start()` | `server.ts:432` | 막음 | 사용량 화면은 이것 없이 읽혀요. backfill은 `normal`에서 |
| af inbox 다리 `createAfInboxBridge` | `server.ts:433-440` | 켬. 단 `observePr: false` | inbox 조회에 필요해요. PR 관찰자의 시작(`af/server-inbox.ts:84`)은 막아요 |
| `automations`, `factory` | `server.ts:441-442` | 막음 | 무인 실행. VM에서는 플래그도 꺼요 |
| `worktreeCleanup.start()` | `server.ts:443` | 막음 | 파일을 지워요 |
| `unwatchedApprovals.start()` | `server.ts:444` | 막음 | 기다린 승인을 거절해요. 재시작이 나이를 이어 주므로(`services/sessions/unwatched-approvals.ts:66-72`) 켜면 부팅 직후에 거절이 나갈 수 있어요 |
| `generatedImages.start()` | `server.ts:446` | 막음 | 세션에 알림을 붙여요 |
| `prFeedback`, `autoRetry`, `checksLoop` | `server.ts:447-449` | 막음 | 일을 벌여요 |
| `inboxSettler.start()` | `server.ts:451` | 막음 | 실패한 run을 정리해요 |
| `botRunDriver.start()` | `server.ts:452` | 막음 | 봇 run을 진행시켜요 |
| 업데이트 상태의 방송 구독 | `server.ts:453` | 켬 | 화면에 알리기만 해요 |
| 자체 업데이트 `updates.start()` | `server.ts:454` | 막음 | VM에서는 플래그도 꺼요 |
| `af.prepareHost()`, Serve 잔여 정리, `listen` | `server.ts:599-601` | 켬 | `prepareHost`는 host의 시작이에요(`af/server-wiring.ts:296`). Serve는 §3.4 |
| 서버 lock 쓰기 | `server.ts:620-626` | 켬 | 로컬 CLI가 서버를 찾아요 |
| 봇 연결의 MCP 엔드포인트 탐색 | `server.ts:627-629` | 막음 | 외부에 연결해요 |
| `searchBackfill.start()` | `server.ts:633` | 막음 | 검색은 이미 색인된 것으로 답해요(`services/search/backfill.ts:39-44`) |
| 도구 재확인 `setup.status({refresh: true})` | `server.ts:644-647` | 막음 | 프로바이더 CLI를 실행해요. 사람이 화면에서 누르면 돼요 |
| 홈 러너에 붙기 `startHomeRunner` | `server.ts:650` | 켬(붙기만) | 러너 유닛은 떠 있어요. 세션을 시작시키는 것이 전부 막혀 있어서 워커가 생기지 않아요 |
| 붙이기·큐·진행 루프, 충돌 추적 `afRuntime.start()` | `server.ts:652` → `af/runtime.ts:89-95` | 막음 | 워커를 붙여요 |
| `sandboxes.reattach()` | `server.ts:655` | 막음 | 컨테이너를 다시 띄워요(`execution/sandboxes.ts:288-299`). VM에서는 `dockerBackend`도 꺼요 |
| QA 배정(새로) | §8 | 막음 | 승인은 받아 두고 배정은 재개 뒤 |

수락 시험(CD-3)은 넷을 봐요.

1. "막음" 줄마다 시험 하나. 그 줄을 `boot-hold` 경로에 넣으면 그 시험이 실패해요.
2. **대기 중인 세션이 든 DB**로 `boot-hold` 서버를 띄워도 `startQueued`가 0번 불려요.
3. 가짜 호출기의 `af-calls.jsonl`에 `human`이 아닌 쓰기 호출이 0줄이고, 가짜 네트워크로 나간 요청이 0건이에요.
4. **표에서 빠진 것을 잡는 검사.** 모든 메서드 호출을 적는 가짜 서비스 묶음으로 `boot-hold` 기동을 돌려, 불린 시작 메서드의 집합이 위 표의 "켬" 목록과 **정확히 같은지** 봐요. 누가 "켬"을 하나 더하면 이 시험이 실패하고, 표와 같이 고쳐야 해요.

사람의 조작 가운데 `boot-hold`에서 되는 것은 조회, 취소, 보류와 일시정지, QA 승인, 재개예요. 취소는 언제나 돼요. **새 일을 시작하는 조작**(세션 시작, 화면의 run 시작)은 서버가 409(`host_boot_hold`)로 거절하고 "먼저 재개"를 보여요. 사람이 터미널에서 직접 친 `af start`는 Desk가 막지 않아요. af에는 이 모드가 없어요.

**`boot-hold`를 둔 이유.** 대역 밖 정지가 진짜 정지가 되려면 다시 켰을 때 워커가 저절로 살아나면 안 돼요. 대가는 점검 재부팅 뒤 사람이 한 번 눌러야 한다는 것이에요.

**`codeden host adopt`** — 격리된 복원본을 주인으로 올려요. VM의 로컬 CLI이고 root 도우미(`afdesk-hostctl`, §7.4의 재개와 같은 것)가 마운트를 바꿔요.

1. **원본의 쓰기를 먼저 거둬요.** 사람이 원본 인스턴스를 종료하고 원본이 쓰던 GitHub 자격과 Tailscale 노드를 폐기한 뒤, `--original-retired <인스턴스 id>`로 그 사실을 적어요. 도구는 이것을 확인할 수 없어요. 옛 자격이 거절되는 것을 EV-3가 증거로 남겨요. 복원본과 원본은 `host-id`가 같아서, 둘이 같이 살면 같은 카드에 워커를 붙여요.
2. `/data`를 읽기·쓰기로 다시 올리고 모드를 `adopting`으로 써요. 서버·러너·타이머는 여전히 안 떠요.
3. 사람이 `af hold --global --pause`를 쳐요(사람 전용 동사, §16.2). `adopt`는 af 상태를 바꾸지 않아요.
4. `codeden host adopt --commit`이 `af status --all --board`의 `global.hold`가 `{mode: "pause", drained: true}`인지 봐요(`CONTRACTS.md:844`). 아니면 거절해요.
5. Desk DB를 정화해요. §26.4의 복원과 같은 규칙이에요: `<home>/desk.server.lock`을 배타로 잡고(서버가 없음을 증명), **같은 파일시스템의 스테이징**에 사본을 만들어 정화하고, 검증한 뒤 `rename()`으로 바꿔요(`CONTRACTS.md:1163`). 정화는 기존 함수(`bots/backup/backup-restore.ts:72-103`의 `applyPostRestoreSafetyState`)를 쓰고, estop과 `policy_epoch`는 지금 값보다 내려가지 않아요.
6. QA 항목을 더해요: 끝나지 않은 작업은 `unknown`, 미결 QA 승인은 void, 임대는 회수.
7. 설치 토큰과 러너 lock을 다시 발급하고 세션을 전부 지워요(데스크톱, 폰, QA 노드).
8. 결속을 새 값으로 쓰고 모드를 `boot-hold`로 둬요. 재개는 사람이 따로 해요.

어느 단계에서 실패해도(디스크 부족 포함) 모드는 `adopting`에 남고 서버는 안 떠요. 다시 실행하면 5부터 멱등으로 가요.

## 8. 모바일 QA 분리

### 8.1 원칙

- **QA는 af의 입력이 아니에요.** QA 결과는 `run.done`, 병합, 릴리스, 카드 완료를 승인하지 않아요. 기존 계약도 `isAfRunDone: z.literal(false)`를 박아 뒀어요(`app/packages/contracts/src/harness-progress.ts:548`).
- **서버가 Mac에 명령을 보내지 않아요.** Mac이 당겨 가요. 서버가 줄 수 있는 것은 "등록된 suite 하나 + 커밋 SHA"뿐이에요.
- **실행은 app-qa CLI가, 빌드·설치·기기 선택은 Desk의 실행기가** 해요. app-qa는 이미 설치된 앱을 패키지 이름으로 몰아요(app-qa `README.md:33-34`).

### 8.2 단계

| 단계 | 구성 | 들어가는 것 | #135에 필요한가 |
|---|---|---|---|
| P0-a | **app-qa만.** Desk 없이 터미널에서 | 고정 smoke suite, `--run-id`, `--result-json` | 예. **가장 먼저** |
| P0-b | 같은 Mac의 Desk + app-qa | 요청·승인·실행·결과·QA 탭·폰 승인. **임대·claim·heartbeat는 없어요.** 서버가 같은 Mac에서 실행기를 직접 불러요 | 예 |
| P1 | VM의 Desk + Mac의 `codeden qa-node` | 임대, claim, heartbeat, 노드 세션, 업로드 | 예 |
| P2 | GitHub Actions의 가상 기기 | — | **아니오.** 이슈를 만들지 않아요. 비공개 저장소의 **남은 포함량과 지출 차단을 둘 다** 확인한 뒤 따로 골라요. 자동 유료 폴백은 없어요. Linux 2코어 $0.006/분 + macOS $0.062/분이면 20분 + 15분 한 세트가 $1.05예요([요금표](https://docs.github.com/en/billing/reference/actions-runner-pricing)). 기기 화면의 읽기·조작 권한 분리와 여러 워커 배정도 수요가 생길 때 봐요 |

### 8.3 자료 모델(Desk DB, 새 Drizzle 스키마 `schema-qa.ts`)

지금 QA 증거의 메타데이터는 메모리의 `Map`에만 있어요(`qa-evidence/store.ts:35`). 파일은 따로이고, 서버를 다시 켜면 메타데이터가 사라져요. §26.4대로 Drizzle 마이그레이션으로만 만들어요.

| 표 | 열쇠 | 주요 열 | 단계 |
|---|---|---|---|
| `qa_evidence_records` | `evidence_id` | 기존 `QaEvidenceRecord` 그대로. `Map`을 대체 | P0-b |
| `qa_requests` | `request_id`(클라이언트의 UUID) | `project_id`, **`af_run`**(core의 run id), `card_key`, `af_request_id`(있으면), `commit_sha`, `suite_id`, `suite_version`, `required_platforms`, `payload_sha256`, `state`(`draft`·`approved`·`closed`), `approved_by`, `approved_at` | P0-b |
| `qa_jobs` | (`request_id`, `platform`, `attempt`) | `state`(`queued`·`running`·`reported`·`unknown`·`cancelled`. P1에서 `leased` 추가), `cancel_requested_at`, `cause`(`initial`·`human_rerun`) | P0-b |
| `qa_job_leases` | (`request_id`, `platform`, `attempt`) | `node_id`, `lease_id`, `granted_at` | P1 |
| `qa_job_results` | (`request_id`, `platform`, `attempt`) | `status`, `code`, **`built_commit_sha`, `artifact_sha256`, `installed_sha256`**, `app_qa_run_id`, `device_id`, `device_name`, `os_version`, `required_test_ids`, `tests`, `failed_step`, `result_sha256` | P0-b |
| `qa_job_artifacts` | (`request_id`, `platform`, `attempt`, `artifact_id`) | `kind`, `rel_path`, `sha256`, `bytes` | P0-b |
| `qa_nodes` | `node_id`(서버가 만듦) | **`session_id`**, `project_ids`, `platforms`, `last_seen_at`, `state` | P1 |

- **실행의 단위는 플랫폼 하나예요.** Android 결과를 낸 뒤 iOS를 시작하기 전에 죽어도 Android의 결과는 그대로 남고 iOS만 다시 다뤄요.
- **연결의 열쇠는 core의 run id예요.** origin 없이 터미널에서 시작한 run도 카드(`key: run:<run>`)로 보이므로 `card_origin`만으로는 못 찾아요. `af_run`이 항상 있어요.
- 플랫폼은 `android`와 `ios`를 같은 표에서 다뤄요. 기존 관찰 layer(`android_qa_observation`, `harness-progress.ts:308-314`)는 수동 증거의 것이고 건드리지 않아요. 자동 QA의 결과는 이 표들이 원본이에요.
- 파일은 증거 뿌리 아래 `requests/<request_id>/<platform>/<attempt>/`에 둬요.

### 8.4 결과가 어느 빌드의 것인지

PASS가 승인한 커밋의, 실제로 설치된 바이너리의 것임을 사슬로 묶어요.

| 고리 | 누가 | 무엇을 |
|---|---|---|
| 1 | 승인 | `payload_sha256` = SHA-256(`project_id, af_run, commit_sha, suite_id, suite_version, required_platforms`). 본 것과 승인한 것이 같아요 |
| 2 | 실행기 | QA 전용 체크아웃에서 `git rev-parse HEAD == commit_sha`이고 작업 트리가 깨끗한지 본 뒤 빌드. **af가 관리하는 worktree는 쓰지 않아요** |
| 3 | 실행기 | 산출물의 SHA-256을 `artifact_sha256`으로 적어요(APK는 파일, `.app`은 정렬한 파일 목록의 해시) |
| 4 | 실행기 | 설치한 뒤 **기기에서 읽은** 설치본의 해시를 `installed_sha256`으로 적어요(Android는 설치된 `base.apk`, iOS Simulator는 앱 컨테이너) [추정: 두 플랫폼에서 읽어 낼 수 있는지는 QA-0에서 확인] |
| 5 | 실행기 → app-qa | `qa run --run-id dq-<요청>-<플랫폼>-<attempt>` — 결과가 이 id에 묶여요 |
| 6 | 서버 | `built_commit_sha == commit_sha`, `artifact_sha256 == installed_sha256`, `app_qa_run_id`가 그 작업의 것, 기기가 카탈로그의 전용 기기일 때만 PASS를 받아요. 하나라도 아니면 `BLOCKED(binding_mismatch)` |

화면은 카드, 커밋, 산출물 해시, 기기 이름과 OS, attempt를 같이 보여요.

### 8.5 요청, 승인, 인증

- **요청 만들기.** 같은 `request_id` + 같은 내용이면 기존 것을 돌려주고, 내용이 다르면 409예요. 커밋은 타이핑하지 않고 **서버가 이미 가진 af 투영**에서 골라요: 그 run의 PR 줄의 `sha`(board의 `prs[].sha`, `CONTRACTS.md:254`). QA 코드는 af를 부르지 않아요(LN-1의 lint 규칙). push되지 않은 커밋은 QA 노드가 가져올 수 없으므로, PR이 없는 run에는 요청을 만들 수 없어요. 봇·PM은 초안까지만 만들어요.
- **승인은 사람만.** 데스크톱 소유자와 `mobile:standard` 세션이에요. 읽기 전용 폰은 QA 승인이 거절돼요(GET·HEAD가 아닌 요청은 몇 가지 자기 관리 예외만 통과해요, `security.ts:174-194,385-400`). 승인 두 번은 한 번과 같아요(상태 CAS). Slack·GitHub 메시지와 MCP 도구는 승인이 아니에요.
- **노드의 인증(P1).** 지금의 페어링을 써요: `POST /api/network/tailscale/pair`(로컬, `routes/network.ts:403`)로 코드를 만들고 노드가 `POST /api/auth/pair/exchange`(`routes/api.ts:489`, `routes/network.ts:496`)로 세션을 받아요. 범위는 새 값 `qa:node`예요.
  - 페어링할 때 **서버가** `qa_nodes` 줄을 만들고 세션 id와 허용 프로젝트를 묶어요. 노드 id는 요청 본문이 아니라 **세션에서만** 나와요. claim, started, 업로드, report, 취소 확인 모두 그래요.
  - 지금의 주체 판정은 "`mobile:readonly`가 아니면 소유자"예요(`routes/harness-progress.ts:31-40`). 이것을 **허용 목록**으로 바꿔요: `mobile:standard`만 소유자, `mobile:readonly`는 읽기, 그 밖의 범위는 주체 없음(거절). 같은 판정을 쓰는 곳을 전부 찾아 고치는 것이 QA-6의 일이에요.
  - `tailscaleGate`(`security.ts:293-404`)에 가지를 더해요: `qa:node` 세션은 `/api/qa-node/*`와 `GET /api/health`만. `/api/auth/ws-ticket`도 못 써요. 모바일 세션은 `/api/qa-node/*`를 못 봐요.
- **실행기의 카탈로그.** Mac의 로컬 파일 `qa-suites.json`에 suite마다 저장소, 플랫폼별 빌드 argv, 산출물 경로, 앱 id, 전용 기기, **비어 있지 않은** 필수 테스트 id 목록이 있어요. 항목의 해시가 요청의 `suite_version`과 다르면 `BLOCKED(suite_mismatch)`예요.
- **기기 충돌.** 실행기는 한 번에 작업 하나만 해요. 두 번째는 `queued`로 기다려요.

### 8.6 임대, 멱등성, 단절(모델 13, P1)

| 상황 | 규칙 |
|---|---|
| 만료의 시계 | **서버만** 판정해요. 서버 프로세스의 단조 시계로 "이 프로세스가 TTL 동안 heartbeat를 못 봤다"를 재요. 벽시계와 노드의 시계를 쓰지 않아요. 서버가 다시 뜨면 모든 임대가 새 TTL을 받아요(재시작이 대량 만료를 만들지 않게) |
| claim 응답 유실 | 다시 claim하면 **같은 임대**를 받아요. 세대 상한은 없어요 |
| 시작 전 임대 만료 | `queued`로 돌아가요. 그 임대로 온 `started`는 거절돼요 |
| `started`와 기기 | 노드는 `started`의 **ack를 받은 뒤에만** 저널에 시작 표지를 쓰고 기기를 건드려요 |
| `started`의 ack 유실 | 서버는 이미 `running`이에요. 노드가 같은 임대로 다시 보내면 ack가 다시 와요. 그 사이 만료돼 `unknown`이 됐고 저널에 시작 표지가 없으면 노드가 반납하고 `queued`로 돌아가요 |
| 노드의 배타 예약 | 기기를 건드리기 전에 저널의 `(요청, 플랫폼, attempt)` 항목을 배타로 만들고(`O_EXCL`) `fsync`해요. 이미 있으면 **실행하지 않고** 저널의 것으로 보고해요 |
| 실행 중 임대 만료 | `unknown`("실행 미확인")이에요. **자동으로 대기열에 되돌리지 않아요** |
| 늦은 보고 | 같은 임대면 `unknown`에서도 받아 `reported`가 돼요 |
| 결과 기록 뒤 ack 유실 | 다시 보내요. `result_sha256`이 같으면 200(변화 없음), 다르면 409. 먼저 기록된 결과를 덮어쓰지 않아요 |
| 노드 부모만 죽음 | 자식이 기기에 남을 수 있어요. 재시작한 노드는 저널에 적어 둔 프로세스 그룹을 끝내고 기기를 반납한 **뒤에** `BLOCKED(interrupted)`를 보고해요. 자동 재실행은 없어요 |
| 취소 | 아래 |
| 다시 실행 | 사람이 누를 때만 그 플랫폼의 attempt가 늘어요. 옛 attempt와 그 늦은 보고는 기록으로 남고 현재 판정을 바꾸지 않아요 |

**"취소 완료"의 정의.** 서버가 "이 작업은 기기에서 실행 중이 아니고 앞으로도 시작할 수 없다"를 아는 때예요. 세 길이 있어요.

1. 아무도 쥐지 않았다(`queued`) → 바로.
2. 시작 전 임대였다 → 임대를 거두면 돼요. 기기 시작에는 새 `started`의 ack가 필요하고, 취소된 작업은 ack를 주지 않아요. 노드의 확인이 필요 없어요.
3. `running`이나 `unknown`이었다 → **노드가 프로세스를 끝내고 기기를 반납한 뒤 확인했을 때만.** 그때까지는 "취소 요청됨", 노드가 없으면 "취소 요청됨 · 노드 오프라인"이에요.

시안의 "노드가 확인한 뒤에만"은 2번과 맞지 않아서 이렇게 고쳤어요.

**모델.** 새 파일 `design/model/qa_lease_model.py`(모델 13)예요. af의 절차가 아니라서 `abort_model.py`에 넣지 않고, `gates_model.py`처럼 탐색기를 빌려 써요. 결과예요(소스와 출력은 부록 B).

| 설정 | 상태 | 전이 | 결과 |
|---|---|---|---|
| 설계(모든 장치 켬) | 202 | 632 | 반례 0, 순환 0 |
| 겹침: 시계가 뛰어 임대가 일찍 만료 | 209 | 730 | 반례 0 |
| 겹침: 노드 저널의 배타 예약 끔 | 202 | 632 | 반례 0. 설계에서는 예약의 거절 가지에 닿는 전이가 **0개**라서 켠 것과 수치가 같아요(아래) |

| 성질 | 뜻 |
|---|---|
| Q1 (안전) | 작업 하나는 기기에서 한 번만 실행을 시작한다 |
| Q2 (안전) | 기록된 결과는 바뀌지 않는다(처음 기록된 값과 같다) |
| Q3 (안전) | 서버가 끝 상태(결과 기록됨, 취소 완료)로 보이면 기기는 점유돼 있지 않다 |
| Q4 (수렴) | 노드와 연결이 살아 있는 끝 상태는 결과 기록됨 또는 취소 완료다 |
| Q5 (수렴) | 노드가 없는 끝 상태에 임대나 실행 중이 남지 않는다 |

| 변이 | 끄는 장치 | 깨져야 할 성질 | 결과 |
|---|---|---|---|
| `qa_requeue_running` | 실행 중 만료를 대기로 되돌림 | Q3 (그리고 Q1은 **나오면 안 됨**) | Q3. Q1은 안 나옴 |
| `qa_requeue_no_journal` | 위 + 저널 예약 없음 | Q1 | Q1, Q3, Q4 |
| `qa_rerun_on_restart` | 재시작 뒤 저널을 무시하고 재실행 | Q1 | Q1, Q4 |
| `qa_no_start_ack` | ack 없이 기기 실행 시작 | Q3 | Q3, 순환 |
| `qa_overwrite` | 다른 내용의 재보고가 덮어씀 | Q2 | Q2. 274 상태·888 전이. 덮어쓴 상태를 실제로 만들고 "처음 기록과 다르다"를 상태에서 검사해요 |
| `qa_cancel_optimistic` | 누르자마자 "취소 완료" | Q3 | Q3 |
| `qa_no_reap` | 남은 자식을 확인하지 않고 보고 | Q3 | Q3 |
| `qa_no_late_report` | 미확인 뒤의 늦은 보고를 받지 않음 | Q4 | Q4 |
| `qa_no_lease_expiry` | 임대에 기한 없음 | Q5 | Q5 |

모델이 가르쳐 준 것 하나: 실행 중 만료를 되돌리면 노드 저널이 **두 번 실행**은 막아 주지만, 서버가 그 작업을 "대기"로 보는 동안 사용자가 취소하면 기기가 도는 중에 "취소 완료"가 나와요(Q3). 그래서 되돌리지 않는 규칙이 주 장치이고 저널은 겹침이에요.

저널의 배타 예약은 설계의 모델에서 한 번도 발동하지 않아요. 서버가 실행 중인 작업을 다시 내주지 않으므로 거절 가지에 닿는 전이가 0개예요(세어 봤어요). 이 장치가 하는 일은 변이 둘의 차이로만 보여요: 되돌림만 켜면 거절 가지에 6번 닿고 Q1이 안 나와요. 되돌림에 예약까지 끄면 Q1이 나와요. 스크립트는 앞의 것에서 "Q1이 나오면 실패"도 같이 검사해요.

P0-b는 이 모델에서 연결이 늘 살아 있고 실행기가 서버 안에 있는 부분이에요. 저널의 배타 예약, 자식 종료 뒤 보고, 먼저 온 결과 우선은 P0-b에서도 같아요.

### 8.7 증거의 저장

지금의 `POST /api/qa-evidence`는 파일이 이미 디스크에 있다고 보고 메타데이터만 받아요. 검증은 증거 뿌리가 있고 배열이 비지 않았을 때만 돌고, 실패는 400이에요(`qa-evidence/store.ts:51-56`). 업로드가 없어요.

- **업로드(P1).** `PUT /api/qa-node/jobs/<요청>/<플랫폼>/<attempt>/artifacts/<artifact_id>`에 바이트와 `sha256`·`bytes`를 보내요. 서버는 같은 디렉터리의 임시 파일에 쓰고 → `fsync` → 해시와 크기 대조 → `rename` → 디렉터리 `fsync` → **그 뒤에** DB 줄을 써요. P0-b는 같은 기계라서 같은 절차를 파일 복사로 해요.
- **한도.** 파일 하나 20MB, 작업 하나 200MB, QA 증거 전체 5GB(설정값). 그리고 데이터 볼륨의 빈 공간이 2GB 아래면 507로 거절해요. **QA 업로드가 원장과 취소 표지가 쓸 공간을 먹지 않게** 하려는 것이에요.
- **같은 내용 재전송은 200, 다른 내용은 409.** 덮어쓰지 않아요.
- **재시작 뒤 정리.** 임시 파일과, DB 줄이 없는 한 시간 넘은 파일을 지워요.
- **결과 보고의 트랜잭션**이 참조한 증거가 디스크에 있고 해시가 맞는지 다시 봐요. 없으면 409(`evidence_missing`)이고 결과는 기록되지 않아요.
- **상태별 증거 요건.** PASS와 FAIL은 `summary_json`과 리포트가 있어야 해요. BLOCKED는 사유 코드만으로 돼요(기기가 없으면 스크린샷도 없어요).
- **`ENOSPC`.** 파일 쓰기에서 나면 507. DB에서 나면 결과가 기록되지 않고 노드는 저널을 쥔 채 나중에 다시 보내요. 노드 저널에서 나면 기기를 건드리기 **전**이라 실행하지 않아요. 어느 경우에도 PASS가 생기지 않아요.

### 8.8 판정과 화면

| 값 | 뜻 | 되는 때 |
|---|---|---|
| **PASS** | 판정했고 통과 | 필수 테스트 id **전부**가 결과에 있고 전부 PASS, 목록이 비어 있지 않고 카탈로그와 같고, §8.4의 사슬이 맞을 때만 |
| **FAIL** | 판정했고 실패 | 설치·실행했고 필수 테스트 하나 이상이 FAIL |
| **BLOCKED** | 판정할 수 없었음 | 기기 없음·미준비, 빌드·설치 실패, 인프라 오류, 필수 테스트 미실행·0개, 리포트 없음, 결속 불일치, 실행 도중 중단. `code`에 사유 |
| **미확인** | Desk가 모름 | 임대 뒤 노드가 사라짐, 실행 중 만료, 복원 정화. 끝 상태가 아니에요 |

- app-qa의 `qaStatus`(PASS·FAIL·INCONCLUSIVE·BLOCKED·NOT_RUN·SKIPPED, app-qa `src/report/status.ts`)는 닫힌 쪽으로 옮겨요: PASS→PASS, FAIL→FAIL, 나머지는 BLOCKED.
- **전체 표시**는 계산해요. 필수 플랫폼의 현재 attempt가 **전부 PASS일 때만** 전체 PASS. 하나라도 FAIL이면 FAIL, 아니면 BLOCKED, 아니면 미확인, 아니면 대기.
- **화면은 셋이에요.** 폰이 네이티브 앱이라 웹만으로는 "폰 LTE에서 승인"이 안 돼요.

| 화면 | 패키지 | 하는 일 |
|---|---|---|
| 태스크의 QA 탭 | `app/apps/web` | 요청, 승인, 플랫폼별 결과, 증거, 취소, 다시 실행 |
| iOS 앱 | `mobile/ios` | 요청 조회, 승인(`mobile:standard`), 결과와 증거. 지금 증거 조회는 `/api/harness-progress/qa-evidence`를 써요(`SurfaceRepository.swift:103-108`) |
| Android 앱 | `mobile/android` | 같음(`ReadOnlyRepositoriesImpl.kt:72`) |

- **되돌아오기.** 폰이 백그라운드나 단절에서 돌아오면 같은 core run id, 같은 QA 요청, 같은 attempt를 다시 읽어요. 화면의 주소는 `af_run` + `request_id`예요.
- **알림.** 실패·BLOCKED·미확인이 기록되면 `qa.result` 이벤트를 내고 푸시 dispatcher가 받아요(지금은 `bot.approval_created`만 봐요, `push/push-dispatcher.ts:37-39`). 본문은 core run id, QA 요청, 플랫폼, 실패 단계, 세션이 있어야 열리는 증거 링크예요. 결과를 봇의 원래 요청으로 돌려주는 연동은 P0 뒤로 미뤄요.

### 8.9 app-qa와 증거 보호

- **app-qa에 더할 것.** 지금 `qa run`은 판정 집계, QA 상태, 리포트 경로, 선택적으로 JUnit 경로를 사람이 읽는 줄로 찍어요(app-qa `src/cli/commands/run.ts:68-72`). 기계가 읽을 안정된 결과가 필요해요: `--result-json <파일>`(`RunSummary`를 그대로)과 `--run-id <id>`. 지금 `RunStore`는 기존 디렉터리를 거부하지 않으므로(`src/runner/store.ts:16-17`), `--run-id`를 주면 run 디렉터리를 **배타로** 만들고 이미 있으면 기기를 건드리기 전에 2로 끝나게 해요.
- **P0의 고정 suite는 탭·입력을 하지 않아요.** app-qa에서 대상을 누르거나 입력하는 동작은 결정적으로 안전한 대상이어도 Jev의 commit 확인을 거치고, 답을 못 받으면 실행하지 않아요(app-qa `src/runner/prepare.ts:190-213`). 이 게이트를 **풀지 않아요.** 키와 키 파일이 없는 환경에서 도는 P0 suite는 앱 실행과 첫 화면의 고정 문구 확인까지예요. 탭·입력이 필요한 회귀(페어링, 재연결)는 app-qa가 아니라 **프로젝트의 Espresso·XCUITest**에 남겨요(이슈 댓글 3의 작업 순서 2). 그 시험을 Desk의 QA 요청으로 돌리는 것은 #135의 범위가 아니에요.
- **실행 계정.** QA 노드와 빌드는 전용 macOS 계정에서 돌아요. 그 계정에는 소유자의 SSH 키, 서명 키, 스토어 자격, 운영 토큰이 없어요(K4). 후보 커밋의 빌드 스크립트가 그 계정에서 도는 것은 피할 수 없어요. 그래서 `codeden qa-node`는 claim하기 전에 계정을 검사해요(QA-7): `~/.ssh`에 개인키 0개, `ssh-add -l`의 키 0개, 키체인의 코드 서명 신원 0개(`security find-identity -v -p codesigning`), `gh auth status`가 로그인 없음. 하나라도 있으면 claim하지 않고 끝나요.
- **증거의 내용.** app-qa의 PNG는 비식별화되지 않아요(app-qa `src/runner/sanitize.ts`). iOS 초기화는 그 Simulator의 키체인을 재설정해요(app-qa `src/drivers/ios.ts`). 그래서 전용 AVD·Simulator와 합성 데이터만 쓰고, 증거는 세션이 있어야 내려받아요.
- **실기기가 필요한 것**(생체 인증, PIN, 실제 푸시)은 필수 테스트에 넣지 않고 "실기기 확인 필요(자동 판정 없음)" 줄로 보여요. Simulator 결과로 통과시키지 않아요. 보유 기기에서 한 확인은 수동 증거로 따로 남겨요(EV-2의 마지막 칸).

## 9. 보안 — 위협과 막는 장치

| # | 위협 | 막는 장치 | 남는 위험 |
|---|---|---|---|
| 1 | 인터넷에서 VM에 닿음 | 보안 그룹 인바운드 0, 서버는 loopback, sshd는 방화벽이 `tailscale0`만, Funnel 끔 | Tailscale 계정 탈취 → 2단계 인증. 사람의 일 |
| 2 | tailnet의 허용되지 않은 기기 | ACL(§3.4). 허용 기기의 성공과 미허용 기기의 거절을 둘 다 시험 | 소유자 기기가 뚫리면 VM도 뚫려요 |
| 3 | Mac의 다른 프로세스가 포워드 포트로 VM의 `/mcp`·설치 토큰 길에 닿음 | 포워드는 attach 진입(4327)으로만(`permitopen`). 거기서 `/mcp`는 404, 설치 토큰은 거절 | — |
| 4 | 데스크톱의 자격이 다른 서버로 감(포트 충돌, 재접속) | `ExitOnForwardFailure`, 교환 전 `instanceId` 대조, 세션은 Origin에 묶임, SSH가 죽으면 요청 차단, 실패 때 로컬 서버로 넘어가지 않음 | Mac의 같은 사용자 프로세스가 앱의 메모리를 읽을 수 있으면 세션을 얻어요. 12시간짜리이고 지울 수 있어요 |
| 5 | Mac의 워커·에이전트가 `af --remote`로 사람 전용 동사를 냄 | 범위 안이면 거절. tty는 로컬 판정이 Human일 때만(§4.2). `AcceptEnv` 비움 | 범위 밖에서 pty를 흉내 내는 로컬 프로그램은 로컬에서도 같은 일을 해요. 기존 한계 |
| 6 | 폰 세션으로 과한 일 | 기존 `tailscaleGate`의 거절 목록, 읽기 전용의 변경 금지 | — |
| 7 | QA 노드(또는 뚫린 Mac)가 VM을 조종 | `qa:node`는 `/api/qa-node/*`만. 노드 id는 세션에서만. 다른 노드의 작업에는 못 씀. SSH 자격 없음 | 거짓 PASS를 보고할 수 있어요 → QA는 아무것도 자동 승인하지 않아요 |
| 8 | 뚫린 VM이 Mac에서 명령을 실행 | VM은 Mac으로 연결을 시작하지 못함. 서버가 주는 것은 suite id와 커밋 SHA뿐 | 후보 커밋의 빌드 스크립트는 Mac에서 돌아요 → 전용 계정(§8.9) |
| 9 | 워커가 GitHub 쓰기 자격을 얻음 | §5.2. 워커와 러너의 환경, 저장소 설정, 로그, 스냅숏에 없음. `publish` 한 호출의 환경에만. 러너는 다른 유닛 | 같은 uid라서 자격 파일과 `publish` 프로세스의 환경을 일부러 읽으면 읽혀요. 최소 권한 토큰 + SEC-1 |
| 10 | 재해 복구 사본에서 비밀이 샘 | 모델 키·GitHub 자격·노드 키는 루트 볼륨. 스냅숏은 암호화하고 접근을 좁힘([EBS 암호화](https://docs.aws.amazon.com/ebs/latest/userguide/ebs-encryption.html)) | 설치 토큰, 세션 해시, vault, 쿠키는 사본에 있어요 → 비밀이 든 사본으로 다루고 `adopt`가 다시 발급·삭제 |
| 11 | 복원한 VM이 옛 승인·예약으로 일을 벌임, 원본과 같이 삶 | 읽기 전용 마운트의 격리, 볼륨 id 결속, `adopt`의 원본 폐기 확인과 정화. 공개키 목록·유닛·자격은 루트 볼륨이라 복원한 볼륨에서 오지 않음 | 원본 폐기는 사람이 해요. 도구는 확인하지 못해요 |
| 12 | 요금 폭주 | 유료 run은 #135 밖. 무인 실행 금지(`boot-hold`, `automations`·`factory` 끔) | AUTH-1에서 다뤄요 |
| 13 | QA 업로드가 디스크를 채워 취소를 막음 | 한도와 빈 공간 하한(§8.7) | af 자신의 `ENOSPC`는 고장 모델대로 |
| 14 | 워커의 외부 통신 | 이 설계는 막지 않아요. 등급 A는 수명의 장치이지 격리가 아니에요 | SEC-1(run 단위 외부 통신 차단, `G7`·`DC-1b`와 같이) |
| 15 | 워커(같은 uid)가 SSH 공개키를 더하거나 포워드 전용 키의 제한을 지움 | 공개키 목록은 root 소유의 `/etc/ssh/authorized_keys.d/afdesk`. 홈의 `authorized_keys`는 sshd가 보지 않음 | — |
| 16 | 재부팅 뒤 대기 중이던 세션·봇 run이 저절로 시작 | `boot-hold`의 기동 경로는 "켬" 목록만(§7.4). 목록과 정확히 같은지 시험 | 사람이 터미널에서 직접 시작한 것은 막지 않아요 |

## 10. 계약 변경 제안 (승인 필요)

이 문서는 `CONTRACTS.md`, `DESIGN.md`, 모델 파일을 고치지 않았어요. 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8: 모델 먼저 → 반례 0 → SPEC)로 승인받아 DS-0에서 반영해요.

| # | 문서·절 | 제안 |
|---|---|---|
| 1 | `DESIGN.md` §9.2 G9, §0.6 T9 | **G9 부분 개정.** "127.0.0.1에만 바인딩"은 유지. "끈다"를 "`remoteAccess`(LAN 비밀번호 방식)는 끈다. 헤드리스 호스트에서는 tailnet 안의 SSH 포워드와 Tailscale Serve를 켠다"로. 진입별 접근표(§3.2)를 계약에 넣음 |
| 2 | `DESIGN.md` §0.8 | 새 항목 **"상시 운영 VM(헤드리스 호스트)"**. 착수 조건: UD2 재결정, 일반 사용자의 등급 A. "VM 검증 환경"과 "원격 러너"의 두 줄은 그대로 |
| 3 | `DESIGN.md` §0.5 UD2 | 재결정 문구: "원격 VM의 워커는 API 키. 구독 토큰은 사용자가 약관을 확인한 뒤의 선택지. 인증 파일 복사 금지" |
| 4 | `CONTRACTS.md` §3, §3.1, §5.3 | `af remote add/list/remove`, `af --remote`. 자식으로 띄움, argv 인용, 지원 동사 목록, 종료 코드 **75**, 로컬 주체 판정이 먼저(범위 안은 거절), pty 규칙, 환경 전달 없음 |
| 5 | `CONTRACTS.md` §6.6 | 줄 추가: "헤드리스 호스트의 상시 OS 타이머 — `afdesk`의 user 유닛. 10초마다 `af reconcile --all --timeout 5`, 정확도 1초. 재부팅을 넘는다(linger). 격리에서는 돌지 않는다" |
| 6 | `CONTRACTS.md` §7.2·§8, `DESIGN.md:266` | 화면의 표시 규칙(§6.2): 카드는 `card_state` 그대로, 띠 다섯 가지, "미접수"를 확정하지 않음, 4의 `pending`을 읽음, 취소의 대상 고정(`card` 형태를 화면의 취소에서 쓰지 않음). `DESIGN.md:266`의 "미접수"를 "접수 여부 미확인"으로 |
| 7 | `CONTRACTS.md` §7.1 | 호출기는 `publish`에만 GitHub 자격을 자식 환경에 싣는다. 서버의 환경과 로그에는 두지 않는다(K3) |
| 8 | `CONTRACTS.md` §26.4 | 재해 복구 사본과 Desk 백업의 구분(§7.2). 헤드리스 호스트의 결속·모드·`adopt`(§7.4). 모드는 부팅마다 `boot-hold`에서 시작하고, 재개는 서버를 `normal`로 다시 띄움. `boot-hold`의 기동 경로는 "켬" 목록만. 정화 항목 추가(QA 작업 → `unknown`, 미결 QA 승인 void, 임대 회수, 설치 토큰과 러너 lock 재발급, 세션 전부 삭제) |
| 9 | `CONTRACTS.md` 새 절(§27 제안) "모바일 QA" | `qa_*`는 Desk 영역이고 af의 입력이 아님. 승인은 사람만. 결과와 빌드의 결속(§8.4). 판정의 정의(§8.8). 임대·보고·취소의 규칙(§8.6). 증거 저장(§8.7) |
| 10 | `M1.md` §7 | E-8–E-10에 "터미널 쪽이 `af --remote`"인 경우. E-8의 `--origin` 취소는 그대로 두되, 화면의 취소는 대상 고정임을 적음 |
| 11 | TS 코드 계약 | `app/packages/contracts`: `MobileScope`에 `"qa:node"`와 `"desktop:attach"`(`network.ts:236`), 진입 종류에 `"ssh-attach"`, QA 스키마, 호스트 모드, `HealthResponse.instanceId`. `afdesk-flags.ts`의 `AfdeskFlags`에 `headlessHost` |
| 12 | `design/model/` | `abort_model.py`에 모델 12와 변이 10개(부록 A). 모델 1–4의 전이는 그대로, F2 설명에 출처 한 줄. 새 파일 `qa_lease_model.py`에 모델 13과 변이 9개(부록 B). 새 모델은 **변이마다 기대 성질을 검사**. `output.txt`, 새 `qa_output.txt`, `README.md` 갱신 |
| 13 | `CONTRACTS.md` §4.1·§24, `M4.md` K16 | 헤드리스 호스트의 배치(§6.3): linger가 켜진 사용자 매니저, `afdesk-root.service`, 서버·러너·상시 타이머는 user 유닛, 부팅 가드만 시스템 유닛. 등급은 user 유닛 안과 SSH 세션 양쪽에서 A여야 함 |

## 11. 구현 분해

한 패키지 = 한 브랜치 = 한 PR이에요. 저장소가 다르면 이슈도 그 저장소에 열어요.

**PR을 열기 전(2026-12-02 전).** 대상 저장소마다 아래가 0으로 끝나야 해요(`AGENTS.md:11-14`). 아니면 PR을 열지 않고 사람에게 물어요. `agentflow-desk`, `agentflow-core`, `app-qa`, 그리고 리허설이 PR을 여는 시험용 저장소 모두예요.

```bash
set -euo pipefail
R=<owner>/<repo>
states=$(gh api "repos/$R/actions/workflows" --jq '.workflows[].state')   # gh 가 실패하면 여기서 1로 끝난다
! printf '%s\n' "$states" | grep -v '^disabled_manually$' | grep -q .
```

**SHA 고정.** core와 app-qa는 병합된 SHA를 쓰는 쪽에 박아요: `deploy/vm/versions.env`에 core의 SHA, QA 실행기의 설정에 app-qa의 SHA. "최신"을 쓰지 않아요.

**시험의 틀.** 패키지마다 `IMPLEMENTER-GUIDE.md:74`의 순서예요: 시험을 먼저 쓰고, 실패를 보고, 구현하고, 통과를 보고, **장치를 끄고 다시 실패를 봐요.** 아래 표의 "끄면 실패"가 그 장치예요.

**시험이 0개여도 통과하는 명령을 쓰지 않아요.** 이 저장소의 vitest는 고른 시험이 없어도 0으로 끝나요(`app/vitest.config.ts:269`의 `passWithNoTests: true`). `cargo test <필터>`도 맞는 시험이 없으면 성공이에요. 그래서 수락 명령은 아래 틀을 거쳐요. 틀은 **고른 시험의 수**를 단언해요.

```bash
# vt <시험 파일…> : 파일마다 시험이 1개 이상 돌았고, 건너뛴 것·todo·실패가 0이어야 0
vt() {
  local out; out=$(mktemp) || return 1
  ( cd app && pnpm exec vitest run "$@" --reporter=json --outputFile="$out" ) || return 1
  jq -e --argjson files "$#" '
    .success == true and .numFailedTests == 0 and .numPendingTests == 0 and .numTodoTests == 0
    and ([.testResults[] | select((.assertionResults | length) > 0)] | length) == $files' "$out" >/dev/null
}
# ct <크레이트> <필터> : 맞는 시험이 1개 이상일 때만 돌린다. 0개면 1
ct() {
  local n; n=$(cargo test -p "$1" "$2" -- --list 2>/dev/null | grep -c ': test$') || return 1
  cargo test -p "$1" "$2"
}
```

- `vt`의 파일 경로는 `app/` 기준이에요. 필드 이름(`success`, `numPendingTests`, `testResults[].assertionResults`)은 설치된 vitest 5.1.0의 JSON 리포터 소스에서 확인했어요. **틀 자체는 돌려 보지 않았어요.** 첫 패키지가 "없는 파일을 주면 1"을 한 번 확인해요.
- pytest는 모은 시험이 없으면 5로 끝나요([종료 코드](https://docs.pytest.org/en/stable/reference/exit-codes.html)). 그래도 출력의 통과 수를 같이 봐요.
- 그 밖의 실행기(`node --test`, `swift test`, Gradle)는 표의 명령이 실행된 시험의 수를 직접 봐요.

### 11.1 순서

```mermaid
flowchart LR
  PF0["PF-0 사전 확인"] --> DS0["DS-0 설계 변경 + 모델"]
  DS0 --> CT1["CT-1 contracts"]
  DS0 --> CD1["CD-1 core: af --remote"]
  DS0 --> CD2["CD-2 deploy/vm"]
  PF0 --> QA0["QA-0 app-qa 단독 P0"]
  CT1 --> QA1["QA-1 server: QA 영속화"]
  QA0 --> QA2["QA-2 server: 요청·승인·실행기"]
  QA1 --> QA2
  DS0 --> LN1["LN-1 scripts: lint 규칙"]
  LN1 --> QA2
  QA2 --> QA3["QA-3 web: QA 탭"]
  QA2 --> QA4["QA-4 mobile/ios"]
  QA2 --> QA5["QA-5 mobile/android"]
  QA3 --> EV2["EV-2 P0 증거"]
  QA4 --> EV2
  QA5 --> EV2
  QA2 --> CD3["CD-3 server: 호스트 모드"]
  CT1 --> CD3
  CD3 --> CD4["CD-4 server: attach 진입·세션·Serve"]
  CD4 --> CD5["CD-5 server: publish 자격"]
  CD4 --> CD6["CD-6 cli: host·session"]
  CT1 --> CD7["CD-7 web: 띠와 모드"]
  CD3 --> CD7
  CD6 --> CD8["CD-8 desktop: 원격 붙기"]
  CD7 --> CD8
  CD2 --> BK1["BK-1 deploy/vm: 사본과 복원"]
  CD6 --> BK1
  CD1 --> EV1["EV-1 Lima 리허설"]
  CD2 --> EV1
  CD5 --> EV1
  CD8 --> EV1
  EV1 --> EV3["EV-3 AWS + 복원 훈련"]
  BK1 --> EV3
  CD5 --> QA6["QA-6 server: 노드 API·임대"]
  QA6 --> QA7["QA-7 cli: qa-node"]
  QA7 --> EV4["EV-4 P1 증거"]
  EV2 --> EV4
  EV3 --> EV4
```

server 패키지의 병합 순서는 QA-1 → QA-2 → CD-3 → CD-4 → CD-5 → QA-6이에요. P0가 먼저예요. LN-1은 QA-2 앞이에요(QA 코드가 호출기를 import하지 못하게 하는 규칙이 먼저 있어야 해요). CD-3이 QA 배정을 막는 것을 검사하므로 QA-2 뒤예요. CD-7의 모드 배너는 CD-3의 호스트 모드가 있어야 해요. P1 증거(EV-4)는 P0 증거(EV-2)와 AWS 이전(EV-3) 둘 다의 뒤예요.

### 11.2 하위 이슈

| ID | 패키지 | 내용 | 수락 명령 | 수락 기준과 "끄면 실패" |
|---|---|---|---|---|
| PF-0 | 없음(증거만) | Lima에 Ubuntu 24.04를 띄우고 손으로: 일반 사용자 `afdesk`, `loginctl enable-linger afdesk`, 지금의 core 설치, 사용자 매니저 안에서 `af scope init --delegate`. 세 저장소의 CI 사전 검사 | `U`는 `sudo -u afdesk env XDG_RUNTIME_DIR=/run/user/<uid>`의 줄임이에요. ① `limactl shell afdesk-pf -- U systemd-run --user --wait --pipe --collect <af> doctor \| jq -e '.doctor.scope.grade == "A" and .doctor.recovery.timer == true'` ② VM 안에서 `ssh afdesk@localhost <af> doctor \| jq -e '.doctor.scope.grade == "A"'` ③ `limactl shell afdesk-pf -- lsblk -o NAME,SERIAL,MOUNTPOINT` ④ 위의 CI 검사 | ①은 **user 유닛 안**, ②는 **SSH 세션**이에요(§6.3의 두 호출 자리). 둘 다 등급 A이고(`CONTRACTS.md:286`. 출력의 자리는 core `af-cli/src/doctor.rs:1807-1820`) `.doctor.scope.root`가 같으며 `…/user@<uid>.service/…/afdesk-root.service/afdesk` 꼴. `sudo -u afdesk <af> doctor`처럼 **사용자 매니저 밖에서 잰 값은 증거로 쓰지 않아요.** ②의 세션에서 가짜 워커로 시작한 run의 워커 pid가 그 뿌리 아래에 있고(`/proc/<pid>/cgroup`), SSH를 끊어도 살아 있음(끄면 실패: `disable-linger`면 죽음). `af doctor`에 oomd 경고가 없음. 하나라도 아니면 **멈추고 묻기**(§12의 2번). 추가 디스크의 serial이 비어 있지 않고 디스크마다 다름. CI 검사 0 |
| DS-0 | `design/` | §10의 1–10·12·13 | `cd design/model && python3 -I abort_model.py > /tmp/a.txt && diff /tmp/a.txt output.txt` · `python3 -I gates_model.py > /tmp/g.txt && diff /tmp/g.txt gates_output.txt` · `python3 -I qa_lease_model.py > /tmp/q.txt && diff /tmp/q.txt qa_output.txt` · `d=$(git diff main -- design/model/output.txt) && ! printf '%s\n' "$d" \| grep -q '^-[^-]'` | 세 명령이 0. 넷째는 `output.txt`에 **지워진 줄이 없음**(더하기만)이고, `git diff`가 실패하면 통과하지 않아요. 모델 12: 4,588 상태, 반례 0, 변이 10/10. 모델 13: 202 상태, 반례 0, 변이 9/9. 끄면 실패: 변이마다 지정한 성질이 안 나오거나 나오면 안 되는 성질이 나오면 스크립트가 1로 끝남. 소유자의 설계 변경 승인 |
| CT-1 | `app/packages/contracts` | §10의 11 | `cd app && pnpm --filter @codeden/contracts typecheck` · `vt packages/contracts/test/network.test.ts packages/contracts/test/qa.test.ts packages/contracts/test/host-mode.test.ts` | 통과. 기존 값은 그대로(추가만). 끄면 실패: `MobileScope`에서 `"qa:node"`를 빼면 `qa.test.ts`가 실패 |
| CD-1 | core `crates/af-cli` | §4.1–4.2 | `ct af-cli remote` · `set -o pipefail; python3 -m pytest -q tests/afdesk/test_remote.py \| tee /tmp/cd1.txt && grep -Eq '[1-9][0-9]* passed' /tmp/cd1.txt` | pytest는 하네스가 빌드한 실행 파일을 써요(전역 설치본 아님). **가짜 `ssh`는 sshd처럼 동작해야 해요**: 목적지 뒤의 인자를 공백으로 이은 **한 문자열**을 `sh -c`에 넘겨요. 인자 배열을 그대로 `exec`하는 가짜는 원격 셸의 해석을 건너뛰어서 인용이 틀려도 통과하므로 금지예요. 실제 sshd의 양 끝은 EV-1에서 봐요. 공백·따옴표·`$()`·빈 인자가 그대로 도착. 표준 오류가 표준 출력과 섞이지 않음. 원격 코드 0·1·2·3·4·78 그대로. 닿지 못하면 75. 원격이 130이나 신호로 끝나도 75. `scope`·`work`·`tools`는 2. **범위 안에서 부르면 2.** `CI=1`이면 tty가 있어도 pty 없음. `AF_HUMAN_SURFACE=1`을 줘도 원격의 주체가 Human이 아님. 호출 뒤 로컬 상태 뿌리에 새 파일 0. 끄면 실패: 인용을 끄면 argv 시험이, 로컬 주체 판정을 끄면 범위 안 시험이 실패 |
| CD-2 | `deploy/vm/`(새로) | 멱등 `provision.sh`: 사용자와 linger, bind 마운트(§7.1), `af scope init --delegate`, 시스템 유닛 하나와 user 유닛 셋과 `user@<uid>.service`의 drop-in(§6.3), sudoers의 `afdesk-hostctl`, 방화벽, sshd 설정(`AuthorizedKeysFile /etc/ssh/authorized_keys.d/%u`)과 공개키 틀(§3.3), tailnet 정책, Lima 템플릿, `versions.env`, 운영 문서 | `limactl start --name afdesk-reh deploy/vm/lima.yaml` · `limactl shell afdesk-reh -- sudo /opt/afdesk/provision.sh --check` · `limactl shell afdesk-reh -- sudo /opt/afdesk/check-scope.sh` · `limactl shell afdesk-reh -- sudo /opt/afdesk/check-sockets.sh` · `limactl shell afdesk-reh -- sudo /opt/afdesk/check-state-root.sh` | `--check`가 0. `check-scope.sh`: PF-0의 ①②와 같은 두 자리에서 등급 A이고 뿌리가 같음. 서버와 러너 유닛의 cgroup이 `user@<uid>.service/app.slice/` 아래, 가짜 워커의 cgroup이 `afdesk-root.service/afdesk/` 아래(끄면 실패: 서버를 시스템 유닛으로 옮기면 1). `check-sockets.sh`가 듣는 소켓을 §3.6의 목록과 **정확히** 비교해 0(끄면 실패: 방화벽 규칙을 지우거나 서버를 `0.0.0.0`으로 띄우면 1). `check-state-root.sh`가 SSH 호출·타이머 유닛·서버의 `af state-root` 출력이 같음을 봄. `systemctl --user stop afdesk-server` 뒤 러너와 워커의 pid가 살아 있음(끄면 실패: 러너를 서버 유닛에 넣으면 죽음). SSH 세션을 전부 끊어도 유닛과 워커가 남음(끄면 실패: `disable-linger`). 타이머의 `AccuracySec`가 1초. `/run/afdesk/start-ok`가 없으면 user 유닛 셋이 뜨지 않음. 홈의 `~/.ssh/authorized_keys`에 넣은 키로는 로그인이 안 됨. 포워드 전용 키로 `ssh <host> sh`가 셸을 주지 않고 `-L …:127.0.0.1:4317`이 거절됨. `afdesk`가 `sudo`로 부를 수 있는 것이 `afdesk-hostctl`뿐임 |
| QA-0 | `app-qa` 저장소 | `--run-id`(배타), `--result-json`, 고정 smoke suite(**탭·입력 없음**, §8.9). **Desk 없이** | `npm ci && node bin/qa.ts setup && node bin/qa.ts doctor` · `npm test` · `node --test --test-reporter=tap --test-name-pattern='run-id\|result-json\|smoke-suite' "test/**/*.test.ts" > /tmp/qa0.tap; grep -Eq '^# pass [1-9]' /tmp/qa0.tap && grep -q '^# fail 0' /tmp/qa0.tap` · `npm run typecheck` · EV-2a의 절차 | Node 24. 셋째 명령은 새 시험(이름에 `run-id`, `result-json`, `smoke-suite`)이 **실제로 골라져 돌았는지**를 봐요. 같은 `--run-id`로 **동시에** 두 번 실행하면 하나만 기기를 건드리고 다른 하나는 2(시험은 기기 조작 횟수 1을 봄. 끄면 실패: 배타 생성을 `ensureDir`로 되돌리면 2가 됨). `--result-json`의 파일이 `RunSummary` 모양. 고정 suite에 탭·입력 단계가 없음(끄면 실패: 탭 단계를 하나 넣으면 키 없는 환경에서 그 케이스가 PASS가 아님). 유료 키와 키 파일이 없는 환경에서 돎 |
| QA-1 | `app/apps/server` | `schema-qa.ts`와 마이그레이션, `QaEvidenceCollector`를 DB로, 증거 저장 절차(§8.7) | `vt apps/server/test/qa-persistence.test.ts apps/server/test/qa-artifacts.test.ts` | 증거를 넣고 스토어를 다시 만들어도 같은 기록(끄면 실패: `Map`으로 되돌리면 사라짐). 임시 파일 뒤에 죽인 경우 재시작이 치움. 같은 내용 200, 다른 내용 409. 빈 공간 하한 아래면 507. `ENOSPC`를 주입해도 PASS 줄이 안 생김 |
| LN-1 | `app/scripts` | lint 규칙 `no-af-import-from-qa`: `apps/server/src/qa/**`와 `qa-evidence/**`가 호출기(`af/invoke`)나 control bridge를 import하면 위반. 지금의 규칙 목록(`no-af-outside-invoker` 등, `app/scripts/lint-af-boundaries.mjs:1198-1202`)에 더해요 | `vt scripts/lint-af-boundaries.test.mjs` · `cd app && pnpm lint:af` | 시험에 **위반 fixture**(가짜 `src/qa/x.ts`가 호출기를 import)와 통과 fixture가 있고, 규칙을 빼면 위반 fixture의 시험이 실패. 기존 규칙의 시험은 그대로 통과. 이 시험 파일은 vitest의 `scripts` 프로젝트가 돌려요(`app/vitest.config.ts:153`) |
| QA-2 | `app/apps/server` | QA 서비스(요청·승인·작업·보고·취소), 결속 검사(§8.4), P0-b 실행기(임대 없음), `qa.result` 이벤트와 푸시 | `vt apps/server/test/qa-service.test.ts apps/server/test/qa-binding.test.ts` · `cd app && pnpm lint:af` | 승인 두 번이 한 번과 같음. 읽기 전용 세션의 승인 403. `installed_sha256`이 다르면 BLOCKED(끄면 실패: 대조를 끄면 PASS). 필수 테스트 0개면 BLOCKED. 실행 중 서버를 다시 만들면 저널대로(재실행 0). 가짜 실행기로 한 바퀴 돈 뒤 `af-calls.jsonl`의 쓰기 호출 0. 요청의 커밋이 투영의 `prs[].sha`에서만 옴. `pnpm lint:af`가 0(LN-1의 규칙) |
| QA-3 | `app/apps/web` | 태스크 QA 탭 | `vt apps/web/test/qa-tab.test.tsx` | 필수 플랫폼 하나가 BLOCKED·미확인이면 전체 PASS가 안 나옴(끄면 실패: "있는 것만 PASS면 PASS"로 바꾸면 실패). 다른 attempt의 증거가 안 섞임. 권한 없는 세션에 승인 버튼 없음 |
| QA-4 | `mobile/ios` | QA 요청 조회·승인·결과(`Packages/AgentFlowKit`의 도메인·데이터·리듀서와 앱 화면) | `swift test --package-path mobile/ios/Packages/AgentFlowKit --filter Qa 2>&1 \| tee /tmp/qa4.txt; grep -Eq 'Executed [1-9][0-9]* tests?, with 0 failures' /tmp/qa4.txt` | 패키지는 macOS에서도 빌드돼요(`Package.swift`의 `platforms`). 기존 시험은 XCTest예요(`Tests/AgentFlowKitTests/`). 이름에 `Qa`가 든 시험이 1개 이상 돌고 실패 0. 읽기 전용 프로필에 승인 버튼이 없고 서버도 403. 백그라운드에서 돌아오면 같은 run·요청·attempt |
| QA-5 | `mobile/android` | 같음(`:core:model`, `:data`와 앱 화면) | `cd mobile/android && ./gradlew :core:model:test --tests '*Qa*' :data:testDebugUnitTest --tests '*Qa*'` | `:core:model`은 JVM 모듈, `:data`는 Android 라이브러리예요(각 `build.gradle.kts`). `--tests`에 맞는 시험이 없으면 Gradle이 실패해요 [추정: Gradle의 기본 동작. 구현 때 없는 이름으로 한 번 확인]. 그 밖은 QA-4와 같음 |
| CD-3 | `app/apps/server` | `headlessHost`, 모드 읽기, `boot-hold`의 줄인 기동 경로(§7.4의 표), 재개(도우미 호출 뒤 스스로 종료), 시작 조작의 409, `adopt`의 정화 | `vt apps/server/test/host-mode.test.ts apps/server/test/host-adopt.test.ts` | `boot-hold`: 표의 "막음" 줄마다 시험 하나(그 줄을 `boot-hold` 경로에 넣으면 그 시험이 실패). **대기 중인 세션이 든 DB**로 띄워도 `startQueued` 0번(끄면 실패: lifecycle을 켜면 1번). `human`이 아닌 쓰기 호출 0, 가짜 네트워크로 나간 요청 0. 불린 시작 메서드의 집합이 "켬" 목록과 **정확히** 같음(끄면 실패: "켬"을 하나 더하면 실패). 사람의 취소는 되고 세션 시작은 409. 재개 뒤의 새 프로세스가 `normal` 경로를 탐. 모드 파일이 없으면 서버가 뜨지 않음. `adopt`: 서버 lock이 잡혀 있으면 거절, 전체 보류가 `drained`가 아니면 거절, 스테이징에서 `ENOSPC`를 내면 `adopting`에 남고 원본 DB가 그대로, 다시 하면 끝남. estop과 `policy_epoch`가 내려가지 않음. `headlessHost=false`면 기존 시험 전부 그대로 |
| CD-4 | `app/apps/server` | `ssh-attach` 진입과 게이트, `desktop:attach` 세션과 코드 교환, `instanceId`, Serve의 "원함"과 재설정 | `vt apps/server/test/ssh-attach-security.test.ts apps/server/test/tailscale-mobile-security.test.ts apps/server/test/tailscale-desired.test.ts` | attach 진입: `/mcp` 404, 설치 토큰 401, 코드 재사용 401, 다른 Origin 403, 지운 세션 401. 주 리스너와 tailnet 진입에서도 `/mcp`·러너·네트워크 설정을 **진입마다** 시험. 재시작 뒤 Serve가 다시 켜지고 기존 폰 세션이 통과(끄면 실패: "원함"을 안 읽으면 401). 기존 `tailscale-mobile-security.test.ts`가 그대로 통과 |
| CD-5 | `app/apps/server` | `publish`에만 Git 자격(§5.2) | `vt apps/server/test/publish-credential.test.ts` | **합성 토큰**으로: `publish` 자식의 환경에만 있음. 서버의 `process.env`, 러너와 워커의 환경, `af-calls.jsonl`, 로그, 원격 URL, `.git/config`에 0건(끄면 실패: `process.env`에 넣으면 러너 환경 시험이 실패). 자격 파일의 경로가 데이터 볼륨이나 저장소 아래면 서버가 뜨지 않음 |
| CD-6 | `app/apps/cli` | `codeden host status\|resume\|adopt`, `codeden session issue` | `vt apps/cli/test/host-command.test.ts apps/cli/test/session-command.test.ts` | `session issue`의 출력에 설치 토큰이 없음. `resume`은 `boot-hold`에서만 되고 `quarantine`·`adopting`에서는 거절. 서버가 떠 있으면 `adopt` 거절. `adopt` 뒤 모드는 `boot-hold` |
| CD-7 | `app/apps/web` | 요청 띠(§6.2), 취소의 대상 고정, 끊김 띠, 모드 배너와 재개 | `vt apps/web/test/af-request-banner.test.tsx apps/web/test/af-abort-target.test.tsx apps/web/test/host-mode-banner.test.tsx` | 모델 12의 **화면 변이 아홉**(타이머 변이 제외)에 하나씩 대응하는 시험이 있고, 그 규칙을 끄면 그 시험이 실패. 대상 고정: 두 화면이 같은 카드를 다루는 중에 새 run이 생기고 옛 응답과 옛 스냅숏이 늦게 와도, 다시 누른 요청의 본문이 옛 `run`이고 새 run의 카드가 그대로. `boot-hold`에서 시작 버튼이 막히고 재개 버튼이 보임 |
| CD-8 | `app/apps/desktop` | 원격 서버에 붙기(§3.3, §4.4) | `vt apps/desktop/test/remote-attach.test.ts` · `cd app && pnpm lint:electron && pnpm lint:af` | **격리 프로필과 합성 자격**으로: 프로필 디렉터리에 코드와 세션이 0건. 포워드 실패 때 로컬 서버를 띄우지 않음. `instanceId`가 다르면 코드를 보내지 않음. SSH를 죽인 뒤 같은 포트의 가짜 서버로 쿠키가 가지 않음(끄면 실패: 차단을 끄면 가짜 서버가 쿠키를 받음). Electron main이 af를 실행하지 않음(`pnpm lint:af`) |
| BK-1 | `deploy/vm/` | 스냅숏 정책, 마지막 성공 시각을 보는 명령, 복원 스크립트, 훈련 절차 | `deploy/vm/backup-status.sh` · EV-3의 절차 | 마지막 성공이 24시간보다 오래면 1로 끝남. VM에 AWS 자격 없음 |
| QA-6 | `app/apps/server` | `/api/qa-node/*`, `qa:node` 가지, 주체 판정의 허용 목록, 임대와 만료(§8.6) | `vt apps/server/test/qa-node-security.test.ts apps/server/test/qa-lease.test.ts` | 음성 대조군: 노드 A가 본문에 B의 id를 보내도 A의 것으로만 처리, 지운 세션 401, 지우기 전에 받은 WebSocket ticket 거절, 노드 세션으로 `/api/af/*`·`/api/qa/*`·모바일 API 403, 모바일 세션으로 `/api/qa-node/*` 403, `qa:node`가 기존 QA 증거 경로에서 소유자로 판정되지 않음. 모델 13의 변이 아홉에 하나씩 대응하는 시험. 벽시계를 뒤로 돌려도 만료가 같음 |
| QA-7 | `app/apps/cli` | `codeden qa-node`(계정 검사 → claim → 실행 → 업로드 → 보고, 저널) | `vt apps/cli/test/qa-node.test.ts apps/cli/test/qa-node-doctor.test.ts` | 계정 검사(§8.9): 개인키, `ssh-add`의 키, 코드 서명 신원, `gh` 로그인 가운데 하나라도 있으면 claim을 0번 하고 끝남(끄면 실패: 검사를 건너뛰면 claim이 1번). ack 전에는 실행기를 부르지 않음. 저널 항목이 있으면 실행하지 않음. 시작 표지만 있으면 자식 그룹을 끝낸 뒤 BLOCKED를 보고(끄면 실패: 순서를 바꾸면 가짜 자식이 살아 있는 채로 보고됨). 저널의 `ENOSPC`면 실행하지 않음 |

### 11.3 증거 절차

증거는 `docs/evidence/135/`에 명령과 출력으로 남겨요. 유료 호출은 어디에도 없어요.

**EV-1 Lima 리허설** — 가짜 워커 하네스로 실제 af를 몰아요.

- [ ] 원격 모드의 앱으로 태스크 하나를 시작하고 가짜 워커로 `run.done`까지. `af publish`가 시험용 저장소에 PR을 열어요(CI 사전 검사 먼저). `af status --run "$RUN" --summary | jq -r .summary.sha`가 `gh pr view <번호> --json headRefOid -q .headRefOid`와 같고 `af replay --run "$RUN"`이 0(`M0.md:628`의 M0-4와 같은 판정).
- [ ] **Desk 없이 자연 완료.** 워커가 도는 중에 `afdesk`로 `systemctl --user stop afdesk-server`. 러너와 워커가 살아 있고, 서버가 꺼진 동안 `run.done`이 생겨요. 서버를 다시 켜면 같은 run, 같은 카드, 같은 상태.
- [ ] **실제 sshd로 argv.** Mac의 터미널에서 `af --remote vm status --all --board`. 그리고 공백·따옴표·`$()`가 든 인자 하나를 넘겨 원장에 적힌 값이 바이트로 같은지 봐요.
- [ ] **접수 전 단절.** 방화벽으로 요청을 막은 채 취소를 눌러요. 화면은 "접수 여부 미확인", VM에는 표지 없음, run은 그대로 살아 있어요. 다시 닿으면 "지금은 표지가 없어요 · 다시 누르기".
- [ ] **접수 후 단절.** 취소를 누르고 응답 전에 SSH를 죽여요. VM에는 표지와 `run.aborted`. 다시 붙으면 카드가 CANCELLED, 띠가 "접수됨".
- [ ] **대상 고정.** 창 둘로 같은 카드. A가 취소를 누르고 응답을 잃은 사이 B가 그 카드에 새 run을 시작. A가 다시 눌러도 새 run은 살아 있어요.
- [ ] **상시 타이머만 남는 경우(전원 장애 없이).** 시험 빌드의 af로 해요. run을 `AF_TEST_DISABLE=sup_watch`로 시작하고(감독자의 표지 감시 끔), 서버 유닛을 멈춘 뒤, `AF_TEST_FAULT=abort.intent_synced:kill AF_TEST_DISABLE=guard,timer af abort --run "$RUN"`으로 표지 내구화 직후에 중단 명령을 죽여요(감시자를 떼지 않고 일회성 타이머를 걸지 않아요. 이름은 `CONTRACTS.md:493,703`, 틀은 `M0.md:151`) [추정: `sup_watch`를 시작 때의 환경으로 주는 것이 맞는지는 준비 때 확인]. 그 뒤 아무도 af를 부르지 않아요. 60초 안에 `af status --all --board`가 CANCELLED. **대조군:** `afdesk-reconcile-all.timer`를 멈추고 같은 절차 → 60초 뒤에도 ABORTING이고 `cleanup.pending`에 남아요.
- [ ] **같은 것을 전원 장애로.** 훅 없이 취소를 접수시킨 직후 `limactl stop --force`로 전원을 끊고, 다시 켜요(`boot-hold`. 서버의 루프는 막혀 있어요). 60초 안에 CANCELLED. 대조군은 타이머를 mask하고 같은 절차.
- [ ] `limactl stop` → `start`. `boot-hold`로 올라오고 워커 0, 폰 세션은 살아 있어요. 재개를 누르면 이어져요.
- [ ] 진입마다: 허용 기기의 SSH·443 성공, 미허용 tailnet 기기의 거절. sshd만 멈춤 → 폰은 되고 데스크톱은 15초 안에 끊김 표시. tailscaled만 멈춤 → 전부 끊김, VM의 워커는 계속.
- [ ] 섞어 쓰기: `M1.md` §7의 E-8–E-10을 터미널 쪽을 `af --remote`로 해서. run 원장, 저장소 제어 원장, 전체 제어 원장이 `cmp`로 같고 `af status --all --board`가 `self`를 빼고 같아요.

**EV-2 P0 QA**

- [ ] (a) **Desk 없이 터미널에서**: 전용 AVD와 Simulator, 고정 앱 id. 양쪽 첫 화면의 고정 문구 → PASS. 틀린 기대 문구와 일부러 깨뜨린 빌드 → FAIL. 기기 꺼짐과 필수 케이스 0개 → BLOCKED. 유료 키 없이.
- [ ] (b) 전원에 꽂고 화면을 잠근 Mac, 폰 LTE의 네이티브 앱에서 요청 한 건을 승인. 양쪽 기기에 후보 빌드가 설치되고 같은 suite가 돌아요. 노출 범위(§3.6의 소켓 목록)와 실제 통신 경로를 같이 적어요.
- [ ] 정상 빌드와 깨뜨린 빌드에서 두 플랫폼의 표시가 다르게 나와요. Simulator를 끄면 전체 PASS가 안 나와요.
- [ ] 표시된 증거가 그 카드, 그 커밋, 그 산출물 해시, 그 attempt의 것이에요. 다른 실행의 리포트가 안 섞여요.
- [ ] 읽기 전용 폰은 승인하지 못해요. 백그라운드·단절 뒤 같은 run·요청·attempt로 돌아와요.
- [ ] 같은 요청을 두 번 보내도 기기 시작은 한 번. 실행 중 Desk를 재시작해도 재실행하지 않고 사실에 맞는 상태가 남아요. 재시작 뒤 증거가 남아 있어요.
- [ ] 실패 알림에 run id, 플랫폼, 실패 단계, 세션이 있어야 열리는 증거 링크.
- [ ] QA가 PASS여도 run 원장, 제어 원장, PR의 상태가 그대로예요(전후를 `cmp`).
- [ ] **실기기 수동 증거(자동 판정 없음).** 보유한 Android 기기와 iPhone에서 생체 인증, PIN, 실제 푸시 수신을 사람이 확인하고 기기·OS·시각·화면 기록을 `docs/evidence/135/device-manual.md`에 남겨요. QA 탭에는 "실기기 확인 필요" 줄로만 보이고 Simulator 결과로 채워지지 않아요.

**EV-3 AWS 이전과 복원 훈련** — 사람이 계정으로 해요.

- [ ] 이전 전: 리전의 가용 용량, 인스턴스 유형, arm64에서 프로젝트의 빌드 도구가 도는지, 동시 run 둘의 부하, 예상 월액(스냅숏은 §5.5의 식으로).
- [ ] 보안 그룹 인바운드 0, 바깥에서 22·443 닫힘, `check-sockets.sh` 0.
- [ ] EV-1의 체크리스트를 EC2에서 다시. **Mac을 30분 재운 뒤** 워커가 그동안 진행했음(Lima는 호스트와 같이 잠들어서 이것을 못 봐요).
- [ ] 기준을 준비해요: 완료한 run, 도는 run, 취소한 run. 스냅숏을 찍어요. 그 뒤에 비상정지 하나와 PR 하나를 더해요.
- [ ] 스냅숏으로 새 볼륨 + 새 인스턴스. **격리로 올라와요**: `/data`가 읽기 전용, 서버·러너·타이머 없음, Serve 없음, 워커 0. 읽기만으로 기준과 비교(끝난 run의 원장 파일이 `cmp`로 같음). 전후로 복원 볼륨의 원장 해시가 같아요.
- [ ] **같은 기간 롤백.** 원본 인스턴스에서 볼륨만 그 스냅숏의 것으로 바꿔 켜요 → 격리.
- [ ] **실제 `adopt`.** 복원본에서: 원본을 종료하고 원본의 GitHub 자격과 노드를 폐기 → `adopt` → `af hold --global --pause` → `adopt --commit`. 중간에 디스크를 채워 한 번 실패시키고 다시 해요. `boot-hold`로 올라오고 사람이 재개. 그 전에는 워커·예약·QA 배정·GitHub 쓰기가 0. 그 뒤에는 옛 설치 토큰, 옛 폰 세션, 옛 GitHub 자격이 거절돼요.
- [ ] 스냅숏 뒤의 PR이 복원본에서 어떻게 보이는지 적어요.
- [ ] 걸린 시간(스냅숏, 볼륨, 부팅, 비교, `adopt`), 마지막 성공 스냅숏의 시각, 첫 주의 실제 청구액.

**EV-4 P1 QA** — 실제 저장 경계마다 하나씩이에요.

- [ ] Mac을 끊은 채 EC2에서 조회·요청·승인이 돼요. QA는 "대기".
- [ ] 임대만 받은 작업과 기기에서 시작한 작업이 화면에서 구분돼요(대기 / 실행 미확인).
- [ ] 승인 두 번, claim 응답 유실, `started`의 ack 유실, 증거 저장 뒤 DB 실패, 결과 기록 뒤 ack 유실, 옛 attempt의 늦은 보고, 벽시계 이동, Desk 재부팅, Mac 재부팅. 각각에서 같은 플랫폼의 기기 시작 횟수가 1 이하, 두 번째 요청은 대기, 먼저 기록된 증거는 그대로, 실행하지 않은 플랫폼에 PASS 없음.
- [ ] 취소: 시작 전이면 바로, 실행 중이면 노드가 프로세스를 끝내고 기기를 반납한 뒤에만 "취소 완료".
- [ ] 노드 세션으로 `/api/af/*`가 막혀요. VM에서 Mac으로 가는 연결이 ACL에 막혀요.
- [ ] QA가 PASS여도 원장·병합·릴리스가 그대로예요.

### 11.4 #135를 닫는 조건

§11.2의 표에 있는 패키지(PF-0부터 QA-7까지, LN-1 포함)의 PR이 병합되고 EV-1부터 EV-4까지의 체크리스트가 전부 명령과 출력으로 채워졌을 때예요.

닫는 조건이 **아닌** 것(후속 이슈로 열어요):

| ID | 내용 | 여는 때 |
|---|---|---|
| AUTH-1 | 프로바이더 API 키를 워커 환경에 넣는 배선, 리뷰어의 자격, 첫 유료 run | `cost.call` 천장 뒤 |
| SEC-1 | run 단위의 파일·외부 통신 격리(`G7`, `DC-1b`와 같이). §5.2의 틈을 닫음 | M7 러너 격리와 같이 |
| P2 | CI의 가상 기기, 기기 화면 권한 분리, 여러 워커 | 수요와 지출 차단을 확인한 뒤 |

## 12. 사람이 확인해야 하는 것

도구로 정할 수 없는 것만이에요.

1. **설계 변경 승인**(§10). 특히 G9의 부분 개정, 새 항목 "상시 운영 VM", 종료 코드 75, `boot-hold`(재부팅 뒤 한 번 눌러야 함).
2. **PF-0의 결과가 등급 A가 아닐 때의 결정.** core의 K16 쪽을 먼저 고칠지, #135를 미룰지.
3. **AWS 계정의 실제 값.** 가용 용량, arm64와 빌드 도구, 실제 청구액.
4. **원본 폐기.** 복원본을 올릴 때 원본 인스턴스의 종료와 자격 폐기는 사람이 하고 사람이 확인해요.
5. **QA 카탈로그.** 어느 저장소·기기·테스트 id가 "필수"인지, QA 전용 macOS 계정.
6. **구독 토큰을 쓸 것인가.** AUTH-1의 일이에요. 쓰지 않으면 확인할 것이 없어요.
7. **AUTH-1로의 범위 축소.** Astra 11이 요구한 "프로바이더 키와 리뷰어 자격을 워커에 넘기는 설계"를 #135에서 하지 않고 AUTH-1로 미뤘어요(§5.1). #135는 가짜 워커로만 닫혀요. 이 축소를 받아들일지.
8. **VM의 GitHub 토큰.** 그 저장소들에만 쓰는 최소 권한으로 발급하는 일. 같은 uid의 워커가 일부러 읽으면 읽힌다는 것(§5.2)을 받아들일지, SEC-1을 #135 앞에 둘지.

## 부록 A. 모델 12 (원격 표면)

저장소의 `design/model/abort_model.py`를 `/tmp`에 복사해 그 탐색기(`explore`, `report`)로 돌렸어요(2026-11-26, `python3 -I remote_surface_model.py`, 종료 코드 0).

**`abort_model.py`에 넣는 절차.** 그 파일은 `def main():`(`abort_model.py:876`)과 `sys.exit(main())`(`:979-980`)으로 끝나므로 뒤에 붙이면 안 돼요.

1. 아래 소스에서 뺄 것: 첫 줄(`#!`), `import os`·`import sys`, `sys.path.insert(…)`, `from abort_model import …`, `L, A, D = 0, 2, 3`(같은 값이 `abort_model.py:60`에 있어요), 맨 끝의 `if __name__ == "__main__":` 블록.
2. 남은 것(문서 문자열부터 `main12`까지)을 `def main():` **앞**에 넣어요.
3. `main()` 안의 `print("결과: …")` 줄(`:975`) 바로 앞에 `print()`, `allok &= main12(tr)`, `print()` 세 줄을 넣어요.

이 절차대로 `/tmp`에서 합쳐 돌려 봤어요(종료 코드 0, 7분). 출력의 앞 68줄은 지금의 `design/model/output.txt`와 같고, 그 뒤에 아래의 모델 12 출력이 붙고, 마지막 줄 `결과: 기대대로`가 그대로예요. `output.txt`에서 지워지는 줄이 없어요.

```
== 모델 12: 원격 표면(클라이언트와 core 기계 사이의 끊김, 표지의 효력과 내구화, 대상 고정) ==
설계(모든 장치 켬)                                  상태     4588  전이     26349  반례 0
-- 겹침 확인: 꺼도 반례가 없어야 한다
SIGHUP 무시 끔(F2 가 덮는다)                        상태     4364  전이     24973  반례 0
F3 없음(다시 누르지 않아도 R1–R6, R8)                  상태     4588  전이     26345  반례 0
상시 타이머 끔 + 서버 불사 + 전원 장애 없음                  상태     1170  전이      5219  반례 0
-- 변이: 지정한 성질의 반례가 나와야 한다
remote_optimistic 보내자마자 '접수됨'                상태     5332  전이     30767  반례: R1, R7
    기대 성질 R1: 나옴
remote_eof_accept 종료 코드 없는 종료를 접수로 봄         상태     4932  전이     28405  반례: R1, R7
    기대 성질 R1: 나옴
remote_code4_durable 4 의 intent_durability 를 안 봄 상태     4796  전이     27509  반례: R1, R7
    기대 성질 R1: 나옴
remote_aborting_durable ABORTING 을 접수로 봄     상태     4764  전이     27291  반례: R1, R7
    기대 성질 R1: 나옴
remote_code0_cancelled 종료 코드 0 을 '취소됨'으로 그림  상태     4676  전이     26759  반례: R1, R2
    기대 성질 R2: 나옴
remote_no_vm_timer 후속 호출이 Desk 서버뿐           상태     4588  전이     25901  반례: R3
    기대 성질 R3: 나옴
remote_no_deadline 요청에 기한 없음                 상태     3660  전이     19831  반례: R4
    기대 성질 R4: 나옴
remote_no_reread board 를 다시 읽지 않음            상태     1760  전이     10476  반례: R5, R7, 순환(C)
    기대 성질 R5: 나옴
remote_no_demote 끊겨도 '효력 있음'을 둠              상태     4588  전이     25911  반례: R6
    기대 성질 R6: 나옴
remote_retry_by_origin 대상을 고정하지 않음           상태     5682  전이     32928  반례: R1, R8
    기대 성질 R8: 나옴
변이 검출: 10 / 10
결과: 기대대로
```

<details>
<summary>소스</summary>

```python
#!/usr/bin/env python3
"""모델 12: 원격 표면. 클라이언트 C(화면) ↔ core 기계 V(원장, af, Desk 서버). abort_model.py 에 붙일 것.

V 안의 중단 절차(계약 §6.4)는 바꾸지 않고 줄여서 쓴다.
  cmd  V 의 중단 명령: 0 없음, 1 도착(표지 전), 2 link() 됨(디렉터리 fsync 전), 3 fsync 를 지남(성공이면 dur=1, 실패면 dur=0)
  vis  표지가 보인다(효력)      dur  표지가 디스크에 내려갔다(접수. 모델 9 의 d)
  run  L 살아 있음, A run.aborted 기록됨, D run.done     mem  범위 안 프로세스
  srv  V 의 Desk 서버(화면의 HTTP 길은 이것이 살아 있어야 한다)      link  C↔V 연결
  wire 0 없음 | 1 요청(대상 고정) | 2 요청(--origin, 변이에서만)
       | 3 응답 0 | 4 응답 4(intent_durability 없음) | 5 응답 4(pending: intent_durability) | 6 응답 1·3 | 7 응답 0 {"already":"done"}
  b    요청 띠: 0 없음, 1 요청 중, 2 접수됨(전원이 나가도 남는다), 6 효력 있음·저장 미확정, 3 접수 여부 미확인, 7 이번 요청 거절됨
  k    카드(core 의 card_state 를 그대로): 0 살아 있음, 1 ABORTING, 5 CANCELLED, 6 완료
  want 사용자가 취소를 원한다      boot 남은 전원 장애 횟수      r2 같은 카드의 다음 run: 0 없음, 1 살아 있음, 2 취소됨

안전  R1 띠가 "접수됨"이면 표지가 있다(전원 장애 뒤에도).   R2 카드가 CANCELLED 면 run.aborted, 완료면 run.done.
      R8 사용자가 누르지 않은 다음 run 은 취소되지 않는다.
수렴  R3 표지가 있으면 V 는 연결과 무관하게 범위 0 + 끝 상태 + 표지 내구화로 간다.
      R4 "요청 중"에 머물지 않는다.   R5 화면이 닿는 끝 상태에서 카드는 사실과 같고 풀 수 있는 띠는 풀려 있다.
      R6 화면이 닿지 않는 끝 상태에서 저장 미확정인 효력을 주장하지 않는다.
      R7 (F3: 사용자가 다시 누른다) 화면이 닿는 끝 상태에서 원한 취소는 접수돼 있다.
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from abort_model import explore, found, report  # noqa: E402

L, A, D = 0, 2, 3
F12 = ["run", "vis", "dur", "mem", "cmd", "srv", "link", "wire", "b", "k", "want", "boot", "r2"]
IX12 = {n: i for i, n in enumerate(F12)}
INIT12 = (L, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0)
BASE12 = dict(optimistic=False, eof_unknown=True, code4_checks_pending=True, board_aborting_effective_only=True,
              code0_cancelled=False, deadline=True, status_reread=True, vm_timer=True, server_tick=True,
              offline_demotes=True, pin_target=True, ignore_sighup=True, server_immortal=False, power_loss=True,
              f3=True)


def U12(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX12[k]] = v
    return tuple(t)


def card12(run, vis):
    return 5 if run == A else 6 if run == D else 1 if vis else 0


def trans12(s, c):
    run, vis, dur, mem, cmd, srv, link, wire, b, k, want, boot, r2 = s
    o = []
    E = lambda lab, **kw: o.append((lab, "env", U12(s, **kw)))
    P = lambda lab, **kw: o.append((lab, "prog", U12(s, **kw)))
    reach = link == 1 and srv == 1
    # ---- 안전(상태 술어) --------------------------------------------------
    if b == 2 and vis == 0:
        o.append(("검사", "env", "R1 띠는 '접수됨'인데 표지가 없다"))
    if (k == 5 and run != A) or (k == 6 and run != D):
        o.append(("검사", "env", "R2 카드의 끝 상태가 원장과 다르다"))
    if r2 == 2:
        o.append(("검사", "env", "R8 누르지 않은 다음 run 이 취소됐다"))
    # ---- 환경 -------------------------------------------------------------
    if b != 1 and wire == 0 and k == 0:
        if reach:
            E("user:화면에서 취소", want=1, wire=(1 if c["pin_target"] else 2), b=(2 if c["optimistic"] else 1))
        else:
            E("user:화면에서 취소(닿지 않음)", want=1, b=3)
    if cmd == 0 and run == L:
        E("other:V 의 터미널이나 폰이 af abort", cmd=1)
    if run == L and vis == 0 and cmd in (0, 1):
        E("run 이 완료됨(run.done)", run=D)
    if r2 == 0 and run in (A, D):
        E("같은 카드에 다음 run 이 시작됨", r2=1)
    if link == 1:
        kw = dict(link=0, wire=(0 if wire >= 3 else wire))
        if not c["ignore_sighup"] and cmd:
            kw["cmd"] = 0
        E("net:연결 끊김(가던 응답은 유실)", **kw)
        if wire in (1, 2):
            E("net:연결 끊김(가던 요청도 유실)", link=0, wire=0)
    else:
        E("net:연결 복구", link=1)
    if cmd:
        E("fault:V 의 중단 명령과 감시자가 죽음", cmd=0)
    if cmd == 1:
        E("fault:표지를 공개하지 못함(종료 코드 1·3)", cmd=0, wire=(6 if (reach and b == 1 and wire == 0) else wire))
    if cmd == 2:
        E("fault:디렉터리 fsync 실패(표지는 보인다)", cmd=3)
    if srv == 1 and not c["server_immortal"]:
        E("fault:V 의 Desk 서버가 죽음(가던 응답은 유실)", srv=0, wire=(0 if wire >= 3 else wire))
    if srv == 0:
        E("V 의 Desk 서버가 다시 뜸", srv=1)
    if boot > 0 and c["power_loss"]:
        keep = vis if (dur or run == A) else 0
        E("fault:V 전원 장애(프로세스 전부 죽음, 내려가지 않은 표지는 사라짐)",
          boot=boot - 1, cmd=0, mem=0, srv=0, wire=0, vis=keep, dur=(dur if keep else 0))
    # ---- 진행: V ----------------------------------------------------------
    if wire in (1, 2) and reach and cmd == 0:
        if wire == 2 and r2 == 1:
            P("V:--origin 이 가장 최근 요청(다음 run)을 찾아 취소", r2=2, wire=(3 if b == 1 else 0))
        elif run == A:
            P("V:요청 도착, 이미 run.aborted → 종료 코드 0", wire=(3 if b == 1 else 0))
        elif run == D and vis == 1:
            P('V:요청 도착, 완료된 run → 0 {"already":"done"}', wire=(7 if b == 1 else 0))
        else:
            P("V:요청 도착, af abort 시작", wire=0, cmd=1)
    if cmd == 1:
        P("V:commit gate 아래에서 link() 로 표지 공개", vis=1, cmd=2)
    if cmd == 2:
        P("V:같은 gate 아래에서 디렉터리 fsync (접수)", dur=1, cmd=3)
    if cmd == 3:
        resp = lambda code: (code if (reach and b == 1 and wire == 0) else wire)
        if run == L:
            P("V:범위 종료, run.aborted 기록 → 종료 코드 0(fsync 가 실패했었으면 4 intent_durability)",
              mem=0, run=A, cmd=0, wire=resp(3 if dur else 5), dur=1)
        else:
            P('V:완료된 run 의 범위 종료 → 0 {"already":"done"}', mem=0, cmd=0, wire=resp(7 if dur else 5))
        P("V:예산 소진 → 종료 코드 4(정리 남음)", cmd=0, wire=resp(4 if dur else 5))
    f2 = c["vm_timer"] or (c["server_tick"] and srv == 1)
    if vis == 1 and cmd == 0 and (mem or run == L or dur == 0) and f2:
        P("F2:범위 밖 후속 호출(상시 타이머, 서버의 주기 호출) → fsync 다시, 범위 종료, 승격",
          mem=0, dur=1, run=(A if run == L else run))
    # ---- 진행: C ----------------------------------------------------------
    if wire >= 3 and link == 1:
        if c["code0_cancelled"] and wire in (3, 7):
            P("C:[변이] 종료 코드 0 이면 표준 출력을 안 보고 카드를 '취소됨'으로", wire=0, b=2, k=5)
        elif wire == 3:
            P("C:응답 0 → 접수됨(카드는 board 가 바꾼다)", wire=0, b=2)
        elif wire == 4:
            P("C:응답 4(intent_durability 없음) → 접수됨", wire=0, b=2)
        elif wire == 5:
            P("C:응답 4(intent_durability) → " + ("효력 있음·저장 미확정" if c["code4_checks_pending"] else "[변이] 접수됨"),
              wire=0, b=(6 if c["code4_checks_pending"] else 2))
        elif wire == 6:
            P("C:응답 1·3 → 이번 요청 거절됨", wire=0, b=7)
        else:
            P("C:응답 0 already done → 띠 없음", wire=0, b=0)
    if b == 1 and c["deadline"]:
        P("C:요청 기한 만료 → 미확인(가던 응답은 버림)", b=3, wire=(0 if wire >= 3 else wire))
    if b == 1 and link == 1 and wire == 0 and cmd == 0:
        P("C:종료 코드 없이 닫힘 → " + ("미확인" if c["eof_unknown"] else "[변이] 접수됨"), b=(3 if c["eof_unknown"] else 2))
    if not reach and b == 6 and c["offline_demotes"]:
        P("C:닿지 않음 → '효력 있음'을 미확인으로 내림", b=3)
    if reach and c["status_reread"]:
        truth = card12(run, vis)
        if k != truth:
            P("C:board 반영(card_state)", k=truth)
        if run == A and (b in (3, 6) or (b == 0 and want == 1)):
            P("C:board 가 CANCELLED → 접수됨", b=2)
        elif run == D and b in (3, 6):
            P("C:board 가 완료 → 띠 없음", b=0)
        elif run == L and vis == 1 and b == 3:
            P("C:board 가 ABORTING → " + ("효력 있음·저장 미확정" if c["board_aborting_effective_only"] else "[변이] 접수됨"),
              b=(6 if c["board_aborting_effective_only"] else 2))
        elif run == L and vis == 0 and b == 6:
            P("C:board 에 표지 없음 → 미확인", b=3)
    if c["f3"] and not any(kind == "prog" for _, kind, _ in o):
        if b in (3, 7) and want == 1 and k == 0 and reach and wire == 0:
            P("F3:사용자가 다시 누름(같은 대상)", wire=(1 if c["pin_target"] else 2), b=1)
    return o


def sinks12(c):
    def sinks(s):
        run, vis, dur, mem, cmd, srv, link, wire, b, k, want, boot, r2 = s
        bad = []
        if vis == 1 and (mem or run == L or cmd or dur == 0):
            bad.append("R3")
        if b == 1:
            bad.append("R4")
        if link == 1 and srv == 1:
            if k != card12(run, vis) or b == 6 or (b == 3 and (vis == 1 or run != L)):
                bad.append("R5")
            if c["f3"] and want == 1 and vis == 0 and run == L:
                bad.append("R7")
        elif b == 6:
            bad.append("R6")
        return bad
    return sinks


def check12(name, kw, must=(), show=False):
    cfg = dict(BASE12, **kw)
    res = explore(trans12, INIT12, cfg, sinks12(cfg))
    ok = report(name, res, F12, not must, detail=show)
    got = set(n.split("(")[0] for n in found(res))
    missing = [m for m in must if m not in got]
    if must:
        print("    기대 성질 %s: %s" % (",".join(must), "나옴" if not missing else "!! 안 나옴"))
    return ok and not missing


def main12(show=False):
    ok = True
    print("== 모델 12: 원격 표면(클라이언트와 core 기계 사이의 끊김, 표지의 효력과 내구화, 대상 고정) ==")
    ok &= check12("설계(모든 장치 켬)", {})
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= check12("SIGHUP 무시 끔(F2 가 덮는다)", dict(ignore_sighup=False))
    ok &= check12("F3 없음(다시 누르지 않아도 R1–R6, R8)", dict(f3=False))
    ok &= check12("상시 타이머 끔 + 서버 불사 + 전원 장애 없음", dict(vm_timer=False, server_immortal=True, power_loss=False))
    print("-- 변이: 지정한 성질의 반례가 나와야 한다")
    muts = [
        (dict(optimistic=True), "remote_optimistic 보내자마자 '접수됨'", ("R1",)),
        (dict(eof_unknown=False), "remote_eof_accept 종료 코드 없는 종료를 접수로 봄", ("R1",)),
        (dict(code4_checks_pending=False), "remote_code4_durable 4 의 intent_durability 를 안 봄", ("R1",)),
        (dict(board_aborting_effective_only=False), "remote_aborting_durable ABORTING 을 접수로 봄", ("R1",)),
        (dict(code0_cancelled=True), "remote_code0_cancelled 종료 코드 0 을 '취소됨'으로 그림", ("R2",)),
        (dict(vm_timer=False), "remote_no_vm_timer 후속 호출이 Desk 서버뿐", ("R3",)),
        (dict(deadline=False), "remote_no_deadline 요청에 기한 없음", ("R4",)),
        (dict(status_reread=False), "remote_no_reread board 를 다시 읽지 않음", ("R5",)),
        (dict(offline_demotes=False), "remote_no_demote 끊겨도 '효력 있음'을 둠", ("R6",)),
        (dict(pin_target=False), "remote_retry_by_origin 대상을 고정하지 않음", ("R8",)),
    ]
    n = 0
    for kw, name, must in muts:
        good = check12(name, kw, must, show)
        n += 1 if good else 0
        ok &= good
    print("변이 검출: %d / %d" % (n, len(muts)))
    return ok


if __name__ == "__main__":
    good = main12("--trace" in sys.argv)
    print("결과: %s" % ("기대대로" if good else "기대와 다른 항목 있음"))
    sys.exit(0 if good else 1)
```

</details>

## 부록 B. 모델 13 (QA 임대와 결과)

같은 방식으로 돌렸어요(`python3 -I qa_lease_model.py`, 종료 코드 0). 새 파일 `design/model/qa_lease_model.py`로 둬요.

Opus D1을 반영해 고친 뒤의 것이에요. 바뀐 것은 둘이에요. (가) `qa_overwrite`가 위반 문자열을 바로 내지 않고 **결과를 덮어쓴 상태를 만들어요.** 그림자 변수 `res0`(처음 기록된 결과)을 두고 "`res`가 `res0`과 다르다"를 상태에서 검사해요. (나) `qa_requeue_running`에 "Q1이 나오면 실패"를 더했어요. 설계의 수치(202 상태, 632 전이)는 그대로이고 `qa_overwrite`만 202 → 274 상태로 바뀌었어요. "배타 예약 끔"이 설계와 수치가 같은 까닭은 §8.6에 적었어요(설계에서는 그 가지에 닿지 않아요).

```
== 모델 13: QA 임대와 결과(응답 유실, 노드 재시작, 취소, 재제출) ==
설계(모든 장치 켬)                                  상태      202  전이       632  반례 0
-- 겹침 확인: 꺼도 반례가 없어야 한다
시계가 뛰어 임대가 일찍 만료돼도                           상태      209  전이       730  반례 0
노드 저널의 배타 예약 끔(서버가 실행 중 만료를 되돌리지 않으므로)       상태      202  전이       632  반례 0
-- 변이: 지정한 성질의 반례가 나와야 한다
qa_requeue_running 실행 중 만료를 대기로 되돌림          상태      414  전이      1339  반례: Q3
    기대 성질 Q3: 나옴
    나오면 안 되는 성질 Q1: 안 나옴
qa_requeue_no_journal 되돌림 + 저널 예약 없음         상태      414  전이      1339  반례: Q1, Q3, Q4
    기대 성질 Q1: 나옴
qa_rerun_on_restart 재시작 뒤 저널을 무시하고 재실행       상태      202  전이       632  반례: Q1, Q4
    기대 성질 Q1: 나옴
qa_no_start_ack ack 없이 기기 실행 시작              상태      499  전이      1649  반례: Q3, 순환(C)
    기대 성질 Q3: 나옴
qa_overwrite 다른 내용의 재보고가 덮어씀                 상태      274  전이       888  반례: Q2
    기대 성질 Q2: 나옴
qa_cancel_optimistic 누르자마자 '취소 완료'           상태      145  전이       459  반례: Q3
    기대 성질 Q3: 나옴
qa_no_reap 남은 자식을 확인하지 않고 보고                 상태      236  전이       746  반례: Q3
    기대 성질 Q3: 나옴
qa_no_late_report 미확인 뒤의 늦은 보고를 받지 않음        상태      226  전이       692  반례: Q4
    기대 성질 Q4: 나옴
qa_no_lease_expiry 임대에 기한 없음                 상태      132  전이       375  반례: Q5
    기대 성질 Q5: 나옴
변이 검출: 9 / 9
결과: 기대대로
```

<details>
<summary>소스</summary>

```python
#!/usr/bin/env python3
"""모델 13: 모바일 QA 작업 하나(요청·플랫폼·attempt)의 임대와 결과. 서버 S(Desk DB 의 qa_* 표) ↔ QA 노드 N(Mac).

af 의 상태가 아니다. 새 파일 design/model/qa_lease_model.py 로 두고 abort_model 의 탐색기를 빌려 쓴다.
  att  서버의 작업 상태: Q 대기, LS 임대(시작 전), RN 실행 중, UK 미확인, RP 결과 기록됨, CN 취소 완료
  h    노드가 쥔 것: 0 없음, 1 임대를 받음, 2 started 를 보냈고 ack 를 기다림(기기는 아직 안 건드림),
       3 기기에서 실행 중(저널에 시작 표지), 4 저널에 결과 있음, 5 시작 표지만 있고 프로세스가 죽음
  hs   노드가 쥔 임대가 낡았다(서버가 그 임대를 거둬 갔다)
  rw   가는 응답: 0 없음, 1 claim 의 임대, 2 started 의 ack, 3 report 의 ack
  jn   노드 저널의 이 작업 항목: 0 없음, 1 열림(시작 표지나 결과가 있다), 2 닫힘(ack 를 받았거나 최종 거절)
  dv   기기를 QA 프로세스가 점유 중     execs 기기에서 실행을 시작한 횟수
  res  서버에 기록된 결과(0 없음, 1 PASS, 2 FAIL, 3 BLOCKED)     jres 노드 저널의 결과
  res0 처음 기록된 결과(검사용 그림자 변수. 구현에는 없다)
  link, nd(노드 프로세스), cq(사용자가 취소를 요청)

안전  Q1 작업 하나는 기기에서 한 번만 실행을 시작한다.   Q2 기록된 결과는 바뀌지 않는다(res == res0).
      Q3 서버가 끝 상태(결과 기록됨, 취소 완료)로 보이면 기기는 점유돼 있지 않다.
수렴  Q4 노드와 연결이 살아 있는 끝 상태는 '결과 기록됨' 또는 '취소 완료'다.
      Q5 노드가 없는 끝 상태에 '임대'나 '실행 중'이 남지 않는다(대기 또는 미확인으로 내려간다).
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from abort_model import explore, found, report  # noqa: E402

Q, LS, RN, UK, RP, CN = range(6)
F13 = ["att", "h", "hs", "rw", "jn", "dv", "execs", "res", "jres", "link", "nd", "cq", "res0"]
IX13 = {n: i for i, n in enumerate(F13)}
INIT13 = (Q, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0)
BASE13 = dict(lease_expiry=True, requeue_running=False, journal_exclusive=True, start_ack_first=True, rerun_on_restart=False,
              reap_before_report=True, cancel_optimistic=False, first_wins=True, late_report=True,
              clock_jump=False)


def U13(s, **kw):
    t = list(s)
    for k, v in kw.items():
        t[IX13[k]] = v
    return tuple(t)


def trans13(s, c):
    att, h, hs, rw, jn, dv, execs, res, jres, link, nd, cq, res0 = s
    o = []
    E = lambda lab, **kw: o.append((lab, "env", U13(s, **kw)))
    P = lambda lab, **kw: o.append((lab, "prog", U13(s, **kw)))
    up = link == 1 and nd == 1

    def start(lab, force=False, **kw):
        if jn != 0 and c["journal_exclusive"] and not force:
            # 저널의 배타 예약(O_EXCL)이 실패한다: 기기를 건드리지 않고 저널에 있는 것으로 보고한다
            o.append((lab + " → 저널에 이미 있음: 실행하지 않고 저널의 것으로 보고", "prog",
                      U13(s, h=(4 if jres else 5), jn=1, **kw)))
        elif execs >= 1:
            o.append((lab, "prog", "Q1 같은 작업이 기기에서 두 번 실행을 시작했다"))
        else:
            o.append((lab, "prog", U13(s, h=3, jn=1, dv=1, execs=execs + 1, **kw)))

    # ---- 안전(상태 술어) --------------------------------------------------
    if att in (RP, CN) and dv == 1:
        o.append(("검사", "env", "Q3 끝 상태인데 기기가 점유돼 있다"))
    if res0 != 0 and res != res0:
        o.append(("검사", "env", "Q2 기록된 결과가 처음 기록과 다르다"))
    # ---- 환경 -------------------------------------------------------------
    if link == 1:
        E("net:연결 끊김(가던 응답은 유실)", link=0, rw=0)
    else:
        E("net:연결 복구", link=1)
    if nd == 1:
        E("fault:노드 프로세스가 죽음(자식은 기기에 남을 수 있다)", nd=0, rw=0, h={1: 0, 2: 0, 3: 5}.get(h, h))
    else:
        E("노드 재시작", nd=1)
    if rw:
        E("net:응답 유실", rw=0)
    if cq == 0 and att in (Q, LS, RN, UK):
        if att == Q:
            E("user:QA 취소(아무도 쥐지 않음) → 취소 완료", cq=1, att=CN)
        elif c["cancel_optimistic"]:
            E("user:QA 취소 → [변이] 바로 '취소 완료'", cq=1, att=CN)
        else:
            E("user:QA 취소 → '취소 요청됨'", cq=1)
    if up and res != 0 and h == 4:
        other = 1 if res != 1 else 2
        if c["first_wins"]:
            E("bug:노드가 다른 내용으로 다시 보고 → 409, 변화 없음", h=h)
        else:
            E("bug:노드가 다른 내용으로 다시 보고 → [변이] 덮어씀", res=other)
    if c["clock_jump"]:
        if att == LS:
            E("clock:시계가 뛰어 임대가 일찍 만료(시작 전) → 대기", att=Q, hs=(1 if (h in (1, 2) or rw == 1) else hs))
        elif att == RN:
            E("clock:시계가 뛰어 임대가 일찍 만료(실행 중) → 미확인", att=UK)
    # ---- 진행: 서버 --------------------------------------------------------
    silent = link == 0 or nd == 0 or (h == 0 and rw == 0)
    if c["lease_expiry"] and silent:
        if att == LS:
            P("S:heartbeat 없음, 임대 만료(시작 전) → 대기", att=Q, hs=(1 if (h in (1, 2) or rw == 1) else hs))
        elif att == RN:
            if c["requeue_running"]:
                P("S:[변이] 임대 만료(실행 중) → 대기", att=Q, hs=(1 if h else hs))
            else:
                P("S:heartbeat 없음, 임대 만료(실행 중) → 미확인", att=UK)
    if att == Q and cq == 1:
        P("S:취소 요청 + 아무도 쥐지 않음 → 취소 완료", att=CN)
    # ---- 진행: 노드 --------------------------------------------------------
    if up and h == 0 and rw == 0:
        if att == Q and cq == 0:
            P("N:claim → S 가 임대를 줌", att=LS, rw=1, hs=0)
        elif att == LS:
            P("N:claim → S 가 같은 임대를 다시 줌", rw=1, hs=0)
        elif att == RN and jn == 0:
            P("N:claim → S 가 '실행 중'인 임대를 알려 줌(ack 유실 뒤 재시작). 저널에 없음 → ack 로 취급", rw=2, hs=0)
        elif att == UK and jn == 0:
            P("N:claim → S 가 '미확인'인 임대를 알려 줌. 저널에 없음 → 반납, 대기로", att=Q)
        elif att in (RN, UK) and jn == 1:
            P("N:claim → S 가 쥐고 있던 임대를 알려 줌. 저널에 있음 → 저널의 것으로 보고 준비", h=(4 if jres else 5), hs=0)
    if up and rw == 1:
        P("N:임대 수신", h=1, rw=0)
    if nd == 1 and h == 1 and rw == 0:
        if not c["start_ack_first"]:
            start("N:[변이] started 의 ack 없이 기기 실행 시작")
        elif link == 1:
            if att == LS and hs == 0 and cq == 1:
                P("N:started → S 가 취소 요청을 보고 임대를 거둠 → 취소 완료", att=CN, h=0)
            elif att == LS and hs == 0:
                P("N:started → S 가 '실행 중'으로 기록, ack 를 보냄", att=RN, h=2, rw=2)
            else:
                P("N:started → S 가 거절(낡은 임대) → 실행하지 않고 버림", h=0, hs=0)
    if up and h == 2 and rw == 2:
        start("N:started 의 ack 수신 → 저널에 시작 표지, 기기 실행 시작", rw=0)
    if up and h == 0 and rw == 2:
        start("N:재시작 뒤 ack 수신 → 저널에 시작 표지, 기기 실행 시작", rw=0)
    if up and h == 2 and rw == 0:
        if att == RN and hs == 0:
            P("N:ack 유실 → started 를 다시 보냄(같은 임대) → S 가 ack 를 다시 보냄", rw=2)
        elif att == UK and hs == 0 and jn == 0:
            P("N:ack 유실 뒤 임대 만료 → 저널에 없음 → 반납, 대기로", att=Q, h=0)
        else:
            P("N:started 재시도 → S 가 거절 → 버림", h=0, hs=0)
    if nd == 1 and h == 3:
        if cq == 1 and link == 1:
            P("N:실행 중 취소 확인 → 프로세스 종료·기기 반납 뒤 ack", h=0, dv=0, att=(CN if att in (RN, UK) else att))
        for r, name in ((1, "PASS"), (2, "FAIL"), (3, "BLOCKED")):
            P("N:실행 끝(%s), 저널에 결과, 기기 반납" % name, h=4, jres=r, dv=0)
    if nd == 1 and h == 5:
        if c["rerun_on_restart"]:
            start("N:[변이] 재시작 뒤 저널을 무시하고 자동 재실행", force=True)
        elif c["reap_before_report"]:
            P("N:재시작, 시작 표지만 있음 → 남은 자식 종료·기기 반납 → BLOCKED(interrupted) 를 저널에", h=4, jres=3, dv=0)
        else:
            P("N:[변이] 재시작, 남은 자식을 확인하지 않고 BLOCKED(interrupted) 를 저널에", h=4, jres=3)
    if up and h == 4 and rw == 0:
        ok_state = att in ((RN, UK) if c["late_report"] else (RN,))
        if ok_state and hs == 0 and res == 0:
            P("N:증거를 올린 뒤 결과 보고 → S 가 기록, ack 를 보냄", res=jres, res0=jres, att=RP, rw=3)
        elif att == RP and res == jres:
            P("N:같은 결과를 다시 보고 → 200(변화 없음), ack 를 다시 보냄", rw=3)
        else:
            P("N:결과 보고 → S 가 거절(취소됨, 낡은 임대) → 저널을 닫음", h=0, hs=0, jn=(1 if hs else 2))
    if up and h == 4 and rw == 3:
        P("N:report 의 ack 수신 → 저널을 닫음", h=0, rw=0, jn=2)
    return o


def sinks13(s):
    att, h, hs, rw, jn, dv, execs, res, jres, link, nd, cq, res0 = s
    bad = []
    if link == 1 and nd == 1:
        if att not in (RP, CN):
            bad.append("Q4")
    elif att in (LS, RN):
        bad.append("Q5")
    return bad


def check13(name, kw, must=(), never=(), show=False):
    cfg = dict(BASE13, **kw)
    res = explore(trans13, INIT13, cfg, sinks13)
    ok = report(name, res, F13, not must, detail=show)
    got = set(n.split("(")[0] for n in found(res))
    missing = [m for m in must if m not in got]
    extra = [m for m in never if m in got]
    if must:
        print("    기대 성질 %s: %s" % (",".join(must), "나옴" if not missing else "!! 안 나옴"))
    if never:
        print("    나오면 안 되는 성질 %s: %s" % (",".join(never), "안 나옴" if not extra else "!! 나옴"))
    return ok and not missing and not extra


def main13(show=False):
    ok = True
    print("== 모델 13: QA 임대와 결과(응답 유실, 노드 재시작, 취소, 재제출) ==")
    ok &= check13("설계(모든 장치 켬)", {})
    print("-- 겹침 확인: 꺼도 반례가 없어야 한다")
    ok &= check13("시계가 뛰어 임대가 일찍 만료돼도", dict(clock_jump=True))
    ok &= check13("노드 저널의 배타 예약 끔(서버가 실행 중 만료를 되돌리지 않으므로)", dict(journal_exclusive=False))
    print("-- 변이: 지정한 성질의 반례가 나와야 한다")
    muts = [
        (dict(requeue_running=True), "qa_requeue_running 실행 중 만료를 대기로 되돌림", ("Q3",), ("Q1",)),
        (dict(requeue_running=True, journal_exclusive=False), "qa_requeue_no_journal 되돌림 + 저널 예약 없음", ("Q1",), ()),
        (dict(rerun_on_restart=True), "qa_rerun_on_restart 재시작 뒤 저널을 무시하고 재실행", ("Q1",), ()),
        (dict(start_ack_first=False), "qa_no_start_ack ack 없이 기기 실행 시작", ("Q3",), ()),
        (dict(first_wins=False), "qa_overwrite 다른 내용의 재보고가 덮어씀", ("Q2",), ()),
        (dict(cancel_optimistic=True), "qa_cancel_optimistic 누르자마자 '취소 완료'", ("Q3",), ()),
        (dict(reap_before_report=False), "qa_no_reap 남은 자식을 확인하지 않고 보고", ("Q3",), ()),
        (dict(late_report=False), "qa_no_late_report 미확인 뒤의 늦은 보고를 받지 않음", ("Q4",), ()),
        (dict(lease_expiry=False), "qa_no_lease_expiry 임대에 기한 없음", ("Q5",), ()),
    ]
    n = 0
    for kw, name, must, never in muts:
        good = check13(name, kw, must, never, show)
        n += 1 if good else 0
        ok &= good
    print("변이 검출: %d / %d" % (n, len(muts)))
    return ok


if __name__ == "__main__":
    good = main13("--trace" in sys.argv)
    print("결과: %s" % ("기대대로" if good else "기대와 다른 항목 있음"))
    sys.exit(0 if good else 1)
```

</details>

## 부록 C. 외부 자료

| 주제 | 출처 | 이 문서가 쓴 사실 |
|---|---|---|
| Claude Code 인증 | https://code.claude.com/docs/en/authentication | `ANTHROPIC_API_KEY`, `claude setup-token` |
| Claude Code 법률·준수 | https://code.claude.com/docs/en/legal-and-compliance | OAuth는 "ordinary use", 한도는 "ordinary, individual usage" 전제 |
| Codex 인증 | https://developers.openai.com/codex/auth | 자동화는 API 키 권장, `auth.json`은 비밀번호처럼 |
| Tailscale Serve | https://tailscale.com/docs/reference/tailscale-cli/serve | tailnet 전용, loopback 대상, Funnel은 공인 |
| Tailscale SSH | https://tailscale.com/docs/features/tailscale-ssh | `check` 모드, tailscaled 재시작 때 세션 끊김 |
| ssh(1) 종료 상태 | https://man.openbsd.org/ssh#EXIT_STATUS | "exits with the exit status of the remote command or with 255 if an error occurred" |
| sshd(8) `authorized_keys` | https://man.openbsd.org/sshd#AUTHORIZED_KEYS_FILE_FORMAT | `permitopen`은 `-L` 포워드의 대상을 제한. `restrict`는 모든 제한을 켬 |
| systemd.timer | https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html | `AccuracySec=`의 기본값은 1분 |
| systemd.kill | https://www.freedesktop.org/software/systemd/man/latest/systemd.kill.html | `control-group`이면 유닛을 멈출 때 cgroup의 남은 프로세스를 전부 죽임 |
| systemd.exec 자격 | https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html#Credentials | `LoadCredential=`은 자격을 유닛에 넘기고 위치를 `$CREDENTIALS_DIRECTORY`로 알림. 이 설계는 쓰지 않아요(§5.2) |
| loginctl(1) | https://man7.org/linux/man-pages/man1/loginctl.1.html | `enable-linger`: 사용자 매니저가 부팅 때 뜨고 로그아웃 뒤에도 남아, 로그인하지 않은 사용자의 서비스가 돌 수 있음 |
| sshd_config(5) | https://man.openbsd.org/sshd_config#AuthorizedKeysFile | `AuthorizedKeysFile`은 절대 경로를 받고 토큰을 씀 |
| pytest 종료 코드 | https://docs.pytest.org/en/stable/reference/exit-codes.html | 모은 시험이 없으면 5 |
| EBS NVMe 볼륨 | https://docs.aws.amazon.com/ebs/latest/userguide/nvme-ebs-volumes.html | 볼륨 id가 장치의 serial. `lsblk -o +SERIAL` |
| EBS 스냅숏 | https://docs.aws.amazon.com/ebs/latest/userguide/ebs-snapshots.html , https://docs.aws.amazon.com/ebs/latest/userguide/how_snapshots_work.html | 시점 일관·증분. 증분의 크기는 이전 스냅숏 뒤에 쓴 데이터 |
| EBS 암호화 | https://docs.aws.amazon.com/ebs/latest/userguide/ebs-encryption.html | 스냅숏 암호화 |
| AWS 서울 요금 | AWS 공개 요금 JSON(`b0.p.awsstatic.com/pricing/2.0/meteredUnitMaps/ec2/USD/current/ec2-ondemand-without-sec-sel/Asia Pacific (Seoul)/Linux/index.json`과 `…/ec2/USD/current/ebs.json`, 2026-11-24 게시) | t4g.xlarge $0.1664/시간, gp3 $0.0912/GB·월, 스냅숏 $0.05/GB·월 |
| GitHub Actions 요금 | https://docs.github.com/en/billing/reference/actions-runner-pricing | Linux 2코어 $0.006/분, macOS $0.062/분 |
| Lima | https://lima-vm.io/docs/config/vmtype/vz/ , https://lima-vm.io/docs/config/mount/ | macOS 기본 vz, 마운트 종류 |

확인 안 함: AWS 스냅숏 수명 주기 정책 서비스의 세부, 공인 IPv4·전송 요금, 인스턴스 유형의 vCPU·메모리, Tailscale이 쓰는 아웃바운드 포트, 신호로 죽은 원격 명령에 OpenSSH가 주는 종료 코드(지원 동사의 코드 밖이면 무엇이든 75로 옮겨요). systemd 쪽: 시스템 유닛의 `Before=user@<uid>.service`와 drop-in의 `Requires=`가 실제로 그 순서를 만드는지, user 유닛과 위임된 뿌리의 공통 조상에 `afdesk`가 쓸 수 있는지, 시스템 유닛의 자격 디렉터리가 같은 uid에게 열리는지(앞의 둘은 PF-0과 CD-2가 봐요. 셋째는 쓰지 않기로 해서 볼 일이 없어요). 시험 실행기 쪽: `--tests`에 맞는 시험이 없을 때의 Gradle, `--filter`에 맞는 시험이 없을 때의 `swift test`, Node 시험 실행기의 TAP 요약 줄 형식(그래서 수락 명령이 실행된 수를 직접 봐요).
