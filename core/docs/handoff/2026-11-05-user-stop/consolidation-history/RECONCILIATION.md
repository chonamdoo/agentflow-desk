# v2 전수 독립 리뷰 재판정 — 2026-11-05 KST

대상 chonamdoo/agentFlow. 모델별 28 이슈/53 댓글의 원문 검토 완료. Astra 3그룹과 실제 claude-fable-5-1 3그룹은 현재 상대 결과를 보지 않고 검토했다. Fable metadata의 요청/관측 모델 일치, exit0 확인. 추정 $26.33994625는 CLI 정가 계산이며 구독 청구 관측이 아니다. 두 모델 모두 제품 실행/테스트는 하지 않았고 아래 부모 실행과 분리한다.

## 판단을 바꾸는 정정

| 주장 | 원자료/코드 대조 | 최종 처분 |
|---|---|---|
| local-ci도 미병합 브랜치에만 존재(Fable G3 첫 finding) | local main에 a0b3c9a/d3f2d72/82d290f, tools/local-ci.sh 존재. 원래 commit hash의 ancestry만으로 cherry-pick 부재를 추론할 수 없음 | **이 부분 기각**. 나머지 reviewer/index/Gradle/Darwin 미병합 판단 유지 |
| N=1이면 shared Git 격리 고려 불필요(Fable G1/G2) | integration worker와 leader/다른 run은 Git common dir 공유. 부모 objects/refs write allow는 하위 보호를 자동 보장하지 않음 | **기각**. 첫 write 이전 owner와 실제 Git write confinement은 N=1에도 필요 |
| after-exec callback으로 첫 worker write 이전 identity 고정 가능 | supervise run_observed callback은 exec 이후. callback 전 child write/crash 가능 | preexec handshake/소유권 원자경계 검증을 필수로 유지. enum/함수 존재는 완성 증거 아님 |
| T1 Mac을 먼저 해야 기존 브랜치 로컬 통합 가능(Fable G3) | 최신 사용자 지시는 개발/테스트 완료 후 사용자 Mac 마지막 | **최신 사용자 지시 우선**. Linux 검증된 후보 로컬 통합 계속, Darwin runtime 미검증 표시 |
| Stage C 600 완료를 다음 개발의 선행 gate로 강제 | frozen 420/600+3 기록, pin drift/lost pair/P1 유실/미계상 비용. 사용자 전체 기능 개발 요청 | freeze/계보·평가 질문 보존. 기능 개발을 취소하지 않으며 benefit/default 승격은 별도 판정 |
| 복구된 600행+모든 P1 tar가 있어야 정정 가능 | 이미 삭제된 P1 원자료는 다른 interrupted 실행으로 복원할 수 없음 | lost/unavailable 보존. 임의 결측 대체·전체 우위 주장 금지 |
| L1-min/L1-crit는 C-skill 때문에 목적까지 폐기(Fable G2 일부) | #6/#7 원문은 clean-SHA, criteria recall, 누락 분류, kill/handoff, 하위 모델 질문 포함 | **실험 위치 v1 지시만 폐기**, v2 측정 질문/메커니즘/비교 범위 보존. gate-only L1과 full v2 done을 구별 |
| #99 수정이 uncommitted WIP뿐(두 모델 review 시점) | 검토 이후 4901bae feature/5bec86b local merge; RED2, install 3버전 각91, Rust355, receipt51 통과 | 시점 차이. 설치 수정 완료로 갱신, render 안내는 미완료. remote main/frozen 변경 주장 없음 |
| 모든 budget/cost 기능이 구현(명칭 기반) | cost.call/collect는 일부 존재하나 cost CLI/Blocked::Budget 생산 경로/worker launch 없음 | 기록·집계·launch 전 제한을 각각 추적. Unknown/null은 0 아님 |
| skill.read는 요청 offset이 없거나 파일이 작으면 full | 2acf052 interp.rs922–941: same_bytes != Some(false), 범위 부재시 파일 길이 fallback | Astra G3 채택. 반환 content digest와 충분한 실제 범위 없으면 full 금지. 진단만 수정, gate/next 권한 부여 금지 |
| #98 T6 요약만 이관하면 충분 | 원문은 B1 같은 run done+bundle 처분, B3 verify와review+개발 suite 2개, B4 tracked와untracked 포함 | 원문 모든 하위조건 #12에 복원. 기존 bundle_invalid 범주 사용, 새 abort-only 생성 금지 |
| lumi v0 mutant 부재가 모든 최신 평가기 부재 | 참고 파일은 feat/lumi-app-v0의 특정 버전. 후속 chain/신규 버전은 같은 것이 아님 | 해당 source pin에만 한정. 유료 pilot 전 해당 oracle의 validity 확인, 비공개 정답 비열람 |
| Android Bench 수치 불일치는 agentFlow 버그 | 원문 자체의 snapshot/목록/분모 불일치, 원인 미검증 | archive/reference 유지. 새 benchmark나 scorer 변경은 승인하지 않음 |
| 과거 'Fable 미사용'이 현재도 유효 | 사용자 최신 요청이 실제 Fable5.1+Astra 병렬 검토를 명시 | 이번 요청에만 적용, 역사 기록은 덮어쓰지 않음 |

## 최종 선택과 범위

A local bounded 기반을 유지한다. receipt 2 action은 완료된 기존 기능으로 재사용한다. P1 유효 브랜치 수정과 회귀 → P2 비용·예산과 안전한 task Git 최소 기반 → 실제 worker 소유권·취소·격리 → task ws/DAG/다중 CLI → P3 registry·선택/skill 이관/full-feature → P4 기존 앱의 독립 oracle·실제 host·package·마지막 사용자 Mac 순서다. 매 단계 독립 검사와 로컬 통합을 한다.

