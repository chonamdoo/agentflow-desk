# 중단 프로토콜 모델 (7판)

- `src/bin/abort_model.rs`: 외부 의존성 없는 Rust 전수 탐색기다(`src/lib.rs`의 `explore`/`found`/`report`). 네트워크와 모델 호출이 없다.
- `output.txt`: `abort_model`(모델 1–4 + #135 모델 12 + 병렬 리뷰 모델 15 + #1747 개별 자식 멈춤 + #2316 웹 봇 대화 중단 외부 저장소 + #4952 대화 정지 저장 순서 + #4835 팀 전체 멈춤 + #4989 멈춤 기록과 다시 확인하기)의 출력이다.
- `src/bin/qa_lease_model.rs`: 모바일 QA 임대·결과·취소 모델(모델 13, #135)이다.
- `qa_output.txt`: `qa_lease_model`의 출력이다.
- `src/bin/custom_workflow_model.rs`: v2 커스텀 YAML phase 조합 모델(모델 14, ADR-0007, #166, #2874, `afdesk/5`·`afdesk/12`)이다.
- `custom_workflow_output.txt`: `custom_workflow_model`의 출력이다.
- `src/bin/review_gate_model.rs`: Rust 코드 리뷰 게이트 상태 기계(I1–I10, 변이 10개), Q6 레거시 TS 공장 자동 재리뷰 전이 모델, M18 로컬 리뷰어 실행 시도 예산 분리 모델(E1–E12, 변이 9개, 도달 가능성 9/9)이다(`SPEC/notes/review-gate-rust-fable52.md` §4.7, §6.5, #2341).
- `review_gate_output.txt`: `review_gate_model`의 출력이다.
- `src/bin/factory_loop_model.rs`: 다크 팩토리 루프 항목 상태 기계(I1–I6, HEAD, HOLD, RECOVERY, M07, INBOX, SLOT, CLOSED, VISION, VISION_START, SCOPE, ADMIT, COMMENT_POLICY, BUDGET, FAILURES, EVIDENCE, PROOF, STOP_WRITE, 변이 40개)다(`SPEC/CONTRACTS.md` §7.7, `SPEC/notes/dark-factory-rust-loop.md` §3.3).
- `factory_loop_output.txt`: `factory_loop_model`의 출력이다.
- `src/bin/failover_model.rs`: 복수 계정 페일오버 안 B 및 추천 비전환 상태 기계(`F1`–`F8`, 구독 자동 전환 금지 `#2063`, 추천의 실행 중 전환 금지 `#2408`, 변이 14개)다(`SPEC/CONTRACTS.md` §26.7·§30.4, `ADR-0028`, `ADR-0035`, #322, #668, #2063, #2408).
- `failover_output.txt`: `failover_model`의 출력이다.
- `src/bin/session_failover_model.rs`: 세션 복수 계정 페일오버 및 새 작업 추천 격리 상태 기계(`F1`–`F9` + `POST /api/sessions/:id/switch-account`, `AccountChanged` 재시드, 구독 자동 전환 금지 `#2063`, `allBackupsLimited`, 사용량 한도 자동 재시도 펜스 `F8`, 교차 제공자 새 작업 추천 격리·자동 재시도 차단 `F9` `#2408`, 변이 26개), 음성 인식 목적지 하위 모델(`voice_stt`, `V1`–`V8`, 변이 11개, §29 #4732), 일시 오류·한도 후 재개 정책 분리 및 예약 수명주기 하위 모델(`limit_resume_policy`, `S1`–`S8` 변이 19개 · `L1`–`L11` 변이 26개, §20.2·§23.1·§28·§30.1·§30.9 #4737)다(`SPEC/CONTRACTS.md` §26.7, `ADR-0028`, `s26-7` PR 2b, #2063, #2408).
- `session_failover_output.txt`: `session_failover_model`의 출력이다.
- `src/bin/resume_reseed_model.rs`: 1:1 봇 `--resume` 선행 삭제(pre-clear)·에포크 펜스·`TurnOrderRegistry` 직렬화·재시드 프로토콜(모델 1: `V1`–`V7`, 변이 8개)과 무상태 `visual_decision` 교차 모델(모델 2: `through_seq` 결합, 변이 5개)이다.
- `src/bin/stream_fanout_model.rs`: 실시간 스트림 팬아웃(구독-선행 리플레이·페이지 배출·Lagged 복구), 단조 `estop_epoch`, `TerminalProgressGate`, 유한 봇 세마포어 4개 상태 기계(변이 18개)다.
- `src/bin/delegation_model.rs`: 코딩 위임 종결 상태 기계(모델 16: 성질 17개, 변이 23개)와 일반 워크플로 `delegate_af` 대기·완료 검증 상태 기계(모델 16b, #2328: 성질 `W1`–`W7`, 변이 27개)다(`SPEC/CONTRACTS.md` §26.2·§26.3·§28, ADR-0033 WP-9).
- `delegation_output.txt`: `delegation_model`의 출력이다.
- `src/bin/swarm_board_model.rs`: PM 중심 멀티 프로바이더 스웜 보드 모델이다. 하위 모델 넷(17a 보드·소유권·입장 `B1`–`B9`, 17b 전역 스케줄러 `G1`–`G5`·`FL-L1`, 17c 홈 1:1 결속 `R1`–`R5`, 17d LSP 경고 `L1`–`L4`), 변이 56개, 겹침 확인 1개다.
- `swarm_board_output.txt`: `swarm_board_model`의 출력이다.
- `src/bin/policy_model.rs`: 유효 정책 결정 함수 모델(모델 18, `ADR-0035`)이다. 정지·프로바이더 끄기·모델 해석·권한 축소를 한 함수로 합친 결정표를 입력 전수(169,906,339개)로 검사한다(성질 `P1`–`P25`, 변이 92개).
- `policy_model`의 `P4`는 소유자가 프로바이더를 켜거나 계정 기본 모델을 변경할 때 허용 목록을 갱신하는 경로를 포함한다. `1c4f682e0`에서 `write.rs`의 `apply_settings_patch_on_conn`·`append_account_default_model_on_conn`, `projects_settings.rs`·`providers_secrets.rs`의 HTTP 경로, `policy_provider_model_enforce_e2e.rs`의 소유자·비소유자 시험을 대조했다.
- `330966a72`에서 `normalize_mcp_catalog_entry_effective_surface`가 동작 분류를 확인할 수 없는 카탈로그 항목에 승인을 요구하도록 바꿨다. 정책 모델 입력 75,497,566개에서 반례 0건을 확인했다. 변이 28개를 모두 검출했고 실제 코드 대응 시험 4개가 통과했다.
- `policy_output.txt`: `policy_model`의 출력이다.
- `src/bin/project_materials_model.rs`: 비-GitHub 최근 자료 권한·비밀 보호(19a, B1: `M1`–`M6`), 전송 전 서버 권위 `materialRef` 재검증(19b, B3: `S1`–`S5`), 비승인 결과 카드 체크리스트 영속·승인/`run.done` 분리(19c, B2: `C1`–`C4`) 모델이다(`SPEC/CONTRACTS.md` §46, `#1194` 대안 A, `#1193`).
- `project_materials_output.txt`: `project_materials_model`의 출력이다.
- [수신자별 답장 모델](room_delivery.md)은 #1744의 역순·부분 답장과 중복·연쇄 종료를 검사한다.
- [방 발신자 모델](room_sender.md)은 #1743의 발신자 표시, 소유자 자동 실행 분기, 승인 권한을 분리한다.
- [개인 계정 모델](personal_access.md)은 #1999의 철회 후 응답, 승인 중복 사용과 웹 로그인 인계를 검사한다.
- `src/bin/workflow_predicate_model.rs`: 봇 워크플로 조건식 8종(`equals`·`not_equals`·`gt`·`gte`·`lt`·`lte`·`exists`·`non_empty`)의 작성·조회·실행 진리표와 역변이 10종(`M1`·`M2`·`M3`·`M4a`·`M4b`·`M5`·`M6a`·`M6b`·`M7`·`M8`) 모델(#2332, M15)이다.
- `workflow_predicate_output.txt`: `workflow_predicate_model`의 출력이다.
- `src/bin/completion_check_model.rs`: 고객 프로젝트 완료 검사 상태 기계다(#2525, `SPEC/CONTRACTS.md` §51, `ADR-0038`). 실패 반환 상한, 사용자 우선, 살아 있는 자식 핸들 중단(규칙 A), 재시작 뒤 3조건 신원 검증(규칙 B)과 미확인 생존 그룹 차단·기한 만료(규칙 C), 정지와 미기록 시작 직전 재확인(`estop_epoch`·`paused`·`provider_disabled`·`usage_limit`·`policy_denied`·`approval_changed`), `host_boot_hold` 대기, 무인 쓰기 불가 재시도 차단, `AFDESK_B_OFF=1` 부팅 종결·대기 턴 정리·재활성 비재개, 같은 실패의 조기 중단, 결과 보고를 검사한다(성질 17개, 도달 가능성 29개, 변이 38개).
- `completion_check_output.txt`: `completion_check_model`의 출력이다.
- `src/bin/post_merge_watch_model.rs`: 병합 뒤 감시와 되돌리기 PR 상태 기계다(#2566, `SPEC/CONTRACTS.md` §52).
- `post_merge_watch_output.txt`: `post_merge_watch_model`의 출력이다.
- `src/bin/server_release_model.rs`: Desk 서버의 판 전환과 자동 복귀 상태 기계다(#2575, `SPEC/CONTRACTS.md` §23.1).
- `server_release_output.txt`: `server_release_model`의 출력이다.
- `src/bin/pm_work_tasks_model.rs`: PM 작업 세션과 승인한 계획의 시작 근거 모델이다(#2631, `SPEC/CONTRACTS.md` §54).
- `pm_work_tasks_output.txt`: `pm_work_tasks_model`의 출력이다.
- `coverage.tsv`: 등록된 모델의 `sync_commit`, 커버 대상 파일·함수, 외부 저장소(`external_repo:`) 경계, 인지된 드리프트 기록을 담는 기계 판독 커버리지 사이드카다.
- `src/bin/check_model_drift.rs`: 외부 크레이트 0개의 순수 Rust 드리프트 점검기다(`coverage.tsv` 검증 및 `git diff --name-only <sync_commit>..HEAD` 기반 `"verification drift vs. code change"` 검출).

## 실행

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model > /tmp/out.txt; echo "rc=$?"
diff /tmp/out.txt design/model/output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model -- --trace | less
cargo run --release --manifest-path design/model/Cargo.toml --bin qa_lease_model > /tmp/qa.txt; echo "rc=$?"
diff /tmp/qa.txt design/model/qa_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin custom_workflow_model > /tmp/cw.txt; echo "rc=$?"
diff /tmp/cw.txt design/model/custom_workflow_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin factory_loop_model > /tmp/fl.txt; echo "rc=$?"
diff /tmp/fl.txt design/model/factory_loop_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin failover_model > /tmp/fo.txt; echo "rc=$?"
diff /tmp/fo.txt design/model/failover_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin resume_reseed_model
cargo run --release --manifest-path design/model/Cargo.toml --bin stream_fanout_model
cargo run --release --manifest-path design/model/Cargo.toml --bin swarm_board_model > /tmp/sb.txt; echo "rc=$?"
diff /tmp/sb.txt design/model/swarm_board_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin project_materials_model | diff -u - design/model/project_materials_output.txt && echo SAME
cargo run --locked --release --manifest-path design/model/Cargo.toml --bin room_delivery_model | diff -u - design/model/room_delivery_output.txt
cargo run --release --manifest-path design/model/Cargo.toml --bin room_sender_model | diff -u - design/model/room_sender_output.txt
cargo run --release --manifest-path design/model/Cargo.toml --bin personal_access_model | diff -u - design/model/personal_access_output.txt
cargo run --release --manifest-path design/model/Cargo.toml --bin workflow_predicate_model | diff -u - design/model/workflow_predicate_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin completion_check_model | diff -u - design/model/completion_check_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin post_merge_watch_model | diff -u - design/model/post_merge_watch_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin server_release_model | diff -u - design/model/server_release_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin pm_work_tasks_model | diff -u - design/model/pm_work_tasks_output.txt && echo SAME
cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift
```

## 무엇을 보는가

| 모델 | 다루는 것 | 설계의 상태 수 | 성질 |
|---|---|---|---|
| 1 | run 하나의 취소·일시정지·재개·완료. 워커, 벗어난 자식, verify 잎, 감독자(표지 감시), 호스트, 두 단계 게이트, 범위 밖의 af, 중단 명령(범위 밖과 워커 잎 안), 감시자(**죽음과 멈춤, 범위 안에서 뗀 것**), 조정과 낡은 조정, commit gate, 커널의 동결 지연 | 1,326,540 | I1 I1b I2 I3 I4 I5 I6 I7 I10, C L1 L1e L1p L2 |
| 2 | 저장소·전체 보류, run 둘, PM, 시작 요청의 경합 | 480 | H1 H2, 수렴 |
| 3 | 시작과 취소의 경합: 요청 R, 같은 요청의 동시 재시도, 다시 시작 R′, genesis 전 starter 사망, **죽은 starter의 후손과 시작 범위** | 774 | S1 S2 S3 S5 S6 J, 수렴 |
| 4 | 대기와 기한 | 8 | I9, 수렴 |
| 12 | **원격 표면**(#135): 클라이언트(화면) ↔ core 기계(VM) 사이의 끊김, 표지의 효력(`vis`)과 내구화(`dur`), 디렉터리 `fsync` 실패, 전원 장애, 취소 대상 고정 | 4,588 | R1 R2 R3 R4 R5 R6 R7 R8 |
| 15 | **병렬 리뷰 슬롯**(`SPEC/notes/af-review-parallel-subscription-aware.md` §5.4, FU-D2): job 주인 둘(control 잎의 `af continue`와 워커 잎 안의 주인), 주인마다 슬롯 실행기 둘·고아 실행기, 감독자가 죽은 잎, 리뷰어 둘, `review.max_parallel` 1과 2, run 단위 `review-job` 소유, 슬롯마다의 게이트 재확인과 같은 프로바이더 리뷰 잎 검사, 전부 수거 뒤 채택과 채택 직전 재확인, 중단(표지·범위 kill·기록), 일시정지와 재개 | 6,757 (`max_parallel` 1: 2,115; 워커 잎 안의 B: 865 / 373) | I11 I12 I13 I14 I6, C L1 L1e L2 |

공정성 가정 F1–F5(활성 성질의 전제)와 성질 요약은 `src/bin/abort_model.rs` 및 아래를 따른다:

- `F1`: 고장과 사용자 조작은 언젠가 멈춘다(`prog` 그래프에서 활성 판정).
- `F2`: 고장이 멈춘 뒤, 정리가 남은 저장소에서 범위 밖 `af` 호출(OS 타이머, 주기 호출, 상시 타이머)이 한 번 온다.
- `F3`: 취소를 낸 쪽은 `intent` 표지가 공개될 때까지 다시 낸다.
- `F4`: 호스트가 떠 있으면 워커 없는 살아 있는 run에 워커 붙이기를 다시 시도한다.
- `F5`: 커널의 동결·kill·dead flock 해제는 언젠가 완료된다.
- 전이는 `env`(사용자, 고장, 호스트, 워커)와 `prog`(중단 명령의 다음 단계, 조정, 커널, 감독자, 게이트, 재시도) 둘이다.
- 안전은 모든 도달 상태에서 위반 전이가 없는지로 본다.
- 수렴과 활성은 `prog` 전이만의 그래프에서 본다. 끝 상태마다 성질을 검사하고, 순환이 있으면 활성 위반으로 센다.
- 재시도(F3 취소 다시 내기, F4 워커 다시 붙이기)는 다른 `prog` 전이가 없을 때만 켠다.

## 결과

- `src/bin/abort_model/web_stop.rs`는 #2316 웹 봇 대화 중단 외부 저장소를 전수 탐색한다(1,056 상태·6,232 전이, 반례 0, 순환 0). 중단 의사는 누른 전송에 묶이고, 그 전송이 끝날 때 한 번만 처리한다. 자기 답변이 진행 중이면 중단을 보내고, 아니면 지운다. 전송 결과는 `201`, 이미 끝난 답변을 돌려주는 중복 `200`, 실패, 응답 유실이다. 전송 중에는 다른 답변이 보이거나, 자기 답변이 `201`보다 먼저 보이거나 끝날 수 있다. 불변식은 `W1`(응답당 중단 수락 최대 1회·지연 실패의 새 잠금 해제 금지)·`W2`(종결 후 잠금 잔존 금지)·`W3`(이전 답변의 잠금이 다음 답변을 막지 않음)·`W4`(인증 경계·범위 불일치·확인 실패·봇·대화 격리)·`W5`(종결 이벤트 누락 뒤 재조회 및 실패 후 해제 활성)·`W6`(실패 시 봇 전체 정지 확대 금지)·`W7`(미취소 `200` 또는 미전송 의사로 같은 답변이 잠기는 상태 금지)·`W8`(중단 의사는 자기 전송의 답변만 멈추고 전송보다 오래 남지 않음)이다. 기존 화면 내부 잠금 음성 대조군(`W1`)을 포함한 변이 22종 모두 기대 성질이 나온다(`22 / 22`). 서버가 답변 행을 저장하고 취소 대상으로 등록하기 전에, 사용자가 이미 보이는 답변의 중단을 직접 누르는 경우는 모델에 없다.
- `src/bin/abort_model/grok_acp_cancel.rs`는 #4946 Grok ACP 턴의 중단 순서를 전수 검사한다(4,065경로, 반례 0). 세션을 열기 전·요청 진행 중·첫 응답 뒤 팀원 대기 중의 중단, 동시에 기다리는 승인 둘, 팀원의 끝 시점, 응답하지 않거나 이미 끝난 CLI, 다른 프로세스 그룹의 셸(없음·하나·둘·끝난 뒤 번호가 남에게 다시 쓰임)을 조합한다. 남은 그룹은 한꺼번에 정리하고, 신호 직전에 우리 것인지 다시 확인하고, CLI가 먼저 끝나도 셸을 확인하는지 본다. 승인 만료 → `session/cancel` → 요청마다 `cancelled` 답 1회 → 팀원 항목 닫기 → 표준 입력 닫기 → 남은 프로세스 회수 → 턴 끝 순서를 지키는지 보고 변이 18/18을 검출한다. 프로세스 신호의 실제 동작은 모델에 없다.
- `src/bin/abort_model/session_stop.rs`는 #4952 대화 정지의 저장 순서와 재시작 뒤 자동 이어 하기를 전수 탐색한다(4,027 상태·14,797 전이, 반례 0). PM 하나, PM이 맡긴 작업 하나, PM이 연 대화 하나를 둔다. PM의 답만 정지, 작업까지 정지, 비상 정지를 실행 중과 이어 하기를 기다리는 동안에 낸다. 서버는 다섯 번까지 꺼지고 이전 실행이 남을 수 있다. 정지는 DB에 먼저 저장한 뒤 실행을 끝낸다. 성질은 `S1`(정지한 대화는 되살아나지 않음)·`S2`(정지한 범위의 작업과 PM이 연 대화는 되살아나지 않음)·`S3`(사람의 정지는 저장에 실패해도 실행을 끝냄)·`S4`(이전 실행이 남았으면 시작하지 않음)·`S5`(같은 일의 자동 시작은 세 번까지)·`S6`(PM의 답만 정지하면 승인한 작업은 이어짐)이고 변이 10/10을 검출한다. 저장 전에 서버가 죽은 정지는 아직 받아들여지지 않은 요청이며 응답도 없다. 모델에 없는 것: 작업과 PM이 연 대화의 남은 실행과 시작 횟수(부모와 같은 규칙), 프로젝트 멈춤과 보관, 정지를 푼 뒤, 시작 간격, 예약을 DB에 쓰다 난 오류, 봇과 루틴, 실제 프로세스 신호.
- `src/bin/abort_model/team_stop.rs`는 #4835 팀 전체 멈춤과 #4989 프로세스 목록을 검사한다(133,666상태·429,872전이, 반례 0, 순환 0, 도달 18/18). 리더의 멈춤이 팀원에게 닿는 연결과 팀원마다 보내야 하는 연결, 사용자·상한·시간 초과의 세 까닭, 멈추는 사이 시작한 팀원, 그룹을 벗어나 남은 팀원, 부모가 먼저 끝난 프로세스, 다시 쓰인 PID, 그사이 온 말과 보관을 탐색한다. 성질은 `TS1`(남은 팀원이 있으면 멈췄다고 답하지 않음)·`TS2`(팀이 돌면 보관하지 않음)·`TS3`(멈추는 사이 새 턴 없음)·`TS4`(리더에게 멈춤을 보낸 뒤 늦게 발견한 팀원까지 각각 멈춤을 보냄(#4996))·`TS5`(끝난 결과 보존)·`TS6`(목록에서 알 수 있는 프로세스를 빠뜨리지 않음)·`TS7`(남의 프로세스에 신호 없음)·`TS8`(남의 프로세스를 남은 것으로 세지 않음)·`L_TS`(멈춤은 답으로 끝남)이고 변이 26/26를 검출한다. 프로세스 신호의 실제 동작과 CLI별 전송 형식은 모델에 없다.
- `src/bin/abort_model/stop_check.rs`는 #4989 멈춤 기록, 다시 켜기, 다시 확인하기를 검사한다(181상태·404전이, 반례 0, 순환 0, 도달 5/5). 대화 둘을 함께 멈추는 동안 서버가 두 번까지 꺼지고, 소속을 증명할 수 없는 프로세스가 생기고, 사람이 그것을 직접 끝낸다. 성질은 `SC1`(일부만 멈춘 상태 없음)·`SC2`(남은 것이 있으면 보관도 멈췄다는 답도 없음)·`SC3`(다시 켜도 `stopping` 유지)·`SC4`(다시 확인하기는 신호 없음)·`SC5`(증명하지 못한 프로세스에 신호 없음)·`SC6`(남은 것의 PID를 보임)·`L_SC`(모두 끝나면 보관까지 감)이고 변이 8/8을 검출한다. `af pause`의 거절과 되돌리기는 모델에 없다.
- `src/bin/abort_model/subagent.rs`는 #1747 개별 자식 멈춤 계약을 검사한다. 어댑터 여섯 종류(`ClaudeAgent`·`AcpProbed` 개방, `AcpUnprobed`·`CodexSpawn`·`Agy`·`Other` 차단), 독립 제어·부모 일치·쓰기 권한의 여덟 조합, 첫 전달 전 상태 열한 종류(전송 전 `RunnerUnavailable`·`PersistFailed` 포함), 두 요청 사이의 상태 열두 종류(`ChildStopped`·`HandleLost`·`RunnerUnavailable` 포함), 제공자 결과 여섯 종류(`ControlError` 포함)를 조합해 38,016경로를 전수 검사한다. 각 경로에서 같은 멈춤을 두 번 요청하고, 재시작 시 `Requested→Unknown` 복원, 전송 뒤 단절 시 동일 연결 기존 접수 `202` 반환, 결과 불명·접수 직후 재시작·재연결·다른 연결·종료 뒤 중복 응답, 전송 전 실행기 단절·영속 실패 시 무호출·무영속 거절, 전송 전 선행 영속 순서, `ControlError` 뒤 무재시도·경로별 부모 `interrupt` 대체 금지, `child1` 멈춤 시 형제(`child2`)와 부모의 정상 완료 보존, 거부 시 상태 무오염을 확인하며 변이 30/30을 검출한다. 실제 제공자 지원은 `claude 2.1.353`의 `stop_task`(`#1747#issuecomment-7860673207`)와 `grok 2.0.31`의 `_x.ai/subagent/cancel`(`#5016`)에서 확인했다. `codex`·`agy`는 관찰 전용이다.

- 설계(모든 장치 켬): 여섯 모델(1–4, 12, 15) 모두 반례 0, 순환 0.
- 겹침 확인(꺼도 반례가 없어야 하는 보조 장치): 모델 1 다섯(감시자, PDEATHSIG, 감독자의 표지 감시, 잎에 넣을 때의 게이트 재검사, 잎 안의 af가 감시자를 뗌), 모델 12 셋(SIGHUP 무시, F3 없음, 상시 타이머 끔 + 서버 불사 + 전원 장애 없음), 모델 15 셋(job 주인이 띄우기 전에 표지를 보지 않음, 슬롯 실행기의 `PDEATHSIG` 끔, 게이트 4단계의 같은 프로바이더 리뷰 잎 검사 끔). 모두 반례 0.
- **고장 모델(계약 §0)과의 대응.** 공정성 가정 F1(고장은 멈춘다)과 F2(그 뒤 af 호출이 한 번 온다: lock을 잡는 동사, OS 타이머, 데스크톱의 주기 호출, **헤드리스 호스트의 상시 타이머**. 그 호출은 못 끝내면 감시자에게 넘긴다)가 고장 모델의 진행 가정이다. "후속 af 호출이 한 번도 없고, 감시자와 감독자는 죽지 않는다": 251,860 상태, 반례 0. "후속 호출이 없고 감시자와 감독자도 죽을 수 있다": 반례가 나온다. 이것은 변이가 아니라 **고장 모델의 밖**이다. 출력의 `[고장 모델의 밖: 반례가 나와야 한다]` 줄이다. 그 경우의 약속은 "보이고, `af reconcile --all` 한 번으로 끝난다"이고 모델이 아니라 행렬(X28 (c))이 본다. 모델 12의 `remote_no_vm_timer`가 모델 1의 이 "후속 호출 없음" 설정과 같은 상황이다.
- 변이(장치를 끈 설정): 모델 1은 25개, 모델 2는 3개, 모델 3은 8개, 모델 4는 2개, **모델 12는 10개(지정 성질 검사)**, **모델 15는 10개(지정 성질 검사)**. **58개 모두 반례가 나온다.**
- **설계 변경 #135(DS-0).** `src/bin/abort_model.rs`에 모델 12(원격 표면, 4,588 상태·26,349 전이, 반례 0, 변이 10/10, 겹침 3)를 더했다. 모델 1–4의 전이는 바꾸지 않고 F2 설명에 헤드리스 호스트의 상시 타이머 출처를 더했다. 변이마다 기대 성질(R1, R2, R3, R4, R5, R6, R8)이 실제로 나오는지 검사한다.
- **병렬 리뷰 슬롯(D-M, `SPEC/notes/af-review-parallel-subscription-aware.md` §5.4, 리뷰 1회차 반영).** 모델 15를 더했다. 성질: I11 표지·정지 뒤에 리뷰어가 "가입 중"에서 "살아 있음"으로 가지 않는다(슬롯마다, 고아 실행기 포함). I12 사실 채택은 표지·정지가 없고 모든 슬롯이 수거됐을 때만 일어난다. I13 한 프로바이더(슬롯)에 리뷰어는 하나다(설계 §5.2의 "프로바이더당 슬롯 하나라 경로가 충돌하지 않는다"는 전제를 성질로 적은 것). job 주인이 죽어도 슬롯 실행기는 바로 죽지 않는다(`PR_SET_PDEATHSIG(SIGTERM)`과 정리 시간). 그동안 고아 실행기는 게이트를 지나 리뷰어를 띄울 수도 있고, 정리하고 끝날 수도 있다. 변이 넷: 둘째 슬롯의 게이트 재확인 끔 → I11, 일부 슬롯만 수거해도 채택 → I12, 채택 직전의 표지·정지 재확인 끔 → I12, 게이트 4단계의 같은 프로바이더 리뷰 잎 검사 끔 → I13(다른 성질의 반례 없이). 겹침 둘: job 주인이 띄우기 전에 표지를 보지 않음(슬롯 게이트가 덮는다), 슬롯 실행기의 `PDEATHSIG` 끔(같은 프로바이더 잎 검사가 덮는다). `max_parallel` 2에서는 리뷰어 둘이 함께 살아 있는 상태에 닿고 1에서는 닿지 않는다. I13은 같은 프로바이더의 리뷰 잎이 살아 있는데 리뷰어가 잎에 가입하는 순간(게이트 5단계)에 검사한다. 그래서 같은 프로바이더의 잎 둘이 함께 있는 상태는 저장되지 않는다. 모델은 슬롯 번호와 프로바이더를 같은 것으로 둔다(풀 순서 고정). 계약은 리뷰 잎 영수증의 `provider`로 가리고, 프로바이더를 알 수 없는 살아 있는 잎은 같은 프로바이더로 본다. 모델보다 거부가 늘 뿐이고 거부 길(2초 뒤 `already_running`)은 모델에 있다. 고아 실행기는 슬롯마다 하나로 센다. 고아의 수는 job 주인이 죽고 다시 뜰 때마다 늘 수 있어 셈으로 두면 상한이 없다. 그래서 job 주인이 죽을 때 같은 슬롯에 고아가 생기면 단계가 높은 쪽을 남긴다. 가입한 쪽이 둘인 경우는 위의 I13 검사 때문에 저장된 상태에 없으므로, 버려지는 쪽은 언제나 게이트 전의 고아다. 게이트 전의 고아는 같은 슬롯의 남은 고아와 같은 일(게이트 재확인, 4단계 대기, 거부, 정리)만 할 수 있고 원장에 쓰지 않으므로, 버려도 I11, I12, I13, L1e에서 빠지는 반례가 없다. 리뷰어의 `PR_SET_PDEATHSIG(SIGKILL)`는 모델에서 슬롯 실행기와 함께 즉시 죽는 것으로 둔다. 계약의 4단계는 잎의 구성원이 있거나 감독자가 살아 있으면 막으므로, 리뷰어가 실행기보다 잠깐 더 살아도 같은 프로바이더의 새 가입은 막힌다. PDEATHSIG는 그 신호를 건 스레드가 끝날 때도 울린다. 기준 코드의 감독자는 자식을 부르는 쪽(주) 스레드에서 띄운다(`af:crates/af-sandbox/src/supervise.rs`의 `spawn_admitted`). job 주인이 슬롯 실행기를 주 스레드에서 띄우는지는 아직 코드가 없어 `[미확인]`이고, 계약 §4.5가 요구한다.
- **병렬 리뷰 슬롯 확장(FU-D2).** 모델 15를 job 주인 둘, 감독자가 죽은 리뷰 잎, 워커 잎 안의 주인으로 넓히고 성질 I14(run에서 동시에 살아 있는 승인된 리뷰어 수 ≤ `review.max_parallel`)를 더했다. 설계 넷(`max_parallel` 2: 6,757 상태·61,084 전이, `max_parallel` 1: 2,115 상태·15,167 전이, 워커 잎 안의 B `max_parallel` 2: 865 상태·5,247 전이, `max_parallel` 1: 373 상태·1,869 전이) 모두 반례 0, 순환 0이다. 게이트 4단계의 같은 프로바이더 리뷰 잎 검사 끔은 run 소유와 2단계 소유 확인이 덮어 겹침 확인 셋째로 옮겼고, I14 변이 일곱(run 소유 끔, 산·죽은 이전 리뷰 잎 확인 끔, 2단계 소유 확인 끔, 실패한 슬롯 뒤 남은 슬롯 띄움, 워커 잎 안 리뷰어 실행 둘)을 더해 총 10개 변이가 모두 기대 성질을 낸다(`output.txt`).
- **모델 15를 모델 1(`State1`)에 넣지 않은 이유(실측).** 모델 1에 슬롯 필드 둘(없음·가입 중·살아 있음·끝남)과 게이트 lock 값 둘만 더한 축소판을 만들어 설계 설정 하나만 돌렸다: 22,160,112 상태·227,597,484 전이, 57초, 최대 RSS 10.3 GB. 지금의 `abort_model` 전체(모델 1의 탐색 34번 포함)는 67초, 최대 RSS 2.85 GB다. job 주인, 고아 실행기, 채택까지 넣으면 상태는 더 늘고, 모델 1의 설정 34개를 모두 그 크기로 다시 돌려야 한다. 그래서 따로 두고, 모델 15가 빼는 모델 1의 경로는 아래 근거로 모델 1이 본다: (가) 동결 → kill → 동결 완료 대기·해제, `empty_under_lock`, `pre_record_kill`: 모델 15는 동결과 kill을 한 단계로 합친다. 이 경로는 범위의 구성원이 무엇인지와 무관하고, 모델 1은 게이트로 들어온 자식(`adm`), verify 잎(`gate`), control 잎의 af(`oc`)를 구성원으로 두고 본다. 슬롯 실행기는 control 잎의 af, 리뷰어는 게이트로 들어온 자식과 같은 종류다. (나) 감독자의 표지 감시, 감시자, sweep 인계, 감시자 유효성: 모델 15는 이들을 F2 조정 하나로 줄인다. 이들이 F2를 채우는지는 모델 1의 변이(`sup_watch`, `guard_progress`, `sweep_handover`, `guard_waits`)가 본다. (다) lock 보유자의 죽음과 멈춤: 모델 15는 죽음(flock 해제)만 둔다. 게이트 lock을 쥔 채 멈춘 보유자는 모델 1의 `lock == 4`(게이트 보유자)와 `lock == 3` 경로, `owner_evidence`·`holder_deadline` 변이가 본다. (라) 재개는 모델 15에 넣었다(`run.resumed`, 범위가 빈 뒤에만). 워커와 attempt는 넣지 않았다: 슬롯 게이트는 attempt를 읽지 않고, 워커 게이트(I2, I5)와는 run lock으로만 겹친다. 그 경합은 모델 1이 본다.
- **설계 변경 #62(7판 뒤).** 모델 3: 시작 범위의 격리(S6). 변이 "시작 범위의 이름이 요청마다 다르지 않음(start_scope_unique)"은 C, S6(요청 id를 잘라 쓰면 한 요청의 시작 범위 끝내기가 묘비 없는 다른 요청의 starter·후손을 끝낸다).
- **7판에서 더한 것.** 모델 1: 감시자가 **멈춘다**(SIGSTOP. pid는 살아 있다). 변이 "감시자의 유효성 확인 끔"은 C, L1, L1e, L2(멈춘 감시자가 인계를 막는다). 변이 "잎 안의 af가 뗀 감시자를 유효하다고 봄"도 같다. F2는 "범위 밖의" 후속 호출이다. 모델 3: 죽은 starter의 후손(`git worktree add`와 훅). 변이 "시작 범위 없음"은 S5(되돌린 뒤 워크트리가 다시 생긴다). **이 확장에서 설계의 결함 하나를 찾았다**: 묘비를 본 starter가 스스로 되돌리면, 같은 요청의 죽은 starter가 남긴 후손이 그 뒤에 워크트리를 다시 만든다. 그래서 되돌리기는 시작 범위가 빈 것을 확인할 수 있는 범위 밖의 주체만 한다(계약 §3.4의 7, §3.5).
- 6.1판에서 더한 변이: 후속 호출의 sweep이 감시자에게 인계하지 않음(C, L1, L2), 범위 밖에서 일하는 af가 control 잎에 들어가지 않음(순환), 재검사도 control 잎도 없음(I1), sweep이 genesis 없는 요청을 보지 않음(모델 3의 J).
- 2회차 리뷰의 변이 둘: "고아 잎 정리 끔(게이트는 명세대로)"은 순환(L2), "lock을 못 잡으면 기록 없이 포기"는 C, L1, L2, 순환(L1)로 잡힌다.
- 5판에서 더한 변이: 게이트의 표지 확인 끔(I3), commit gate 끔(I10), 낡은 조정이 다시 읽지 않음(I7), 감시자가 명령보다 먼저 끝남, 감독자가 표지를 보지 않음, 요청에서 journal을 찾을 수 없음(모델 3의 J).
- "lock 보유자 확인 실패(표지는 있음)"는 L1(원장 기록)이 깨지지만 L1e(프로세스 0)는 유지된다. cgroup은 있으나 lock 보유자를 끝낼 수 없는 환경의 보증 수준이다.

## 모델이 말하지 않는 것

시간(기한은 "언젠가"다), 단계의 원자성이 구현에서 지켜지는지, 동시에 도는 중단 명령 둘, run 셋 이상의 간섭, 파일시스템이 `fsync`를 지키는지, 등급 C·D. 이것들은 결함 주입 행렬(`SPEC/M0.md` §6, `SPEC/M4.md` §5)이 본다.

## 모델을 고칠 때

- 설계의 절차(`SPEC/CONTRACTS.md` §5, §6)를 바꾸면 이 모델의 해당 전이를 같이 바꾸고 다시 돌린다. 대응표는 `SPEC/M0.md` §2에 있다.
- 새 장치를 넣으면 그것을 끄는 변이도 넣는다. 변이에서 반례가 안 나오면 그 장치를 모델이 보지 않는 것이다.

## 게이트 모델 (`src/bin/gates_model.rs`, 6판. 7판에서 넓혔다)

M1–M3의 설계에서 따진 것과, 7판에서 M0에 더한 두 가지(표지의 내구성, 잎의 재사용)를 닫는 모델이다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin gates_model > /tmp/gates.txt; echo "rc=$?"
diff /tmp/gates.txt design/model/gates_output.txt && echo SAME
```

| 모델 | 다루는 것 | 상태 | 성질 | 변이 |
|---|---|---|---|---|
| 5 | 일시정지의 세대와 낡은 조정, 워커 잎 안에서 부른 일시정지 요청 | 606 | I7 I1b R1 C L1p | 5 / 5 |
| 6 | 보류: 취소 보류의 이행 의무, 전체 보류와 genesis의 직렬화, 보류 중의 워커와 PM. **7판: `hold.drained`와 `--clear`(H4b), 일시정지된 run과 취소 보류, 다른 저장소의 run과 전체 보류의 감시자** | 2,308 | H1 H2 H4 H4b H5 C L1 | 10 / 10 |
| 7 | managed task의 취소, 역할 세션의 수명. **7판: `run-tasks`를 부르는 위치, 일시정지와 task attempt(T4)** | 208 | T1 T2 T3 T4 C | 7 / 7 |
| 8 | 범위 밖에서 run을 위해 일하는 제어 프로세스. **7판·#63: 가입 직전에 멈춘 프로세스, "lock 아래의 빈 확인", 범위 디렉터리 `sc`, 가입 뒤 재검사** | 37 | O1 I3 C L1 | 4 / 4 |
| 9 | **표지의 내구성**: 전원 장애, 접수의 시점(디렉터리 `fsync`) | 18 | D1 C L1 | 2 / 2 |
| 10 | **이전 감독자와 같은 이름의 잎에 붙은 새 워커** | 12 | I7 C | 1 / 1 (겹침 2) |
| 11 | **범위 안의 호출자와 다음 run 의 pin 입력** (`DC-1a` 동사 게이트 / M7 `DC-1b`·`G7` 직접 쓰기 전제) | 15 | N1 N1a N2 C | 5 / 5 (겹침 1) |

일곱 다 설계에서 반례 0이고, 변이 34개가 모두 반례를 낸다(일곱 바이너리를 합쳐 209개: `abort_model` 58 + `gates_model` 34 + `qa_lease_model` 17 + `custom_workflow_model` 18 + `review_gate_model` 19(I1–I10 10 + M18 9) + `factory_loop_model` 40 + `delegation_model` 23). **설계 변경 #65 (`DC-1` Option C)**: `pin_verb_guard`·`apply_human_only`·`error_fail_closed`는 M0 `DC-1a`에서 강제하고, `pin_write_guard`·`run_hole`은 M7 러너 격리(`G7`, `DC-1b`)의 전제 조건으로 모델링한다(`DC-1b`가 닫힐 때까지 M7 자기 개선 루프의 `staged` 이상 승격 경로는 켜지 않는다). **설계 변경 #63**: 모델 8에 범위 디렉터리 `sc`, 안전 I3·O1, 변이 `post_join_recheck`를 넣고 `empty_under_lock` 변이에서 lock 없는 기록을 분리했다. 7판에서 다시 만든 리뷰의 반례: Codex 9(취소 보류를 푼 뒤에 그 보류가 취소했어야 할 run이 생긴다 → 모델 6의 `clear_needs_drain`), Codex 4(조정이 빈 것을 본 뒤의 가입 → 모델 8의 `empty_under_lock`), Codex 5(→ 모델 10), Codex 1(→ 모델 9), Opus M3(→ 모델 6의 `obligation_covers_paused`), Opus B2·M10(→ 모델 7). 계약 §2.3, §4.5, §5.2, §6.2, §16–§18의 절차를 바꾸면 이 모델의 해당 전이를 같이 바꾸고 다시 돌린다.

## QA 임대 모델 (`src/bin/qa_lease_model.rs`, #135)

모바일 QA 작업 하나(요청·플랫폼·attempt)의 임대·노드 저널·결과 보고·취소를 검증하는 모델이다(`SPEC/CONTRACTS.md` §27). `af`의 원장·중단 상태가 아니므로 `abort_model`과 분리하고 탐색기(`explore`, `found`, `report`)만 공유한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin qa_lease_model > /tmp/qa.txt; echo "rc=$?"
diff /tmp/qa.txt design/model/qa_output.txt && echo SAME
```

| 모델 | 다루는 것 | 상태 | 성질 | 변이 |
|---|---|---|---|---|
| 13 | 모바일 QA 임대·노드 저널 배타 예약·`started` ack 선행·취소 완료·재제출·만료 뒤 보고 거절(#799)·`CancelAcking` 저널·`evidence_missing`·시작 직후 임대 확인·커밋 시점 만료(#1462)·시작 직후 임대 상실 시 저널 닫기(#1540)·임대 생존 중 401/403 게이트 상실(#1542)·취소 요청된 attempt 의 늦은 보고 뒤 cancel-ack(#1460)·만료 경계 회복 원자 판정(#1435)·비일시 4xx 3회 상한(#1508) | 480 | Q1 Q2 Q3 Q4 Q5 Q6 | 17 / 17 (겹침 2) |

- 설계(모든 장치 켬): 480 상태·1,401 전이, 반례 0, 순환 0.
- #1462: 노드는 취소·임대 중단을 받으면 자식을 끝내고 기기를 반납한 뒤 `CancelAcking`을 저널에 적고 cancel-ack를 보낸다. 200이나 409를 받을 때까지 재시작 뒤에도 다시 보낸다(`runner.rs` `finish_cancel`·`recover_stale_journals`). 변이 `qa_cancel_ack_before_reap`(Q3)와 `qa_cancel_ack_drop_unsettled`(Q4)가 이 순서와 정착 조건을 고정한다. 증거 없는 PASS·FAIL 보고는 409 `evidence_missing`이고 노드는 `Reporting`을 유지한다. 시작 직후 임대 확인에서 임대를 잃으면(`stale_lease`·401·403) 자식을 끝내고 기기를 반납한 뒤 저널을 `Completed(lease_lost)`로 닫고 보고도 cancel-ack도 보내지 않는다. attempt는 `unknown`에 남아 사람의 다시 실행을 기다린다(#1540). 예전 동작(이 경우에 `BLOCKED(interrupted)`를 보고)은 서버가 재시작 회복과 구분하지 못해 만료 뒤 결과로 기록하므로 변이 `qa_gate_loss_reports_interrupted`(Q6)로 남긴다. 서버는 보고 커밋 시점에 임대 만료를 다시 확인하고 미확인으로 쓴 뒤 409 `stale_lease`를 돌려준다.
- 커밋 시점 만료와 회복 보고(#1435, 소유자 결정 (가)): 회복 보고 `BLOCKED(interrupted)`가 아직 `running`인 attempt에 닿았는데 커밋 시점에 임대가 만료됐으면, 서버는 같은 트랜잭션 안에서 attempt를 `unknown`으로 내리고 회복 예외를 적용해 `reported`로 기록한다(`server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs` `report_qa_attempt_with_evidence_impl`의 `expired_running_recovery`). 같은 임대·같은 노드·취소 요청 없음·증거 없음일 때만이며, 그 밖의 보고는 지금처럼 `409 stale_lease`다. 노드는 바뀌지 않는다(`stale_lease`는 여전히 끝 거절). 모델에서는 가드 `expiry_boundary_atomic`(기본 켬)이 이 전이를 맡는다. 끄면 변이 `qa_expiry_boundary_rejects_recovery`(Q4, #1435 전 코드)가, 회복이 아닌 결과까지 받으면 변이 `qa_expiry_boundary_accepts_any`(Q6)가 반례를 낸다. 다른 임대·다른 노드의 보고는 모델 밖(노드 하나·임대 하나)이며 서버 시험 `server-rs/crates/af-desk-db/tests/qa_cancel_ack_db.rs`의 `foreign_lease_or_node_recovery_at_the_expiry_boundary_is_rejected_without_demotion`이 맡는다.
- #1508(`90c0d645b`): `qa_request_not_active`는 끝 거절(409) 목록에 들어갔다. 노드에서는 모델의 끝 거절 전이와 같은 효과(저널을 닫음)를 낸다. 모델 13에는 요청 단위 활성 상태가 없어서 따로 넣지 않는다. `RECOVERY_REPORT_4XX_MAX_ATTEMPTS = 3`은 전이 하나로 넣었다: `evidence_missing`을 받은 PASS·FAIL 보고는 `report_rejected_4xx`로 저널을 닫을 수 있고, 그 뒤 임대 만료로 `unknown`(사람의 다시 실행 대기)에 닿는다. 회복 보고는 모델에서 200 또는 끝 거절만 받으므로 이 상한에 닿지 않는다. 만료 경계도 서버가 한 번에 판정하므로 회복이 재전송에 기대지 않는다.
- `Q4`(#799): 노드와 연결이 살아 있는 끝 상태는 결과 기록됨·취소 완료, 또는 기기를 반납하고 저널을 닫은 `unknown`(사람의 다시 실행 대기)이다. 단, 취소 요청 없는 재시작 회복 `BLOCKED(interrupted)`를 가진 `unknown`은 대기로 인정하지 않는다(회복은 반드시 `reported`에 닿아야 한다). `Q6`(#799): 임대가 만료된 뒤의 결과는 기록되지 않는다. 예외는 같은 임대·취소 요청 없음인 재시작 회복 `BLOCKED(interrupted)`다. `Q6` 검사는 수락 조건과 따로 적은 식으로 판정하고, 기록 전이는 그대로 둔다. 옛 규칙(같은 임대면 만료 뒤에도 받음)은 변이 `qa_accept_late_result`(Q6)로, 회복 거절은 `qa_reject_recovery`(Q4)로, 취소 요청을 무시한 회복은 `qa_recovery_ignores_cancel`(Q6)로 남긴다. 회복 보고에 증거가 없어야 한다는 조건은 모델 밖이며 서버 가드 `server-rs/crates/af-desk-db-delivery/src/qa_nodes_leases.rs:2768`가 맡는다. 음성 시험은 `server-rs/crates/af-desk-db/tests/qa_lease_and_room_db.rs`의 `interrupted_recovery_rejects_evidence_metadata_with_stale_lease`다(`43f0f78be`, #1434). `Q4`의 회복 보장은 노드가 회복 보고를 ack나 끝 거절 때까지 저널에 두고 다시 보낸다는 설계 가정에 기댄다. `af-qa-node`는 회복 보고를 `Reporting` 저널에 적은 뒤 보내 이 가정을 지킨다(`server-rs/crates/af-qa-node/src/runner.rs:453`, #1433).
- 겹침 확인: 시계 점프 조기 만료(487 상태, 반례 0), 노드 저널 배타 예약 끔(480 상태, 반례 0 — 서버가 실행 중 만료를 되돌리지 않으므로 거절 가지에 닿지 않는다).
- #1460: 취소 요청된 attempt 의 결과 보고가 `409 stale_lease`를 받으면 서버는 같은 임대이고 `stop_requested_at`이 있을 때만 본문에 `cancelRequested: true`를 싣는다. 노드는 그때 저널을 `CancelAcking`으로 바꾸고 cancel-ack를 보내 attempt를 `cancelled`로 끝낸다. 취소 요청 없는 늦은 보고는 지금처럼 `unknown`에 남는다. 상태 `sc`는 취소 요청을 알고도 저널을 닫은 경우를 표시하며, `Q4`는 이 `unknown`을 사람의 다시 실행 대기로 인정하지 않는다. 예전 동작(cancel-ack 없이 저널을 닫음)은 변이 `qa_stale_report_drops_cancel`(Q4)로 남긴다.
- 변이 17개 모두 지정한 기대 성질이 나오는지(그리고 `qa_requeue_running`에서 Q1은 나오지 않는지) 검사한다. `qa_overwrite`는 그림자 변수 `res0`으로 덮어쓴 상태를 실제로 검사한다(624 상태·1,913 전이, Q2).

## 커스텀 워크플로우 조합 모델 (`src/bin/custom_workflow_model.rs`, ADR-0007, #166)

`afdesk/5`의 v2 커스텀 YAML phase 조합(`V19` 완화 + `V07`/`V12`/`V14`/`V21` 사전·런타임 검증 + Step 0 스냅샷→`bundle.pinned.graph.definition` 핀 고정·다이제스트 검증 + `afdesk/5` §25.4 자동 갱신 및 `78` `kit_too_old`/`kit_upgrade_blocked` + 내장 보고 그래프 사람 전용 `Approval` vs 커스텀 PR `review → spec_check → done` + `abort.intent`/`commit.gate`)을 검증하는 모델이다(`SPEC/CONTRACTS.md` §2.1, §3.4, §14, §25.4). `src/lib.rs`의 탐색기(`explore`, `found`, `report`, `trace`)를 공유한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin custom_workflow_model > /tmp/cw.txt; echo "rc=$?"
diff /tmp/cw.txt design/model/custom_workflow_output.txt && echo SAME
```

| 모델 | 다루는 것 | 상태 | 성질 | 변이 |
|---|---|---|---|---|
| 14 | v2 커스텀 YAML 조합(`V19` 완화), `afdesk/5`·`afdesk/12` 자동 갱신·`78` 차단, Step 0 스냅샷·`bundle.pinned.graph.definition` 고정·변조 차단, `V07`/`V10r`/`V11`/`V12`/`V14`/`V21`, 내장·커스텀 보고 `Approval` vs 커스텀 PR 완료, `abort.intent`/`commit.gate` | 1,198 | I1 I2 I3 I4 I5 I6 I7 C | 18 / 18 |

- 설계(모든 장치 켬): 1,198 상태·2,277 전이, 반례 0, 순환 0.
- 변이 18개(`no_v14_rounds_cap`, `no_v14_prestart_guard`, `no_commit_gate`, `no_terminal_lock`, `no_step0_snapshot_pin`, `no_bundle_pin`, `no_pin_digest_check`, `worker_self_approve`, `no_approval_gate`, `no_v10r_guard`, `no_v11_guard`, `no_v12_stage_guard`, `no_v12_approval_guard`, `no_v21_guard`, `no_v07_forward_dag`, `no_kit_cap_guard`, `no_kit_report_cap_guard`, `no_kit_upgrade_block`) 모두 지정한 기대 성질(`I1`–`I7`) 반례가 나온다.

## 리뷰 게이트 모델 (`src/bin/review_gate_model.rs`)

Rust 코드 리뷰 게이트의 라운드 상한·head 고정·반려 한도·커버리지·사람 자리·회로 차단기·지적 닫힘·교차 프로바이더 규칙(I1–I10), 레거시 TS 공장의 자동 재리뷰 전이(Q6), M18 로컬 리뷰어 실행 시도 예산 분리 모델(E1–E12)을 검증한다(`SPEC/notes/review-gate-rust-fable52.md` §4.4–§4.7, §6.5, 부록 C, #2341).

M18은 로컬 검증기의 리뷰 라운드와 검토자별 실행 시도를 분리한다. 리뷰는 최대 3라운드다. 각 라운드에서 검토자 2명이 각각 최대 2회 실행할 수 있다. 전체 실행 상한은 12회다. 실행 전에 서명 이력에 시도를 기록한다. 재시작과 검토 대상 변경은 사용한 예산을 복원하지 않는다. 한쪽의 수정 요청은 다른 쪽의 실행 실패로 사라지지 않는다. 실행 한도 소진과 세 번째 검토의 미수렴은 서로 다른 사람 검토 사유로 구분한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin review_gate_model | diff -u - design/model/review_gate_output.txt && echo SAME
cargo test --release --manifest-path design/model/Cargo.toml --bin review_gate_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | Rust 리뷰 게이트(라운드·반려·head·커버리지·위험 단계·사람 자리·차단기·지적 닫힘·교차 프로바이더) | 4,890 | 21,751 | I1 I2 I3 I4 I5 I6 I7 I8 I9 I10 (반례 0, 순환 0) | 10 / 10 |
| 2 | Q6 레거시 TS 자동 재리뷰 전이(`rereview.ts`/`owned.ts`/`failures.ts`, CI green 전제; `recover`/`recheck`/`restart` 제외) | 14 | 17 | I1 | TS 현행 반례 확인, Q6(가) 반례 0 |
| 3 | M18 로컬 리뷰어 실행 시도 예산 분리(3라운드·리뷰어별 2회·전체 12회·실행 전 예약 영속·재시작·대상 변경·부분 응답·사람 검토 사유 분리) | 502,359 | 1,067,276 | E1–E12 (반례 0, 순환 0, 도달 가능성 9/9) | 9 / 9 |

## 공장 루프 모델 (`src/bin/factory_loop_model.rs`, `df-h2h3`)

공장 루프 호스트 계약(`SPEC/CONTRACTS.md` §7.7, `SPEC/notes/dark-factory-rust-loop.md` §3.3)의 항목 상태 기계와 불변식(`I1`–`I6`, `HEAD`, `HOLD`, `RECOVERY`, `M07`, `INBOX`, `SLOT`, `CLOSED`, `VISION`, `VISION_START`, `SCOPE`, `ADMIT`, `COMMENT_POLICY`, `BUDGET`, `FAILURES`, `EVIDENCE`, `PROOF`, `STOP_WRITE`)을 검증한다. `src/lib.rs`의 탐색기(`explore`, `found`, `report`)를 공유한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin factory_loop_model > /tmp/fl.txt; echo "rc=$?"
diff /tmp/fl.txt design/model/factory_loop_output.txt && echo SAME
cargo test --release --manifest-path design/model/Cargo.toml --bin factory_loop_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | 공장 루프 항목 상태 기계(종결 불변, 단일 run·`request_id` 선기록, `RunDone`/`MergedObserved` 완료 진실, 사람 중단·`kill switch` 재시작 차단, 보호 경로·`admitted` 자동 병합 금지, `kill switch` 중 `AfAbort` 전용, head 이동 재검증, `boot-hold`/`estop` 우선순위 `M07`, 크래시 복구 빌드 자리, 비종결 INBOX 정리, `StartDeferred` 미부착 복귀·빌드 슬롯 반환 `SLOT`, `queued`/`building` 닫힌 이슈 `IssueClosedObserved` 처리 `CLOSED`, `VISION.md` 누락·공백·정책오류 fail-closed 게이트 차단 `VISION`, 수동 admit `Admitted` 신뢰·로컬 저장소 격리 `SCOPE`·kill switch 중 입수 차단 `ADMIT`, 시작 전 `VISION.md` 보호 경로 해석 실패 시 `af start` 차단 `VISION_START`, 주석 금지 `held(comment_policy)` 게이트 `COMMENT_POLICY`, 일일 예산 정지 `BUDGET`, 연속 실패 3회 정지 `FAILURES`, `ready` 뒤 서명 증거 철회의 자동 재리뷰 `PROOF`, 그 기록 직전 정지 재확인 `STOP_WRITE`) | 345,664 | 1,478,212 | I1 I2 I3 I4 I5 I6 HEAD HOLD RECOVERY M07 INBOX SLOT CLOSED VISION VISION_START SCOPE ADMIT COMMENT_POLICY BUDGET FAILURES EVIDENCE PROOF STOP_WRITE (반례 0) | 40 / 40 |

- #2505: `ready` 항목의 서명 증거가 철회되면 `verifying(gates)`로 돌아가 다시 검증한다. 정지 중에는 이 전이를 기록하지 않고 `ready`를 유지하며, 정지가 풀리면 증거를 다시 확인한다. 변이는 `mut_ready_ignores_revoked_proof`(PROOF), `mut_revocation_write_ignores_stop`(STOP_WRITE), `mut_revocation_rereview_skips_gates`(HEAD)다. `cf268c1b5`(#2543)가 `loop_task.rs`의 `process_ready_item` 준비 실패 기록 직전과 `process_verifying_gates` 주석 정책 평가 직후에 `mid_pass_stop` 재확인을 반영했다.
- #1664에서 CI 통과와 검사 없는 유예 만료를 같은 통과 입력으로 취급한다. 검증을 끄거나 현재 프로젝트·실행·커밋에 맞는 결과가 있을 때 병합 대기로 진행한다. 필수 결과가 없거나 맞지 않으면 같은 단계에서 기다린다. `mut_missing_receipt`는 이 대기를 생략해 `EVIDENCE` 반례를 만든다. 파일 판독과 실제 검토자 신원은 모델 범위 밖이다.
- #836(`c7eadf317`): 공장 루프는 `af start` 직전에 `resolve_start_protected_paths`로 `VISION.md` 보호 경로를 해석해 시작 요청에 싣는다. 해석이 실패하면 `last_error`만 남기고 이번 패스의 시작을 멈춘다. 항목 상태는 바뀌지 않는다. 이 가드는 `queued`의 첫 시작과 `building(run 없음)`의 부팅 복구 재호출에 모두 걸린다. board에서 같은 `request_id` run을 채택하는 경로에는 걸리지 않는다. 모델은 두 시작 전이에 `vision_ok`를 조건으로 넣었다. `VISION_START`는 `vision_ok = 0`에서 `AfStart`가 나가면 반례를 낸다. 가드를 끈 변이는 `mut_start_ignores_vision`(VISION_START)이다. `RECOVERY` 끝 상태 검사는 `vision_ok = 1`일 때만 본다. 일일 예산 정지와 같이, `VISION.md`가 고쳐질 때까지 복구 재호출을 기다리는 것은 정상이다.

## 복수 계정 페일오버 모델 (`src/bin/failover_model.rs`, `s26-7`, #322)

복수 계정 자동 전환 안 B(`SPEC/CONTRACTS.md` §26.7, `ADR-0028` Class A/B `B9`, PR #322)의 턴 단위 페일오버 이력(`TurnFailoverHistory`·`FailoverCursor`), 프로바이더별 opt-in OFF 관문, `backupAccountIds` 허용 목록, 실행 전 알림·`tool_event` 금지, 턴 내 계정 재사용 금지, 홉 상한 및 소진 시 즉시 중단, 하위 에이전트 이력·정책 상속 불변식(`F1`–`F7`)과 `SPEC/CONTRACTS.md` §30.4의 교차 프로바이더 전환 금지(`F8`, `account_failover.rs` `is_bot_failover_candidate_allowed`)를 전수 검증한다. 허용 백업은 같은 프로바이더의 `C2`·`C4` 둘이고 기본 계정 `C1`은 허용 목록에 없다(#668 m-h). `src/lib.rs`의 탐색기(`explore`, `found`, `report`)를 공유한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin failover_model > /tmp/fo.txt; echo "rc=$?"
diff -u /tmp/fo.txt design/model/failover_output.txt && echo SAME
cargo test --release --manifest-path design/model/Cargo.toml --bin failover_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | 복수 계정 페일오버 안 B 상태 기계(구독 자동 전환 금지 `#2063`, `autoSwitchOnLimit=false`·`AFDESK_B_OFF=1`·한도 외 오류·`failover_on_limit=false` 차단, `backupAccountIds` 허용 목록(`C2`·`C4`), 실행 성공 전 토스트·`tool_event` 금지, 계정 재사용 금지, 홉 상한·소진 시 즉시 중단, 하위 에이전트 상속, 교차 프로바이더 전환 금지) | 317 | 594 | F1 F2 F3 F4 F5 F6 F7 F8 (반례 0, 순환 0) | 12 / 12 |

### 커버리지 기록 (`failover_model`, `coverage.tsv`)

- `sync_commit`: 정본은 `design/model/coverage.tsv`다.
- 커버 대상 파일과 심볼: 정본은 `design/model/coverage.tsv`다.

| 모델 동작 / 불변식 | 대응 코드 파일 및 함수 (`bfa3a9b51`) |
|---|---|
| `F1` 교차 단계 1 (`proactive` → `single`/`pass1`·`single:reseed`) `TurnFailoverHistory` 보존 | `bot_chat_runner.rs`: `TurnFailoverHistory::record`, `SubagentPoolResolution::begin_failover`, `claim_candidate`, `resolve_subagent_pool_on_db`, `run_bot_passes` (`pool.primary_limited` (`bot_chat_runner.rs:6951`) → `run_pass_with_failover_and_evidence` / `single:reseed`) |
| `F1` 교차 단계 2 (`pass1` → `pass2`) `TurnFailoverHistory` 보존 | `bot_chat_runner.rs`: `run_bot_passes` (`pass1` `&mut pool` → `pass2` `&mut pool`), `SubagentPoolResolution::begin_failover` |
| `F1`·`F7` 교차 단계 3 (메인 → `subagent`) `TurnFailoverHistory`·정책 상속 | `bot_chat_runner.rs`: `run_subagent_fanout_and_synthesis` (`pool.clone()`), `run_single_subagent_task` (`pool.begin_failover`, `eligible_candidates`, `claim_candidate`) |
| `F1` 교차 단계 4 (팬아웃 → `synthesis`) `TurnFailoverHistory` 보존 | `bot_chat_runner.rs`: `run_subagent_fanout_and_synthesis` (`run_pass_with_failover(..., phase: "synthesis")`) |
| `F2` 동종 프로바이더 opt-in OFF·`AFDESK_B_OFF=1`·한도 외 오류·`failover_on_limit` 관문 | `account_failover.rs`: `is_bot_failover_candidate_allowed`, `is_class_b_account_failover_disabled`; `settings.rs`: `AccountFailoverSettingsData::is_auto_switch_enabled`, `read_account_failover_settings`; `bot_chat_runner.rs`: `is_rate_limit_turn_error`, `claim_candidate`, `run_pass_with_failover_and_evidence`, `run_bot_passes` |
| `F3` `backupAccountIds` 허용 목록 강제 | `account_failover.rs`: `is_bot_failover_candidate_allowed`; `settings.rs`: `ProviderAccountFailoverPolicy`, `validate_account_failover_patch`, `dedup_trimmed_backup_ids`; `bot_chat_runner.rs`: `resolve_subagent_pool_on_db` (`same_provider_backups`), `eligible_candidates` |
| `F4` 백업 실행 성공 전 알림·`tool_event` 미발행 | `bot_chat_runner.rs`: `run_bot_passes` (`proactive_from` 지연), `finalize_proactive_success`, `run_pass_with_failover_and_evidence`, `run_single_subagent_task`, `build_failover_tool_event`, `emit_bot_failover_realtime_event`; `account_failover.rs`: `build_failover_event_payload` |
| `F5` 동일 턴 내 계정 재사용 금지 | `account_failover.rs`: `is_bot_failover_candidate_allowed` (`attempted_account_ids`), `same_account_ref`; `bot_chat_runner.rs`: `TurnFailoverHistory::record`, `begin_failover`, `claim_candidate` |
| `F6` 홉 상한 및 백업 소진 시 무루프 즉시 중단 | `bot_chat_runner.rs`: `eligible_candidates`, `run_pass_with_failover_and_evidence` (`all_exhausted` 즉시 `Err` 반환), `run_single_subagent_task` |
| `F7` 하위 에이전트 페일오버 이력·정책 상속 | `bot_chat_runner.rs`: `run_subagent_fanout_and_synthesis` (`let mut pool_owned = pool.clone()`), `run_single_subagent_task`; `account_failover_bot_e2e.rs`: `subagent_task_respects_same_provider_opt_in_gate` |
| 실제 코드 반례 재현 시험(`#322` R1 B1) | `bot_chat_runner.rs`: `turn_failover_history_blocks_cross_phase_reentry_into_opt_in_off_provider`; `account_failover_bot_e2e.rs`: `cross_phase_proactive_to_reactive_failover_blocks_opt_in_off_provider_reentry`, `deep_drill_cross_phase_failover_blocks_opt_in_off_reentry_and_formats_cross_provider_copy` |

## 세션 복수 계정 페일오버 모델 (`src/bin/session_failover_model.rs`, `s26-7` PR 2b)

세션 수동 전환(`POST /api/sessions/:id/switch-account`), `AccountChanged` 1회 재시드(`--resume` 비우기 및 재시드 소비), 세션 자동 페일오버 루프(`usage_limit_reached`, opt-in 관문, `AFDESK_B_OFF=1`, 쿨다운 기록, 홉 상한), `allBackupsLimited` 종료 및 `provider.failover` 발행 순서 불변식(`F1`–`F7`)과 사용량 한도 자동 재시도의 estop·정책 정지 펜스(`F8`)를 전수 검증한다. `src/lib.rs`의 탐색기(`explore`, `found`, `report`)를 공유한다.

```sh
cargo run --release --locked --manifest-path design/model/Cargo.toml --bin session_failover_model > /tmp/sfo.txt; echo "rc=$?"
diff -u /tmp/sfo.txt design/model/session_failover_output.txt && echo SAME
cargo test --locked --manifest-path design/model/Cargo.toml --bin session_failover_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | 세션 복수 계정 페일오버 상태 기계(구독 자동 전환 금지 `#2063`, 무지정 `switch-account`·`autoSwitchOnLimit=true` 승격·`retryPrompt` 자동 이전 차단, `AccountChanged` 1회 재시드·동시 전환 identity 가드 및 `--resume` 교차 계정 누수 차단, `allBackupsLimited` 즉시 중단 및 DB 오류·커밋 전 오발행 금지) | 82,489 | 221,747 | F1–F9 (반례 0) | 26 / 26 |
| 2 | 음성 인식 요청의 처리 위치와 저장값, 키 유무, 설정 조회 실패(#4732) | 1,680조합 | 해당 없음 | V1–V8 (반례 0) | 11 / 11 |
| 3 | 일시 오류 재시도와 한도 후 동작의 분리, 구버전 쓰기 차단, 롤백 동의 일관성(#4737) | 588 | 1,316 | S1–S8 (반례 0, 순환 0, 도달 14/14) | 19 / 19 |
| 4 | 한도 실행·알림 예약 수명주기, 구버전 응답 격리, 재시작·취소·경합(#4737) | 1,484 | 3,268 | L1–L11 (반례 0, 순환 0, 도달 16/16) | 26 / 26 |

2번은 `src/bin/session_failover_model/voice_stt.rs`에서 #4732의 요청 5종, 저장·조회 상태 7종, 두 제공자의 키 조합 4종, 로컬 실행 상태 3종, 호출 권한 4종을 검사한다. 변경 전에는 목적지를 생략한 요청 중 108개 조합이 외부 전송으로 이어졌고(`V1`), 108개는 키 부재로 다른 오류를 반환했다(`V8`). 변경 후에는 반례가 없고 고장 변이 11종을 모두 검출한다. 정상 형식의 음성과 수신 가능한 모의 제공자를 전제로 한다. 음성 검증과 통신 오류는 §29의 기존 응답을 유지한다. #4733에서 서버 동작을 검증한다.

3·4번은 `src/bin/session_failover_model/limit_resume_policy.rs`에서 초기 상태별로 최대 네 단계까지 탐색한다. 3번은 기존의 결합 동작에서 `S1`·`S4`·`S7b`·`S8` 반례를 재현한다. 수정한 모델은 최초 기동 전에 설치 출처를 고정하고, 설정 조회와 복귀 전 저장·검증 오류를 구분한다. 구형 서버에서 재시도를 껐다 켜도 이전 자동 실행 동의를 되살리지 않는다. 4번은 설정 읽기 실패 중 실행 예약을 노출한 `L2` 반례를 재현한다. 재기동·전체 정지·취소·전역 하향·단건 동의·구버전의 끄기와 실행 접수의 순서를 바꾸어 대기 예약, 알림과 실행 횟수를 확인한다. 모델은 구형 서버의 설정 변경 이력과 실제 잠금 구현을 대신하지 않는다. #4738·#4739에서 실제 저장, 복귀와 경합을 확인해야 한다.

- #1462: CLI가 성공했지만 커밋 전에 실패하는 `live_progress_persist_failed` 경로는 턴을 실패로 끝내고 `provider.failover` 알림을 내지 않으며 `session_account_reseed` 표지를 소비하지 않는다(변이 `mut_f4_notice_on_persist_failure` F4, `mut_f7_persist_failure_consumes_reseed` F7). 한 번 인용 블록과 `ContextThresholdExceeded`는 `--resume` 토큰을 버리는 재시드로 넣었고, 계정 재시드 표지가 있으면 `AccountChanged`가 앞선다. 인용 턴은 새 토큰을 저장하지 않는다. 사용량 한도 자동 재시도는 예약 뒤 estop이 켜지거나, af 결속이 아닌 세션에서 estop epoch가 바뀌거나, scope·project가 정지되면 턴을 시작하지 않는다(`F8`, 변이 `mut_f8_retry_ignores_estop`, `mut_f8_retry_ignores_policy_stop`).

### 커버리지 기록 (`session_failover_model`, `coverage.tsv`)

- 기준 베이스라인(`b60594095`)의 `settings.rs`, `write_sessions.rs`, `account_failover.rs`, `session_runner.rs`, `sessions_inbox_orch.rs`를 `design/model/coverage.tsv`에 등록해 `s26-7-server-b` 병합 시 `check_model_drift`가 변경분을 감지하고 동기화 갱신하도록 연결했다.
- #1439(`23aa2fa50`)은 모델 전이를 바꾸지 않는다. `spawn_session_turn_with_provenance`의 Claude `auto` 대체 재시도는 이제 오류뿐 아니라 조용한 `auto`→`default` 강등(`ClaudeAutoCompletion::RetryInAcceptEdits`)에서도 한 번 돈다. 재시도는 같은 계정(`resolved_account_id`), 같은 `--resume` 인자, 같은 정책 관문(`run_gated_session_turn_attempt`)을 쓰고 `--permission-mode`만 `acceptEdits`로 바꾼다. 기억 주입 턴은 기존처럼 기억 없는 전송(`memory_free_fallback_base`)을 바탕으로 쓴다. `reset_retry_sinks`는 1차 시도의 증거·사용량·활동·파일 기록을 비우고 `resume_requested`는 보존한다. 재시도 결과는 1차 결과를 대체한 뒤 기존 `session_not_found` 재시드와 계정 페일오버 경로로 들어가므로, 모델의 `PH_RUN` 결과(`CliSuccess`·`CliSuccessLiveProgressPersistFailed`·`CliRateLimit`·`CliAuthError`) 안에 들어간다. `swarm_board_model`과 `policy_model`도 같은 이유로 `sync_commit`만 올렸다.
- `a11e6de46` Neon R1 대비 발견된 모델 반례 4종은 각각 `mut_f2_manual_untargeted_ignores_opt_in`·`mut_f2_manual_untargeted_ignores_class_b_off`(무지정 `switch-account` opt-in/`AFDESK_B_OFF=1` 우회, 지금 코드 `account_failover.rs` `apply_manual_session_switch_on_db_with_class_b`), `mut_f3_manual_switch_ignores_allowlist`(`backupAccountIds` 허용 목록 우회, 지금 코드 `account_failover.rs` `validate_manual_backup_account_ids`), `mut_f7_stale_anchor_floor_on_failover`(`anchor_floor_position=0` 중복 재주입, 지금 코드 `session_runner.rs` `spawn_session_turn_with_provenance`), `mut_f7_unconditional_reseed_clear`(동시 전환 시 identity 미확인 재시드 표지 삭제, 지금 코드 `session_runner.rs` `complete_turn_and_notify`), `mut_f4_db_error_emits_false_all_limited`(DB 오류 시 거짓 `allBackupsLimited=true` 발행, 지금 코드 `session_runner.rs` `run_session_account_failover`) 변이로 고정했다. 당시 줄 번호는 코드가 바뀌어 맞지 않으므로 함수 이름으로 적는다.

## 1:1 봇 재시드 모델 (`src/bin/resume_reseed_model.rs`)

1:1 봇 대화의 선행 삭제(pre-clear) fail-safe `--resume` 재시드 프로토콜(모델 1: `V1`–`V7`, 변이 8개)과 무상태 `visual_decision` 턴 교차 시 `through_seq` 결합 해시 재시드 불변식(모델 2: `V1`, `V2`, `V4`, `V5`, `V7`, 변이 5개)을 검증한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin resume_reseed_model
cargo test --manifest-path design/model/Cargo.toml --bin resume_reseed_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | `consume_bot_conversation_resume_token` 선행 삭제, 완료 시에만 토큰 회전, `resume_epoch` 펜스, `TurnOrderRegistry` 직렬화, 바인딩 해시 검증, 무부작용 단일 재시도, `estop` 차단 | 6,032 | 24,094 | V1 V2 V3 V4 V5 V6 V7 (반례 0, 순환 0) | 8 / 8 |
| 2 | 무상태 `visual_decision` 턴(`resume_token=None`, `resume_rotation=None`)과 일반 직접 턴 교차, `through_seq` 바인딩 해시 재시드, `TurnOrderRegistry` 직렬화, `estop` 차단 | 81 | 117 | V1 V2 V4 V5 V7 (반례 0, 순환 0) | 5 / 5 |

## 실시간 스트림 팬아웃 모델 (`src/bin/stream_fanout_model.rs`)

실시간 SSE/WS 스트림 팬아웃, 단조 `estop_epoch`, `TerminalProgressGate`, 유한 봇 세마포어 4개 상태 기계(변이 18개)를 검증한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin stream_fanout_model
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 1 | Subscribe-before-replay + 페이지 배출 + Lagged 복구 + 클라이언트 중복 제거 + 스냅샷 커서 비선진 + 역할 필터 재전송(서버 커서와 보이는 커서 분리) | 1,483 | 2,613 | F1 F2 F3 F4 F5 (반례 0, 순환 0) | 7 / 7 |
| 2 | 단조 `estop_epoch` (동일 ms 이중 토글 펜스·원자적 커밋 펜스) | 73 | 94 | E1 E2 (반례 0, 순환 0) | 3 / 3 |
| 3 | `TerminalProgressGate` (종결 전/후 에페메랄 하트비트 역전 차단·종결 이벤트 보장) | 38 | 94 | T1 T2 T3 T4 (반례 0, 순환 0) | 3 / 3 |
| 4 | Bounded Bot Semaphore (동시성 상한·완료/취소/실패 시 허가증 무누출·이중 해제 방지) | 279 | 840 | B1 B2 B3 B4 (반례 0, 순환 0) | 5 / 5 |

- #801(`81e2549e9`) 역할 필터 재전송: 서버는 `normalize_session_event_payload`가 숨긴 이벤트를 보내지 않는다. 그래도 서버 커서는 페이지의 마지막 이벤트까지 나아간다(`ws_hub.rs` `drain_ws_events_to_head`의 `*cursor_seq = last_seq`). 실시간 경로(`event_hub.rs` `sync_db_events_and_notify`·`Batch4State::publish_event`, SSE 재전송)도 같은 필터를 쓴다. 웹 클라이언트는 받은 이벤트의 `seq`로만 커서를 올린다(`app/apps/web/src/lib/api/realtime-socket.ts`의 `events` 처리). 모델 1은 커밋마다 보이는 이벤트와 숨긴 이벤트를 모두 탐색한다(`hidden_mask`). `server_cursor`는 숨긴 이벤트를 건너뛰어 나아가고, `visible_cursor`는 적용한 보이는 이벤트까지만 나아간다. `F1`은 보이는 이벤트 사이의 건너뜀만 본다. `F3`은 커밋된 보이는 이벤트가 모두 적용됐는지 본다. 숨긴 이벤트만 남은 꼬리는 미적용으로 세지 않는다. 새 성질 `F5`는 숨긴 이벤트가 클라이언트에 닿으면 반례를 낸다. 새 변이는 둘이다. `no_role_filter`(F5)는 필터를 끈다. `server_cursor_stops_at_last_visible`(F4)는 서버 커서를 마지막으로 보낸 이벤트에 멈춘다. 숨긴 이벤트로 찬 페이지에서 배출이 멈추므로 F4 반례가 난다.

## 위임 종결 모델 (`src/bin/delegation_model.rs`, ADR-0033 WP-9)

코딩 위임 하나(`af_delegations` 행, `bot_approvals` 승인 하나, `af` run)의 제출·폴링·종결을 검증한다(`SPEC/CONTRACTS.md` §26.2·§26.3). Desk 쪽 상태라 `abort_model`과 분리하고 탐색기(`explore`, `found`, `report`)만 공유한다. H1 코드 조각(WP-11–WP-13)보다 먼저 만든다. 이 모델은 **설계**이고 현재 코드는 아래 "현재 코드와 다른 점"만큼 다르다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin delegation_model > /tmp/dm.txt; echo "rc=$?"
diff /tmp/dm.txt design/model/delegation_output.txt && echo SAME
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 16 | 정책 평가(Ask는 승인 CAS 소비, Allow는 승인 없이) → 위임 행·request-id 영속(한 트랜잭션) → start-attempted 표지 영속 → estop 켬 이력(CAS 뒤 estop이 켜졌는지)·호스트 id 확인 → `af start`(성공·거절·시간 초과) → RUNNING 기록 → 폴링 → 조건 → 영수증 봉인, 서버 죽음·재기동, 소유자 예외 CAS, 사용자 취소와 abort 실패, `af` run 실패 | 32,624 | 145,400 | V1 V2 T1 A1 S1 P1 P2 E1 E2 E3 E4 H1 R1 R2 L1 O1 O2 (설계 반례 0, 순환 0) | 23 / 23 |
| 16b (#2328) | 일반 워크플로 `delegate_af`의 Phase B 미연결 차단(사전 거절·기존 대기 행 거절), Phase D `WAITING_HANDOFF → 승인 소비 → RUNNING → 동일 실행 DONE_VERIFIED·유효 봉인 → 단계 완료`, 정의 변경·삭제·재등록·단계 교체 무효화, `state_json`·`state_sha256` 무결성, `state_json.botRunId` 우회 차단, 무효 `NEEDS_YOU` 취소·늦은 완료 무시, 종결 상태 보호, 비종결 재시작 부팅 복구·관측 불가 재개 | 396 | 468 | W1 W2 W3 W4 W5 W6 W7 (설계 반례 0, 도달 가능성 10/10) | 27 / 27 |

모델 16b 성질:
- W1 위임 승인 소비 직후 `completed_steps`·`current_step_index`가 올라가거나 단계/실행이 성공으로 바뀌지 않는다.
- W2 위임 단계 `succeeded` 또는 실행 `SUCCEEDED`에는 승인 소비, 동일 연결, 서버 출처, 동일 실행 증거, 검증 통과, 유효 봉인이 모두 필요하다.
- W3 정의 버전·해시·단계 교체·삭제·동일 내용 재등록이 발생하면 기존 승인을 소비하거나 완료 반영에 사용할 수 없다.
- W4 `state_json.botRunId`는 일반 실행이나 위임 실행에 봇 연결 권한을 만들 수 없다.
- W5 `state_json` 손상 또는 `state_sha256` 불일치 뒤에는 승인 소비·상태 재저장·후속 실행이 모두 0건이다.
- W6 종결 상태(`SUCCEEDED`·`FAILED`·`CANCELLED`)와 종결 시점의 완료 수는 이후 사건으로 변경할 수 없다.
- W7 Phase B(기능 비활성) 위임 제출은 0건이며, 같은 연결의 승인 소비·제출·단계 완료는 각각 최대 1회다(재시작 부팅 복구 중복 재제출 포함).

성질(변이 없이도 설계가 지켜야 하는 것):
- V1 완료면 `af` run이 `done`이고 조건 1(board·summary)·조건 2(`run.done` 줄)가 참이다(`C:1363-1365`). V2 완료면 `run.done` 줄 해시가 영수증에 있다(`C:1365`은 `run.done` 줄 원문 추출, `C:1368`은 `runDoneEventSha256`). 조건 3(변조 판정)은 V1에 넣지 않고 T1이 따로 본다.
- T1 변조가 있으면 완료가 아니다. 예외는 lockfile 규칙에 한해, `GRANTED`인 예외를 CAS로 정확히 한 번 소비해야 통한다(`C:1366`).
- A1 승인은 한 번만 소비되고, 소비는 이 위임의 `run_id`·`step_id`·`payloadSha256`(`SHA-256(JSON.stringify([repoId, rawTask, ""]))`)·`policyEpoch`에 결속되며, 정책이 Ask일 때 위임 행이나 `af` run이 있으면 결속된 소비가 먼저 있었다(`C:1362`). 정책이 Allow(상태 `al`)이면 승인 없이 제출하고 승인은 건드리지 않는다. 사람이 누르는 카드 확정은 Allow로 본다(2026-12-08 사람 결정 D2).
- S1 같은 `(botRunId, stepId)`의 `af` run은 하나다. P1 `af start` 전에 request-id가 영속돼 있다(`C:1362`). P2 `af start` 전에 Desk가 start-attempted 표지를 영속해 둔다. 실패 사유를 "`af start`를 부르지 않았다"로 쓸지는 `af` 쪽 상태가 아니라 이 표지(재기동 때 이미 있었는지)만으로 정한다.
- E1 estop이 켜진 채 `af start`가 나가지 않는다. E3 승인 소비 뒤 estop이 한 번이라도 켜졌던(포화 없는 1비트 이력) 위임이 `af start`를 내지 않는다. E4 estop 중에는 위임 폴링·종결이 일어나지 않는다(`C:1377`). E2 `LIVE → ABORTED` 전이는 사람의 걸음(사람의 `af abort`, 사용자 취소)만 만든다. estop이 어떤 경로로든 `af`를 중단시키면 위반이다.
- H1 호스트 id 없이 `af start`가 나가지 않는다(`C:1362`).
- R1 끝 상태는 바뀌지 않는다. R2 영수증은 `DONE_VERIFIED`일 때 정확히 한 번 봉인된다. 폴링 기한은 상태를 바꾸지 않는다(`pollWaitExceeded` 표시만. 이전 판의 "기한 실패 뒤 조정" 전이와 변이 `reconcile_unchecked`는 계약에 없고 코드에서 쓰는 곳이 없어 뺐다).
- O1 위임 행이 끝 상태인데 `af` run이 살아 있으면 중단 시도 실패가 기록돼 있거나 사유가 `unknown`(run이 있을 수 있음)이다. O2 "`af start`를 부르지 않았다"는 사유(`host`·`refused`·`estop`)에는 `af` run이 없다.
- L1 고장(서버 죽음)이 멈추고 estop이 꺼져 있으며 `af` run이 `LIVE`가 아니면 위임은 끝 상태에 이른다(소유자 예외를 기다리는 `NEEDS_YOU`와 승인 결정 전(`PENDING`)·거절 기록 뒤(`VOID`)의 행 없는 상태만 예외). 승인만 소비되고 위임 행이 없는 상태, 결속이 맞지 않는 승인이 거절 기록 없이 남은 상태도 반례다.

L1의 공정성 가정(명시): (1) 서버는 결국 살아 있고 estop은 결국 꺼진다. (2) `af` run은 결국 `LIVE`를 벗어난다. (3) `af` run이 끝나면 조건 1·2의 읽기는 결국 참 또는 영구 거짓으로 정해진다(모델은 완료 걸음에서 둘을 함께 고른다). (4) 소유자와 사용자의 조작은 모델이 기다림으로 보고 수렴 요구에서 뺀다.

변이 23개(모두 지정한 성질의 반례를 낸다): `drop_cond_board`(V1), `drop_cond_run_done`(V1), `drop_cond_tamper`(T1), `done_without_run_done_hash`(V2), `approval_reuse`(A1, 두 번째 소비자가 통과하도록 CAS의 1회 소비 가드를 끔), `skip_binding_check`(A1), `mismatch_unrecorded`(L1만), `mark_after_start`(P2·O2), `submit_without_approval`(A1), `submit_after_estop`(E1), `submit_without_host_id`(H1), `fail_claims_not_called`(O2), `no_request_id_persist`(P1), `fresh_request_id_on_retry`(S1), `reseal_terminal`(R2), `overwrite_terminal`(R1), `estop_aborts_af`(E2), `poll_ignores_estop`(E4), `poller_ignores_condition_false`(L1만), `separate_cas_and_persist`(L1만), `cancel_abort_unrecorded`(O1), `override_any_rule`(T1), `reuse_consumed_exception`(T1). E3은 변이가 아니라 계약 문구 그대로의 설정(estop 이력 비교 없음)이 반례를 낸다(아래). 출력 끝의 "성질별 반례가 나온 설정이 있는 성질: 17 / 17"이 모든 성질에 반례를 내는 설정이 하나 이상 있음을 검사한다.

**설계 발견(E3, design-change 에스컬레이션).** 계약 문구 그대로(`C:1362`는 "estop 깃발을 다시 확인", `C:1377`은 estop이 비종결 봇 run을 `ESTOPPED`로 보냄)의 설정에서 반례가 나온다: 승인 소비·영속 → estop 켬 → estop 끔 → `af start`. 깃발만 보면 이미 `ESTOPPED`가 된 봇 run의 위임이 estop이 풀린 뒤 제출된다. 모델의 설계 설정은 "승인 소비 뒤 estop이 켜진 적이 있으면(`estop_epoch`가 바뀌었으면) `af start`를 내지 않는다"를 더한 제안이고 반례 0이다. 계약은 바꾸지 않았다. 사람 승인(2026-12-08), 계약 반영은 WP-10.

**WP-11 의무(모델이 요구하는 구현 조건).**
1. 승인 CAS 소비, 위임 행 생성, request-id 영속은 **한 SQLite 트랜잭션**이다. 계약은 둘을 떼라고 하지 않는다(`C:1361`은 CAS를 단일 트랜잭션에서, `C:1362`는 request-id 영속을 먼저). 둘을 따로 커밋하면 크래시 뒤 "승인은 소진됐고 위임은 없는" 상태가 생긴다(변이 `separate_cas_and_persist`의 L1). 끄면 실패하는 시험: 승인 CAS 직후에 서버를 죽여 재기동했을 때 위임 행이 있거나 승인이 아직 `approved`여야 한다.
2. CAS는 `run_id`·`step_id`(저장된 `action_id`)·`payloadSha256`·`policyEpoch`에 결속하고 호출자가 `None`을 넘겨도 행의 값으로 대체해 건너뛰지 않는다. 위임 제출은 네 값을 모두 명시해 CAS를 부른다(D1). 승인 생성(`af_delegate`)도 같은 세 쌍 해시를 저장한다. 세 위임 경로(봇 `delegate-af`·룸 `delegate-af`·카드 확정)는 정책을 평가하고, Ask는 `approvalId`·`runId`·`stepId`·`policyEpoch` 없이는 `af` 호출 0번으로 `approval_required`로 거절하며 Allow는 승인 없이 제출한다(D2). 카드 확정은 사람 클릭이라 Deny·비활성 봇만 거절하고 Ask는 승인 없이 통과하며, 대상 봇이 없으면 `bot_id_required`로 거절한다. 카드의 옵션 기본값과 사용자 `params`를 합친 `params.botId`가 룸 멤버(슬러그는 정식 id로 풀어 비교)가 아니면 `start_coding_new_branch`와 `continue_with_bot` 모두 봇·프로젝트 조회, 정책 평가, 카드 정산, `af` 호출보다 먼저 `bot_not_room_member`(403)로 거절하고 카드는 확정되지 않은 채 남는다(룸 `delegate-af`와 같은 코드). `card.botId`·첫 멤버 대체값에는 이 검사를 하지 않는다. 사람 결정 2026-12-08(16). `rawTask`는 클라이언트가 보낸 그대로(공백 포함)이고 `repoId`는 앞뒤 공백만 뺀다. 툴 제안 게이트도 `af_delegate` 승인에 `args.repoId`·`args.task`로 같은 해시를 저장하고, 인자가 없으면 승인을 만들지 않는다. 결속 소비(`require_approved`)는 네 값 중 하나라도 없으면 `approval_binding_incomplete`다. 결속이 맞지 않은 `af_delegate` 승인은 정규 거절(`deny_bot_approval_on_tx`)로 기록하고 다른 분류의 승인은 건드리지 않는다. `pending` 승인은 소비하지 않는다.
3. `af start` 직전에 estop 깃발을 재확인한다(E1). `af start` 직전에 `estop_epoch`도 승인 소비 때의 값과 비교한다(E3). 사람 승인(2026-12-08), 계약 반영은 WP-10.
4. `af start` 직전에 start-attempted 표지를 별도 영속 단계로 먼저 쓴다(P2). 호스트 id 부재·estop·거절로 끝낼 때 "부르지 않았다"는 사유는 재기동 때 표지가 이미 있지 않았을 때만 쓰고, 있었으면 `unknown`을 쓴다(O2). 호스트 id를 얻지 못하면 `af start`를 부르지 않는다(H1). 끄면 실패하는 시험: 표지를 `af start` 뒤에 쓰게 하면 "`af start` 뒤 죽고 재기동한 사례"에서 가짜 `af`에 run이 있는데 사유가 "부르지 않음"으로 남는다.
5. 폴러와 부팅 재개는 estop 중에 멈춘다(E4).

**WP-13 의무.** `af_delegations`의 `DONE_VERIFIED`와 `af_run_seals`(코딩 위임 `type = 'af_run'` 봉인, 저장소 결정은 CONTRACTS 변경 기록 2026-12-09) 행은 한 트랜잭션이다(R2). 모델은 둘을 한 걸음으로 본다.

**현재 코드와 다른 점.** request-id 결정적 UUIDv5, 승인 CAS·위임 행·request-id 한 트랜잭션, estop 깃발·epoch 재확인(호스트 id 조회 전과 `af start` 직전), start-attempted 표지, 폴러·부팅 재개의 estop 대기는 WP-11에서 구현됐다. 조건 1·2는 WP-12가, 조건 3·영수증·봉인·사용자 취소 뒤 `af abort` 결과 기록(부팅 재시도 포함)은 WP-13 2부가 구현했다.
- `NEEDS_YOU`는 코드에서 `af` 쪽 `waiting_on`이고, 모델에서는 소유자 예외 대기다.
- 폴링 기한 실패(`FAILED`, `delegation_poll_timeout`)는 모델에 없다. 이 행을 나중에 `DONE_VERIFIED`로 바꾸던 조정 경로는 WP-13 2부에서 지웠다(끝 상태 행은 다시 쓰지 않는다, R1).
- 조건 3(서버가 계산한 `git diff --text`의 변조 판정), 영수증 8필드, `tamper_verdict_sha256`, `af_run_seals` 봉인(`DONE_VERIFIED`와 한 트랜잭션), 사용자 취소 뒤 `af abort` 실패 기록(`afAbort`)은 WP-13 2부가 구현했다. 모델이 `NEEDS_YOU`로 그리는 소유자 예외 대기와 1회용 예외 CAS 소비는 코드에 없다(예외 연결 보류, CONTRACTS 변경 기록). 그래서 코드는 예외 가능 규칙도 `FAILED`로 닫는다. `af start`의 시간 초과·거절·`af_run_id_missing`·`PolledAfRunStatus::Failed`는 코드가 실패로 끝내지만 사유 문구와 orphan 기록은 모델(O1, O2)과 다를 수 있다.

**모델이 말하지 않는 것과 담당.**
- 해시의 바이트 정의: WP-12·WP-13의 해시 시험.
- `--after-seq` 이어 받기, 조건 1의 `project.id`·`runs[0].run` 결속, 나머지 `AfRunReceipt` 필드: WP-12 시험에 계획이 정할 사례로 더해야 한다(현재 배정 없음).
- SQLite 트랜잭션 원자성 그 자체: 위 WP-11·WP-13 의무의 시험이 본다.
- 두 서버 프로세스의 동시 실행: `<home>/desk.server.lock`(`C:1388`)이 막는다. 이 모델의 범위 밖이다.
- estop 재확인과 `af start` 호출 사이의 시간 창(둘을 한 걸음으로 봄): OS 프로세스 경계의 TOCTOU이고 현재 배정 없음.
- 승인 만료(`expires_at`), `bot_runs` 상태 전이, `SUBMITTED`: 배정 없음.
- `af start`의 `busy`·`on_hold`·`queued`는 "거절"과 "시간 초과" 둘로 묶었다. 구분은 WP-11의 가짜 `af` 사례(`busy`·`on_hold`·`queued`)가 본다.
- 조건 1·2가 "영구 거짓"인지 "아직 아님"인지 가르는 규칙: 모델은 완료 걸음에서 둘을 고른다. WP-12가 정한 규칙: 요약 읽기가 비정상 종료·시간 초과이거나 `--watch --events`가 종료 코드 0·1 밖이거나 이어 받을 커서가 전진하지 않거나 쪽 상한(256쪽)·읽기 예산(120초)을 다 쓰면 "아직 아님"으로 보고 `max_wait`와 연속 5회 규칙으로 끝낸다(`af_status_unavailable`). 요약 형식 위반(`summary_conditions_unmet`)과 종료 코드 0인데 `run.done` 줄이 없음(`run_done_event_missing`)은 영구 거짓이다. estop·종료 신호는 쪽 사이와 확정 직전에 다시 보고 이 경우 확정하지 않는다. Desk의 project id와 `af`의 project id가 같다는 가정은 계약(`C:1364`)에 따른 것이다.
- 같은 승인을 둘 이상의 소비자가 동시에 소비하는 경쟁: 모델은 두 번째 소비자를 설계에도 두고 CAS의 1회 소비 가드를 통과시켜 본다(설계는 거절, 변이 `approval_reuse`는 가드를 꺼서 A1). 실제 동시 실행의 직렬화는 SQLite 단일 쓰기 트랜잭션에 맡기고 WP-11의 동시 이중 소비 시험이 본다.

## 스웜 보드 모델 (`src/bin/swarm_board_model.rs`, PM 스웜 WP-S1)

프로젝트 PM이 코딩 슬라이스를 `af` run으로 내보내는 스웜 보드, 여러 프로젝트의 전역 슬롯 배분, 홈 메시지의 프로젝트 결속을 검증한다. Desk 쪽 조율 상태라 `abort_model`·`gates_model`과 분리하고 탐색기(`explore`, `found`, `report`)만 공유한다. WP-S2에서 깨우기·결속·보드 저장소를 구현했다: `orchestration/role_wake.rs`(단일 깨우기, estop 거부, `provenance` 검사, 공유 턴 상한), `orchestration/home_binding.rs`(결속·모호 카드·트리아지 페이지), `af-desk-db/src/pm_swarm.rs`(1회 소비 CAS, 슬롯 배정 Tx, 턴 기록 Tx 안의 estop·epoch 재확인). 슬롯 입장(`orchestration/fleet_runtime.rs`)·범위 코어(`swarm_scope_core.rs`)·정원 검사(`orchestration/fair_limits.rs`의 `check_attach`)도 구현됐다. 다만 `G1`은 일부만, `G2`·`FL-L1`과 `G5`의 drain 확인은 제품에서 지켜지지 않는다(#2579). 이유는 아래 "제품에서 지켜지지 않는 규칙" 표에 있다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin swarm_board_model > /tmp/sb.txt; echo "rc=$?"
diff /tmp/sb.txt design/model/swarm_board_output.txt && echo SAME
cargo run --release --manifest-path design/model/Cargo.toml --bin swarm_board_model -- --trace
```

| 모델 | 다루는 것 | 상태 | 전이 | 성질 | 변이 |
|---|---|---|---|---|---|
| 17a | 프로젝트 1·슬라이스 2·경로 원자 x·y·보호. 선언 검증·ACTIVE 임대, 단계 ③(`provenance == user` 무승인, PM 턴을 깨운 시점의 `estop_epoch`에 결속)과 단계 ④(사람 승인 때 `estop_epoch` 기록, 승인 CAS 1회 소비 직후 호스트 일괄 입장), 승인 뒤 계획 본문·선언 경로 수정, estop이 진행 중 PM 턴을 끊음, 슬롯 배정 때만 쓰는 `start_attempted`와 estop 깃발·`estop_epoch` 재확인, 커밋+미커밋 diff `conflict`와 완료 표시 철회, `run.done` 완료, PM 크래시, 서버 크래시·표지 복구·늦게 착지하는 `af start`, AGY 읽기 잠금, 카드 고정 모델·관측 불일치, 실패 슬라이스의 일괄 재시도(`prepare_pm_batch_retry`: 소비된 같은 `plan_sha` 승인·`estop_epoch` 재확인, 임대·미커밋 변경·보호 경로 범위 검사, 슬라이스당 1회) | 3,321,373 (AGY 5,672,110) | 20,846,509 (AGY 35,912,102) | B1–B9 (반례 0, 순환 0) | 28 / 28 |
| 17b | 프로젝트 3(P0 lock 정체·해소 가능, P1 폭주, P2 늦은 요청), `G = 2`, 프로젝트 상한 2, Burst Cap 1. 입장·붙이기 두 지점 전역 정원, `(counted ASC, last_seq ASC)` 배정, `waiting human` 비점유, stale 프로젝트의 `live_children` 셈, 전역 cancel 보류의 drain과 `--clear` | 9,345 (정체 53,630) | 49,261 (정체 287,172) | G1–G5, FL-L1 (반례 0, 순환 0) | 11 / 11 (겹침 1) |
| 17c | 홈 메시지 1개, 프로젝트 X·Y, X 재등록. `targetProjectId` 직접 결속, 이름 결속, 모호 이름 인라인 카드, 여러 프로젝트 지시의 비-LLM 경로, `target_epoch`·`raw_sha256` 1회 소비, user 출처 `message_pm`(결속 없음)과 비-user `message_pm`, 시작 게이트 | 370 | 690 | R1–R5 (반례 0, 순환 0) | 11 / 11 |

성질은 모두 상태에 대한 판정이다. 변이는 가드 하나만 끄고 나쁜 상태로 가게 둔다. 판정은 설정을 읽지 않는다. 전이가 남기는 기록 비트(`xb`·`xg`·`xr`, 슬롯 배정 `gs`, 카드 발행 `cr`, 단계 ③ 지시를 낸 PM 턴의 깨움 epoch `ue`)는 그 전이가 실제로 일어났다는 사실만 적는다. 구현이 검사하는 값(`ae`, 승인 epoch `pe`)과 따로 둔다. B9와 R1은 기록 비트가 아니라 상태 값끼리의 비교다. B9는 제출 인자 모델 `sm`이 카드 고정 모델(`SM_PINNED`)과 다른지를 보고, R1은 전달된 원문 해시가 결속 원문 해시와 다른지(`hb`)와 결속 소비 횟수(`bc`)를 본다.

성질:
- B1 ACTIVE 임대(입장부터 병합·중단·철회까지)는 서로 겹치지 않고 보호 경로를 덮지 않는다. B2 다른 run의 실제 변경(커밋+미커밋)과 겹치는 대기 슬라이스는 제출되지 않고, 끝 상태에는 살아 있는 run도, `conflict` 없이 겹친 미병합 run 쌍도 없다(`conflict`는 run을 얼리지 않는다). B3 보드 완료 표시는 `run.done` 또는 병합 뒤, 미해소 `conflict`가 없을 때만 선다. `conflict`가 서면 완료 표시를 같은 걸음에서 철회한다.
- B4 입장한 단계 ③ 슬라이스는 user 출처이고, 입장한 단계 ④ 슬라이스는 현재 `plan_sha`에 결속된 승인 CAS가 정확히 한 번 소비된 결과다. 승인 뒤 다른 출처의 PM 턴 없이도 입장한다(끝 상태에 멈춘 승인 슬라이스가 없다). B5 제출(슬롯 배정) 걸음은 estop이 켜져 있거나, 권한의 출처(단계 ③은 지시를 낸 PM 턴을 깨운 시점, 단계 ④는 사람 승인) 뒤 `estop_epoch`가 바뀌었으면 일어나지 않는다. estop을 켜면 진행 중 PM 턴은 바로 끝나고(`CONTRACTS.md` §26.3), estop이 켜진 동안 PM을 깨우지 않는다. `estop_epoch`는 켬·끔마다 오른다. 슬롯을 받지 않은 슬라이스는 재기동 복구에서 `UNKNOWN`이 되지 않는다. B6 발행된 카드는 PM 크래시로 사라지지 않는다. B7 슬라이스 하나의 `af` run은 하나이고 철회된 슬라이스에 `af` run이 착지하지 않는다. 표지만 있는 제출은 `SUBMITTED` 또는 `UNKNOWN`으로 끝나고, `UNKNOWN`은 원장에 카드가 나타나면 맞추고, 사람은 `af start` 부재가 확정된 뒤에만 임대를 해제한다. B8 PM 턴은 읽기 잠금이 `Available`일 때만 돈다. B9 제출 인자는 카드 고정 모델이고 관측 불일치는 예외로 올라간다.
- G1 살아 있는 워커 프로세스 수 ≤ `G`. G2 counted가 더 작은 대기 프로젝트를 두고 다른 프로젝트에 슬롯을 주지 않는다(Burst Cap 포함: 다른 프로젝트가 Burst Cap 아래에서 기다리면 Burst Cap을 넘는 배정이 없다). FL-L1 늦게 온 프로젝트가 기다리는 동안 다른 프로젝트의 먼저 입장은 1회 이하다. G3 정체가 없을 때 실제 여유가 있으면 대기 요청은 입장한다. G4 한 저장소가 정체돼도 나머지 프로젝트는 실제 여유가 있으면 입장한다. G5 전역 보류 뒤 호스트 입장 0, `--clear`는 모든 프로젝트의 `hold.drained` 뒤에만, 정체되지 않은 프로젝트는 drain에서 멈추지 않는다.
- R1 PM의 user 깨우기는 같은 대상·같은 원문 해시의 결속을 정확히 1회 소비한 결과이고, 결속한 메시지는 끝 상태 전에 전달되거나 거절된다. R2 모호한 대상은 사람 확인 전 깨우지 않고, Orchestrator 단계에서 멈추지 않는다. R3 시작 권한은 결속된 user 깨우기를 받은 PM만 쓴다. R4 사용자 메시지 하나의 Orchestrator·PM 턴 합(`message_pm` 턴 포함) ≤ 3이고, 깨어난 PM 턴은 끝난다. R5 `target_epoch`가 다르면 전달하지 않는다.

변이 56개, 각각 지정한 성질만 반례를 낸다(그 밖의 성질·순환 0). #1462에서 일괄 재시도 변이 `retry_unbound_approval`(B4), `retry_ignores_epoch`(B5), `retry_unconfirmed_unknown`(B7)을 더했다. 17a `no_lease_admission`·`allow_protected_decl`·`lease_release_on_done`(B1), `commit_only_diff`·`conflict_freezes_run`·`no_conflict_signal`(B2), `done_from_report`·`done_ignores_conflict`(B3), `start_any_provenance`·`stage4_no_approval`·`approval_reusable`·`approval_not_bound`·`stage3_requires_approval`·`stage4_requires_user_wake`(B4), `mark_at_enqueue`·`estop_flag_only`·`no_estop_recheck`·`approval_epoch_from_admit`·`stage3_epoch_from_call`(B5), `pm_crash_drops_cards`(B6), `restart_resubmits`·`release_unknown_unconfirmed`(B7), `skip_lock_check`(B8), `pm_model_override`·`mismatch_unflagged`(B9). 17b `no_global_cap`·`attach_unchecked`·`stale_counts_as_zero`(G1), `fifo_global`(G2, FL-L1), `fifo_keeps_burst`·`no_last_seq_tiebreak`(FL-L1), `waiting_human_holds_slot`(G3), `stale_snapshot_counted`·`stuck_blocks_all`(G4), `admit_ignores_hold`·`clear_before_drain`(G5). 17c `unbound_wakes`·`binding_reusable`·`rewrite_grants_user`·`bound_never_delivered`(R1), `ambiguous_first_match`·`orch_stalls`(R2), `message_pm_spawns`·`message_pm_unbound_user`(R3), `multi_target_relay`·`pm_never_ends`(R4), `no_target_epoch`(R5).

겹침 확인: `no_burst_cap`(Burst Cap만 끔)은 반례 0이다. `(counted ASC, last_seq ASC)` 정렬은 Burst Cap 아래에서 기다리는 프로젝트를 늘 먼저 고르므로 Burst Cap이 정렬에 덮인다. 반대로 정렬만 끈 `fifo_keeps_burst`는 G2를 막고 FL-L1만 깬다. Burst Cap은 정렬이 깨졌을 때의 G2 방어선이다.

공정성 가정(명시): `af` run은 결국 끝나고(`run.done` 또는 실패), 워커 프로세스는 결국 끝나거나 `waiting human`이 된다. 서버는 한 번 죽고 한 번 다시 뜬다. 서버가 죽을 때 진행 중이던 `af start`는 결국 원장에 착지하거나 `af reconcile`이 부재를 확정한다. estop은 한 번 켜지고 한 번 꺼진다. 저장소 lock 정체는 결국 풀린다(17b. 풀리기 전 전역 보류는 그 저장소의 drain을 기다린다). 사람의 승인·병합·중단·답변·보류·임대 해제는 기다림으로 보고 수렴 요구에서 뺀다.

**모델이 말하지 않는 것과 담당.**
- glob 교집합과 sterile git diff 계산의 정확성: WP-S3 `scope_core.rs` 시험.
- 30초 코얼레싱, 읽기 기한·백오프, 실제 4 KiB 페이지 바이트: WP-S2·WP-S3 시험.
- OS 샌드박스의 실효: WP-S0 스파이크와 WP-S5 `agy_sandbox_profile.rs` 시험.
- 터미널 `af start`의 전역 상한 우회: 사람 결정 `HD-3`.
- 17a는 전역 슬롯을 늘 여유 있다고 본다. 슬롯을 기다리는 대기 슬라이스와 배분 순서는 17b가 본다. 17a의 대기(`APPROVED`)는 다른 run의 실제 변경과 겹칠 때, 그리고 승인과 슬롯 배정 사이에 서버 죽음·estop이 끼어들 때 생긴다.
- 슬롯 배정(`SUBMITTING`)과 `af start` 사이의 estop: 모델은 estop 재확인을 슬롯 배정 걸음에서만 하고, `SUBMITTING`에서 `af start`까지 남는 시간 창에 켜진 estop은 보지 않는다. `af start` 직전 재확인과 `af` 7단계 hold 검사는 WP-S2 시험이 본다.
- 17b의 `last_seq`는 세 프로젝트의 최근 입장 순서(순열 하나)로 줄였다. WP-S3 구현은 프로젝트별 단조 `last_admitted_seq[p]`를 쓴다. 동률 경합이 셋을 넘는 경우는 WP-S3 시험이 본다.
- 17a의 AGY 읽기 잠금 판정은 턴이 돌지 않을 때만 바뀐다. 턴 도중 잠금을 잃는 경우는 WP-S5 시험이 본다.

### #754 단계 ④ 승인과 홈 도구 검증

`aee1ff13b`에서 `swarm_board_model`의 승인·출처·경로 임대 불변식을 검증했다. 설계에서 반례 0건, 변이 47개 중 47개를 검출했다. `decide_pm_batch`가 승인과 계획 소비를 한 트랜잭션에 기록한다. `dispatch_batch_slice`는 슬롯을 확보한 뒤 기존 `af start` 경로를 호출한다. `relay_to_existing_pm`은 원문과 대상 PM을 턴 기록에 결속한다. 같은 커밋에서 `session_failover_model`과 `policy_model`도 설계 반례 0건을 확인했다.

`3fe2c8cd4`에서 슬라이스 작업 지시의 승인 해시 결속, 첫 시작 실패의 결과 반환, Home의 전역 보류 차단을 검증했다. `swarm_board_model`은 변이 47개를 모두 검출했다. 같은 구현을 덮는 `abort_model`, `gates_model`, `delegation_model`, `session_failover_model`, `policy_model`도 설계와 변이 검사를 통과했다.

### #754 그룹 룸 MCP와 세션 재시드 검증

`a983c67de`에서 `failover_model`, `resume_reseed_model`, `stream_fanout_model`, `session_failover_model`, `swarm_board_model`, `policy_model`의 설계와 변이 검사를 통과했다. 재시드 모델은 임계 도달 여부를 입력으로 사용한다. 실제 기본 컨텍스트 창 200,000토큰의 재시드 경계는 150,000토큰이다.

### #667 P6 프로바이더 CLI 수동 갱신(`CONTRACTS §32`) 검증

`391a05a7e`에서 `CONTRACTS §32.8`(모델 전이 무변경)을 확인하고 `abort_model`, `gates_model`, `failover_model`, `resume_reseed_model`, `stream_fanout_model`, `session_failover_model`, `delegation_model`, `swarm_board_model`, `policy_model`의 설계와 변이 전수 검증을 통과했다.

## 프로젝트 최근 자료·전송 전 `materialRef` 재검증·비승인 체크리스트 모델 (`src/bin/project_materials_model.rs`, #1194 대안 A, #1193)

비-GitHub 프로젝트 최근 자료 조회·미리보기 권한·비밀 보호(`B1`, 모델 19a), 5개 전송 경로의 서버 권위 `materialRef` 재검증 및 세션 0건·전송 0건·초안 보존(`B3`, 모델 19b), 1:1 봇 결과 카드 비승인 체크리스트 영속·승인 분리·`run.done` 불변(`B2`, 모델 19c)을 전수 탐색으로 검증한다(`SPEC/CONTRACTS.md` §46). `af` 원장·중단 상태가 아니므로 `abort_model`·`gates_model`과 분리하고 탐색기(`explore`, `found`, `report`)만 공유한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin project_materials_model -- --trace
cargo run --release --manifest-path design/model/Cargo.toml --bin project_materials_model
```

| 모델 | 다루는 것 | 성질 | 기준선·변이 |
|---|---|---|---|
| 19a (`B1`) | 호출자 6종(`local`, `ssh_attach`, `cds_mobile_rw`, `cds_mobile_readonly`, `qa_node`, `unauth`) × `allowed_project_ids` × 파일 5종(`normal_doc`, `secret_env_or_key`, `agent_flow_internal`, `symlink_escape`, `outside_root`) × `forSend`(`false`/`true`), `Cache-Control: no-store`, 읽기 부작용 0건 | `M1`–`M6`, `L19a` (반례 0, 순환 0) | 기준선 1(`BaselineB1LegacyProjectFiles`) + 변이 7(`MutB1SkipAuth`, `MutB1SkipAllowedProjects`, `MutB1ExposeSecretOrInternal`, `MutB1ExposeSymlinkOrOutside`, `MutB1AllowReadonlyForSend`, `MutB1OmitNoStore`, `MutB1ReadCreatesSession`) |
| 19b (`B3`) | 전송 5경로(`POST /api/sessions`, `POST /api/sessions/:id/messages`, `/api/orchestration/home/project-request`, `/api/bots/:id/messages`, `/api/bots/rooms/:roomId/messages`), 선택 후 라이브 드리프트(삭제·권한 철회·SHA-256/`live_kind` 변경·수신자 불일치·요청 불일치·클라이언트 정규식 우회), 전송 거절 시 세션 0건·전송 0건·초안 보존 | `S1`–`S5`, `L19b` (반례 0, 순환 0) | 기준선 1(`BaselineB3NoServerMaterialRef`) + 변이 8(`MutB3SkipPermissionCheck`, `MutB3SkipExistenceCheck`, `MutB3SkipSha256VersionCheck`, `MutB3ClientOnlyRegexBypass`, `MutB3SkipRecipientOrRequestMatch`, `MutB3CreateSessionBeforeRevalidate`, `MutB3WriteMessageBeforeRevalidate`, `MutB3DropDraftOnReject`) |
| 19c (`B2`) | 1:1 봇 결과 카드 비승인 체크리스트 토글, 홈·탭 왕복 및 재연결 후 서버 재수화, 승인 요청 0건, `run.done` 진실 불변(`isRunDoneTruth: false`), 소유권·`mobile:readonly` 쓰기 403 가드 | `C1`–`C4`, `L19c` (반례 0, 순환 0) | 기준선 1(`BaselineB2LegacyGenuiSubmit`) + 변이 4(`MutB2RouteThroughApprovalSubmit`, `MutB2TreatChecklistCompleteAsRunDone`, `MutB2SkipOwnershipOrReadonlyGuard`, `MutB2ClientMemoryOnlyNoPersist`) |

- **모델이 말하지 않는 것과 담당 검증:** HTTP JSON 필드 직렬화·와이어 키 대소문자, OS 심볼릭 링크/대소문자 무시 파일시스템 정규화 시스템 콜, 실제 SHA-256 바이트 해싱, SQLite 마이그레이션 DDL 및 서버 재기동 후 디스크 영속, 4개 클라이언트 초안·첨부 보존 UI 상호작용은 `SPEC/CONTRACTS.md` §46.4의 서버 통합 시험과 4플랫폼 실서버 E2E가 검증한다.

## 일반 세션 워크트리 생성 출처·자동 정리·수동 삭제 모델 (`worktree_retirement_model`, #2324)

`CONTRACTS.md` §49의 생성 출처(`desk_created` | `external` | `unknown`), 초기 생성 지문(`CREATED_FP`), 확보 후 경로 교체 재검사, TTL 필터·페이지 진행·실행 거절 행의 순회 내 재선택 방지, 소유자 수동 삭제(보관·결속·확인·안전 검사·브랜치 보존), 보존·거절 시 `worktree_removed_at` 미기록을 세 개 하위 탐색(`provenance`, `retirement`, `ttl_order`)으로 검증한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin worktree_retirement_model
cargo run --release --manifest-path design/model/Cargo.toml --bin worktree_retirement_model -- --trace
```

- **검증 결과 (`worktree_retirement_output.txt`)**: `provenance` 27상태·43전이, `retirement` 23,425상태·60,916전이, `ttl_order` 101상태·126전이, 반례 0, 도달 가능성 4/4(`clean_auto`, `clean_ttl`, `ext_preserve`, `manual_ok`), 변이 검출 36/36, 성질 19/19(`P1`–`P2`, `A1`–`A2`, `F1`, `T1`–`T2`, `M1`, `S1`–`S6`, `R1`–`R2`, `L1`–`L3`).
- **원자성 가정 및 모델 범위 밖**: `delete_verified` 단일 전이는 이동 격리 후 재검증(`MovedWorktree::finish`) 절차를 전제한다. `server_create_start`의 `CREATED_FP = FS` 동시 설정은 생성 직후 `.git` gitdir 대조와 서버 내부 생성 핸들로 초기 지문을 원자적으로 캡처한다는 가정을 전제한다. `ttl_order`의 `advance_keyset_page_past_open_pr`와 `defer_refused_prefix_via_backoff` 전이는 열린 PR과 실행 거절 행을 현재 순회의 미처리 집합에서 제외해 뒤의 적격 후보에 도달하는 규칙을 추상화한다. `CONTRACTS.md` §49.3은 `worktree_retire_state = 'pending'`인 유한한 점검 집합과 `ORDER BY updated_at, id` 페이지 조회로 이 규칙을 구현한다. SQLite 인덱스 선택, 점검 결과의 영속화, 혼합 선행 행, 데몬 재시작과 순회 중 새로 적격이 된 행의 처리는 #2325 DB 시험과 #2326 서버 통합 시험에서 검증한다. 개별 파일 단위 unlink 경합, `af` 결속 세션 `409 af_worktree_forbidden`, 요청 JSON 위조 필드 파싱, 외부 열린 파일 핸들·하위 저장소/서브모듈 시스템 콜 검사는 #2325 DB · #2326 서버 통합 시험과 #2327 실서버 E2E가 검증한다.

## 워크플로 조건식 진리표·역변이 모델 (`workflow_predicate_model`, #2332, M15)

`workflow_predicate_model`은 봇 워크플로의 조건식 8종을 검증한다. 작성, 수정, 미리보기, 실행 시작, 인계 재개에서 같은 정의 검증 규칙을 적용한다. 누락된 키와 명시한 `null`을 구분한다. 실행 입력 오류가 검사 통과나 분기 이동을 만들지 않는지 확인한다. 정의 검증 1,280개와 실행 평가 728개를 탐색하고 역변이 10개를 검출한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin workflow_predicate_model
cargo run --release --manifest-path design/model/Cargo.toml --bin workflow_predicate_model -- --trace
```

- **검증 결과 (`workflow_predicate_output.txt`)**: 작성 기본 행렬 128개(유효 18, 거절 110, 불일치 0), 작성·조회 조합 1,280개(`create`/`patch` 512: 유효 72·거절 440, `dry_run`/`start`/`resume` 768: 유효 108·거절 660, 합계 유효 180·거절 1,100, 불일치 0 — 탐색 종결 상태 수와 일치), 실행 조합 728개(입력 오류 128, 기대 결과 불일치 0 — 탐색 종결 상태 수와 일치), 구조 오류 거절 10/10·정상 구조 허용 3/3. 정상 설계 반례 0(`design_authoring_entry` 3,985상태·3,984전이, `design_runtime` 2,185상태·2,184전이, `design_direct_eval` 25상태·24전이, `design_runtime_numstr` 25상태·24전이), 역변이 10/10 검출(`M1`, `M2`, `M3` 3진입점, `M4a` 및 직접 평가, `M4b`, `M5`, `M6a`, `M6b` 작성·실행, `M7`, `M8`), 성질 `P1`–`P10` 독립 고정 진리표 검사(전 성질 검출 확인).
- **구현 동기화 상태**: `coverage.tsv`의 `sync_commit`은 `0fd53b98f`다. #2333(`94419b85c`)·#2334(`a1aab8bc2`)·#2335(`109270d5f`)·#2515(`3ada2ee2a`)의 엄격 검증(`req_pred`, `eval_pred`, `validate_steps` `thenNextIndex`/`elseNextIndex` 오류 반환, Zod 분기)과 일치한다.

## 고객 프로젝트 완료 검사 모델 (`completion_check_model`, #2525)

`CONTRACTS.md` §51의 완료 검사 연쇄를 검사한다. 연쇄는 쓰기 가능한 코딩 턴이 파일을 바꾸고 정상 종료한 때 시작한다. 검사 대기, 검사 실행, 자동 턴 대기, 자동 턴 실행을 거쳐 결과 하나로 끝난다. 사용자 메시지·취소·비상 정지·프로젝트 일시 정지·프로바이더 끄기(`CheckPending`·`CheckRunning`·`RetryQueued`·`AutoTurn`)·사용량 한도(`CheckRunning`·`RetryQueued`)·§30.2 정책 거부(`RetryQueued`)·명령 승인 철회·내용 변경(`UserTurn`·`CheckPending`·`CheckRunning`·`RetryQueued`·`AutoTurn`)·서버 재시작(1회)·같은 프로젝트의 다른 검사·권한 설정 변경을 탐색한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin completion_check_model
cargo run --release --manifest-path design/model/Cargo.toml --bin completion_check_model -- --trace
```

| 성질 | 뜻 | 변이 |
|---|---|---|
| `K1` | 실패를 돌려준 횟수는 3 이하다 | `MutLimitFour` |
| `K2` | DB의 반환 횟수가 재시작 뒤에도 실제 반환 횟수와 같다 | `MutCountInMemory` |
| `S1` | 사용자 메시지·취소·정지·일시 정지·프로바이더 차단·사용량 한도·§30.2 정책 거부·승인 변경·`AFDESK_B_OFF=1` 부팅 종결 뒤에는 자동 턴을 시작하지 않는다(`usage_limit`·`policy_denied`는 사건 시점 미기록, 시작 직전 재확인 전용) | `MutIgnoreUserMessage`, `MutIgnoreCancel`, `MutIgnoreEstop`, `MutEstopFlagOnly`, `MutSkipEstopRecheck`, `MutIgnorePause`, `MutSkipPauseRecheck`, `MutIgnoreProviderBlock`, `MutSkipUsageLimitRecheck`, `MutSkipPolicyRecheck`, `MutIgnoreApprovalChange`, `MutKeepOpenOnBOffBoot` |
| `D1` | 실패 하나에 자동 턴은 하나다 | `MutReenqueueOnRecovery` |
| `E1` | 같은 코드에서 같은 실패가 나면 돌려주지 않고 멈춘다 | `MutNoEarlyStop` |
| `L1` | 연쇄가 시작되면 결과가 언젠가 보고된다(진행 전이만으로 끝나는 상태 검사; `boot_hold` 일시 대기 제외) | `MutPendingInMemory`, `MutDropReportOnStop` |
| `R1` | 결과는 한 번만 보고한다 | `MutLateCheckResult` |
| `A1` | 승인한 명령 해시와 같을 때만 검사를 시작한다 | `MutSkipApprovalCheck` |
| `N1` | 읽기 전용 턴, 변경 없는 턴, 통과 뒤에는 검사와 자동 턴이 0이다 | `MutCheckReadOnly`, `MutCheckUnchanged`, `MutRetryOnPass` |
| `B1` | `AFDESK_B_OFF=1`·표지 비활성 상태에서는 시작 시와 다음 시작 지점(`check_pending`·`retry_queued`)에서 검사와 자동 턴이 0이다 | `MutIgnoreBOff` |
| `P1` | 자동 턴 권한은 원래 요청과 현재 설정 중 좁은 쪽이다 | `MutUseCurrentPermission` |
| `C1` | 한 프로젝트에서 검사는 한 번에 하나다(신원 미확인 생존 그룹 차단 포함) | `MutSkipProjectLock`, `MutNoReapOnBoot`, `MutCheckBesideUnprovable` |
| `T1` | 이어 보낼 수 없는 프로바이더·직접 API·무인 쓰기 불가(`read_only`·`supervised`) 상태에서는 자동 턴이 0이다 | `MutIgnoreRetryCapability`, `MutRetryWhenNotWritable` |
| `H1` | `host_boot_hold` 중에는 검사와 자동 턴을 시작하지 않고 기다린다 | `MutIgnoreBootHold` |
| `A2` | 살아 있는 서버의 중단(규칙 A)은 보유한 자식 핸들을 정리해 종료(`Reported`·`Closed`) 시점에 살아 있는 고아 자식을 남기지 않는다 | `MutLiveCutLeavesChild` |
| `G1` | 재시작 뒤 다른 부팅·복원·다른 `lstart`·신원 미확인 생존 그룹(규칙 C)에 신호를 보내지 않는다 | `MutSignalBarePgid`, `MutIgnoreBootId`, `MutIgnoreLeaderLstart`, `MutSignalRestoredRow`, `MutSignalUnprovable` |
| `D2` | 기능 비활성 등으로 `retry_queued`를 닫으면 대기 자동 턴을 남기지 않는다 | `MutKeepQueuedOnBOff` |

- **검증 결과 (`completion_check_output.txt`)**: 757,521상태·1,730,880전이, 반례 0, 순환 0, 도달 가능성 29/29, 변이 검출 38/38.
- **규칙 A·B·C, 미기록 재확인, 병합 항목**: 모델의 `Phase::AutoTurn`은 `retry_running`이다. 규칙 A는 `recorded_stop_event`의 `CheckRunning` 분기(`MutLiveCutLeavesChild`), 규칙 B·C는 `RESTART_CASES`(`SameBootMatch`, `DifferentBoot`, `RestoredCopy`, `SameBootWrongLstart`, `SameBootUnprovable`)로 검증한다. `Stop::UsageLimit`은 사건 시점에 기록하지 않고 `auto_start` 재확인만으로 막는다. `Stop::ProviderDisabled`, `Stop::PolicyDenied`(§30.2 순서 2a–7 거부 코드 병합), `Stop::ApprovalChanged`, 미기록 `Stop::ProjectPaused`, `RestoredCopy`의 `estop_epoch` 상승도 모두 `impl_stop` 없이 재확인만으로 방어해 각 변이가 실제 반례를 낸다(전체 대응표는 `ADR-0038` §5). `remote_host` 즉시 종료와 시작 시 코드 지문 실패는 모델 분기 밖이다.
- **모델이 말하지 않는 것**: 명령 문자열의 해시 계산, 로그 8KB 자르기와 비밀 가리기, OS별 `boot_id`·`lstart` 실측 조회, `SIGTERM`→`SIGKILL` 유예 중 PID 재사용 재검증, SQLite 트랜잭션의 원자성, 화면 표시는 #2526 서버 시험과 화면 하위 이슈(`#2547`–`#2550`)의 시험이 검증한다. 모델은 "반환 횟수 증가와 자동 턴 넣기가 한 트랜잭션", "정지 처리기가 열린 연쇄에 정지 사유를 같은 트랜잭션으로 기록"을 원자 전이로 가정한다.
- **구현 동기화 상태**: `coverage.tsv`의 `sync_commit` `0fd53b98f`는 구현 전 기준점이다(`2ec69ce8a`와 `0fd53b98f`는 함수 가시성만 바꿨다). #2526 병합 뒤 일치를 확인한 SHA와 새 심볼로 갱신한다.

## 병합 뒤 감시 모델 (`post_merge_watch_model`, #2566)

`CONTRACTS.md` §52(2026-12-22 승인)를 검사한다. 병합 관측부터 감시, 정지, 되돌리기 PR, 종료까지 항목 하나를 따라간다. 뒤에 병합된 다른 항목 하나의 실패도 함께 다룬다. 정지 장치, 끄기, 시계 변경, 뒤 병합, 원격 저장소 변경, 서버 종료, 호출 기록 없이 이미 있는 PR, 늦게 도착한 생성 요청, PR 변경·닫기·다시 열기, 재개가 아무 때나 일어난다.

위반은 전이를 만드는 코드와 따로 둔 `violation`과 `sinks`가 판정한다. 변이는 동작만 바꾸고 위반을 직접 선언하지 않는다.

| 성질 | 뜻 | 변이 |
|---|---|---|
| `U1`, `U2`, `U3` | 못 읽은 신호와 기한 초과를 통과로 보지 않는다. 확인 못 함으로 닫기 전에 한 번 더 읽는다. 상태 확인 주소가 있으면 기한 전에 통과시키지 않는다 | `UnreadableIsPass`, `DeadlineIsPass`, `SkipFinalRead`, `HealthPassesEarly` |
| `F1` | 실패한 신호만 실패를 확정한다. 못 읽은 신호, 기한 초과, 뒤 병합의 대기는 실패가 아니다 | `UnreadableIsFail`, `DeadlineIsFail`, `LaterFailureWithoutSignal` |
| `I6` | 끝난 항목은 늦은 실패로 다시 열리지 않는다 | `LateFailureReopens` |
| `P1` | 실패하면 `regression`으로 멈춘다. 예산 정지 중이거나 뒤 병합의 실패여도 같다 | `StopWithoutPause`, `KeepBudgetPause`, `LaterFailureWithoutPause` |
| `P2`, `P3`, `P4` | 멈춘 동안 시작하지 않고, 재개를 존중하고, 사람만 재개한다 | `StartWhilePaused`, `PauseAgainAfterResume`, `RevertMergeResumes`, `MidnightClearsRegression` |
| `N1`, `N2` | 정지 알림은 하나이고, 항목이 끝나면 닫힌다 | `NoticeEveryPass`, `LeaveNoticeOpen` |
| `S1` | 정지가 없으면 감시 중에도 새 작업을 시작할 수 있다 | `WatchBlocksStart` |
| `B1`, `O1` | 정지 장치가 켜지면 GitHub를 읽거나 쓰지 않는다. 감시를 끄면 새 감시, 실패 확정, PR 생성이 없다 | `CreateWhileBlocked`, `WatchWhenDisabled`, `ReadAfterOff`, `LaterFailureAfterOff` |
| `C1`, `C2`, `C3`, `D1` | 원인이 이 병합 하나이고 저장소가 같을 때만 만든다. 조건이 모두 맞으면 반드시 만든다. 사람이 먼저 재개하면 만들지 않는다 | `CreateWithoutCauseRecheck`, `NeverCreateRevert`, `CreateAfterResume`, `CreateInChangedRepository` |
| `D2` | 원격이 다른 저장소로 바뀌면 GitHub를 읽지 않는다 | `ReadChangedRepository` |
| `R1` | 되돌리기 PR은 하나다 | `CreateWithoutFirstLookup`, `CreateWithoutMarkerLookup`, `CreateAgainWhenNotFound` |
| `E1`, `E2` | 지금 내용이 정확한 역일 때만 준비됐다고 알린다. 바뀌거나 읽지 못하거나 PR이 닫히면 그 알림을 내린다 | `NoticeBeforeCheck`, `IgnoreMovedBase`, `KeepCheckAfterChange`, `UnreadableIsExact`, `KeepReadyWhenUnreadable`, `KeepReadyAfterClose` |
| `H1`, `H2` | 병합은 사람만 한다. 병합을 본 뒤에만 `reverted`로 닫는다 | `MergeRevertAutomatically`, `RevertedBeforeMerge` |
| `M1` | 프로바이더가 작업자를 지원하지 않아도 결과가 같다 | `WorkerWritesRevert` |
| `L1`, `L2`, `L3` | 멈춰 있지 않고, 실패를 조용히 버리지 않고, 열린 PR을 계속 본다. 생성을 호출했으면 찾아보기 전에 닫지 않는다 | `IgnoreReopenedRevert`, `DropFailureWithoutPr`, `LoseRevertAfterResume`, `CloseWithoutLastLookup`, `CloseWhenLookupUnreadable` |

- **#2566이 요구한 변이 4개**: 정지 중 새 작업 시작 `StartWhilePaused`, 되돌리기 두 번 `CreateWithoutMarkerLookup`·`CreateAgainWhenNotFound`, 확인 못 함을 통과로 처리 `UnreadableIsPass`·`DeadlineIsPass`, 비상 정지 중 PR 생성 `CreateWhileBlocked`.
- **검증 결과 (`post_merge_watch_output.txt`)**: 615,624상태·4,020,264전이, 반례 0, 순환 0, 도달 27/27, 변이 44/44. `--trace`를 붙이면 변이마다 반례 경로가 나온다.
- `coverage.tsv`의 `sync_commit`은 구현 전 기준점이다. #2565, #2567–#2570 병합 뒤 갱신한다.

## Desk 서버의 판 전환과 자동 복귀 모델 (`server_release_model`, #2575)

`CONTRACTS.md` §23.1의 배포, `rollback`, 복원을 이어서 검사한다. 판은 넷이고 v1에서 시작한다. 사람은 더 새 판을 올리거나, 되돌리거나, 멈춤에서 복원한다. 판마다 DB 변경은 셋 중 하나다: 없음, 마이그레이션 있음, 마이그레이션 없이 구조만 바뀜. 단계마다 `hostctl` 종료(1회), 서버 재시작(1회), 멈추지 않는 서버(1회), 확인과 멈춤 사이에 시작된 run, 포트를 잡은 다른 프로세스, 백업 뒤 앞 판의 쓰기, 재부팅 뒤 읽을 수 없는 기록과 바뀐 데이터 볼륨을 탐색한다. 범위는 둘이다: 사람의 조작 3번과 재부팅 1번, 조작 2번과 재부팅 2번.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin server_release_model
cargo run --release --manifest-path design/model/Cargo.toml --bin server_release_model -- --trace
```

| 성질 | 뜻 | 변이 |
|---|---|---|
| `D1` | 옛 판은 더 새 판이 바꾼 DB를 열지 않는다 | `MutRollbackSkipsDbCheck`, `MutRollbackChecksDbBeforeStop`, `MutFallbackKeepsOldRelease`, `MutFixRefreshesChangedDb`, `MutDeployOlderRelease`, `MutReturningBeforeRestore` |
| `M1` | 마이그레이션이 있거나 구조가 바뀌면 자동 복귀하지 않는다 | `MutIgnoreSchemaDiff`, `MutIgnoreMigrationList` |
| `P1` | 서버 프로세스는 하나다 | `MutSkipStopWait`, `MutTrustUnprovedStop` |
| `S1` | 끝난 배포는 판 하나를 고르거나, 멈춤이면 새로 뜨는 서버가 없다 | `MutStartBeforeIntent`, `MutRecoverTreatsStartingAsCancel`, `MutCancelFromHaltedStarts`, `MutNoHold`, `MutHaltWithoutHold` |
| `R1` | 자동 복귀는 배포당 한 번이다 | `MutReturnTwice` |
| `R2` | 자동 복귀는 배포 직전에 고른 판으로 간다 | `MutFallbackNotUpdated` |
| `K1` | DB 복원은 사람만 한다 | `MutAutoRestoreDb` |
| `C1` | `verified`는 고른 판의 같은 프로세스가 답했다는 뜻이다 | `MutCountAcrossRestarts`, `MutAcceptForeignAnswer`, `MutCancelAlwaysVerified` |
| `H1` | `boot-hold`에서는 확정하지 않는다 | `MutConfirmInBootHold` |
| `H2` | 복원한 DB를 돌아갈 판은 `boot-hold`에서만 처음 열고, 고친 판은 사람이 `resume`한 뒤에만 연다 | `MutBootHoldAfterRestore`, `MutHaltedReturnKeepsMode`, `MutResumeDuringDeploy` |
| `W1` | 멈춘 뒤 다시 센 run이 있으면 판을 바꾸지 않는다 | `MutSkipRunRecheck` |
| `B1` | 백업 뒤에만 새 판을 띄운다 | `MutSkipBackup` |
| `B2` | 복원해도 앞 판이 쓴 데이터를 잃지 않는다 | `MutBackupBeforeStop`, `MutReturnKeepsBackup`, `MutUnusableRecordKeepsFallback` |
| `B3` | 확정한 뒤에는 복원하지 않는다 | `MutConfirmKeepsBackup` |
| `L1` | 배포는 언젠가 끝난다 | `MutNoRecover` |
| `L2` | 끝나면 고른 판이 돈다 | `MutForgetStart` |

모두 막는 장치도 걸러 낸다. `MutNeverReturn`, `MutNeverConfirm`, `MutRefuseEveryRollback`은 각각 자동 복귀, 확정, 사람의 `rollback`에 도달하지 못해 검출된다.

- **검증 결과 (`server_release_output.txt`)**: 조작 3번 3,577,970상태·9,104,080전이, 재부팅 2번 803,569상태·2,050,206전이. 반례 0, 순환 0, 도달 가능성 23/23, 변이 검출 36/36.
- **모델이 말하지 않는 것**: `fsync`와 `rename`의 내구성, systemd의 조건 검사, 구조 지문 계산, 처음 쓸 때 생기는 표, 값 형식만 바뀐 데이터, 묶음 검사와 `buildNumber`의 정확성, `unknown_migration`, 복원 뒤의 지문 재비교, 120초라는 값. 백업 뒤 새 판이 쓴 데이터는 복원하면 사라지며 모델은 이를 허용한다. 시험하는 것과 `[미확인]`은 `CONTRACTS.md` §23.1.9에 있다.
- **구현 동기화 상태**: `sync_commit`은 구현 전 기준점이다. `#2576` 병합 뒤 일치를 확인한 SHA와 새 심볼로 갱신한다.

## PM 작업 세션 모델 (`pm_work_tasks_model`, #2631)

`CONTRACTS.md` §54를 검사한다. 하위 모델의 중심은 둘이다. 하나는 작업 세션 둘(뒤 작업은 앞 작업을 기다린다)의 승인, 시작, 턴, 요청, 답, 발송, 멈춤, 정지, 재시작, 끄기를 본다. 다른 하나는 작업 하나의 시작 근거를 본다. 프로바이더의 무인 시작 지원 여부와 코어가 승인 근거를 읽는지 여부를 모두 탐색한다.

```sh
cargo run --release --manifest-path design/model/Cargo.toml --bin pm_work_tasks_model
cargo run --release --manifest-path design/model/Cargo.toml --bin pm_work_tasks_model -- --trace
```

| 성질 | 뜻 | 변이 |
|---|---|---|
| `W1` | 사람이 승인하기 전에는 시작하지 않는다 | `StartBeforeApproval`, `PmApprovesPlan` |
| `W2` | 사람만 완료로 만든다 | `SelfReportCompletes`, `SubmitCompletes`, `TurnEndCompletes`, `AgentAnswersOwnRequest` |
| `W3` | 앞 작업이 완료된 뒤 시작한다 | `IgnoreDependency`, `DependencyOnSubmit` |
| `W4` | 정지 중에는 시작과 새 턴이 없다 | `StartDuringStop`, `CreateAfterStop`, `DeliverDuringStop`, `MessageDuringStop` |
| `W5` | 정지로 풀린 승인은 아무것도 시작하지 않는다 | `StaleApprovalStarts`, `StaleApprovalDelivers` |
| `W6` | 자리 수를 넘지 않는다 | `StartIgnoresCapacity`, `DeliverIgnoresCapacity` |
| `W7`, `W8` | 멈춘 작업은 턴을 받지 않고, 나머지는 계속한다 | `StartWhilePaused`, `DeliverWhilePaused`, `PauseStopsOthers`, `FailureWithdrawsOthers` |
| `W9`, `W10`, `W11` | 재시작해도 세션은 하나이고, 대기는 남고, 끊긴 일만 스스로 이어 한다. 멈췄거나 기다리던 일과 새 말이 온 일은 이어 하지 않는다 | `SecondSessionAfterRestart`, `WithdrawWaitingOnRestart`, `WithdrawWhenFull`, `RestartResumesWaitingTask`, `RestartResumesStoppedTurn`, `RestartLeavesCutTurn`, `NewMessageKeepsResume` |
| `W12`, `W13` | 발송마다 승인이 따로 있고 한 번만 보낸다 | `SendWithoutAnswer`, `ApprovalReused`, `ResendAfterUnknown` |
| `W14`, `W16` | 답 하나로 두 곳이 닫히고, 답이 작업에 닿는다 | `AnswerClosesOnlyInbox`, `SupersedeLeavesInbox`, `AnswerNotDelivered` |
| `W15`, `W17` | 끄면 시작이 없고, 다른 프로젝트의 부모를 받지 않는다 | `OffStarts`, `OffDelivers`, `ForeignParentAccepted` |
| `W18` | 승인 없이 사람이 시작한 것으로 보지 않는다 | `UnapprovedCountsAsPerson` |
| `W19` | 정지 뒤 옛 승인으로 시작하지 않는다 | `OldEpochCountsAsPerson`, `StopAfterClaimIgnored` |
| `W20` | 바뀐 계획을 옛 승인으로 시작하지 않는다 | `RevisedPlanKeepsApproval` |
| `W21` | 승인 한 번으로 두 번 시작하지 않는다 | `ApprovalStartsTwice` |
| `W22` | 작업자는 사람 주체가 되지 않는다 | `MarkerInsteadOfAuthority` |
| `W23` | 승인한 시작이 무인이라는 이유로 거절되지 않는다 | `ApprovedStaysUnattended` |
| `W24` | 승인 없는 시작은 프로바이더가 허용할 때만 된다 | `UnattendedIgnoresProvider`, `OldCoreGetsAuthority` |
| `W25` | 흐름 파일이 바뀌어 닫은 작업은 기다리는 작업도 함께 닫는다 | `RefusalKeepsDependents` |

- **#2631이 요구한 변이 4개**: `UnapprovedCountsAsPerson`, `OldEpochCountsAsPerson`, `ApprovalStartsTwice`, `RevisedPlanKeepsApproval`. 바꾸기 전 계약의 반례는 `ApprovedStaysUnattended`로 남겼다.
- **검증 결과 (`pm_work_tasks_output.txt`)**: 작업 세션 697,056상태·3,331,488전이, 도달 18/18, 변이 37/37. 시작 근거 1,408상태·3,138전이, 도달 6/6, 변이 9/9. 반례 0, 순환 0.
- **팀 턴과 깨우기(`pm_work_tasks_model/team_turn.rs`, #4835)**: 팀 턴은 팀원 둘, 이어지는 턴 둘, 리더의 도구 하나, 새 말 하나, 사용량 네 단계를 탐색한다(1,883,544상태·4,130,320전이, 도달 16/16, 변이 29/29). `TT1`·`TT2`는 턴과 입력의 수명, `TT3`~`TT5`는 팀원 항목, `TT6`은 완료, `TT7`~`TT10`·`TT15`·`TT16`은 말 넣기, `TT11`~`TT13`은 상한, `TT14`는 `지금 보내기`, `TT17`은 결과가 빠지지 않았는데 빠졌다고 알리지 않음, `TT18`은 리더의 도구가 도는데 닫지 않음, `TT19`는 결과가 빠진 턴을 완료로 세지 않음, `TT20`은 재개한 턴에 지난 사용량을 더하지 않음이다. 결과 요청은 이어지는 턴 둘로 따로 탐색한다(135상태·214전이, 도달 3/3, 변이 5/5). `RQ1`은 팀 결과가 빠지거나 팀이 끊긴 턴의 요청을 완료로 세지 않음, `RQ2`는 다른 턴의 요청을 거두지 않음, `RQ3`은 팀이 도는 턴의 요청을 승인하지 않음, `L_RQ`는 정상으로 끝난 턴의 요청을 막지 않음이다. 깨어난 팀원과 취소된 팀원의 상태는 모델에 없고 시험이 본다. 깨우기는 상한 6, 중복, 정지와 보관, 재시작, 실제 시작 뒤의 전달 표시를 본다(7,120상태·27,792전이, 도달 3/3, 변이 8/8, `WK1`~`WK5`). 반례 0, 순환 0. 환산 계산, 기록 파일의 형식, 30초 묶기는 모델에 없다. 팀 사용량과 재시작 구현을 `coverage.tsv`에 연결했다. #4990의 재시작 20가지 순서는 이전 턴 키 고정, 자리 대기, 복구 안내 보존을 확인한다. `abort_model`은 소진 턴만 중단하고 대기열과 새 턴을 보존하며 이전 팀원 카드를 닫는지 확인한다. 중단 사유 선기록과 예약 종료의 원자성도 검사한다. 보호 조건 다섯 가지를 하나씩 빼면 각각 반례가 나온다.
- **재시작 뒤 이어 하기(`pm_work_tasks_model/restart_resume.rs`, #4952)**: 대화 하나에서 서버 꺼짐 네 번, 남은 프로세스, 예약과 시작 사이의 꺼짐, 닫는 까닭, 설정을 탐색한다(460,290상태·1,249,488전이, 도달 15/15, 변이 22/22). `RR1`은 멈췄거나 기다리던 일을 잇지 않음, `RR2`는 이전 프로세스 확인, `RR3`은 시간과 상관없이 3번, `RR4`는 끊긴 턴 번호마다 한 번, `RR5`는 팀원 안내, `RR6`은 상한, `RR7`은 승인을 받은 턴에서만 씀, `RR8`은 깨우기와 겹치지 않음, `RR9`는 설정, `RR10`은 옛 기록, `L_RR`은 조건을 채우면 이어짐이다. 판정 함수는 변이를 모르고 상태만 본다. 반례 0, 순환 0.
- **PM과 작업을 함께 이어 하기(`pm_work_tasks_model/restart_family.rs`, #4952)**: PM 하나, 팀을 돌리는 작업 둘, 다른 대화에서 스스로 생긴 팀 둘까지를 탐색한다(105,568상태·475,470전이, 도달 8/8, 변이 10/10). `RF1`은 멈춘 범위가 다시 돌지 않음, `RF2`는 답을 기다리던 일, `RF3`은 한 번만 시작, `RF4`는 우리가 시작하는 팀은 자리가 있을 때만 시작함, `RF5`는 함께 세는 상한, `L_RF`는 PM의 답만 멈췄을 때 작업이 이어짐이다. 반례 0, 순환 0. 상한 숫자는 줄여서 본다(동시 2, 사용량 2). 시작 간격, 안내 글, 프로세스 확인 방법, 봇 실행의 저장은 모델에 없다.
- **같은 계획의 선택 결과 전달(`pm_work_tasks_model/selected_inputs.rs`, #4833 PR 1)**: 개발 작업(`checks`) 하나, 후속 의존 작업 하나, 무관한 독립 작업 하나, 재시도 1회(시도 1 `run.done` 전·후 재시도 및 출처 복구 뒤 시도 2 정상 완료 포함), 6중 대조 항목 7개 개별 결함 전이를 탐색한다(910상태·2,104전이, 도달 10/10, 변이 12/12). `SI1`은 표시 확인·`selected-input/1`·6중 대조·시작 직전 재확인·재개 확인 누락 시 시작 차단, `SI2`는 무효화된 실행의 늦은 `run.done`이 후속 작업을 열지 못함, `SI3`은 한 작업의 무효화가 독립 작업을 멈추지 않음(`plan_halted` 차단과 sink 검사), `SI4`는 무효화 전 확정 완료가 이후 출처 변경에도 유지됨(동적 `view_is_done` 평가), `SI5`는 깃발 없이 상태 불변식(`dev_pin`/`dev_pin_attempt`)으로 재시도 시 `selected_inputs_json` 복사 방지와 이전 시도 늦은 `run.done` 격리를 검증한다. `environment()`는 원장 `run.done` 도착과 출처 복구만 기록하고 `program()`의 `view_is_done`이 완료 판정을 맡는다. 결함 없는 `Paused` 상태의 `run.done`도 `done_from_paused`로 직접 정상 완료하며, 이를 거부하면 `RejectPausedValidDone -> SI_liveness_valid_dev_progress` sink 반례가 나온다. `check_state`는 `pin_matches`와 독립적으로 개별 `Snapshot` 필드를 대조한다. 반례 0, 순환 0. 실제 파일 직렬화·`af-redact` `SecretKind` 11종 정규식·Landlock 읽기 경계·SQLite 트랜잭션은 모델에 없으며 PR 2·PR 3 구현과 시험이 맡는다.
- **`swarm_board_model`과의 관계**: 17a의 승인 결속, 정지 재확인, `run` 하나 규칙은 그대로 쓴다. 17a는 이미 재기동 뒤 `APPROVED`를 남긴다. 그래서 17a의 전이를 바꾸지 않았다.
- **모델이 말하지 않는 것**: `estop_epoch` 재확인과 `af start` 사이의 짧은 틈, 커넥터 상대편의 중복 처리, 자리 계산의 정확성(17b, #2579), `checks` 작업의 진행과 완료, 화면.

## 전체 모델 커버리지 기록 (`coverage.tsv`) 및 드리프트 점검 (`check_model_drift`)

`design/model/coverage.tsv`가 등록된 모델 바이너리(`design/model/src/bin/*_model.rs`)에 대한 `sync_commit`, 로컬 커버 대상 파일·함수, 외부 저장소(`external_repo:`) 경계, 인지된 드리프트(있을 경우)를 단일 진실 원천으로 기록한다.

```sh
cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift
cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift -- --strict
cargo test --manifest-path design/model/Cargo.toml --bin check_model_drift
```

로컬 커버 파일·함수와 외부 경계의 전체 목록은 `coverage.tsv`가 정본이다. 아래 표는 `main` `0fd53b98f` 기준 요약이다.

**커버리지 기준**: 모델의 모든 전이와 변이마다, 그 가드를 정의한 제품 파일과 심볼을 등록한다. 상태를 제약하는 마이그레이션(테이블·열·`UNIQUE`·트리거)도 등록한다. 가드를 부르기만 하는 파일(예: `af-desk-server/src/server.rs`의 부팅 호출)은 등록하지 않는다. 시험만 부르는 함수 대신 제품이 부르는 함수 이름을 등록한다. 제품에 연결되지 않은 규칙은 가드 함수를 그대로 등록하고 아래 표에 적는다. `check_model_drift`는 등록된 파일만 비교하므로, 빠진 파일은 스스로 찾지 못한다. 규칙과 파일의 대응은 사람이 대조한다.

### 제품에서 지켜지지 않는 규칙

`0fd53b98f`에서 모델 21개의 변이 749개와 전이를 대조했다. 규칙마다 두 가지를 확인했다. 첫째, 가드 함수가 시험이 아닌 제품 진입점에서 실제로 불리는가. 둘째, 가드가 읽는 값마다 제품 코드가 실제 데이터를 채우는가. 둘 중 하나라도 아니면 아래 표에 적는다. 모델의 반례 0은 이 규칙들이 제품에서 지켜진다는 증거가 아니다.

`없음`은 규칙을 지키는 코드가 제품에서 실행되지 않는다는 뜻이다. `일부`는 규칙의 한 부분만 지켜진다는 뜻이다. `꺼짐`은 제품이 그 동작을 하지 않아 규칙이 깨질 일은 없지만, 가드도 실행되지 않는다는 뜻이다.

| 모델 | 규칙 | 상태 | 제품에서 일어나는 일 |
|---|---|---|---|
| `swarm_board_model` | `G2`, `FL-L1` | 없음 | `select_next_admission`·`burst_cap`·`select_next_pm_admission`이 `#[cfg(test)]` 전용이다. 제품의 PM 시작은 `reserve_pm_start`에서 보류와 정원만 검사하고, 어느 프로젝트를 먼저 시작할지는 정하지 않는다. 정원을 세는 방법은 아래 `G1` 줄에 있다(#2579). |
| `swarm_board_model` | `G1` | 일부 | PM 시작은 `reserve_pm_start`가 마지막 조회 때의 실행 수와 아직 조회에 나타나지 않은 PM 시작을 더해 전역·프로바이더 정원과 비교한다. 다음은 지켜지지 않는다. (1) 워커 붙이기는 정원을 보지 않는다. 답을 받은 run은 바로 이어지므로 그동안 정원을 넘을 수 있다. 정원 때문에 붙이기를 미루지 않는 것이 `5e0e359c5`의 동작이다. (2) 아직 한 번도 조회하지 않은 프로젝트도 정상으로 보고 0으로 센다. (3) 읽지 못한(stale) 프로젝트는 `host_live_children`으로 세야 하지만 제품 코드가 이 값을 채우지 않아 0으로 센다. 변이 `stale_counts_as_zero`와 같다. (2)와 (3)을 막으면 되던 시작이 거절되므로 그대로 둔다(#2579). |
| `swarm_board_model` | `G5` | 일부 | 전체 정지로 생긴 보류 중에는 `admit_pm_slice`가 `hold_gate_denial`로 PM 슬라이스 입장을 거절한다. drain 확인 뒤 해제는 실행되지 않는다. `HoldMode::Cancel`을 만드는 곳과 `mark_project_drained`·`clear_global_hold`가 시험 전용이다. 제품은 전체 정지를 따라가는 일시정지 보류만 쓰고, drain 확인 없이 푼다(#2579). |
| `review_gate_model` | `I3`, `I9` | 일부 연결 | #2597에서 `tools/local-verification/verify.mjs`가 `verify-change --managed`에 바인딩(`af-local-review-execution/1`)을 전달하고, `server-rs/crates/af-desk-tools/src/verify_change.rs`의 `round_state_from_history`가 `af-local-review-history/2`에서 `opened_rounds`, 형식·계약 거절 `rejections_in_round`(`I3`, `RequestChanges`는 `rounds.rs`와 같이 `0`으로 초기화), `(attempt.head, attempt.mergeBase)`가 현재 타깃과 일치하는 미해결 차단/주요 지적(부분 응답·A→B→A 복귀 포함)을 채워 `server-rs/crates/af-review-gate/src/readiness.rs`의 `review_pair_with_round_state`로 전달한다. 불완전·손상 이력은 `invalid_history`로 fail-closed 거부한다. **잔여 미연결 범위**: `tools/local-verification/verify.mjs` 리뷰어 출력 스키마에 `responses` 필드가 없어 `(head, mergeBase)`가 바뀐 교차 타깃 이전 지적은 `disposition.rs` 파일 변경 검증 없이 `verify.mjs` 프롬프트 확인에 위임한다. |
| `review_gate_model` | `I6`, `I7`, `I8` | 의도적으로 꺼 둠 | `classify_tier_with_policy_sha`·`evaluate_eligibility`·`parse_principal`·`evaluate_breaker`는 `af-review-gate` CLI에서만 불린다. 제품에 자동 병합이 없고 병합은 사람만 수행한다(`design/SPEC/CONTRACTS.md:1181`, #2597). |
| `review_gate_model` | 슬롯 `R1`–`R11` | 없음 | 후보 선택·시도 채택·라운드 유지 함수(`select_slot_reviewer_candidate`, `queue_slot_attempt`, `evaluate_merge_gate` 등)는 `af-policy`에만 있고 제품 호출처가 없다(#2597). |
| `factory_loop_model` | `I5` | 꺼짐 | 제품에 자동 병합이 없다. `is_auto_merge_eligible`·`violates_auto_merge_exclusion`은 호출처가 없다(#2597). |
| `failover_model` | `F1`, `F3`–`F7` | 의도적으로 꺼 둠 | `is_bot_failover_candidate_allowed`가 입력을 보지 않고 항상 `false`를 돌려준다(`account_failover.rs:208`). `ADR-0028` T4·B9가 구독 계정 자동 전환을 금지한다. `F2`는 항상 거절해서 성립한다(#2597). |
| `session_failover_model` | `F1`, `F3`·`F4`·`F7`의 자동 전환, `F5`, `F6` | 의도적으로 꺼 둠 | `select_next_backup_account`는 항상 `OptInDisabled`, `recommend_manual_backup_account`는 항상 `None`을 돌려준다(`account_failover.rs:702-712`). `ADR-0028` T4·B9가 구독 계정 자동 전환을 금지한다(#2597). |
| `delegation_model` | `T1` 소유자 예외 | 없음 | `evaluate_completion_tamper`가 `owner_override: None`을 넘긴다. 예외 대기와 1회용 소비가 코드에 없다(#2597). |
| `policy_model` | `P4` 계정 준비 | 연결됨 | `5dd39ddd9c`(#3812)가 `is_requested_account_ready_on_db`를 `enforce_provider_policy_for_parent`(`server-rs/crates/af-desk-server/src/policy_shadow.rs:3208`), `evaluate_provider_site_shadow`(`server-rs/crates/af-desk-server/src/policy_shadow.rs:2390`), `server-rs/crates/af-desk-server/src/policy_api.rs:272`, `server-rs/crates/af-desk-server/src/limit_resume.rs:358`, `server-rs/crates/af-desk-server/src/completion_checks.rs:1228`, `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs:1074`, `server-rs/crates/af-desk-server/src/session_runner.rs:8273,10292`에 연결했다. 예외로 `server-rs/crates/af-desk-server/src/routes_batch3/sessions_inbox_orch.rs:1063-1070`의 `skip_chat_account_readiness`는 대화 계정이 미준비 상태이고 다른 프로바이더 소유가 아닐 때, 이미 수락된 동일 `clientMessageId` 재전송(`server-rs/crates/af-desk-db/src/write_sessions.rs:6383-6395`) 또는 봇 호출 메시지에 한해 계정 준비 검사를 건너뛴다. 등록된 모든 프로바이더에 동일하게 적용된다(#2597). |
| `policy_model` | `P10` | 없음 | 사람이 따르는 절차라 제품 코드가 없다. |
| `policy_model` | `P11`·`P13`의 직접 API 부분, `P14`–`P16`, `P18`, `P20`, `P21` | 의도적으로 꺼 둠 | 제품 배선은 완료됐다(`bot_chat_runner.rs:6735`, `bot_chat_runner.rs:6838`). 승인 상수가 `false`다(`direct_api/activation.rs:24-26`, `ADR-0027`, #2597). |
| `policy_model` | `P22` 연결 저장 | 의도적으로 꺼 둠 | 저장 경로가 연결됐다(`server-rs/crates/af-desk-server/src/routes_batch3/bots_platform.rs:5367`). 기능이 꺼져 있어 `capability_unavailable`을 반환한다(`ADR-0027`, #2597). |
| `worktree_retirement_model` | `T1` 열린 PR 제외 | 일부 | 보관과 자동 정리는 지우기 직전에 `ensure_published`로 GitHub에 열린 PR을 묻는다. 열려 있거나 확인하지 못하면 폴더를 남긴다. 포크에서 연 PR은 원래 저장소가 리모트나 연결된 PR 기록에 없으면 보지 못한다. 이때도 커밋은 포크에 푸시된 상태다(#2596). |
| `direct_api_call_model` | 호출 전체 | 의도적으로 꺼 둠 | `DirectApiCallExecutor` 배선은 완료됐다(`bot_chat_runner.rs:6735`, `bot_chat_runner.rs:6838`). 세 런타임 승인 상수가 `false`라 실행이 닫혀 있다(`direct_api/activation.rs:24-26`, `ADR-0027`). |
| `completion_check_model` | 전체 | 병합됨 | `#2526`(`ecc483eaba`·`c9806a37b5`·`60f079fcf2`)로 구현·검증이 병합됐다. |
| `server_release_model` | 전체 | 병합됨 | `#2576`(`0b16cdcccb`)로 구현·복귀 경로가 병합됐다. |

| 모델 | `sync_commit` | 상태 |
|---|---|---|
| `abort_model` | `0fd53b98f` | `2e99bd540`·`6a7a04a03`는 `start`/`pm-start` 기능 탐지와 `FeatureSupport` import 이동만 다루며 중단 명령 조립 규칙은 같다. `0fd53b98f`(#2563)는 `write_bots.rs`의 `is_estop_on_conn`을 `pub`으로 바꾸기만 했고 판정은 같다. |
| `gates_model` | `0fd53b98f` | `0b63dfd1f`가 `boot_hold.rs` 차단 시작 경로에 스웜 배치 `approve`/`retry`를 추가해 부팅 보류 차단을 유지·강화했다. `7f55c340d`는 D2 복구 시험만 추가했다. |
| `qa_lease_model` | `0fd53b98f` | `248c86368`는 미사용 래퍼 제거와 시험 전용 가시성 축소뿐이며 임대 전이는 같다. |
| `custom_workflow_model` | `0fd53b98f` | `2e99bd540`는 읽기 전용 단계 ID 조회 보조 함수만 추가했다. |
| `review_gate_model` | `0fd53b98f` | #2341 M18 로컬 리뷰어 실행 시도 예산 분리 모델과 `signed_readiness.rs`(`MAX_EXECUTION_ATTEMPTS`, `MAX_TOTAL_EXECUTIONS`, `HISTORY_SCHEMA`)·`af-desk-tools/src/verify_change.rs`(`verify_managed_history_file`, `verify_with_managed`)를 `coverage.tsv`에 등록했다(`review_gate_output.txt`: M18 502,359상태·1,067,276전이·반례 0·도달 가능성 9/9·변이 9/9, 게이트 4,890상태·21,751전이·I1–I10·변이 10/10, 슬롯 변이 9/9). M18 규칙을 실행하는 `tools/local-verification/verify.mjs`와 슬롯 규칙의 `af-policy` `review_policy.rs`·`review_quota.rs`·`review_entitlement.rs`·`review_round.rs`도 커버한다. 실제 검토 경로의 `readiness.rs`(`review_pair`)를 추가했다. |
| `factory_loop_model` | `0fd53b98f` | `bd5f04491`(#2513)의 증거 철회·정지 재확인 모델에 `cf268c1b5`(#2543) `loop_task.rs` `mid_pass_stop` 재확인이 반영됐다. `0913b9968`은 M18 서명 이력 검증을 추가했다(345,664상태·1,478,212전이·반례 0·변이 40/40). 범위·주석 가드를 제품이 부르는 `evaluate_gates_with_manifest`·`evaluate_project_diff_gates_with_manifest`·`lint_comments_in_diff_with_files`(`af-adr-lint`)로 바로잡았다. |
| `failover_model` | `0fd53b98f` | `4d8ba9076`는 폐기된 자동 전환 설정 쓰기를 거절하고 `41e7e4f33`는 `auth_generation`을 전파한다. `provider_headroom.rs`·`multi_account.rs`·마이그레이션 2종을 `coverage.tsv`에 보강했다. `F1`–`F8` 불변식은 같다. |
| `resume_reseed_model` | `0fd53b98f` | `6c1402547`(#2512)가 `complete_bot_chat_message_and_rotate_resume`에 `expected_estop_epoch` 검증을 추가해 모델의 `epoch_guard`와 일치한다. `0fd53b98f`(#2563)는 `write_bots.rs`의 `is_estop_on_conn`을 `pub`으로 바꾸기만 했고 판정은 같다. |
| `stream_fanout_model` | `0fd53b98f` | `13f234b94`가 미사용 `Batch4State::publish_records`를 제거해 `coverage.tsv`를 `sync_db_events_and_notify`·`Batch4State::publish_event`로 갱신하고 `realtime-socket.ts`(`normalizeServerMessage`)를 추가했다. `normalize_session_event_payload` 역할 필터는 같다. `0fd53b98f`(#2563)는 `write_bots.rs`의 `is_estop_on_conn`을 `pub`으로 바꾸기만 했고 판정은 같다. |
| `session_failover_model` | `0fd53b98f` | `a4b81ad0d`(#2480)·`568ad4440`(#2516)가 여유 계정 추천 격리(`F9`)와 세션 생성 직전 재확인을 반영해 `provider_headroom.rs`·`features/read_api/usage.rs`·`multi_account.rs`·마이그레이션 2종을 `coverage.tsv`에 추가했다. `41e7e4f33`·`4d8ba9076`은 `auth_generation` 전파와 폐기 설정 거절이다. |
| `delegation_model` | `0fd53b98f` | `468f8cd9e`(#2336)·`c80b70d83`(#2337)·`7e3974a51`(#2518)가 `workflow_af_delegations`·`DONE_VERIFIED`·정의 변경 시 소비된 `delegate_af` 인계 무효화를 반영했다(모델 16b `DEF_RECREATE`·`W3`와 일치). `20261222010000_workflow_af_delegations/migration.sql`을 추가하고 테스트 전용 `create_af_delegation`을 `create_af_delegation_inner`로 교체했다. `0fd53b98f`(#2563)는 `approve_review_handoff_for_execution`이 저장되지 않는 `estop_active` 키 대신 `is_estop_on_conn`으로 전체 정지를 읽게 고쳤다. 정지 중 승인 거절을 강화하며 전이는 같다. `workflow_runtime/executor.rs`를 추가했다. |
| `swarm_board_model` | `0fd53b98f` | `6b7286821`(#2506)·`0b63dfd1f`(#2514)가 단일 트랜잭션 계획 승인·소비, 배치 전체 검증, `host_boot_hold` 차단을 반영했다. 주석/테스트 전용 심볼 4개를 운영 심볼(`compute_project_scope_status_for_board`, `authorize_role_wake_with_host_mode`, `authorize_session_turn_with_host_mode`, `consume_bound_binding_on_conn`)로 교체하고 스웜 마이그레이션 2종을 추가했다. `L1` 가드 `lsp_manager/bridge.rs`(`maybe_prepare_session_lsp_bridge_mcp`)·`providers/mod.rs`(`allows_lsp_bridge`)를 추가했다. |
| `policy_model` | `0fd53b98f` | `7476c46bd`·`152f71a41`은 `SettingsWriter` 3단 권한과 opt-in 정책을, `a4b81ad0d`는 클라이언트 `headroomSelectionConfirmed` 제거를 추가했다. `settings_contract.rs`·`20261222020000_rate_limit_window_auth_scope/migration.sql`을 추가했다. `P1`–`P25` 불변식은 같다. `0fd53b98f`(#2563)는 `write_bots.rs`의 `is_estop_on_conn`을 `pub`으로 바꾸기만 했고 판정은 같다. 연결 저장 가드 `upsert_provider_binding_as`를 추가했다. |
| `project_materials_model` | `0fd53b98f` | 누락됐던 `project_materials.rs`(`verify_material_ref_for_send`), `bot_result_checklists.rs`(`handle_bot_result_checklist_route`·`get_bot_result_checklist`·`upsert_bot_result_checklist_item`), `20261214010000_bot_result_checklist_items/migration.sql`을 `coverage.tsv`에 추가했다. `1fb49ff40` 이후 자료 권한·재검증·체크리스트 규칙은 같다. |
| `room_delivery_model` | `0fd53b98f` | `rooms.rs` 요약 필드·`room_runner.rs` `auth_generation` 전파·`bots_platform.rs` 위임 조회 필터·테스트 가시성 변경뿐이며 답장 전달 규칙은 같다. |
| `room_sender_model` | `0fd53b98f` | `rooms.rs` 요약 필드·`room_runner.rs` `auth_generation` 전파·`bots_platform.rs` 위임 조회 필터·테스트 가시성 변경뿐이며 발신자·보류 규칙은 같다. |
| `personal_access_model` | `0fd53b98f` | `72890652d`는 기기 탐색 API(`recheck_discovery_permits`)를 추가했고 `browser_live/mod.rs`는 테스트 헬퍼 가시성만 좁혔다. DB·서버 `personal_access.rs`를 `coverage.tsv`에 추가했다. 기존 개인 계정 모델 불변식은 같다. |
| `worktree_retirement_model` | `0fd53b98f` | `3b0e1da7f`(#2325)·`584532b58`(#2326)·`a0884550d`(#2517)가 §49 출처·회수 상태·TTL 삭제 직전 재확인(`ensure_ttl_eligible`, `claimed_session_row_on_conn`)을 반영했다. 마이그레이션 2종(`20261108041036_session_worktree_cleanup`, `20261222010000_session_worktree_origin`)을 추가했다. |
| `workflow_predicate_model` | `0fd53b98f` | `94419b85c`(#2333)·`a1aab8bc2`(#2334)·`109270d5f`(#2335)·`3ada2ee2a`(#2515)가 엄격 조건식 검증과 `decide_rule` 이동 번호 오류 거절을 반영했다. |
| `direct_api_call_model` | `0fd53b98f` | `#2419`(`1bd0f5817`) `DirectApiBindingStore`·`direct_api_ledger.rs`(`DirectApiCallLedger`)와 `#2420`(`e16c4bbe7`) `direct_api/{executor,policy,transport,pricing,anthropic_messages,openai_responses,google_generate_content,types}.rs` 및 마이그레이션 3종(`20261215090000_direct_api_harness_ids`, `20261218090000_provider_account_key_registrations`, `20261222030000_direct_api_call_ledger`)을 대조해 `coverage.tsv`에 추가했다. **`#2421` 실전 배선은 아직 미병합이다.** 정지·정책 판정을 정의한 `af-policy/src/lib.rs`(`stop_decision`, `effective_policy`)를 추가했다. |
| `completion_check_model` | `0fd53b98f` | 구현 전 기준점(`#2526` 미병합). `2ec69ce8a`는 `resolve_provider_binary`·`subtool_calls_server`·`spawn_spec`의 가시성 축소뿐이며 동작은 같다. `0fd53b98f`(#2563)는 `write_bots.rs`의 `is_estop_on_conn`을 `pub`으로 바꾸기만 했고 판정은 같다. |
| `post_merge_watch_model` | `b7c8c983c` | #2566. 병합 뒤 감시와 되돌리기의 구현 전 기준점. #2568이 `branch_ci`를 `commit_runs`로 바꾸고 감시와 정지를 연결해 새 파일 3개와 심볼 9개를 `coverage.tsv`에 더했다. #2569가 되돌리기 초안의 생성, 확인, 관측을 연결해 새 파일 3개와 심볼 13개를 더하고 `handle_watch_needs_human`을 `change_failed_watch`로 바꿨다. #2570이 배포 결과와 상태 확인 주소 읽기를 연결해 새 파일 3개와 심볼 9개를 더했다. `sync_commit`은 #2570 병합 뒤에 갱신한다. `post_merge_watch_output.txt`: 615,624상태·4,020,264전이·반례 0·순환 0·도달 27/27·변이 44/44. |
| `server_release_model` | `b4035f3b2` | #2575. 구현 전 기준점(`#2576` 병합 뒤 갱신). `server_release_output.txt`: 3,577,970상태·9,104,080전이와 803,569상태·2,050,206전이·반례 0·순환 0·도달 가능성 23/23·변이 36/36. |

## D22 대표 PM 자율 위임·Class B 격리 형식 검증 (Option A)

| 호스트 모델 | D22 하위 모듈 | 출력 스냅샷 | 탐색 규모 | 기준 설계 | 도달 가능성 | 변이 검출 |
|---|---|---|---|---|---|---|
| `abort_model` | `abort_model/d22_orchestration.rs` | `output.txt` | 상태 `965`, 전이 `2,028` | 반례 `0`, 순환 `0` | `6 / 6` | `12 / 12` (`D22A1`–`D22A9`, `L_D22A`) |
| `gates_model` | `gates_model/d22_gates.rs` | `gates_output.txt` | 상태 `254`, 전이 `465` | 반례 `0`, 순환 `0` | `5 / 5` | `10 / 10` (`D22G1`–`D22G7`) |
| `policy_model` | `policy_model/d22_policy.rs` | `policy_output.txt` | 입력 `368,640` | 반례 `0` | — | `12 / 12`, 성질 `8 / 8` (`D22P1`–`D22P8`) |
| `swarm_board_model` | `swarm_board_model/d22_board.rs` | `swarm_board_output.txt` | 상태 `840`, 전이 `3,338` | 반례 `0`, 순환 `0` | `6 / 6` | `9 / 9` (`D22S1`–`D22S7`) |
| `pm_work_tasks_model` | `pm_work_tasks_model/d22_work_tasks.rs` | `pm_work_tasks_output.txt` | 상태 `1,541`, 전이 `3,711` | 반례 `0`, 순환 `0` | `6 / 6` | `10 / 10` (`D22W1`–`D22W9`) |

## Rust 모델(pstack) 작성·유지 절차

1. **실제 코드 먼저 확인**: 새 모델을 만들거나 기존 모델을 고칠 때는 추정하지 않고 대응하는 실제 Rust 파일·함수·분기 조건을 먼저 읽는다.
2. **커버리지 기록과 `sync_commit` 갱신**: 모델의 모든 전이·변이마다 가드를 정의한 로컬 파일·함수와 상태를 제약하는 마이그레이션을 `design/model/coverage.tsv`와 이 `README.md`에 함께 적고, 외부 저장소(`agentFlow`) 코드는 `external_repo:` 접두사로 경계를 명시한다. `sync_commit`은 모델과 실제 코드가 일치함을 확인한 커밋 SHA로 기록한다.
3. **성질 비약화 및 변이 검증**: 안전성·활성 성질을 약하게 만들거나 skip하지 않는다. 새 가드를 추가하면 해당 가드를 끄는 변이(mutation)를 함께 넣어 기대한 반례가 실제로 검출되는지 확인한다.
4. **반례의 실제 코드 재현**: 모델 탐색에서 반례가 나오면 곧바로 버그로 단정하지 않고, 먼저 실제 코드에 대한 재현 테스트로 리플레이해 진짜 결함인지 모델 추상화 오차인지 판별한다.
5. **드리프트 점검**: 커버 대상 파일을 변경한 뒤에는 `cargo run --manifest-path design/model/Cargo.toml --bin check_model_drift`를 실행한다. `"verification drift vs. code change"`가 출력되면 변경 diff를 검토해 모델을 갱신(또는 불변식 유지 확인)하고 전수 탐색·변이 검증을 다시 통과시킨 뒤 `sync_commit`을 올린다.
6. **`AGENTS.md` §5 불변**: 중단 절차를 바꿀 때는 코드보다 먼저 `design/model/src/bin/abort_model.rs`를 고치고 `cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model`로 반례 0을 확인하는 규칙을 그대로 유지한다.

## 설계가 바뀔 때

`SPEC/IMPLEMENTER-GUIDE.md` §8의 설계 변경 절차: 반례를 찾은 사람은 `design-change` 이슈를 열고, 설계 담당이 **먼저 이 폴더의 모델을 고쳐** 그 반례를 변이로 넣고 설계에서 반례 0을 보인 뒤에 SPEC을 고친다.

## 작업자가 요청한 스킬만 전달하는 모델 (#4794)

`cargo run --release --manifest-path design/model/Cargo.toml --bin worker_skills_model -- --trace`로 실패 경로를 확인한다. 기본 출력은 [worker_skills_output.txt](worker_skills_output.txt)에 둔다.

#4804에서 `coverage.tsv`의 기준 커밋을 `af35b9a421`로 갱신했다. 이 버전의 `pm_mcp.rs`와 `pm_runtime.rs`는 작업 세션에도 `select_coding_worker`를 적용한다. 모델은 등록·활성·승인·중단 조건을 공유하고 `completion`별로 붙이기와 제출·격리 검사를 분리한다. `RequireAttachedForWork`는 제출 가능한 작업을 거절하는 반례를, `LaunchWithoutIsolation`은 격리되지 않은 작업을 시작하는 반례를 찾는다. 새 전달 규칙은 목표 설계다. 모델 통과만으로 제품의 배선이나 모델의 선택 품질을 확인할 수 없다.

- 시작과 목록은 `providers/mod.rs`의 `allows_skill_mcp`, `work_items.rs`의 `supports_scoped_session_mcp`, `orchestration/pm_work.rs`의 `start`, `pm_work_view.rs`의 `is_mcp_unsupported`에 대응한다. 일반 대화, 단일 코딩, 검사, 작업 세션별로 붙이기·결과 제출·격리·선택형 스킬 조회를 독립적으로 조합한다. `approved`는 그 경로의 유효한 시작 근거다. 단일 코딩은 사용자 턴으로 시작할 수 있고 추가 계획 승인을 요구하지 않는다.
- 이미 승인한 혼합 계획에서 검사 항목과 작업 세션을 한 쌍씩 대조한다. 혼합 쌍은 양쪽이 `approved && !stopped` 일반 게이트를 공유한 상태만 보며, 단독 입장 검사는 네 게이트를 모두 따로 검사한다. 한쪽이 다른 쪽의 능력을 빌리거나 실행을 잘못 막는 변이를 확인한다. 승인 전 계획 전체의 유효성 판정은 별도다.
- 작업 세션 입장에서는 승인만 소비하고(`run=false`) 즉시 `HandedOver { read }`로 이동한다(`RunBeforeHandover` 검출). 여기서 `connect_ok`면 `Listed` 또는 `Unsupported`(`run=true`)로, `connect_fail`이면 `ConnectFailed`(`run=false`, `failure_recorded`)로 이동한다. `invariant`는 실제 전이 사건(`Event::ConnectOk`·`Event::ConnectFail`·`Event::Reevaluate`)을 직접 받아 결과 상태로 성공을 역추정하지 않으며, `connect_fail`에서 성공 결과(`run=true`, `failure_recorded=false`, `Listed`/`Unsupported`)를 돌려주는 변이(`SuccessOnConnectFail`)와 `HandedOver`에서 `Listed`로 옮길 때 선제 `copy=true`를 일으키는 변이(`CopyOnHandoverList`)를 함께 검사한다. 실패 순간과 이후 재평가(`reevaluate`)에서 재발송·권한 축소·제공자 호출·실패 누락 변이를 모두 검사한다. `Listed`와 `Unsupported`에서는 인계 및 무효화 초기화를 두지 않는다. 실제 인계와 연결 사이의 경합은 #4797과 #4799 통합 시험에서 확인한다.
- 조회 전 주입·복사는 `skill_mcp.rs`의 `maybe_prepare_session_skill_mcp_with_af_bin`과 `maybe_prepare_bot_skill_mcp_with_af_bin`에 대응한다. 후보를 좁히는 `auto_resolve.rs`의 `resolve_auto_skills_from_candidates`는 후속 구현에서 별도로 검사한다.
- 승인과 응답은 `project_skill_trust.rs`의 `allowed`, `external_repo:agentFlow/crates/af-cli/src/skill_mcp.rs`와 `external_repo:agentFlow/crates/af-core/src/render.rs`에 대응한다. 전용 마이그레이션은 없다. 승인·시도 변경은 기존 권한을 무효화하는 사건으로 모델링한다.
- 한 작업자의 선택형 항목 하나와 참고 파일 하나를 다룬다. 요청 전후에 한 조건이 깨지는 경우와 파일 0·1·2개 분량의 예산을 탐색한다. 다른 작업자와 프로젝트는 요청 주체 불일치로 표현한다. 실제 경합·바이트 계산·여러 페이지의 완전성은 통합 시험으로 확인한다. 필수 부착과 직접 지정은 이 모델의 범위 밖이다.
