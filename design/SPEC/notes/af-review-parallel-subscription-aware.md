<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 코드, 계약, 모델, git 상태를 바꾸지 않았다. 모델 호출, 네트워크, gh 호출 없음. 로그인 파일과 kit 토큰은 읽지 않았다)
baselines: agentflow-desk@bf7a25fde (main), agentFlow@7860e265 (코어, 읽기만)
target path: design/SPEC/notes/af-review-parallel-subscription-aware.md
  (작성 시점에 리더 체크아웃 쓰기가 `af hook guard-host-worktree`로 막혀 있어 스크래치패드에 썼다. 옮기는 것은 사람 또는 결속된 run이 한다)
revised: 2026-12-05 D-0·D-M 구현과 리뷰 2회차에 맞춰 §2.1의 승인 수, §5.2, §5.4, §5.6, §8 D-M의 수락 문구를 고쳤다(계약은 CONTRACTS.md 2026-12-05 변경 기록)
related: design/SPEC/notes/review-gate-rust-fable52.md (Desk 로컬 리뷰 게이트), gpui-screen-gallery-and-layout-gate.md, dark-factory-rust-loop.md (같은 날 다른 에이전트가 쓰는 중. 이 문서는 고치지 않는다)
-->

# af 리뷰 단계의 구독 상태 연동 병렬 리뷰 설계

- 표기: 표시가 없는 사실은 원문을 직접 읽어 확인한 것이다. `[추정]`은 간접 근거, `[미확인]`은 확인하지 못한 것, `[제안]`은 이 문서가 새로 정하는 것이다.
- 접두 `af:`는 코어 저장소 `agentFlow@7860e265`의 경로다. 접두가 없으면 이 저장소 `bf7a25fde`의 경로다.
- 용어. **독립 단위**: `distinct()`를 통과한 고정(pin)된 프로바이더 실행 파일 하나. 계정 수나 모델 수와 무관하다. **슬롯**: 독립 단위 하나에 배정한 리뷰어 실행 한 번. **동시 실행 수**: job 주인이 띄워 동시에 살아 있는 슬롯 실행기 수의 상한이고, run 전체에서 동시에 살아 있는 승인된 리뷰어 수의 상한이다(`CONTRACTS.md` §4.5). 슬롯 수와 다른 값이다. **독립성 바닥(floor)**: 승인으로 인정하는 데 필요한 독립 단위 수의 하한.

## 0. 결론과 성공 기준

1. 리뷰어 실행과 승인 판정은 계속 af 코어만 한다. Desk는 설정을 고르고 `af` 동사를 부르고 원장에서 나온 결과를 보여 준다. Desk에 두 번째 리뷰어 실행기를 만들지 않는다.
2. 구독이 하나뿐일 때는 **명시적 단일 리뷰 강등 모드**를 권한다(§3 D1의 (b)). 기본값은 지금과 같은 "승인 2, 서로 다른 프로바이더"이고, 사람이 프로젝트 단위로 바닥을 낮췄을 때만 승인 1로 끝난다. 원장, board, 화면에 `single`이 남는다. 이것은 계약 변경이므로 사람이 정한다.
3. 같은 프로바이더의 모델 두 개나 계정 두 개는 독립 단위 하나다. 승인 2로 세지 않는다. agy 리뷰어는 `agy-integration-tos-2026-12.md` §6의 조건(측정 R-1~R-6, 능력 표지 `afdesk/8`)이 채워진 저장소에서만 슬롯이 된다(2026-12-05 결정). 그 전에는 슬롯이 최대 2개이고 동시 실행 수 선택지는 1과 2다. 채워지면 슬롯은 최대 3개이고 선택지는 1, 2, 3이다.
4. 병렬 실행은 슬롯마다 자식 `af` 프로세스 하나가 리뷰어 하나를 감독하는 방식으로 넣는다. 결과는 모든 슬롯이 끝난 뒤 슬롯 번호 순서로 한 번에 적는다. 그래서 원장은 순차 실행과 바이트가 같다.
5. 슬롯 설정은 프로젝트 프로필의 개인 덮어쓰기(`.local.yaml`)로 전달하고, 그 파일은 새 `af review set` 동사가 쓴다. `af start`에 리뷰어 플래그를 더하지 않는다.
6. 구독 판정은 af의 실행 가능 여부와 Desk의 로그인 확인을 둘 다 통과한 것만 "쓸 수 있음"으로 본다. 화면의 판정은 안내일 뿐이고 승인의 근거는 원장의 `evidence.review`뿐이다.

성공 기준:

| # | 기준 | 확인 방법 |
|---|---|---|
| S1 | 슬롯 2개를 동시 실행 수 2로 돌린 원장이 동시 실행 수 1의 원장과 바이트가 같다(시험 시계와 씨앗 고정) | §7 T-A1 |
| S2 | 리뷰어 2개가 살아 있을 때 `af abort`를 하면 범위가 비고, 표지 이후에 `evidence.review`가 하나도 적히지 않는다 | §7 T-A3, `abort_model` |
| S3 | 인증 실패, 시간 초과, 장애로 끝난 슬롯은 어떤 설정에서도 승인으로 세지 않는다 | §7 T-A5, T-A6 |
| S4 | 바닥이 `cross_provider`인 run은 독립 단위 2개의 승인 없이는 `run.done`에 닿지 않는다(지금과 같다) | §7 T-A7 |
| S5 | 화면의 "이 run에 쓰인 리뷰어"는 설정이 아니라 board(원장)에서 온다 | §7 T-D5 |
| S6 | 유료 모델 호출 시험 0건 | 모든 시험이 가짜 프로바이더 실행 파일을 쓴다 |

## 1. 구독 상황별 동작 표

"기본"은 사람이 아무것도 고르지 않았을 때의 동작이다. "쓸 수 있는 프로바이더"의 판정은 §6.1이다. 표의 승인 수는 독립 단위 기준이다.

| 상황 | 기본 동시 실행 수 | 필요한 승인 | 슬롯 배정 | 원장에 남는 것 | 화면 | 계약 변경 |
|---|---|---|---|---|---|---|
| **A. 쓸 수 있는 리뷰어 0** (로그인 없음, 전부 꺼짐, pin 없음, 샌드박스 없음) | 해당 없음 | 2 (닿을 수 없다) | 없음 | 리뷰 단계에서 `evidence.review{verdict: unavailable, reviewer: "unavailable:no_reviewer"}`(샌드박스가 없으면 `…:no_sandbox_backend`)가 필요한 수만큼. 결정은 `blocked(review_unavailable)` (지금 그대로, `af:crates/af-cli/src/review.rs:1540-1560`) | 시작 전 경고 "리뷰어가 없어 완료할 수 없습니다"와 로그인/설치 안내. 기본 버튼은 안내, 보조 버튼 "그래도 시작"(리뷰에서 멈추고, 로그인 뒤 `af continue`로 이어진다) | 없음 |
| **B. 프로바이더 1, 계정 1** (예: claude만) | 1 | 기본 2 → 닿을 수 없다. 사람이 바닥을 `single`로 낮추면 1 | 1개 (그 프로바이더) | 기본: `…:pool_below_min` 2건과 `blocked(review_unavailable)`. 강등: genesis에 `review_floor: "single"`, `evidence.review{approve}` 1건, board `independence: "single"` | 기본: "교차 리뷰에는 구독 2개가 필요합니다"와 두 갈래(구독 추가 / 단일 리뷰 허용). 강등 뒤: 리뷰 단계와 run 카드에 "단일 리뷰" 표지가 계속 보인다 | **있음** (H1) |
| **C. 프로바이더 1, 계정 여러 개** (예: claude 계정 2개) | 1 | B와 같다 | 1개. 계정은 슬롯 단위로 고르지 않는다 | B와 같다 | B와 같고 "같은 프로바이더의 계정은 독립 리뷰로 세지 않습니다" 한 줄 | 없음 (B의 H1만) |
| **D. 프로바이더 2** (claude + codex) | 2 | 2 | claude 1, codex 1 (pool 순서) | `evidence.review` 2건(슬롯 번호 순), `cost.call{kind: reviewer}` 2건. board `independence: "cross_provider"` | 슬롯 카드 2장(프로바이더 고정, 모델/강도 선택), 동시 실행 수 [1][2] | 병렬 실행만 (H3) |
| **E. 프로바이더 2, 하나가 agy** | 1 | B와 같다 | 1개 (claude 또는 codex) | B와 같다 | B와 같고 "agy는 af 리뷰어로 쓸 수 없습니다" 한 줄 | 없음 (B의 H1만) |
| **F. 프로바이더 3** (claude + codex + agy) | 2 | 2 | D와 같다. agy 슬롯 없음 | D와 같다 | D와 같다. 동시 실행 수 3은 보이지 않는다 | 없음. agy 리뷰어는 별도 에픽 (H5) |
| **G. 리뷰 도중 한 슬롯이 로그아웃, 만료, 인증 실패** | 변하지 않는다 | run이 시작할 때 고정한 바닥 그대로 | 변하지 않는다. 다른 리뷰어가 대신 서지 않는다 | 그 슬롯은 `evidence.review{verdict: unavailable}`. 승인이 아니다. 바닥이 `cross_provider`면 한 번 재시도(`review`) 뒤 `blocked(review_unavailable)` (`af:crates/af-core/src/next.rs:2269-2273`). 바닥이 `single`이고 다른 슬롯이 승인했으면 승인으로 끝나고 `independence: "single"` | 슬롯 카드에 "인증 실패"와 다시 로그인 안내. 자동 강등 없음 | 없음 |
| **H. 리뷰 도중 한 슬롯이 사용량 한도나 장애** | 변하지 않는다 | 위와 같다 | 위와 같다 | 시도를 소모하지 않는 장애면 `provider.error`만 남고 그 슬롯의 `evidence.review`는 없다. 결정은 `blocked(provider_unavailable{retry_after})`이고 board의 `waiting.kind`는 `provider_backoff` | "한도 대기 중"과 남은 시간. 사람이 할 일 없음 | 없음 |
| **I. run 사이에 구독 수가 줄었다** (저장은 2 슬롯, 지금은 1) | 저장값을 조용히 바꾸지 않는다 | 저장값 그대로 | 저장값 그대로 | 시작 전에는 아무것도 적지 않는다 | 시작 전 점검이 차이를 보여 주고 세 갈래를 낸다: 다시 로그인 / (프로젝트 바닥이 `single`일 때만) 슬롯을 1개로 줄여 저장 / 그대로 시작(리뷰에서 멈춘다) | 없음 |
| **J. run 사이에 구독 수가 늘었다** (저장은 1 슬롯, 지금은 2) | 저장값 그대로 | 저장값 그대로 | 저장값 그대로 | 없음 | "교차 리뷰를 켤 수 있습니다" 제안 한 줄. 누르면 슬롯 2, 동시 실행 수 2로 저장 | 없음 |