#74의 SQLite/daemon/wait/timer/signal/HA/auth/tenant/effect/restore 제안은 기존 요구/경계로 보존하며, 현재 local profile의 새 필수범위로 승격하지 않는다. 고정된 요구가 생길 때 Temporal 동일 조건 비교. 자체 분산 B는 보류. 사용자 미결 SLO/권한/배포 profile을 확정하지 않는다.

## 원자료와 외부 판정

- `raw/` 검색28/REST107 issue+PR objects(이슈28), 본문28/댓글53, 각 source hash. 과거 v1 104 inventory 미사용.
- `requirement-mapping.json`: 양 모델 요구 **419개**를 원문 구조와 하위요구 그대로 보존, 원래 이슈 링크/목적지/처분 연결. 이는 의미가 자동으로 옳다는 보장이 아니라 누락을 잡는 추적 검사다.
- `MASTER_12.md`: 몇 단계의 사용자용 checklist + 전체28 대응표/#74 R/F/REUSE지도/#105 T1–16. 원문과 댓글/PR을 삭제하지 않는다.
- `check_consolidation.py`: 검색/REST/raw/groups/model/419 mapping 대조, missing/duplicate/wrong repo/invented issue/변경된 하위요구 고장 변형 거부. semantic 판단은 이 문서와 실제 코드/실행 증거로 한다.
- 초기 실제 실행은 `t4-validation.json`의 hash/원시 로그/JUnit. 모델은 이를 실행하지 않았다. host Landlock ENOSYS는 full CI pass 아님. 후속 실제 Linux kernel guest 결과는 아래 업데이트와 별도 evidence JSON으로 구분한다.
- Felix 글은 기존 완전 source snapshot `../issue74-depth-20261104/sources/article-tool.json`의 전체 103행을 다시 읽음. 원자료/전문 방법/외부 판정기를 적용. 원문 전문을 재게시하지 않음.

통합 후 열림은 #12 하나가 목표다. 다른 15 open 항목의 닫힘은 '통합 추적, 구현 완료 아님'. 기존 closed12/댓글53/모든 PR state를 보존한다. v1 변경·코드 원격 push 없음.

실제 발행과 REST readback 완료: `publication-result.json` — open [12], closed27, 원래 댓글53+통합 안내15, #12 외 본문·제목 모두 동일, 모든 PR 상태/본문/댓글 동일. 처음에는 GitHub가 닫힌 #98을 선두에서 참조하는 B1–B4 task checkbox를 자동 완료 처리했다. 독립 readback이 로컬 원본과의 4개 차이를 잡았고, checkbox의 선두 issue ref를 제거해 전부 미완료로 되돌렸다. 최종 REST 본문은 MASTER_12.md와 바이트 동일. 이 자동 완료 변형도 checker 음성 대조에 추가했다. 초기 readback은 감사 목적으로 그대로 보존한다.

## 후속 구현 검증 업데이트 (2026-11-04 UTC)

- 최신 사용자 모델 규칙은 **기본 GPT-6.1 Sol 구현 + Opus 5.5 검토**다. Fable/Astra는 새 명시 요청 때만 호출한다. 과거에 완료한 두 모델 검토의 모델명·원문은 바꾸지 않는다. 진행하던 Astra 후속 호출은 즉시 중단했으며 다시 시작하지 않았다.
- readiness `727522e`: 실제 Linux 6.8/Landlock ABI4에서 선택 305개 중 299 pass + 도구 보완 뒤 정확한 실패 5개 pass = 304 distinct pass, 선택 real JDK/Gradle 1 skip. 전체 CI·Mac·실제 모델 효익 판정이 아니다. `integration-verification-complete.json` 참조.
- cost `8aa97bf`: FD 열거 경합 RED2→GREEN2와 81 black-box pass. host 호출이 여러 node를 걸치면 owner를 추정하지 않는다. null 결측과 known subtotal을 유지한다.
- budget `e03a26b`: Opus 5.5 후속 정적 반례를 실제 Linux의 고정 바이너리로 재현했다. 마지막 default-off envelope·stale backoff·abort hint RED3 + 정상 대조1, 기존 8aa off-mode 대조1 pass, 수정본 전체 budget42 pass/0skip. 초기 두 KeyError는 fixture 오류로 보존했고 제품 반례로 세지 않는다. `budget-bounded-red-result.json`·`budget-bounded-green-result.json` 및 이전 controlled RED/GREEN 자료 참조.
- budget의 실제 구현은 reviewer batch의 opt-in 사전 admission이다. pin된 run 상한과 AF_JOB ceiling 1회 관측을 사용한다. host 비용은 cap 밖, unknown은 admission에서 원 예약액 전액이고 측정 USD는 null이다. CLI cap은 Claude advisory/Codex none이며 실제 청구 hard cap·여러 run의 누적 job 회계·managed worker 종료를 입증하지 않는다. 살아 있는 owner/replaced-path abort의 즉시 reviewer 종료는 알려진 미보장 범위로 정본에 표시했다.
- local main `1017e8e`는 readiness·cost·budget을 로컬 병합했고 제품 tree가 테스트한 e03a와 같다. 원격 코드·PR·동결 cohort는 변경하지 않았다. 이슈 #12는 실제 완료한 좁은 capability만 체크했고 후속 worker/전체 비용 항목은 남겼다. `budget-publication.json`의 REST readback 참조.
- task Git `173b1a2`는 11 actual-Git 검사와 quota/int-CAS 고장 변형을 확보한 독립 library 후보다. 아직 main 미병합이며 Opus 검토 중이다. CLI·manifest journal·물리적 종료·OS worker 격리·통합 merge를 완료했다는 뜻이 아니다.
