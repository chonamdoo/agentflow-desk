<!-- model: claude-opus-5-5 (medium) · 2026-11-26 · 대상: notes/cloud-desk-final.md · 읽기 전용, 부록 모델은 /tmp에서 재현 -->

# 클라우드 Desk 최종 설계(#135) 검토 (Opus 5.5)

수정 후 게시

부록 모델 두 개는 주장한 수치가 그대로 재현돼요. 게시 전에 막아야 할 것은 세 가지예요. 첫째, `boot-hold`에서 "켬(읽기)"로 둔 시작점 하나가 실제로는 대기 중인 세션을 띄워요. 둘째, vitest가 파일 0개면 실패한다는 주장이 틀려서 수락 명령이 시험 없이도 통과할 수 있어요. 셋째, VM의 systemd 유닛 배치가 core의 등급 A 전제(사용자 매니저 아래 cgroup 위임)를 다루지 않아요.

| ID | 심각도 | 위치 | 문제 | 수정안 |
|---|---|---|---|---|
| **A. 계약·안전 보장 위반** |||||
| A1 | 높음 | §7.4 시작점 표의 "lifecycle … `server.ts:425-432` 켬(읽기)" · `server.ts:427` → `services/sessions/lifecycle.ts:62-91` | `SessionLifecycle.start()`는 `scheduleDrain()` → `drainQueue()` → `sessions.startQueued(session)`를 불러요. 읽기가 아니라 **대기 세션(워커)을 띄우는 일**이에요. 첫 턴 제목 생성 같은 모델 훅도 있어요. Astra 06(차단)이 요구한 "복원 VM은 일을 시작하지 않는다"가 이 줄에서 깨져요. CD-3 시험은 "막음" 줄만 검사하므로 그대로 통과해요. 범위 `425-432` 안에는 "막음"으로 분류한 `orchestration`(428)과 `github`(429)도 섞여 있어요 | lifecycle을 "막음"으로 옮겨요. 범위를 줄 단위로 다시 적어요. CD-3에 "`boot-hold`에서 queued 세션이 시작되지 않음" 시험을 더해요 |
| A2 | 중간 | §7.4 "시작점 전부" 표 · `server.ts:325`, `:405-418`, `:420`, `:634`, `:645`, `:655` | 표에 없는 시작점이 있어요. `extensionHost.init()`, media boot recovery(`MediaRecovery.reconcileInFlightEffects`, 외부 readback), `botRunDriver.reconcileUncertainMediaRuns()`, `searchBackfill.start()`, `setup.status({refresh:true})`, `sandboxes.reattach()`(dockerBackend), `observePr`가 켜진 afInbox 브리지예요 | 줄마다 켬·막음과 근거를 적어요. "막음" 줄마다 CD-3 시험을 둬요 |
| A3 | 높음 | §6.3 유닛 표, CD-2, PF-0 · core `af-sandbox/src/cgroup.rs:2638-2685`(`is_systemd_delegated_root`는 `user@<uid>.service/…/afdesk-root.service/afdesk`만 받음) | 등급 A 범위 뿌리는 **afdesk 사용자의 systemd 사용자 매니저 아래**에 있어야 해요. 문서는 시스템 유닛인지 사용자 유닛인지, `loginctl enable-linger`, `afdesk-root.service`를 다루지 않아요. 시스템 유닛(`system.slice`)의 러너가 user 매니저 쪽 cgroup으로 프로세스를 옮기는 것은 공통 조상(루트)에 쓰기 권한이 없어 막힐 가능성이 커요 [추정: cgroup v2 위임 규칙]. 일회성 OS 타이머(`systemd-run --user`, `CONTRACTS.md:531`)도 user 매니저가 있어야 돌아요. PF-0의 `sudo -u afdesk … doctor`는 afdesk의 user 매니저 밖에서 돌아 등급 판정이 실제와 다를 수 있어요 [추정] | 서버·러너·조정 타이머를 afdesk의 **user 유닛**(linger)으로 둘지 확정해요. 부팅 가드만 시스템 유닛으로 두고, 둘의 순서 의존을 적어요. PF-0과 CD-2는 `machinectl shell afdesk@` 또는 user 유닛 안에서 `af doctor`의 `scope.grade == A`를 보게 해요 |
| A4 | 낮음 | §7.1 "afdesk 홈이 /data 아래" [추정] | 홈의 `~/.ssh/authorized_keys`(포워드 전용 키 제한 포함)가 스냅숏에 들어가요. 복원하면 옛 키가 되살아나는데 `adopt`는 키를 바꾸지 않아요 | `authorized_keys`는 루트 볼륨(`AuthorizedKeysFile /etc/ssh/afdesk_keys`)에 둬요. 아니면 `adopt` 정화 항목에 넣어요 |
| **B. 수락 명령이 시험 없이도 통과함** |||||
| B1 | 높음 | §11 "시험의 틀" 문단의 "vitest는 고른 파일이 0개면 실패(기본값)", 모든 `cd app && pnpm exec vitest run …` · `app/vitest.config.ts:269` | 루트 설정에 `passWithNoTests: true`가 있어요. 경로가 틀리거나 파일이 없어도 0으로 끝나요. CD-1의 `cargo test -p af-cli remote`도 맞는 시험이 0개면 성공이에요. Astra 19가 요구한 "선택된 시험 수 단언"이 빠졌어요 | 명령마다 `--reporter=json` 출력의 `numTotalTests > 0`(또는 기대 개수)을 확인해요. cargo는 `-- --list`로 시험 이름을 단언해요. 틀린 주장 문장은 지워요 |
| B2 | 중간 | QA-2의 `node --test scripts/lint-af-boundaries.test.mjs` · 해당 파일 5행이 `from "vitest"` | vitest 파일을 node 시험 실행기로 돌리는 명령이라 깨져요. `src/qa → af/invoke` import 금지 규칙도 지금 없어요(규칙 목록: `no-af-outside-invoker` 등 6개). 그런데 QA-2 범위에는 규칙 추가가 적혀 있지 않아요. §8.5는 `.summary.sha`를 af에서 읽는다고 했으니 import 금지와 맞는지도 정해야 해요 | `pnpm exec vitest run scripts/lint-af-boundaries.test.mjs`로 바꿔요. QA-2 범위에 새 규칙을 넣어요. sha는 투영(board)에서 읽는다고 명시해요 |
| B3 | 중간 | §11 PR 전 CI 검사의 `test -z "$(gh api … \| grep -v …)"`, DS-0의 `! git diff main … \| grep -q` | `gh api`나 `git diff`가 실패해도 출력이 비어서 **통과**해요. 장치를 꺼도 통과하는 검사예요(AGENTS.md:9) | `set -o pipefail`을 켜고 `s=$(gh api …) \|\| exit 1`로 먼저 받은 뒤 검사해요 |
| B4 | 중간 | QA-4·QA-5 "기존 시험 명령 [추정]" | 도구로 알아낼 수 있는 값을 자리표시로 남겼어요. `mobile/android/gradlew`와 `mobile/ios/Packages/AgentFlowKit`이 있어요 | 예: `cd mobile/android && ./gradlew :data:testDebugUnitTest --tests '*Qa*'`, `swift test --package-path mobile/ios/Packages/AgentFlowKit --filter Qa` |
| B5 | 중간 | CD-1 "로컬 sshd나 가짜 `ssh`" | 원격 셸 해석을 거치지 않는 가짜 ssh로는 인용 시험이 늘 통과해요(Astra 08: 실제 SSH 양 끝) | 가짜 ssh는 sshd처럼 `sh -c "<명령 문자열>"`로 실행해야 한다고 고정하거나, 로컬 sshd를 필수로 해요 |
| B6 | 낮음 | EV-1 "장치 이름 [추정]" | 이름이 이미 있어요: `AF_TEST_DISABLE=guard,sup_watch,timer,sweep`(`CONTRACTS.md:703`), `abort.intent_synced`(`:493`) | 확정값으로 바꿔요 |
| **C. 반영표와 본문 불일치** |||||
| C1 | 중간 | §0 "누락 1 → QA-0", "누락 5 → §8.9와 QA-7" | 누락 1의 "탭·입력 회귀는 Jev 게이트 유지, Espresso/XCUITest 분리"가 본문에 없어요(문서에서 검색 0건). QA-7의 수락 기준에는 전용 macOS 계정과 키 분리 검사가 없어요. 이슈 댓글 2의 체크박스 "생체·PIN·실제 푸시 분리 검증"도 EV-2에 없어요 | QA-0에 분리 문장을 넣어요. QA-7에 "노드 계정에 SSH·서명 키 0"을 검사하는 항목을 넣어요. EV-2에 실기기 수동 증거 체크박스를 더해요 |
| C2 | 낮음 | §0 행 11 "부분 수용" | 미룬 것이 유료 run만이 아니라 키·리뷰어 자격 전달의 **설계**까지예요. Astra 11은 설계를 요구했어요. 설계에는 유료 호출이 필요 없는데 §12의 "사람이 확인할 것"에 이 축소 승인이 없어요 | §12에 "AUTH-1로 범위 축소 승인"을 넣거나, 자격 전달 설계만 §5에 남겨요 |
| C3 | 낮음 | §4.1 "종료 코드가 0,1,2,3,4,78 안에 있는 동사만" · core `scope.rs:7873,7887`, `lifecycle.rs:744` | 인터럽트로 130을 내는 경로가 있어요(run lock 대기 등). 75로 옮기는 동작은 보수적이라 괜찮지만 주장 자체가 틀려요 | "그 밖의 코드(130 포함)는 75"로 고쳐요 |
| C4 | 낮음 | §11.1 그래프 | CD-7의 "모드 배너와 재개"는 CD-3의 호스트 모드 API가 필요한데 간선이 `CT1 → CD7`뿐이에요 | `CD3 → CD7`을 더해요 |
| **D. 부록 모델** |||||
| D1 | 낮음 | 부록 B `qa_overwrite` | 변이가 상태를 바꾸지 않고 `"Q2 …"` 문자열을 바로 내요. 결과 덮어쓰기를 모델링하지 않은 동어반복이라 Q2 성질을 실제로 검사하지 않아요. 같은 이유로 base와 `journal_exclusive` 끔이 상태·전이 수가 같아요(202/632). 기본 모델에서 저널 경로에 한 번도 닿지 않는다는 뜻이에요 | `res`를 덮어쓴 상태를 만들고 "기록된 결과가 바뀌었다"를 상태 술어로 검사해요. 겹침 설명에 "저널 경로는 기본 모델에서 닿지 않음"을 적어요 |
| D2 | 낮음 | §6.3 "타이머가 유일한 복구 주체는 전원 장애 + 서버 미기동뿐" vs 모델 12 | `remote_no_vm_timer`의 반례 경로는 "다른 표면의 abort → 서버 죽음 → `link()` → 중단 명령·감시자 죽음"이에요. **전원 장애 없이** 나와요. 모델에 run별 일회성 OS 타이머와 감독자가 없어서예요. 모델과 본문, EV-1 시나리오의 주장이 서로 달라요 | 모델에 run별 OS 타이머와 감독자를 넣거나, 본문 주장을 모델에 맞춰요 |
| D3 | 낮음 | 부록 A "넣을 때는 import 줄만 빼면 돼요" | `abort_model.py`는 `sys.exit(main())`(980행)로 끝나요. 뒤에 붙이면 `main12`가 정의되기 전에 끝나요. `main()` 연결과 `if __name__` 블록 정리도 필요해요 | "main 블록 앞에 넣고 `main()`에서 `main12()`를 부르며, 결과 줄 앞에 출력"으로 적어요 |