2026-12-05 갱신: E, F 행의 agy 제외는 `afdesk/8`이 없는 저장소에만 해당한다. `afdesk/8`이 있으면 E는 독립 단위 2(D와 같다), F는 독립 단위 3이다(`agy-integration-tos-2026-12.md` §4.4).

라운드 계산(REVIEW.md §1, `af` 정책 `review_rounds_max`): 같은 head를 본 병렬 리뷰어 N명은 **1라운드**다. G와 H의 재시도는 판정이 없으므로 라운드가 아니다(코어 주석 "An unusable verdict is retried once without consuming a round"). 라운드는 `request-changes`가 하나라도 나와 재작업으로 돌아갈 때만 하나 쓴다. Desk의 `MAX_REVIEW_ROUNDS = 3`(`server-rs/crates/af-review-gate/src/rounds.rs:14`)과 같은 셈법이다.

## 2. 확인한 현재 상태

### 2.1 af / Desk / 빈 곳

| 주제 | af 코어 | Desk | 빈 곳 |
|---|---|---|---|
| 리뷰어 풀 | 실행기가 있는 프로바이더는 `claude`, `codex`뿐(`af:crates/af-review/src/launch.rs:17`). `pool()`은 프로바이더당 1명이고 선언은 풀을 좁히기만 한다(`launch.rs:114-131`). 프로필 스키마도 `provider`를 두 값으로 닫는다(`af:crates/af-decl/src/profile.rs:505-510`) | 단계별 재정의는 (provider, model, effort) 한 벌(`experiments/desk-gpui/crates/desk-gpui/src/features/workflows/af_workflow_codec.rs:63-70`). `agy`는 `af_coding_delegation: false`(`server-rs/crates/af-desk-server/src/providers/agy.rs:103`) | 리뷰어별 설정을 담을 자료 구조가 Desk에 없다 |
| 독립성 | `distinct()`가 경로, (dev, inode), sha256 중 하나라도 같으면 같은 리뷰어로 버린다(`af:crates/af-cli/src/review.rs:421-445`). 정본은 "reviewer id = provider 이름, 독립성 = 서로 다른 provider CLI"(`af:docs/design/agent-flow-v2-design.md:1622`) | 해당 없음 | 계정이나 모델이 달라도 독립 단위는 늘지 않는다 |
| 승인 수 | 세 곳이 `.max(2)`로 2 미만을 무시한다: `review.rs:756`, `af:crates/af-core/src/next.rs:749`, `next.rs:2217`. `done_step`도 `approvals.len() < 2`로 따로 막는다(`next.rs:2400`). 시작 출력과 `doctor`의 문구는 "of 2 required"다(`af:crates/af-cli/src/start.rs:5172-5207`, `af:crates/af-cli/src/doctor.rs:758-776`). 바꿀 곳의 전부는 `CONTRACTS.md` §15.2 "바닥을 읽는 곳". 그래프 등록은 `min_approvals < 2`를 V10으로 거부한다(`af:crates/af-core/src/graph.rs:1918`). `next()`는 승인을 `reviewer` 문자열별 최신 판정으로 센다(`next.rs:2218-2255`) | GPUI는 2..5로 묶고(`af_workflow_modal.rs:1184`), Web은 1..5를 허용한다(`app/apps/web/src/components/af/af-workflow-dialog.tsx:1290`) | Web의 1은 `composition_invalid`로 거부되고, 3..5는 풀이 최대 2라 언제나 `pool_below_min`이다. 두 화면 모두 닿을 수 없는 값을 고르게 한다 |
| 실행 순서 | 순차(`review.rs:2027`). 주석: 감독자는 프로세스당 명령 하나만 감독한다(`af:crates/af-sandbox/src/supervise.rs:17-18`). 결과는 루프가 끝난 뒤 run lock 아래에서 한 번에 적는다(`review.rs:2632-2660`) | 해당 없음 | 병렬 실행이 없다 |
| 슬롯 격리 | 슬롯마다 `scratch-<provider>`, `home-<provider>`, `ctl/reviewer-<provider>`, 잎 `review-<seq>-<n>`(`review.rs:2053-2054, 2121-2123, 2178`). `ReviewerPaths`(`af:crates/af-sandbox/src/profile.rs:114-118`) | 해당 없음 | 경로 이름이 프로바이더 이름이라 같은 프로바이더 2 슬롯은 충돌한다 |
| 리뷰어 인증 | 격리된 HOME에서 돈다. claude는 환경 변수 셋(`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`) 또는 호스트가 관리하는 세션만 건네받는다(`af:crates/af-review/src/launch.rs:580-593`, `review.rs:141-166`). codex는 환경 변수 또는 그 job에만 복사한 로그인(`review.rs:267-283`). 인증 실패는 표시용 분류일 뿐 사실은 `unavailable`이다(`launch.rs:631-634`) | 로그인 확인은 CLI 상태 명령(`server-rs/crates/af-desk-server/src/setup_status.rs`, 캐시 300초 `:18`). agy는 세션으로 미룬다(`logged_in: None`, `:936`) | Desk의 "claude 로그인됨"이 "af의 claude 리뷰어가 인증된다"를 뜻하지 않는다(§9 R1) |
| 설정 전달 | `af start`는 `--model reviewer=…`, `--effort reviewer=…`를 거부하고 프로필을 안내한다(`af:crates/af-cli/src/start.rs:2436-2440, 2497-2501`). 프로필 `execution.reviewers[]`(`profile.rs:486-510`)는 지원한다. 개인 덮어쓰기 `.agent-flow/profiles/<id>.local.yaml`에서 `execution`과 `review`를 바꿀 수 있고 목록은 통째로 바뀐다(`profile.rs:13, 107-116`, `af:crates/af-cli/src/decl.rs:765-772`). 리뷰는 고정된 첫 스택의 프로필만 읽는다(`review.rs:719-741`) | `af start` 인자는 워커용만 만든다(`server-rs/crates/af-desk-server/src/features/af_cli/cli.rs:710-752`) | Desk에서 리뷰어 설정을 af로 보내는 길이 없다 |
| 가용성 조회 | `af start`의 `W-REVIEW` 배너와 `reviewers{available, required, pool, backend}`(`start.rs:5167-5233`), `af doctor`의 `host.reviewers`(`af:crates/af-cli/src/doctor.rs:751-776`) | kit pin은 `kit.json`에서 읽는다(`features/af_cli/compositions.rs:588-598`) | 시작 전에 기계가 읽을 리뷰어 가용성 출력이 없다 |
| 결과 표시 | `evidence.review{reviewer, verdict, …}`, `cost.call{kind: reviewer, model_requested, model_observed, effort}`(`review.rs:2428-2499`) | 투영 DB는 `af status --board`의 스냅숏으로만 채운다(`design/SPEC/CONTRACTS.md` §9, §10). `af-board/1`에 리뷰어 필드가 없다(§19) | 실제로 쓰인 리뷰어를 화면이 읽을 길이 없다 |
| 시험 지점 | `review.before_launch`, `review.between_slots`, `review.collected`(`af:crates/af-cli/src/seams.rs:50-52`) | 해당 없음 | 병렬에서 "슬롯 사이"의 뜻이 정해지지 않았다 |

### 2.2 선행 분석과 입력안을 바로잡은 것

| 주장 | 확인 결과 |
|---|---|
| 선행 분석: 승인 하한은 `review.rs:1546-1553`에 있다 | 그 범위는 풀이 모자랄 때 아무도 띄우지 않는 블록이다. 하한은 `review.rs:756`과 `next.rs:749, 2217`, 등록 거부는 `graph.rs:1918`이다 |
| 선행 분석: 구독 1개면 승인 1로 설정하면 된다 | 설정 변경이 아니다. V10, `.max(2)` 세 곳, 정본의 `done` 전제("독립 reviewer 2+", `agent-flow-v2-design.md:166, 458`)를 바꾸는 계약 변경이다 |
| 선행 분석: 구독 1개에서 같은 프로바이더의 다른 모델 2 슬롯 | `pool()`, `distinct()`, `next()`의 승인 셈, 슬롯 경로 네 곳이 모두 프로바이더 이름을 리뷰어의 정체로 쓴다. 지금은 2건을 적어도 승인 1로 세어진다 |
| 입력안(다른 창): agy 리뷰어 슬롯, 동시 실행 수 1..3 | af에 agy 실행기도 프로필 값도 없다. Desk는 agy 로그인 여부조차 미리 확인하지 못한다 |
| 입력안: 리뷰어 모델을 `af` 호출 인자로 넘긴다 | `af start`가 명시적으로 거부한다. 지원 경로는 프로필뿐이다 |
| 입력안: `parallelCount`가 슬롯 수이자 동시 실행 수 | 둘은 다른 값이다. 슬롯 수는 독립 단위 수가 정하고, 동시 실행 수는 그 이하에서 고른다 |
| 입력안: 슬롯마다 `accountId` | af는 Desk의 계정 표를 모른다. 리뷰어 인증은 `af continue`가 도는 환경에서만 온다 |
| 입력안: 구독 원천은 `/api/providers` + `/api/provider-accounts` + `settings.providers.disabled` | 이 셋은 Desk 세션용 설정이다. af 리뷰어가 뜰 수 있는지는 말해 주지 않는다(§6.1) |

## 3. 결정과 대안 비교

### D1. 구독이 하나일 때

| 안 | 닿는 범위 | 장점 | 단점 |
|---|---|---|---|
| (a) 막고 구독 추가를 안내 (지금 동작) | 없음 | 독립성 주장이 그대로다. 코어 변경 0 | 구독이 하나인 사용자는 어떤 워크플로도 `run.done`에 닿지 못한다. 작업 단계의 비용을 다 쓴 뒤 리뷰에서 멈춘다 |
| **(b) 단일 리뷰 강등 모드 (권고)** | `next.rs` 2곳, `review.rs` 2곳, 시작/doctor 문구, 제어 원장 필드 1개, genesis 필드 1개, board 필드 | 일어난 일을 그대로 적는다. 승인 1은 `single`로만 기록되고 교차 리뷰와 섞이지 않는다. 그래프와 V10은 그대로라 내장 그래프의 digest가 변하지 않는다 | 제품이 주장하는 방어(서로 다른 실행 파일의 교차 검증) 없이 끝나는 run이 생긴다. 회귀 원장 #25·#28·#30의 전제를 조건부로 바꾼다 |
| (c) 같은 프로바이더, 다른 모델 2 슬롯으로 승인 2 | (b)의 범위에 더해 `pool()`, `distinct()`, 리뷰어 id, 슬롯 경로, 프로필 스키마 | 사람이 낮추는 동작 없이 2건의 판정을 얻는다. 모델이 다르면 놓치는 곳이 조금 다를 수 있다 `[추정]` | 같은 실행 파일, 같은 공급자, 같은 계정이다. 실행 파일의 결함이나 공급자 공통의 맹점을 둘 다 그대로 통과시킨다. 그런데도 원장에는 "승인 2"로 남아 교차 리뷰와 구별되지 않는다. 한 계정의 한도를 두 배로 쓴다 |

권고는 (b)다. 이유는 셋이다. 첫째, (c)는 약해진 독립성을 승인 수 뒤에 숨긴다. 둘째, (b)는 코어의 정체 규칙("리뷰어 = 프로바이더 실행 파일")을 건드리지 않는다. 셋째, (a)만으로는 구독 하나인 사용자에게 제품이 동작하지 않는다.

(b)의 세부 `[제안]`:

- 바닥은 사람 전용 동사로만 낮춘다: `af project set --review-floor single|cross_provider`. 전체 제어 원장의 `project.config`에 `review_floor`를 더한다. 프로필 키로 두지 않는 이유는 프로필이 체크아웃 안의 파일이라 워커가 고친 것이 병합되면 다음 run의 완료 전제가 사람 동사 없이 낮아지기 때문이다.
- `af start`가 genesis에 그 시점의 바닥을 고정한다. 실행 중인 run은 바닥이 바뀌어도 영향받지 않는다(같은 원장과 정책이면 같은 결정, INV-2).
- 필요한 승인 수 = 바닥이 `single`이면 1, 아니면 `max(min_approvals, 2)`. 승인은 지금처럼 `reviewer`별로 센다. `request-changes`가 하나라도 있으면 바닥과 무관하게 재작업이다.
- 바닥은 하한이다. 바닥이 `single`이어도 독립 단위가 2개면 둘 다 띄운다. 둘 다 승인하면 `cross_provider`로, 하나만 승인하고 하나가 `unavailable`이면 `single`로 표시한다. 달성한 독립성은 새 레코드 없이 채택된 승인 사실에서 계산한다.
- 그래프의 `min_approvals`와 V10은 그대로 둔다.
- 같은 프로바이더의 둘째 모델을 "거부권만 있는 보조 슬롯"(승인 수에 넣지 않고 `request-changes`만 반영)으로 더하는 것은 뒤로 미룬다. 리뷰어 id와 슬롯 경로를 슬롯 번호 기준으로 바꿔야 하고, 효과를 잰 자료가 없다.

### D2. agy 리뷰어

범위 밖이다. 들이려면 넷이 먼저 있어야 한다: 훅과 세션 저장을 끄는 격리 플래그 `[미확인: agy CLI에 있는지]`, 격리된 HOME에 인증을 건네는 방법, 판정 줄과 장애/인증 분류 규칙, `af install --toolchain agy=`의 pin. 이것은 `--provider`를 2종으로 고정한 결정(`CONTRACTS.md` §3.4, ADR-0002 C-2)과 ADR-0013의 어댑터 경계를 건드리므로 별도 에픽으로 둔다. 그때까지 화면은 동시 실행 수 3을 내지 않는다.

**2026-12-05 갱신:** 이 절은 `agy-integration-tos-2026-12.md` §6으로 대체됐다. 네 선행 조건의 닫는 방법과 측정은 그 문서에 있다.

### D3. 병렬 실행의 상한을 어디에 두는가

| 안 | 장점 | 단점 |
|---|---|---|
| 그래프 노드 인자 | 워크플로마다 다르게 줄 수 있다 | 그래프 digest와 V 목록이 바뀐다. 기계마다 다른 값(구독 상태)을 팀이 공유하는 그래프에 넣게 된다 |
| **고정된 프로필의 `review.max_parallel` (권고)** | `af start`가 한 번 읽어 고정한다. `.local.yaml`이 이미 기계별 값을 위한 층이다. 앱과 터미널이 같은 파일을 읽는다 | 프로필 스키마에 키 하나가 는다. 모르는 키는 오류라 kit 능력 표지가 필요하다 |
| `af continue`의 플래그 | 구현이 가장 작다 | 고정되지 않는다. 부르는 쪽마다 값이 달라져 같은 조작의 결과가 달라진다(IMPLEMENTER-GUIDE §5의 10) |

기본값은 1이다. 값이 없는 기존 run과 기존 시험은 한 바이트도 달라지지 않는다. 이 값은 속도를 위한 것이고 판정에 쓰이지 않는다(§5.3의 성질 P-ORDER).

### D4. Desk에서 af로 슬롯 설정을 보내는 길