## 확인한 것

**모델 재현.** 부록 A·B 소스를 `/tmp/rv135`로 뽑아 저장소의 `abort_model.py` 탐색기로 돌렸어요.
- 모델 12: 4,588 상태, 26,349 전이, 반례 0. 겹침 3개 모두 반례 0. 변이 10/10, 종료 코드 0.
- 모델 13: 202 상태, 632 전이, 반례 0. 겹침 2개 모두 반례 0. 변이 9/9, 종료 코드 0.
- 변이마다 지정한 성질이 반례 목록에 들어 있어요. 다만 D1·D2의 한계가 있어요.

**Astra 반영(체크 1).** 01–10과 12–22, 누락 2·3·4·6·7, 잘라낼 것 1–3은 본문에 실제로 반영됐어요. 부분 수용 09(비밀번호 대체)와 17은 근거가 타당해요. 11은 C2, 누락 1·5는 C1이 남아요.

**저장소 인용(체크 2).** 60곳 이상을 직접 읽었고 대부분 맞아요. 대조한 곳은 다음과 같아요.
- server.ts: 328, 421-423, 424, 441-454, 650, 652
- Desk 서버: `server-wiring.ts:316-321`, `runtime.ts:89-95`, `security.ts`(13-26, 100-107, 143-194, 262-284, 293-404), `tailscale-mobile.ts`(237, 316, 491-498, 554-558, 667-684, 750-756), `routes/network.ts:380,403,496`, `routes/api.ts:187-193,268-276,489`, `harness-progress.ts:31-40`, `qa-evidence/store.ts:35,51-56`, `push-dispatcher.ts:37-39`, `access.ts:52-59`, `gateway.ts:190-192`, `control-bridge.ts:84-90,433-441`, `listener.ts:7,30-34`, `afdesk-flags.ts:28-40`, `launcher.ts:53-63`, `agent-env.ts:102-117`, `paths.ts:32,40`, `backup-restore.ts:72`, `server-network.ts:81-82`
- core: `lifecycle.rs:3452-3454`, `host.rs:153-182`, `principal.rs:710-729`, `registry.rs:298-306`, `publish.rs:1454-1458`, `board.rs:746`
- 계약·설계 문서: CONTRACTS의 26, 59-63, 114, 166, 176, 206-213, 453, 491-493, 526-531, 551-567, 604-614, 844, 1083, 1162-1163. DESIGN의 201, 262, 265-266, 1221-1223, 1234, 1376. AGENTS.md:11-14. app-qa의 `store.ts:16`, `run.ts:68-72`, `types.ts:79-93`

틀린 인용과 주장은 셋이에요. `server.ts:425-432`의 분류(A1), vitest 기본값 주장(B1), 종료 코드 집합 주장(C3)이에요.

## 확인 안 함

- 실제 systemd에서 시스템 유닛과 user 매니저 사이 cgroup 이동이 거절되는지는 실행해 보지 않았어요(A3은 정적 근거와 [추정]).
- Lima·EC2·sshd·Tailscale 동작, 시뮬레이터 설치본 해시를 읽어 낼 수 있는지, OpenSSH가 신호로 죽은 원격 명령에 주는 종료 코드는 확인하지 않았어요.
- 빌드·제품 시험·lint·CI는 돌리지 않았고 비밀 파일은 열람하지 않았어요. GitHub의 이슈 본문은 로컬 파일에 댓글 3개만 있어서 대조하지 않았어요.