| 안 | 장점 | 단점 |
|---|---|---|
| Desk가 `.local.yaml`을 직접 쓴다 | 모델과 강도는 af 변경 없이 오늘 된다 | Desk가 af 선언의 형식, 병합 규칙, "어느 프로필 id인가"(리뷰는 첫 스택의 프로필만 읽는다)를 다시 구현한다. 사람이 손으로 고친 파일을 덮을 수 있다 |
| **새 동사 `af review set`이 `.local.yaml`을 쓴다 (권고)** | 쓰는 주체가 af 하나다. 프로필 id 해석, 엄격한 검사, 원자적 쓰기가 한 곳에 있다. 터미널 사용자도 같은 명령을 쓴다. `af stack set`, `af skill attach`와 같은 모양이다 | af 슬라이스가 Desk 화면보다 먼저 필요하다 |
| `af start --reviewer …` 플래그 | 워크플로별, run별로 다르게 줄 수 있고 `start_args`에 남는다 | af가 일부러 거부한 길이다(#282: 리뷰어는 프로젝트 선언). 앱에서 시작한 run과 터미널에서 시작한 run의 리뷰어가 달라진다 |

결과로 설정의 범위는 **프로젝트**다. 워크플로 편집 창의 리뷰 단계에서 고치더라도 "이 프로젝트의 모든 워크플로에 적용"이라고 적는다. `af.workflowDefaults[...].steps[review]`에는 리뷰어를 저장하지 않는다. 선언 파일은 원장이나 상태 파일이 아니고, 상태가 바뀌는 것은 `af start`가 그것을 고정할 때다.

### D5. 구독 판정의 원천

§6.1. 요약: af가 답하는 것(고정, 실행기, 샌드박스, 인증 수단의 존재)과 Desk가 답하는 것(로그인 상태, 사용자가 끈 프로바이더)을 모두 통과해야 "쓸 수 있음"이다. `provider_accounts`는 Desk 세션과 봇의 계정 표이고 af 리뷰어의 원천이 아니다.

### D6. Desk 로컬 리뷰 게이트(`af-review-gate`)와의 관계

둘은 합치지 않는다. `af-review-gate`는 이 저장소의 자체 개발과 PR 리뷰 제출을 판정하는 순수 크레이트다(REVIEW.md §3). af 리뷰 노드는 사용자 프로젝트 run의 완료 전제다. 맞추는 것은 셋뿐이다.

- 리뷰어의 정체를 같은 낱말로 적는다: `provider`, `model`(REVIEW.md §3의 `reviewer`).
- 라운드 셈이 같다(§1 끝).
- 단일 리뷰로 끝난 변경은 자동 병합 자격의 근거가 되지 않는다는 원칙 `[제안]`. 이것은 지금 다른 작업이 `af-review-gate`에 넣고 있는 위험 단계와 병합 자격(5~8단계, 미커밋이라 읽지 않았다 `[미확인]`)이 끝난 뒤, 입력 하나(`review_independence`)를 더하는 후속 이슈로만 다룬다. 이 설계의 슬라이스는 `server-rs/crates/af-review-gate/`의 파일을 고치지 않는다.

## 4. 계약 영향 — 사람 결정 필요

AGENTS.md 3항과 IMPLEMENTER-GUIDE §5의 3·4·5에 걸린다. 아래는 승인 전에는 구현하지 않는다.

| # | 바뀌는 곳 | 제안 문구 | 영향 |
|---|---|---|---|
| H1 | 정본 `af:docs/design/agent-flow-v2-design.md` §9의 `done` 전제(`:166`, `:458`), §16.2 pool(`:1623`). Desk `CONTRACTS.md` §15.2 `project.config`, §16.3 | "`done`에는 독립 reviewer 2+의 approve가 필요하다. 단, 그 run의 genesis가 `review_floor: single`을 고정했으면 독립 reviewer 1의 approve로 충분하다. 이 값은 `af project set --review-floor`(사람만)가 적은 `project.config.review_floor`에서만 오고, 없으면 `cross_provider`다. V10(`min_approvals < 2` 거부)은 그대로다." | 회귀 원장 #25·#28·#30의 전제가 조건부가 된다. D1의 (a)/(b)/(c) 중 고르는 결정이다 |
| H2 | `CONTRACTS.md` §19 `af-board/1` | run 행에 `"review": {"floor", "required", "max_parallel", "independence", "slots": [{"reviewer", "model_requested", "model_observed", "effort", "verdict", "seq"}]}`. 전부 원장에서 계산한다. 리뷰 노드가 없는 run은 `null` | 더하기만 한다. 화면은 이 필드만 읽는다 |
| H3 | `CONTRACTS.md` §4.5(감독자), §13(장애점 이름). 정본 §16.2 | "리뷰 job의 주인은 슬롯마다 자식 `af`(슬롯 실행기)를 띄울 수 있다. 슬롯 실행기는 §4.5의 감독자 규칙을 그대로 지키고 원장에 쓰지 않는다. 동시에 살아 있는 슬롯 실행기는 고정된 프로필의 `review.max_parallel`(없으면 1) 이하다. 사실은 모든 슬롯이 끝난 뒤 슬롯 번호 순으로 한 번에 적는다." 장애점 `review.all_launched` 추가, `review.between_slots`의 뜻 일반화(§5.5) | 중단 절차의 순서는 바꾸지 않는다. 모델에 성질을 먼저 더한다(§5.4). FU-D2에서 계약은 이 한도를 "job 주인이 띄워 살아 있는 실행기"와 "run 전체에서 동시에 살아 있는 승인된 리뷰어"로 나눠 적고, run에 리뷰 job 주인을 하나로 했다(`review-job` 소유, `CONTRACTS.md` §4.5) |
| H4 | `CONTRACTS.md` §16.3(동사), §14·§25.4(능력 표지) | `af review show --json`(읽기 전용), `af review set`(선언 쓰기), `af project set --review-floor`. 능력 표지 `afdesk/6`. relay 대상에 없으면 78 `kit_too_old` | 새 동사 둘과 표지 하나 |
| H5 | `agy-integration-tos-2026-12.md` §10의 K3b, K7, K11 | **2026-12-05 번복.** agy 리뷰어를 조건부로 넣는다: ACP 런처, OS 샌드박스의 리뷰어 프로필, 호출자 HOME 예외. 측정 R-1~R-6이 통과하고 kit에 `afdesk/8`이 있는 저장소에서만 풀에 든다. 그 전에는 풀 밖이다 | 동시 실행 수 선택지는 `afdesk/8` 전에는 1, 2. 뒤에는 1, 2, 3 |
| H6 | 없음(범위 확정) | 같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다. 보조 슬롯은 뒤로 미룬다 | 구독 1개의 선택지는 (a) 또는 (b)뿐 |
| H7 | 없음(Desk 기본값) | 독립 단위가 2개면 Desk는 동시 실행 수 2를 기본으로 권한다. af의 기본은 1로 둔다 | 두 프로바이더의 한도를 동시에 쓴다 |
| H8 | 없음(Desk 동작) | 쓸 수 있는 리뷰어가 0이어도 "그래도 시작"을 허용한다(af는 시작을 막지 않는다, `start.rs:5167-5168`) | 막는 쪽을 고르면 로그인 전에 작업 단계를 미리 돌릴 수 없다 |
| H9 | 없음(검증 방법) | 실제 프로바이더로 병렬 리뷰를 한 번 돌려 보는 확인은 사람이 터미널에서 한다. 시험과 CI에는 넣지 않는다 | 유료 호출 2회 정도. IMPLEMENTER-GUIDE §5의 8 |

`CONTRACTS.md` §3.4(`af start`)와 §6.2·§6.4(중단 순서)는 바꾸지 않는다. `review-*` 잎은 이미 조정의 대상이다(§6.1 표).

## 5. af 코어 설계

### 5.1 슬롯과 필요한 승인 수

```
units     = distinct(pinned) ∩ 실행기 ∩ 프로필 선언 ∩ 샌드박스      # 지금의 available()
slots     = units (프로바이더당 1, pool 순서: claude, codex)
required  = 1 if 고정된 floor == single else max(node.min_approvals, 2)
launch    = len(slots) >= required 일 때만. 아니면 지금처럼 required건의 unavailable 사실
```

바닥이 `single`이고 독립 단위가 0이면 `unavailable:no_reviewer` 1건이다. `start`의 배너와 `doctor`의 "of 2 required" 문구는 `required`를 읽게 바꾼다(`start.rs:5171-5210`, `doctor.rs:776`).

### 5.2 슬롯 실행기

지금 루프 몸통(`review.rs:2027-2535`)을 숨은 내부 명령 `af review-slot --job <dir> --slot <n>`으로 옮긴다 `[제안]`. 프로세스 안에서 스레드로 나누지 않는 이유는 감독자의 전제("감독하는 프로세스에 다른 자식이 없다", `supervise.rs:17-18`)와 "fork는 주 스레드에서"(`CONTRACTS.md` §4.5)를 그대로 지키기 위해서다. 감독자를 여러 자식용으로 고치는 것은 Class A 코드의 큰 수술이다.

| 단계 | 누가 | 하는 일 |
|---|---|---|
| 1 | job 주인(`af continue`) | 지금과 같다: run lock 아래에서 풀 계산, 예산 승인, 슬롯마다 `call_id`와 `cost.call{status: incomplete}` 선기록, 체크아웃과 프롬프트 준비 |
| 2 | job 주인 | run에 하나다(`review-job` 소유. 워커 잎 안의 `af continue`는 리뷰어를 띄우지 않는다). 슬롯 번호 순으로, 자기가 띄워 살아 있는 실행기가 `max_parallel` 미만이고 실패한 슬롯이 없을 때 다음 슬롯 실행기를 띄운다. 띄우기 전마다 중단 표지와 job 소유(`owns_job`)를 다시 본다 |
| 3 | 슬롯 실행기 | 잎 `review-<seq>-<n>`에 가입(run lock 아래의 게이트 검사는 지금 그대로) → 리뷰어 하나를 샌드박스에서 감독 → 유출 검사, 판정, 장애 분류 → `review-<seq>/slot-<n>/collected.json`을 원자적 rename으로 쓴다. 원장에 쓰지 않는다 |
| 4 | job 주인 | 모든 실행기가 끝나기를 기다린다. 하나라도 `refused`, 인터럽트, 잎 정리 실패면 지금의 규칙대로 아무 사실도 채택하지 않는다 |
| 5 | job 주인 | run lock을 잡고 표지를 다시 본 뒤, **슬롯 번호 순으로** `provider.error`, `evidence.review`, `cost.call`을 적는다(지금의 `review.rs:2632-2660`과 같은 순서) |

- 격리: 슬롯의 scratch, home, pid 파일, 잎, 영수증은 지금 이름 그대로다. 프로바이더당 슬롯이 하나라 충돌이 없다.
- 리뷰어 출력의 원문은 슬롯 실행기 밖으로 나가지 않는다. `collected.json`에는 유출 검사를 지난 결과만 들어간다. 호스트 세션 토큰은 지금처럼 메모리에만 둔다.
- 슬롯 실행기에는 `PR_SET_PDEATHSIG(SIGTERM)`를 건다. 즉시 종료가 아니다. job 주인이 죽어도 실행기는 자기 잎을 정리한 뒤 끝나고, 그 사이에 게이트를 지날 수 있다. 이 창에서 리뷰어가 겹치지 않게 하는 것은 run 단위 `review-job` 소유와 슬롯 게이트 2단계의 소유 확인이다. 게이트 4단계의 같은 프로바이더 `review-*` 잎 검사가 한 번 더 막는다(프로바이더는 잎 영수증의 `provider`로 가리고, 알 수 없으면 같은 것으로 본다. `CONTRACTS.md` §4.4, §4.5). 남은 것은 잎과 조정이 끝낸다.
- 워커 잎 안에서 불린 `af continue`는 리뷰어를 띄우지 않는다. 결정이 리뷰면 2(`forbidden_in_leaf`)로 끝난다(`CONTRACTS.md` §4.5). 까닭과 대안은 §5.4의 "워커 잎 안의 리뷰".
- 한 슬롯이 일찍 `request-changes`를 내도 다른 슬롯을 끝내지 않는다. 지금도 순차 루프는 끝까지 돈다. 재작업에 두 리뷰의 지적을 모두 넘기기 위해서다.
- `max_parallel = 1`이면 첫 슬라이스에서는 지금의 프로세스 안 루프를 그대로 쓴다. 병렬 경로가 안정된 뒤 순차도 슬롯 실행기로 옮기고 옛 루프를 지운다(§8 A6).

### 5.3 성질

| 이름 | 성질 |
|---|---|
| P-ORDER | 같은 리뷰어 출력이면 `max_parallel`이 1이든 2든, 어느 슬롯이 먼저 끝나든 원장에 적히는 레코드의 종류, 순서, 내용이 같다 |
| P-ALL | 한 job의 사실은 띄운 슬롯 전부가 수거됐을 때만 채택한다. 일부만 채택하는 일은 없다 |
| P-NOFAKE | `unavailable`, 인증 실패, 시간 초과, 유출, 장애는 승인으로 세지 않는다. 띄우지 못한 슬롯을 다른 리뷰어가 대신하지 않는다 |
| P-FLOOR | 필요한 승인 수는 genesis에 고정된 바닥과 그래프에서만 나온다. 실행 중의 구독 상태로 낮아지지 않는다 |

### 5.4 중단 — `abort_model`에 먼저 더할 것

중단의 순서는 바꾸지 않는다. `af abort`는 표지를 공개하고 범위를 끝내며, `review-*` 잎과 control 잎(job 주인과 슬롯 실행기가 든다)은 이미 그 대상이다. 바뀌는 것은 "살아 있는 리뷰어가 동시에 둘"이고 "가입이 둘"이라는 점이다. 그래서 코드보다 먼저 `design/model/src/bin/abort_model.rs`에 리뷰어 슬롯 둘을 더했다. 처음에는 모델 1(`State1`)에 넣으려 했으나, 넓힌 상태가 설정 하나에 2,216만 상태·10.3 GB여서 따로 둔 모델 15로 옮겼다(근거와 모델 1에 남긴 경로는 `design/model/README.md`).

- 상태: job 주인 둘(A는 범위 밖, B는 범위 밖이거나 워커 잎 안. 워커 잎 안의 B는 설계에서 리뷰어를 띄우지 않고, 변이에서 띄우면 B가 죽은 뒤 그 리뷰어의 손자가 워커 잎에 남는다), 주인마다 슬롯 실행기 둘(`x_k`: 게이트 전, 가입 중, 리뷰어 살아 있음, `collected.json` 씀, 거부, 수거됨)과 고아 실행기(슬롯마다 하나, 새 소유에 밀렸는지 표시), 감독자가 죽고 리뷰어만 남은 `review-*` 잎(프로바이더마다 하나), `adopt ∈ {0, 1}`. 구성원은 job 주인, 살아 있는 실행기, 고아, 남은 리뷰어다. 주인 칸 하나는 그 고아가 남은 동안 다시 쓰지 않는다(다른 칸이 새 주인을 맡는다).
- 검사할 성질:
  - **I11 (표지 뒤 가입 없음)**: `intent == 1`이거나 run이 일시정지/중단인 상태에서 `rv_k`가 "가입 중"에서 "살아 있음"으로 가는 전이가 없다. 슬롯마다 따로 본다.
  - **I12 (전부 아니면 없음)**: `adopt`가 1이 되는 전이는 `intent == 0`이고 모든 슬롯이 "수거됨"일 때만 있다.
  - **L1e 확장**: `intent == 1`인 끝 상태에 살아 있는 리뷰어 구성원이 없다(기존 `L1e`의 `mem`에 포함).
  - **I13 (한 프로바이더에 리뷰어 하나)**: 같은 프로바이더의 리뷰 잎이 살아 있는 동안 다른 리뷰어가 그 프로바이더로 가입하지 않는다(이전 job의 고아 실행기 포함).
  - **I14 (동시 리뷰어 한도)**: run 전체에서 동시에 살아 있는 승인된 리뷰어 수는 `review.max_parallel` 이하다(겹친 `af continue` 둘, 워커 잎 안에 살아남은 리뷰어, 고아 실행기, 감독자가 죽은 잎에 남은 리뷰어 포함).
- 변이(끄면 반례가 나와야 한다): 둘째 슬롯의 게이트 재확인 끄기(I11), 일부 수거 채택 허용(I12), 채택 직전의 표지 재확인 끄기(I12), 그리고 `max_parallel` 1에서 I14가 나오는 일곱: run의 `review-job` 소유 끄기, 소유를 잡을 때 감독자가 산 이전 리뷰 잎을 보지 않기, 감독자가 죽은 리뷰 잎을 비우지 않기, 슬롯 게이트 2단계의 소유 확인 끄기, 실패한 슬롯이 있어도 남은 슬롯 띄우기, 워커 잎 안의 `af continue`가 리뷰어를 띄우고 소유도 적지 않기, 워커 잎 안의 `af continue`가 소유를 적고 리뷰어를 띄우기(뒤의 둘은 I13도 나온다).
- 겹침(꺼도 반례가 없어야 한다): job 주인이 띄우기 전에 표지를 보지 않음(게이트가 덮는다), 슬롯 실행기의 `PDEATHSIG` 끄기(run 소유와 2단계 소유 확인이 덮는다), 게이트 4단계의 같은 프로바이더 잎 검사 끄기(run 소유와 2단계 소유 확인이 덮는다. 1회차까지는 I13 변이였다). 처음 안의 "PDEATHSIG 끄기 변이"는 PDEATHSIG가 즉시 종료가 아니어서 겹침으로 옮겼다.
- 수락: `cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model`이 0으로 끝나고, 모델 15의 네 설계(`max_parallel` 2, 1, 그리고 B가 워커 잎 안일 때의 2, 1)가 반례 0이며 "모델 15 변이 검출: 10 / 10"다. "모델 1 변이 검출"은 25 / 25 그대로다.

**워커 잎 안의 리뷰.** 기준 코드(origin/main `53c92c3a`)의 잎 안 경로는 리뷰어를 `execute_observed_checked`(`review.rs:2254`) → `run_observed_pgid_only`(`af-sandbox/src/lib.rs:514`) → `run_inner`(`supervise.rs:4357`)로 띄운다. `run_inner`의 `pre_exec`는 `setsid`만 하고 `PR_SET_PDEATHSIG`를 걸지 않는다(`supervise.rs:4399`–`4409`). 그래서 잎 안의 `af continue`가 죽으면 리뷰어와 그 손자가 워커 잎에 남는다. 이것을 막는 근거는 리뷰어 pid 파일뿐이고(`earlier_reviewers_gone_readonly`, `review.rs:1581`), 빈 곳이 셋이다: (1) pid 파일은 spawn 뒤에 쓴다(`supervise.rs:4426`–`4445`의 `on_start`, `review.rs:2128`). (2) 읽을 수 없는 pid 파일은 건너뛴다(`review.rs:487`). (3) 직접 띄운 자식만 본다. 남은 프로세스는 `review-*` 잎에 있지 않아 범위 밖 job의 (2)와 게이트 4단계에도 보이지 않는다. 모델 15의 변이 "워커 잎 안의 `af continue`가 소유를 적고 리뷰어를 띄움"이 이 경로의 I13·I14 반례다(7단계).

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| (가) 잎 안에서는 리뷰어를 띄우지 않는다. 결정이 리뷰면 2(`forbidden_in_leaf`)로 끝나고, 범위 밖에서 `af continue`를 부르라고 알린다 **[고름]** | `CONTRACTS.md` §4.5. 기준 코드의 `InWorkerLeaf` 리뷰 경로(`review.rs:2237`–`2267`)를 A-2가 막는다. 데스크톱은 진행 루프가 범위 밖에서 부르므로 바뀌지 않는다 | 모든 리뷰어가 범위 밖 슬롯 실행기와 `review-*` 잎을 지나 (2)·4단계·조정이 전부 본다. `af run-tasks`의 잎 안 거부(§18.2)와 같은 모양이다. 새 잎이나 새 신호 규칙이 없다 | 워커 잎 안에서 `af continue`를 부르던 사용자는 리뷰 단계에서 2를 받고 범위 밖에서 다시 불러야 한다(사용자에게 보이는 변화) |
| (나) 잎 안의 리뷰어마다 따로 `review-*` 잎을 둔다 | `CONTRACTS.md` §4.3(잎 안의 af는 잎을 만들지 않는다)을 바꾸거나, 범위 밖 프로세스에 잎 생성을 맡기는 새 경로가 필요하다 | 잎 안 호출이 지금처럼 리뷰까지 한다. 남은 리뷰어가 (2)와 4단계에 보인다 | 잎 규칙과 감독자 경계를 고쳐야 한다(Class A 수술). 범위 밖에 맡기는 경로는 결국 (가)와 같은 범위 밖 호출이 된다 |
| (다) 잎 안 주인의 소유를 그 워커 잎이 빌 때까지 살아 있는 것으로 본다 | `CONTRACTS.md` §4.5 (1)만 고친다 | 새 잎이 없다 | 워커 잎에는 워커 자신이 있으므로, 잎 안 주인이 한 번 죽으면 워커가 끝날 때까지 범위 밖 리뷰도, 같은 워커의 다시 부르기도 busy다 |

(가)를 골랐고 모델 15의 설계가 이것이다. 사용자가 2026-12-05에 승인했다.

`gates_model.rs`에는 리뷰 잎이 없다(검색 0건). 병렬 리뷰가 일시정지와 보류의 성질에 닿는지는 `[미확인]`이고 M0 슬라이스에서 본다.

cgroup이 없는 호스트(macOS)는 종료 보장이 프로세스 그룹까지다(`CONTRACTS.md` §18.1). 슬롯마다 pid 파일이 따로 있고 `end_earlier_reviewers`가 전부 훑으므로 구조는 같지만, 이 경로에서 리뷰어 둘을 동시에 끝내는 것은 시험으로 따로 확인한다(§7 T-A4).

### 5.5 장애점

- `review.between_slots`의 뜻을 일반화한다: "슬롯 하나가 끝나 빈 자리에 다음 슬롯을 띄우기 직전". `max_parallel = 1`에서는 지금과 같은 때에 닿는다. 슬롯 2개에 `max_parallel = 2`면 닿지 않는다.
- `review.all_launched`를 더한다: 띄울 슬롯이 모두 가입을 마친 직후, 아무것도 수거하기 전. "리뷰어 N개가 살아 있는 상태"의 장벽이다.
- `review.before_launch`(슬롯마다)와 `review.collected`(채택 직전)는 그대로다.

### 5.6 새 동사와 기록

- `af review show --json [--project …]` `[제안]`: 읽기 전용, lock 없음, 모델 호출 없음. `{"units": [{"provider", "pinned", "version", "launcher", "credential": "env"|"seeded_login"|"host_session"|"none"}], "backend", "floor", "required", "declared": {"slots": […], "max_parallel"}, "profile": "<id>"}`. `credential`은 수단이 **있는지**만 본다(환경 변수가 설정됐는지, 복사할 로그인 파일이 있는지). 내용을 읽거나 내보내지 않는다.
- `af review set --slot <provider>[:<model>[:<effort>]]… [--max-parallel <n>]`: 다음 `af start`가 고정할 스택마다 그 프로필의 `.local.yaml`에서 `execution.reviewers`와 `review.max_parallel`만 바꾼다(여러 스택이 `execution`을 다르게 해석하면 `af start`가 `stack_conflict`로 막히기 때문). 쓰기 전에 스택마다 다시 해석해 `<프로필>@<스택>.local.yaml`에 가려지지 않는지와 스택 사이의 일치를 본다. 나머지 바이트와 주석은 보존한다. 실행기가 없는 프로바이더, 같은 프로바이더 두 번, `max_parallel`이 1보다 작거나 슬롯 수보다 큼, 가려짐이나 불일치는 2로 거부하고 아무것도 쓰지 않는다. 범위 안(워커 잎, 워커 역할)에서 부르면 2로 거부한다(pin 입력을 쓰는 동사, `CONTRACTS.md` §5.3). 원장에는 쓰지 않는다.
- `af project set --review-floor single|cross_provider`: 전체 제어 원장 `project.config`에 `review_floor`. 범위 안의 af가 부르면 거부한다 `[미확인: 지금 `af project set`이 사람 전용을 어떻게 강제하는지]`.
- genesis: `run.created`(또는 고정된 정책)에 `review_floor`. 없으면 `cross_provider`로 읽는다(기존 원장과 호환).
- board: H2의 `review` 필드.

## 6. Desk 설계

### 6.1 "쓸 수 있는 프로바이더" 판정

| 조건 | 원천 | 신선도 |
|---|---|---|
| 고정됨, 실행기 있음, 샌드박스 있음, 인증 수단 있음 | `af review show --json`(§5.6). 그전까지는 `kit.json`의 pin만 읽고 나머지는 "알 수 없음"으로 표시 | 호출할 때마다 |
| 로그인됨, 만료 임박 | `SetupStatusCache`(`setup_status.rs`, `GET /api/setup/status`). `logged_in == Some(true)`만 통과. `None`(agy)은 통과가 아니다 | 캐시 300초. 창을 열 때와 시작 직전에는 `refresh` |
| 사용자가 끄지 않음 | `settings.providers.disabled`(`af_desk_db::read_disabled_providers`) | 저장 즉시 |

- 판정 결과는 `usable`, `reason`(`not_pinned`, `no_launcher`, `no_backend`, `no_credential`, `logged_out`, `disabled`, `unknown`)으로 낸다. 독립 단위 수 = `usable`인 프로바이더 수(최대 2).
- `provider_accounts`는 표시용 이름과 "같은 프로바이더에 계정이 여럿"을 알리는 데만 쓴다.
- 이 판정은 안내다. 로그인이 리뷰 도중 끊겨도 Desk는 아무것도 고치지 않는다. 결과는 원장에서 읽는다(§1의 G).

### 6.2 서버 경로 `[제안]`

| 경로 | 하는 일 |
|---|---|
| `GET /api/af/review/status?projectId=` | §6.1의 판정, 선언된 슬롯과 동시 실행 수, 프로젝트 바닥, 저장값과 현재의 차이(`drift: none \| fewer \| more`), `checkedAt` |
| `PUT /api/af/review/config` | `{projectId, slots: [{provider, model?, effort?}], maxParallel}`를 검사한 뒤 `af review set …`을 부른다. `usable`이 아닌 프로바이더는 409 `provider_unusable`, 강도를 지원하지 않는 프로바이더의 `effort`는 422. 서버가 프로필 파일을 직접 쓰지 않는다 |
| `POST /api/af/review/floor` | `{projectId, floor, confirm: true}`로 `af project set --review-floor`를 부른다. `confirm`이 없으면 400 |
| (기존) board 투영 | `review` 필드를 그대로 싣는다. 서버가 판정을 다시 계산하지 않는다 |

시작 전 점검: `af start`를 부르는 경로가 `status`를 `refresh`로 한 번 읽고, `drift`나 독립 단위 0을 응답에 실어 화면이 §1의 A, I, J를 보여 주게 한다. 서버는 설정을 스스로 고치지 않는다.

### 6.3 화면 (GPUI, Web)

리뷰 단계 패널은 새 파일에 둔다(`experiments/desk-gpui/crates/desk-gpui/src/features/workflows/review_slots_panel.rs` `[제안]`). `af_workflow_modal.rs`에는 끼우는 한 곳만 고친다. 지금 다른 작업이 고치는 `bots_pane.rs`, `thread_pane.rs`, `send_recovery.rs`는 건드리지 않는다. 크기와 색은 토큰만 쓴다. 지금 승인 수 줄의 `px(4.0)`, `px(11.0)`(`af_workflow_modal.rs:4497-4500`) 같은 값을 새 패널에 옮기지 않는다.

| 요소 | 동작 | `gpui-id:` / `testid:` |
|---|---|---|
| 패널 | 종류가 `review`인 단계에서만 보인다. 머리말 "이 프로젝트의 모든 워크플로에 적용" | `af-review-panel` |
| 구독 요약 | "쓸 수 있는 리뷰어 N / 확인 시각", 새로 고침 | `af-review-subscription-summary`, `af-review-refresh-status` |
| 동시 실행 수 | 칩 [1][2]. 독립 단위 수보다 큰 칩은 내지 않는다 | `af-review-parallel-1`, `af-review-parallel-2` |
| 슬롯 카드 | 프로바이더는 고정 표시, 모델과 강도 선택. 강도를 지원하지 않으면 강도 칸을 내지 않는다. 쓸 수 없으면 사유 | `af-review-slot-claude`, `af-review-slot-codex`, `af-review-slot-model-<provider>`, `af-review-slot-effort-<provider>` |
| 강등 안내 | 독립 단위가 1일 때: "교차 리뷰에는 구독 2개가 필요합니다" + [구독 추가] [단일 리뷰 허용]. 허용은 확인 창을 거친다 | `af-review-degraded-notice`, `af-review-floor-toggle` |
| 시작 전 점검 띠 | §1의 A, I, J | `af-review-preflight-banner` |
| run의 실제 리뷰어 | board `review.slots`에서: 리뷰어, 요청한 모델과 관측된 모델, 강도, 판정. `independence`가 `single`이면 "단일 리뷰" 표지 | `af-run-reviewers`, `af-run-review-independence` |
| 단계 카드 요약 | "· 동시 2 · claude `<model>` + codex `<model>`" 또는 "· 단일 리뷰" | `af-review-stage-summary` |

- 기존 "최소 승인 수" 조절(`af-stage-approvals-dec/inc`, `af-inspector-min-approvals`)은 2로 고정해 보여 주고 조절 단추를 없앤다. 지금은 닿을 수 없는 값을 고르게 한다(§2.1).
- 갤러리 상태(관련 문서의 화면 갤러리에 넣을 것): 독립 단위 0 / 1(기본) / 1(강등 허용) / 2, 한쪽 쓸 수 없음, 저장값보다 줄어듦, 밝은 화면과 어두운 화면.
- Web은 같은 패널을 `app/apps/web/src/components/af/`에 같은 `data-testid`로 둔다.
- 기능 지도(`docs/qa/desk-feature-map.md`)에 위 id와 `api:/api/af/review/status`, `api:/api/af/review/config`, `api:/api/af/review/floor`를 더한다.

## 7. 시험과 평가

모든 시험은 가짜 프로바이더 실행 파일을 쓴다(바이트가 다른 두 실행 파일. 코어에 이미 있는 방식이다, `af:evals/skills/harness/stub_reviewer.py`). 유료 호출 0.

| # | 저장소 | 시험 | 장치를 끄면 |
|---|---|---|---|
| T-A1 | af | 가짜 claude는 느리게, codex는 빠르게 끝난다. `max_parallel` 1과 2의 원장을 시험 시계와 씨앗을 고정해 바이트 비교 | 끝난 순서로 적으면 실패 |
| T-A2 | af | 두 가짜가 각각 2초를 쓴다. `max_parallel = 2`의 job은 3.5초 안에 끝난다 | 순차면 4초 이상이라 실패 |
| T-A3 | af | `review.all_launched:hang`으로 둘을 세워 두고 `af abort --run`. 범위가 비고, 표지 뒤에 `evidence.review`가 없고, 두 pid가 죽었다 | 둘째 슬롯의 게이트 재검사를 끄면 실패 |
| T-A4 | af | 같은 장벽에서 SIGINT. 종료 코드 130, 기록 없음, 둘 다 죽음. cgroup 없는 경로(프로세스 그룹)에서도 한 번 | 한 슬롯만 끝내면 실패 |
| T-A5 | af | claude 승인, codex 비정상 종료. 바닥 `cross_provider`: 사실은 승인 1 + `unavailable` 1, 결정은 `review`, 재시도 뒤 `blocked(review_unavailable)`. 바닥 `single`: 승인으로 끝나고 board `independence: "single"` | `unavailable`을 승인으로 세면 실패 |
| T-A6 | af | 인증 실패 문구를 내는 가짜. 사실은 `unavailable`, stderr에 `review_auth` | 위와 같다 |
| T-A7 | af | pin 0/1/2 × 바닥 둘의 표: `no_reviewer`, `pool_below_min`, 띄움의 기대값과 결정 | 바닥을 실행 중 상태로 읽으면 실패 |
| T-A8 | af | 같은 실행 파일을 두 이름으로 pin(심볼릭 링크, 하드 링크, 복사본). 독립 단위 1. 바닥 `single`에서도 승인 2로 세지 않는다 | `distinct()`를 풀면 실패 |
| T-A9 | af | 범위 안에서 `af project set --review-floor`는 거부. 실행 중에 바닥을 바꿔도 그 run의 결정은 같다(재생) | genesis 고정을 빼면 실패 |
| T-A10 | af | `min_approvals: 1`인 그래프는 여전히 V10으로 거부 | — |
| T-A11 | af | `review.between_slots`는 `max_parallel = 1`에서 닿고 2에서 닿지 않는다. `review.all_launched`는 한 번 닿는다 | — |
| T-A12 | af | `af review set`: 같은 프로바이더 두 번, 실행기 없는 프로바이더, 슬롯 수보다 큰 `max_parallel`은 2로 거부하고 파일이 그대로다. 손으로 쓴 다른 키와 주석이 남는다 | — |
| T-A13 | af | 워커 잎 안에서 `af continue`를 부른다. 결정이 `Review`, `Blocked(review_unavailable)`, 재시도 시각이 지난 `Blocked(provider_unavailable)`인 세 경우 모두 종료 코드 2와 `forbidden_in_leaf`이고, 원장 바이트, `review-job` 소유, `review-*` 디렉터리와 잎이 그대로다 | 입구 거부를 빼면 리뷰어가 띄워지거나 소유·원장이 써져 실패 |
| T-M | Desk | `abort_model`의 I11, I12, 변이 3개 | §5.4 |
| T-D1 | Desk | 판정 표: af 출력 × 로그인 상태 × 꺼짐의 조합별 `usable`과 `reason`. agy의 `None`은 통과하지 않는다 | — |
| T-D2 | Desk | `PUT config`가 가짜 `af`에 넘긴 인자를 그대로 비교. 서버가 프로필 파일을 쓰지 않았음을 확인 | 직접 쓰면 실패 |
| T-D3 | Desk | 시작 전 점검: 저장 2 / 현재 1이면 `drift: fewer`이고 `af review set`이 불리지 않는다 | 자동으로 줄이면 실패 |
| T-D4 | Desk | GPUI 배치 시험: §6.3의 갤러리 상태마다 겹침과 잘림이 없다 | — |
| T-D5 | Desk | 설정은 claude+codex인데 board는 claude 승인 + codex `unavailable`. 화면이 board의 값을 보여 준다 | 설정에서 읽으면 실패 |
| T-D6 | Desk | 기능 지도 검사 | — |

수락 명령(시험 이름은 `[제안]`):

```
# af 코어 (agentFlow). 러너 호출 형식은 그 저장소의 관례를 따른다 [미확인]
cargo build --release --locked --features af-cli/test-seams
python -m pytest tests/test_review_parallel.py tests/test_review_floor.py tests/test_review_set.py -q

# Desk
cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model
cargo test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server review_status review_config review_preflight
cargo test --locked --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui --features desk-gpui/test-support --test review_slots_layout
cargo run --locked --quiet --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-feature-map-check -- --repo-root .
sh tools/lint-diff.sh --staged
```

평가: 병렬의 효과는 T-A2의 시간으로만 잰다. 단일 리뷰가 교차 리뷰보다 결함을 얼마나 놓치는지는 이 설계가 재지 않는다 `[미확인]`. 재려면 `af-review-gate`의 평가 재생(8단계)이 끝난 뒤 그 사례 집합을 쓰는 것이 맞다.

## 8. 슬라이스

이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나. H1~H4의 결정이 먼저다. 순서는 위에서 아래다.

| # | 저장소 | 내용 | 의존 | 수락 명령 |
|---|---|---|---|---|
| D-0 | Desk | 계약 개정: `CONTRACTS.md` §4.5, §13, §14, §15.2, §16.3, §19와 변경 기록(H1~H4에서 승인된 것만) | 사람 결정 | `bash tools/check-adr-ci.sh` `[미확인: 이 검사가 CONTRACTS 변경 기록까지 보는지]` |
| D-M | Desk | `abort_model`의 모델 15: job 주인 둘(워커 잎 안 포함), 리뷰어 슬롯 둘과 고아 실행기, 감독자가 죽은 잎, 워커 잎에 남은 리뷰어, I11, I12, I13, I14, 변이 10개, 겹침 3개(§5.4) | D-0 | `cargo run --release --manifest-path design/model/Cargo.toml --bin abort_model` |
| D-1 | Desk | "최소 승인 수" 조절을 2 고정 표시로(GPUI, Web). 계약 변경 없음. 다른 슬라이스와 독립 | 없음 | GPUI와 Web의 해당 단위 시험, `lint-diff` |
| A-1 | af | `af review show --json` | D-0 | `pytest tests/test_review_show.py` |
| A-2 | af | 슬롯 실행기, `review.max_parallel`, 장애점 둘. 계약과 기준 코드의 차이를 메운다: `verify::owner_of`가 읽을 수 없는 소유 파일을 "없음"으로 본다(`verify.rs:4596`–`4607`, 계약은 거부). 잎 안의 (2)가 pid 파일만 본다(`review.rs:1592`–`1596`). 잎 안 리뷰어의 pid 파일이 spawn 뒤에 써지고(`supervise.rs:4426`–`4445`, `review.rs:2128`), 읽을 수 없으면 건너뛰며(`review.rs:487`), 직접 자식만 본다. 계약은 잎 안 리뷰 실행을 막는다(§5.4 (가)): `review::run`의 입구에서, 리뷰 job에 닿는 모든 길(`lifecycle.rs:3148`–`3154`, `review.rs:1503`–`1522`)에 대해 아무것도 쓰지 않고 2 `forbidden_in_leaf` | D-M | T-A1~T-A4, T-A11, T-A13 |
| A-3 | af | `af review set` | A-2 (`max_parallel` 키) | T-A12 |
| A-4 | af | 단일 리뷰: `--review-floor`, genesis 고정, `required` 계산, 문구 | H1 승인, A-2 | T-A5~T-A10 |
| A-5 | af | board `review` 필드, 능력 표지 `afdesk/6` | A-4 | board 스냅숏 시험 |
| D-2 | Desk | `GET /api/af/review/status`, 시작 전 점검 | A-1 | T-D1, T-D3 |
| D-3 | Desk | `PUT /api/af/review/config`, `POST /api/af/review/floor` | A-3, A-4 | T-D2 |
| D-4 | Desk | GPUI 패널과 갤러리 상태 | D-2, D-3, 화면 갤러리 문서의 틀 | T-D4 |
| D-5 | Desk | Web 패널 | D-2, D-3 | Web 단위 시험과 e2e(가짜 `af`) |
| D-6 | Desk | run 화면의 실제 리뷰어와 독립성 표지 | A-5 | T-D5 |
| D-7 | Desk | 기능 지도와 `docs/qa/regression-scenarios.md` 갱신 | D-4~D-6 | T-D6 |
| A-6 | af | 순차 경로도 슬롯 실행기로 옮기고 옛 루프 삭제 | A-2가 한 릴리스 이상 돈 뒤 | 기존 리뷰 시험 전부 |

**2026-12-23 갱신:** D-1의 Web 부분은 #2878(G-049)로 대체됐다. `afdesk/8`이 있는 저장소는 독립 단위가 3일 수 있어서(위 F 행의 2026-12-05 갱신) 3은 더 이상 닿을 수 없는 값이 아니다. Web은 2와 3만 고르게 하고, 3이면 리뷰어가 부족할 때 리뷰 단계에서 멈춘다고 알린다. V10과 필요한 승인 수의 계산은 그대로다.

H1이 (a)로 정해지면 A-4, `POST floor`, 강등 안내의 [단일 리뷰 허용]을 뺀다. 나머지는 그대로다. Desk 슬라이스는 저장소 kit의 `af`가 새 동사를 가질 때만 켜진다. 없으면 패널은 "af를 갱신해야 합니다"와 지금의 읽기 전용 요약만 낸다.

## 9. 위험과 열린 질문

| # | 내용 | 영향 | 다음 확인 |
|---|---|---|---|
| R1 | Desk가 "claude 구독 로그인됨"이라고 봐도 af의 claude 리뷰어는 환경 변수나 호스트 세션이 없으면 인증하지 못한다(`launch.rs:580-593`). macOS에서 구독 로그인이 격리된 HOME의 리뷰어에게 닿는지 `[미확인]`. Desk가 `af continue`를 띄울 때 그 환경 변수를 주는지도 `[미확인]`(비밀이라 읽지 않았다) | 화면은 "2개 사용 가능"인데 실제로는 claude 슬롯이 매번 `unavailable`일 수 있다 | `af review show`의 `credential`로 드러낸다. 실제 확인은 H9(사람) |
| R2 | 병렬 두 슬롯이 같은 계정의 한도를 쓰는 경우는 없다(프로바이더당 1). 다만 워커와 같은 프로바이더의 리뷰어는 워커와 한도를 나눈다 | 한도 대기가 늘 수 있다 | `provider.error` 빈도를 본다 |
| R3 | 재시도 때 이미 판정을 낸 슬롯도 다시 띄우는지 `[미확인]`. 띄운다면 한 슬롯의 장애가 다른 슬롯의 비용을 두 배로 만든다 | 비용 | A-2에서 확인. 고칠 것이면 별도 이슈 |
| R4 | `af review set`이 쓸 프로필 id: 리뷰는 첫 스택의 프로필만 읽는다(`review.rs:719-723`). 여러 스택 저장소에서 "첫 스택"이 시작 전과 같은지 `[미확인]` | 설정이 다른 프로필에 적힐 수 있다 | A-3의 첫날 확인. 다르면 멈추고 묻는다 |
| R5 | 슬롯 실행기가 워커 잎 안에서 불렸을 때(리뷰어가 워커 잎의 구성원으로 남는 경로) 손자 프로세스 그룹의 종료가 §4.3의 신호 규칙 (3)("직접 띄운 자식의 그룹")에 맞는지 | 계약 §4.3의 문구를 넓혀야 할 수 있다 | D-M과 A-2. 넓혀야 하면 멈추고 묻는다(IMPLEMENTER-GUIDE §5의 5) |
| R6 | `.local.yaml`이 git에서 제외되는지, `dirty_leader` 검사에 걸리지 않는지 `[미확인]` | `af review set` 뒤 시작이 거부될 수 있다 | A-3 |
| R7 | 능력 표지 번호 `afdesk/6`이 비어 있는지 `[미확인]` | 번호만 | D-0 |
| R8 | 리뷰어가 살아 있는 동안 슬롯별 진행("claude 끝남, codex 도는 중")을 화면에 보일 길이 없다. board는 원장에서만 계산하고 사실은 끝난 뒤 한 번에 적힌다 | 병렬에서도 화면은 "리뷰 중" 하나다 | 필요하면 board에 job 디렉터리 기반의 표시용 필드를 더하는 후속 제안 |
| R9 | 바닥이 `cross_provider`인 run이 G로 멈췄을 때, 그 run만 사람이 승인해 단일로 끝내는 길(run 단위 승인)은 넣지 않았다 | 사용자는 다시 로그인하거나 중단하고 새로 시작해야 한다 | 요구가 생기면 기존 승인 레코드 방식으로 별도 설계 |
| Q1 | D1의 (b)에서 바닥을 프로젝트 단위로 둘지, run을 시작할 때마다 물을지 | 프로젝트 단위는 한 번 허용하면 계속 단일로 끝난다. 화면의 표지로만 알린다 | H1과 함께 결정 |
| Q2 | 워크플로별로 리뷰어를 다르게 두는 요구가 있는지 | 있으면 D4의 셋째 안(`--reviewer`)을 다시 연다. af의 #282 결정을 뒤집어야 한다 | 사용자 확인 |

## 10. 결정 기록 (2026-12-05, 사용자)

사용자는 "권장안대로 진행"을 지시했다. 아래는 그 지시로 닫힌 항목이다.

| # | 결정 | 근거 |
|---|---|---|
| H1 | (b) 명시적 단일 리뷰 강등. 기본 바닥은 `cross_provider`이고 `af project set --review-floor single`을 사람이 실행한 프로젝트만 승인 1로 끝난다 | §3 D1 비교 |
| H2 | `af-board/1` run 행에 `review` 필드를 더한다 | §4 H2 |
| H3 | 슬롯 실행기, `review.max_parallel`(af 기본 1), 장애점 `review.all_launched`, `review.between_slots` 뜻 일반화 | §4 H3, §5.2 |
| H4 | `af review show --json`, `af review set`, `af project set --review-floor`, 능력 표지 `afdesk/6` | §4 H4 |
| H5 | **2026-12-05 번복.** agy 리뷰어를 조건부로 넣는다. 측정 R-1~R-6 통과와 능력 표지 `afdesk/8`이 조건이고, 그 전에는 풀 밖이다. H6(같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다)은 그대로다 | `agy-integration-tos-2026-12.md` §6, §17의 결정 2 |
| H6 | 같은 프로바이더의 모델 2개, 계정 2개는 승인 2로 세지 않는다 | §2.2, `af:crates/af-cli/src/review.rs:421-445` |
| H7 | 독립 단위가 2개면 Desk 기본 동시 실행 수는 2, af 기본은 1 | §4 H7 |
| H8 | 쓸 수 있는 리뷰어가 0이어도 "그래도 시작"을 허용한다 | §4 H8, `af:crates/af-cli/src/start.rs:5167-5168` |
| H9 | 실제 프로바이더 확인은 사람이 터미널에서 한 번 한다. 시험과 CI에는 넣지 않는다 | §4 H9 |
| Q1 | 바닥은 프로젝트 단위로 둔다 | H1 권고안의 형태(§3 D1) |
| Q2 | 워크플로별 리뷰어는 이번에 열지 않는다 | 요구 근거 없음. af #282 결정 유지 |

슬라이스 순서는 §8을 따른다. D-0(계약 개정)과 D-M(`abort_model`)이 af 코어 슬라이스보다 먼저다.
