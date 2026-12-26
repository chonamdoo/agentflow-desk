<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다. 모델·네트워크·gh 호출 없음. 로그인 파일을 읽지 않았다)
baselines: agentflow-desk@bf7a25fde (main, 작업 트리에 app/apps/server·app/apps/cli 삭제가 커밋되지 않은 채 있다), agentFlow@7860e265 (코어, 읽기만)
method: 소스 읽기와 `git show HEAD:<path>`. 실행해서 확인한 것은 없다
-->

# Rust 서버의 공장 루프 설계 (소프트웨어 팩토리 → 다크 팩토리)

- 표기: 표시가 없는 사실은 이 문서를 쓰면서 파일을 열어 확인한 것이다. `[제안]`은 이 문서가 새로 정하는 것, `[미확인]`은 확인하지 못한 것이다.
- 접두 `af:`는 코어 저장소 `agentFlow@7860e265`의 경로다. 접두가 없으면 이 저장소의 경로다. `server-rs/crates/af-desk-server/src/`는 `server:`로, `server-rs/crates/af-desk-db/src/`는 `db:`로 줄여 쓴다.
- "옛 TS 구현"은 `git show HEAD:app/apps/server/src/services/factory/*`(92개 파일)와 `HEAD:app/docs/factory-loop.md`다.

## 0. 결론

1. **1차 출하는 "사람이 병합하는 소프트웨어 팩토리"다.** 신뢰하는 작성자의 GitHub 이슈를 받아 `af start`로 만들고, `run.done`을 본 뒤 `af publish`로 PR을 열고, 크기·보호 경로·CI 검사를 통과하면 "병합 대기"로 사람에게 넘긴다.
2. **만드는 주체는 `af` run 하나다.** 리뷰는 그 run 안의 리뷰 단계가 맡는다. Desk는 별도 빌더·리뷰어 세션을 띄우지 않고, 완료를 `desired == "done"`으로만 읽는다.
3. **Desk가 새로 갖는 것은 셋이다.** 입출력이 없는 상태 기계 크레이트 `af-factory-core`, 프로젝트마다 하나인 루프 태스크, `gh` CLI 뒤의 `GithubPort`. 시험은 가짜 시계·`FakeGithub`·가짜 `af` 스크립트로만 돈다.
4. **미루는 것:** 자동 병합(`af merge --expect`는 사람만 부를 수 있다), 스카우트, 교훈 주입, 후속 이슈 등록, 병합 뒤 자동 revert(2차), 웹 공장 화면 연결.
5. **첫 PR은 "작업자 미연결"을 화면에 그대로 보이는 것이다.** 지금은 켜도 아무 일도 일어나지 않는데 화면이 그것을 말하지 않는다.
6. **착수 전에 사람이 정할 것이 6건 있다(§7).** 2026-12-05·12-06 결정과 구현으로 H1–H4가 모두 닫혔다(H4: Rust 붙이기 루프 A1 `#236`·A2 `#251`·A3 `#256`–`#267`, H1–H3: `CONTRACTS.md` §7.7 계약 개정 `df-h2h3`). 계약 PR 병합 뒤 S6(빌드)에 착수할 수 있다.

### 0.1 성공 기준 (1차 출하)

| # | 기준 | 판정 방법 |
|---|---|---|
| C1 | 신뢰 작성자의 이슈 하나가 사람 개입 없이 "병합 대기"까지 간다 | §5.2 시나리오 T1 (가짜 `af`, `FakeGithub`) |
| C2 | 켜지 않았거나 작업자가 없으면 화면이 이유를 보인다 | S1의 수락 명령 |
| C3 | kill switch 뒤에는 공장 루프의 새 `af` 호출이 0건이고(붙이기 루프의 board 읽기는 계속된다, `af-attach-loop-rust.md` §2.8), PR이 없는 빌드는 2초 안에 `af abort`가 나간다 `[제안: 목표값]` | T5 |
| C4 | 서버가 어느 지점에서 죽어도 다시 뜨면 같은 이슈에 run이 둘 생기지 않는다 | T6, 모델의 불변식 I2 |
| C5 | 시험과 CI에서 유료 모델 호출이 0건이다 | 모든 시험이 가짜만 쓴다. 라이브 평가는 `CI=true`에서 거부한다(§5.4) |
| C6 | 병합된 공장 PR의 14일 내 revert 비율, 변경 크기, 비용, 사람 개입 수가 명령 하나로 나온다 | S9의 수락 명령 |

## 1. 지금 상태

| 영역 | Rust에 있는 것 | 옛 TS에 있던 것 | 빈 곳 |
|---|---|---|---|
| 라우트 | kill switch(전역·프로젝트), autonomy, resume, tick, scout, admit, digest, scorecard, vision, 항목 retry·dismiss·spec·spot-check, lessons 삭제 (`server:factory/mod.rs:76-184`) | 같은 것과 `set-type`, `follow-ups/{file,dismiss}`, `spot-check/file-issue` | 넷이 없다. 웹은 부른다(`app/apps/web/src/lib/api/factory-api.ts:203-233`). GPUI 프로토콜은 이 넷을 부르지 않는다 |
| 루프 | 없다. tick과 scout는 `executed:false`, `reason:"no_autonomous_worker_attached"`만 적는다(`db:factory.rs:334-360`) | 30초마다 한 번 도는 pass와 사건 직후 pass | 전부 |
| 항목 단계 | 자유 문자열. admit은 본문의 `stage`를 그대로 저장하고(`server:factory/mod.rs:471-475`), retry는 `queued`·`reviewing`으로 바꾼다(`:602-606`) | 닫힌 열거형 11개(`app/packages/contracts/src/factory-api.ts:63-75`) | 닫힌 열거형과 전이 규칙 |
| 만들기 | `af` 위임: `start_af_delegation`(`server:features/af_cli/delegation.rs:537`), board 폴링(`:1183`), 부팅 재개(`:1050`) | 항목마다 프로바이더 세션을 직접 띄움(`sessions.ts`, `RunnerPort`) | 공장과 위임이 이어져 있지 않다. 출처는 `Room`·`Bot` 둘뿐이다(`:33-44`) |
| 리뷰 | 순수 크레이트 `af-review-gate`(매니페스트, 판정, 라운드, 지적 처리). 기본 모드는 `Shadow`(`server-rs/crates/af-review-gate/src/policy.rs:63-68`) | 다른 프로바이더의 리뷰어 세션, 수정 2라운드 | 공장 호출부. 위험 단계·병합 자격·차단기 모듈은 아직 없다(`src/`에 `tier`, `eligibility`, `breaker` 파일 없음) |
| GitHub | 클라이언트 없음. `gh` 설치 확인만 있다(`server:setup_status.rs:319`) | `github-port.ts`와 `FakeFactoryGithub` | 포트와 가짜 |
| 예산·정지 | kill switch, E-STOP(위임 시작을 막는다, `delegation.rs:546-556`), boot-hold(`server:boot_hold.rs:109`) | 일일 예산, 항목 상한, 연속 실패 3회 정지, 회귀 정지 | 예산과 자동 정지 전부 |
| 스키마 | `factory_items`, `factory_loops`, `factory_digests`, `factory_lessons`. 서버는 뜰 때 `app/apps/server/drizzle/`를 찾아 적용하고, 못 찾으면 DB를 열지 못한다(`db:migrate.rs:125-162`, `:188-189`). #219 뒤 마이그레이션은 `server-rs/crates/af-desk-db/migrations/`에 있고, `find_migrations_dir`는 옛 `drizzle` 후보를 남긴 채 `CARGO_MANIFEST_DIR/migrations` 후보를 더했다 | drizzle이 관리 | 소유권. 그 경로를 가리키는 파일이 `server-rs`·`experiments`·`tools`·`.github`에 104개다 |
| 화면 | GPUI는 Rust 응답 모양(`FactoryProjectState`, `experiments/desk-gpui/crates/desk-protocol/src/ops_studios.rs:288-301`)을 읽는다. 웹은 `FactoryStatus`로 해석한다(`factory-api.ts:161`) | 웹 화면 | Rust 응답(`db:factory.rs:396-517`의 `projectId, loop, items, held, digests, lessons`)에는 `FactoryStatus`가 요구하는 `mode`, `loopState`, `limits` 등이 없다(`app/packages/contracts/src/factory-api.ts:901-`). 웹 화면이 실제로 어떻게 깨지는지는 `[미확인: 실행하지 않음]` |
| "미연결" 표시 | 없다. GPUI와 웹 어디에도 `no_autonomous_worker_attached`를 읽는 코드가 없다 | — | S1 |
| 시험 | `tests/dark_factory_integration.rs` 3건, `db:factory.rs`와 `vision.rs`의 단위 시험 | `test/factory-*.test.ts` 약 60개(삭제됨) | 루프 시험 전부 |

설계가 기대는 기존 결정은 다음과 같다.

- 원래 설계는 공장을 껐다(`design/DESIGN.md:224`의 T9). "이슈에서 일감 받기", "자동 병합", "비용 천장"은 북극성 M7의 요소이고 각각 착수 조건이 있다(`design/DESIGN.md:252-270`).
- 능동 병합은 사람 주체만 한다(`design/SPEC/CONTRACTS.md:1042` §16.6, `af:crates/af-cli/src/merge.rs:222-224`). 리뷰 게이트 노트의 소유자 결정 Q1은 "보류, 2단계 진입 때 계약 개정", Q8은 "문서 전용 변경부터"다(`design/SPEC/notes/review-gate-rust-fable52.md:890`, `:969`).
- 공장 리뷰는 TS를 고치지 않고 Rust 공장 작업자가 생길 때 잇는다(같은 노트 Q3, `:971`). 게이트 결과는 원장에 넣지 않고 Desk DB에 지울 수 있는 캐시로만 둔다(Q2, `:970`).
- Desk DB에는 코딩 상태·승인 답·완료의 사본을 두지 않는다(`CONTRACTS.md:1189-1190` §20.2).
- 포크는 `af` 호출을 이어 붙이는 서비스를 만들지 않는다(`design/SPEC/IMPLEMENTER-GUIDE.md:63`). 호스트의 붙이기·대기열·진행·공장 루프는 board의 안정 필드를 판단에 쓸 수 있다(`CONTRACTS.md:1164` §19, §7.7).

## 2. 범위 결정

### 2.1 무엇을 옮기고 무엇을 버리는가

옛 TS 18,255줄을 1:1로 옮기지 않는다. 그 구현의 큰 부분(세션 띄우기, 리뷰어 고르기, 수정 라운드, 리베이스, 재리뷰, 프로바이더 대기)은 Desk가 프로바이더 세션을 직접 굴렸기 때문에 필요했다. 빌더를 `af` run으로 바꾸면 그 일은 코어가 한다.

| 묶음 | 옛 TS 파일(예) | 결정 | 이유 |
|---|---|---|---|
| 접수, 신뢰 작성자, 유형 분류 | `intake.ts`, `trust.ts`, `classify.ts` | 1차. 분류는 라벨과 키워드만 쓴다 | 모델 호출 없이 결정적으로 시험할 수 있다 |
| 빌더·리뷰어 세션, 수정 라운드, 재리뷰 | `sessions.ts`, `reviewer.ts`, `rereview.ts`, `owned.ts`, `prompts*.ts` | 버린다. `af` run이 대신한다 | 완료는 `run.done`뿐이다(AGENTS.md 3항). 리뷰 상한은 코어 정책 `review_rounds_max`(`af:crates/af-decl/src/policy.rs:24`)가 run에 고정한다 |
| 크기·보호 경로·CI 검사 | `size.ts`, `policy.ts`, `checks.ts` | 1차. 순수 함수로 다시 쓴다 | `warp-factory-final.md:102`의 약점 3(시험을 통과하는 과잉 변경)을 기계로 막는다 |
| 일일 예산, 연속 실패 정지 | `policy.ts`, `failures.ts`, `item-budget.ts` | 1차 | 무인 실행의 최소 안전 장치다 |
| 병합 대기 알림 | `status.ts`, `stuck.ts` | 1차. INBOX로만 알린다 | Desk가 GitHub에 쓰는 일을 0건으로 둔다 |
| 병합 뒤 main CI 감시, revert | `main-ci.ts`, `revert*.ts` | 2차. 1차는 병합 관측까지만 한다 | revert PR도 `af` run으로 만들어야 하고(§3.4), 사람이 병합한다 |
| 병합 대기열, 자동 병합, 리베이스 | `queue.ts`, `merge.ts`, `rebase.ts`, `fast-merge.ts` | 3차. 계약 개정 뒤 | `CONTRACTS.md:1042`(§16.6). Q1·Q8 |
| 스카우트, 영역 리뷰어, 보류 후속 | `scout*.ts`, `follow-ups*.ts` | 3차 | 새 일감을 스스로 만드는 것은 접수 품질을 잰 뒤에 연다. Desk가 이슈를 써야 한다 |
| 교훈 주입 | `lessons.ts` | 미룬다 | T9가 자동 주입을 껐고 승인형 교훈은 M7이다(`DESIGN.md:1190`) |
| 프로바이더 가용성·백오프 | `availability.ts`, `provider-*.ts` | 버린다 | board의 `waiting.kind == provider_backoff`를 읽기만 한다(`CONTRACTS.md:1157` §19) |
| spec 승인, 표본 확인 | `spec-approval.ts`, `spot-checks.ts` | 기존 라우트를 그대로 둔다 | 1차 루프는 읽지 않는다 |

### 2.2 빌더: `af` 위임 대 프로바이더 세션 직접 실행

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) `af` run (채택)** | `server:features/af_cli/`의 argv 조립·호출기·board 해석을 다시 쓴다. 새 코드는 루프와 포트다 | 완료가 `run.done` 하나다. 격리·중단·리뷰·상한이 코어에 있다. 가짜 `af` 스크립트로 시험하는 선례가 있다(`tests/s8_bundle_3/af_delegation_and_room_reply_target_e2e.rs:88`) | Rust 서버가 띄운 run을 `run.done`까지 미는 주체가 확인되지 않았다(§9 R1). 리뷰어를 다른 프로바이더로 두는 것은 코어 조합의 능력에 달렸다 `[미확인]` |
| (나) 프로바이더 세션 직접 실행 | `session_runner.rs`, `providers/` | 지금도 돈다. `AFDESK_TEST_PROVIDER_BIN`으로 시험할 수 있다 | 완료가 세션의 자기 신고가 된다. Desk 안에 두 번째 코어가 생긴다. AGENTS.md 3항과 어긋난다 |

(가) 안에서 위임 모듈을 어디까지 다시 쓸지도 정한다. `start_af_delegation`을 통째로 부르지 않는다. 그 함수는 룸·봇 회신, 프리필 폴백, run마다의 폴러를 함께 한다. 공장은 argv 조립(`build_af_op_argv`), 호출기(`invoke_af_with_options`), board 해석(`parse_af_status_board_for_run`)만 쓰고, pass마다 `af status --board` 한 번으로 프로젝트의 모든 run을 읽는다. `af`를 실행하는 곳이 호출기 하나라는 규칙(`CONTRACTS.md:608-` §7.1)은 그대로다.

### 2.3 리뷰어

| 길 | 결정 | 이유 |
|---|---|---|
| run 안의 리뷰 단계 | **채택** | `run.done`의 전제에 리뷰 승인이 들어 있다(`warp-factory-final.md:101`). Desk가 리뷰를 따로 열면 `REVIEW.md:5-9`의 3라운드 상한을 두 곳에서 세게 된다 |
| `af-review-gate`의 `manifest` | **채택(1차)** | `run.done`의 sha와 기준 브랜치의 diff로 매니페스트를 만들어 크기·보호 경로·diff 완전성을 본다. 모델 호출이 없다 |
| `af-review-gate`의 `judge` | shadow로만(2차) | run 안 리뷰 출력을 제출로 바꾸는 경로(변환 A)는 리뷰 게이트 1단계의 일이다. 결과는 캐시 표 `factory_review_gate_reports`에만 둔다(리뷰 게이트 노트 §4.9) |
| Desk가 띄우는 별도 리뷰어 세션 | 버린다 | (나)와 같은 이유 |

### 2.4 GitHub 접근

| 길 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| **(가) `gh` CLI 하위 프로세스 (채택)** | 새 모듈 하나 | Desk가 토큰을 읽지 않는다. 인증은 `gh auth`가 가진다. `af publish`도 `gh pr create`를 쓴다(`CONTRACTS.md:279`). 가짜 실행 파일로 e2e를 돌릴 수 있다 | 프로세스 실행 비용. 출력 형식이 `gh` 판에 묶인다. 헤드리스 호스트에는 `af publish` 전용 자격만 있다(§7 H5) |
| (나) HTTP 클라이언트 | 새 의존성과 토큰 저장 | 빠르고 ETag를 쓸 수 있다 | Desk가 토큰을 다뤄야 한다. AGENTS.md의 비밀 규칙과 `CONTRACTS.md` §7.1의 자격 경계를 새로 설계해야 한다 |

1차에서 Desk는 GitHub에 쓰지 않는다. PR은 `af publish`가 열고, 라벨·댓글·이슈 등록은 미룬다.

## 3. 구조

### 3.1 크레이트와 모듈 `[제안]`

| 위치 | 내용 | 입출력 |
|---|---|---|
| `server-rs/crates/af-factory-core` (새 크레이트) | `ItemState`, `ItemEvent`, `next()`, `plan()`, `LoopState`, `Limits`, 검사(`size`, `protected`, `trust`), 지표 계산 | 없음. 의존: `serde`, `serde_json`, `af-review-gate` |
| `server:factory/ports.rs` | `GithubPort`, `AfPort`, `FactoryClock`, `InboxPort` 트레이트 | 없음 |
| `server:factory/github_gh.rs` | `GhCli`: `gh` 실행. 실행 파일은 `AFDESK_TEST_GH_BIN`이 먼저다(시험용) | 프로세스 |
| `server:factory/af_port.rs` | `AfInvokerPort`: 기존 호출기를 감싼다 | 프로세스 |
| `server:factory/loop_task.rs` | `FactorySupervisor`, `run_pass()` | DB, 포트 |
| `server:factory/mod.rs` | 기존 라우트. 항목을 바꾸는 라우트는 `ItemEvent`를 만들어 같은 `next()`를 탄다 | HTTP |
| `db:factory.rs` | `apply_item_event`, `append_item_event`, `ensure_factory_schema`(#219는 이 대신 마이그레이션 `20261205120000_factory_loop_rs`로 표를 더했다. §3.6) | SQLite |
| `design/model/src/bin/factory_loop_model.rs` | 상태 기계 모델과 변이 | 없음 |

순수 크레이트를 따로 두는 이유는 `af-review-gate`와 같다. 판정에 입출력이 없어야 모델 대조, 단위 시험, 이력 재생이 같은 함수를 쓴다.

### 3.2 포트 `[제안]`

```rust
pub trait GithubPort {
    async fn viewer_login(&self) -> Result<String, PortError>;
    async fn list_issues(&self, repo: &RepoRef, since: Timestamp) -> Result<Vec<IssueSnapshot>, PortError>;
    async fn issue(&self, repo: &RepoRef, number: u64) -> Result<IssueSnapshot, PortError>;
    async fn pr_status(&self, repo: &RepoRef, number: u64) -> Result<PrSnapshot, PortError>;
    async fn branch_ci(&self, repo: &RepoRef, branch: &str, sha: &str) -> Result<CiSnapshot, PortError>;
}
pub trait AfPort {
    async fn board(&self, project: &ProjectRef) -> Result<BoardSnapshot, PortError>;
    async fn cost_since(&self, project: &ProjectRef, since: Timestamp) -> Result<CostSnapshot, PortError>;
    async fn start(&self, project: &ProjectRef, req: StartRequest) -> Result<StartOutcome, PortError>;
    async fn publish(&self, project: &ProjectRef, run: &RunId) -> Result<PublishOutcome, PortError>;
    async fn abort(&self, project: &ProjectRef, run: &RunId, cause: AbortCause) -> Result<AbortOutcome, PortError>;
    async fn diff(&self, project: &ProjectRef, base: &str, head_sha: &str) -> Result<String, PortError>;
}
pub trait FactoryClock { fn now(&self) -> Timestamp; fn local_day(&self) -> LocalDay; }
```

- `GithubPort`는 읽기만 한다. `PrSnapshot`은 `state`, `head_sha`, `mergeable`, `checks`(이름과 결과)를 갖는다.
- `AfPort::start`는 `--request-id`, `--origin`(표기는 §7 H3), `--title`, `--provider`, `--composition`을 싣는다. 이슈 제목과 본문은 "신뢰하지 않는 입력"으로 표시해 넘긴다(`DESIGN.md:260`).
- `StartOutcome`은 `Accepted{run}`, `Transient{code}`(`busy`, `on_hold`, `at_capacity`), `Refused{code}`로 닫는다. 구분의 근거는 `CONTRACTS.md:204`다.
- `AbortCause`는 계약의 두 값(`user`, `hold`)뿐이다(`CONTRACTS.md:210`).
- 시험용 구현: `FakeGithub`(메모리, 호출 기록), `FakeAf`(메모리), 가짜 `af` 스크립트(`tools.lock.json`의 `af.path`, 기존 `install_fake_af` 방식), `FakeClock`.

### 3.3 항목 상태 기계 `[제안]`

단계는 닫힌 열거형이다. 와이어 문자열은 Rust와 GPUI가 이미 쓰는 낱말(`queued`, `building`, `verifying`, `held`, `merged`, `rejected`, `failed`, `reverted`; `experiments/desk-gpui/crates/desk-gpui/src/factory_incidents_pane.rs:925-935`)을 따르고 셋을 더한다(`candidate`, `ignored`, `ready`).

| 단계 | 뜻 | 들고 있는 값 |
|---|---|---|
| `candidate` | 이슈를 봤다. 신뢰와 유형을 아직 정하지 않았다 | `issue`, `author` |
| `ignored` | 신뢰하지 않는 작성자다. 사람이 들여보낼 때까지 손대지 않는다 | `author` |
| `queued` | 빌드 자리를 기다린다 | `type`, `trust`, `request_id`(미리 만든다) |
| `building` | `af start`를 요청했거나 run이 살아 있다. run 안의 verify와 리뷰를 포함한다 | `request_id`, `run?` |
| `verifying` | `run.done`을 봤다. 하위 단계는 `publish` → `gates` → `ci` | `run`, `done_sha`, `pr?`, `gates?` |
| `ready` | PR이 열렸고 검사가 모두 통과했다. 사람의 병합을 기다린다 | `run`, `done_sha`, `pr`, `head_sha` |
| `held` | 사람이 풀어야 한다. 사유는 닫힌 열거형 `HeldReason` | `reason`, 직전 단계 |
| `watching` (2차) | 병합됐다. 기본 브랜치 CI를 본다 | `merge_sha`, `since` |
| `merged` | board가 그 run의 PR을 병합됨으로 보인다 | `merge_sha` |
| `reverted` (2차) | revert가 병합됐다 | `revert_pr` |
| `rejected` | 사람이 물렸거나 이슈가 닫혔다 | `reason` |
| `failed` | run이 `aborted`·`failed`로 끝났거나 시작이 끝내 거절됐다 | `code` |

`HeldReason`: `protected_path`, `too_large`, `diff_incomplete`, `comment_policy`(프로젝트 `noCommentPolicy == true`일 때 주석 금지 위반, 2차 Phase 2), `ci_red`, `item_budget`, `needs_human`(board의 `waiting.kind == human`), `publish_failed`, `issue_closed`.

전이는 `next(state, event) -> Result<ItemState, Rejected>` 하나다. 사건과 전이는 다음과 같다.

| 사건 | 출처 | 전이 |
|---|---|---|
| `IssueSeen{trusted}` | 접수 | (없음) → `candidate` → `queued`(신뢰) 또는 `ignored`(비신뢰) |
| `Admitted{by}` | `POST factory/admit` | `ignored` → `queued`(`trust = admitted`) |
| `StartInitiated` | 루프(`af start` 직전) | `queued` → `building{run: None}`. 호출 직전에 `request_id`와 단계를 남겨 크래시 복구(T6)에서 같은 `request_id`를 다시 쓰기 위함 |
| `StartAccepted{run}` | `af start` 결과 또는 board의 같은 origin | `queued` → `building`. `building{run: None}` → `building{run}` |
| `StartRefused{code}` | `af start` 결과 | `queued`·`building{run: None}` → `failed`. 일시적 거절은 사건을 만들지 않는다. `StartInitiated` 뒤나 크래시 복구 중 영구 거절이 돌아오는 경우를 포함하기 위함 |
| `RunObserved{desired, waiting}` | board | `building` 유지. `waiting.kind == human`이면 → `held(needs_human)`, 풀리면 되돌아온다 |
| `RunDone{sha}` | board(`desired == "done"`) | `building{run: Some}`·`held(needs_human, 직전 building{run: Some})` → `verifying(publish)`. 사람 대기 중이던 run이 다음 pass 사이에 곧바로 `run.done`으로 끝나는 경우를 받기 위함 |
| `RunEnded{aborted\|failed}` | board | `building`·`held` → `failed` |
| `Published{pr}` | `af publish` 결과 또는 board의 `prs[]` | `verifying(publish)` → `verifying(gates)` |
| `PublishFailed` | `af publish` 3회 실패 | → `held(publish_failed)` |
| `GatesEvaluated{report}` | 순수 검사 | 통과 → `verifying(ci)`. 실패 시 고정 우선순위 **`protected_path` > `diff_incomplete` > `too_large` > `comment_policy`**로 첫 위반 사유의 `held(...)`로 전이한다. `comment_policy`(2차 Phase 2)는 프로젝트 `noCommentPolicy == true`일 때 `CONTRACTS.md` §7.7이 이미 허용한 읽기 전용 `git diff`(`AfPort::diff`)를 `af-adr-lint` 주석 검사기로 평가해 새 주석 위반이 1건 이상이면 `held(comment_policy)`와 보통 우선순위 INBOX를 낸다(`noCommentPolicy == false` 기존 프로젝트 미적용, `af` 호출·`run.done` 차단 0건) |
| `CiObserved{green\|none_after_grace}` | `GithubPort` | `verifying(ci)` → `ready` |
| `CiObserved{red}` | `GithubPort` | → `held(ci_red)`. 실패 1건으로 센다 |
| `HeadMoved{sha}` | `GithubPort` | `ready`·`verifying(gates\|ci)`·`held(too_large\|diff_incomplete\|comment_policy)` → `verifying(gates)`(`done_sha` 유지). 검사는 head 커밋 하나에만 유효하다 |
| `MergedObserved{sha}` | board의 `prs[].merged` | `ready`·`held` → `merged`(2차부터 `watching`) |
| `WatchingCompleted` (2차) | 기본 브랜치 CI 감시 | `watching` → `merged`. 2차 기본 브랜치 CI 감시 기간이 회귀 없이 끝나면 종결 상태로 닫기 위함 |
| `RevertedObserved{revert_pr}` (2차) | board의 revert PR 병합 | `watching` → `reverted`. 2차에서 revert PR 병합이 관측되면 종결 `reverted`로 닫기 위함 |
| `PrClosedObserved` | `GithubPort` | → `rejected(pr_closed)` |
| `IssueClosedObserved` | `GithubPort` | `candidate`·`queued`·`ignored` → `rejected(issue_closed)`. `building` 이후 → `held(issue_closed)` |
| `ItemBudgetExceeded` | 비용 조회 | `building`·`verifying` → `held(item_budget)` |
| `Retry` | 사람 | `failed`·`held(실행 중 run 없음)` → `queued`. 새 `request_id`를 만든다. 실행 중 `building` run이 있거나 `StartInitiated` 뒤 `building{run: None}`에서 board 관측으로 run 부재가 확인되지 않은 `held`에서는 I2 보호를 위해 거절한다 |
| `Dismiss` | 사람 | 끝나지 않은 모든 단계 → `rejected(dismissed)` |
| `KillSwitchAborted` | kill pass | 사유 무관 모든 미발행 빌드(`building`·`held(직전 building, PR 없음)`)의 run을 중단한다. `building`과 `held(needs_human)`은 `queued`(`resume_required = true`)로 보내고, `held(item_budget)`·`held(issue_closed)`는 run만 정리한 채 원래 보류 사유(`held`)를 유지한다 |
| `Resume` | 사람 | `queued(resume_required = true)` → `queued(resume_required = false)`. kill switch 중단 항목이 사람 재개 뒤에만 다시 시작되도록 I4(X19)를 닫기 위함 |

지켜야 할 불변식(모델과 단위 시험이 본다):

- I1. `merged`, `rejected`, `reverted`에서는 어떤 사건도 단계를 바꾸지 않는다.
- I2. 한 이슈에 끝나지 않은 run은 하나뿐이다. `request_id`는 `af start`를 부르기 전에 항목에 적고, 같은 항목은 같은 `request_id`로만 다시 부른다. 코어도 같은 origin의 끝나지 않은 run을 `conflict_state`로 거절한다(`CONTRACTS.md:197`).
- I3. `RunDone` 없이 `verifying`으로 가지 않는다. `MergedObserved` 없이 `merged`로 가지 않는다. 종료 코드 0이나 세션 종료는 사건이 아니다.
- I4. 사람이 중단한 run(`RunEnded{aborted}`)은 `Retry` 없이 다시 시작되지 않는다. kill switch로 중단한 것은 사람의 Resume 뒤에만 다시 시작된다(`DESIGN.md:270`의 X19).
- I5. `held(protected_path)`와 `trust = admitted`인 항목은 어느 단계에서도 자동 병합 대상이 되지 않는다(3차를 위한 예약). `held(comment_policy)`는 `too_large`·`diff_incomplete`와 같은 일반 게이트 보류이므로 I5 영구 제외 대상에 넣지 않는다.
- I6. kill switch가 켜진 동안 `plan()`은 `AfAbort` 말고는 효과를 내지 않는다.

할 일은 `plan(state, loop, observations) -> Vec<Effect>`가 정한다. 효과는 `AfStart`, `AfPublish`, `AfAbort`, `RaiseInbox`, `ResolveInbox`뿐이다. 효과 대기열을 따로 저장하지 않는다. 상태만 보면 다음 효과가 다시 나오고, 모든 효과는 멱등이다(`af start`는 `request_id`로, `af publish`는 기존 `pr.opened`를 돌려주는 것으로(`CONTRACTS.md:279`), `af abort`는 수렴으로).

### 3.4 루프

- **태스크.** `FactorySupervisor`가 프로젝트마다 tokio 태스크 하나를 둔다. 띄우는 조건은 위임 부팅 재개와 같다(`HostMode::Normal`, 레거시 upstream 없음; `server:server.rs:411-419`). pass마다 호스트 모드를 다시 읽으므로 boot-hold에서는 pass가 첫 단계에서 끝난다(`CONTRACTS.md:1395` §26.4, §7.7).
- **주기.** 30초. 시험용 환경 변수 `AFDESK_FACTORY_PASS_MS`(하한 20ms, 위임의 `AFDESK_DELEGATION_POLL_MS`와 같은 규칙). 접수는 5분마다 또는 `POST factory/tick` 때 한다.
- **사건으로 깨우기.** 라우트(kill switch, resume, tick, admit, retry, dismiss)는 DB에 적은 뒤 `tokio::sync::Notify`로 루프를 깨운다. 라우트는 `af`나 `gh`를 부르지 않는다. `POST factory/tick`의 뜻은 "지금 pass를 한 번 돌려라"가 된다.
- **동시성.** pass는 프로젝트마다 하나만 돈다(태스크가 하나다). 항목을 바꾸는 길은 `db.apply_item_event(project, item, expected_rev, event)` 하나다. 한 쓰기 트랜잭션 안에서 행을 읽고 `next()`를 부르고 `rev + 1`로 쓴다. `rev`가 다르면 pass는 그 항목을 건너뛰고 다음 pass에서 다시 본다.
- **부팅 복구.** 따로 복구 절차를 두지 않는다. 첫 pass가 board와 GitHub를 다시 읽고 `plan()`을 돌리면 끊긴 곳에서 이어진다. `building{run: None}`인 항목은 board에서 같은 `request_id`나 origin의 run을 먼저 찾고, 없을 때만 같은 `request_id`로 `af start`를 다시 부른다.
- **kill switch.** 라우트가 DB와 메모리 플래그를 함께 바꾼다. 포트 호출 직전마다 플래그를 다시 읽으므로 켜진 뒤에는 새 `af start`·`af publish`가 나가지 않는다. 깨워진 pass가 PR이 없는 `building` run에 `af abort --run <run> --cause user`를 보낸다(사람이 누른 것이므로 `user`다). PR이 있는 항목은 자리를 지킨다.

pass 한 번의 순서:

1. 문지기: 호스트 모드, E-STOP, 전역 `enabled`, 전역 kill switch, 프로젝트 kill switch, autonomy 모드. 걸리면 `loop.state`와 `loop.reason`만 적고 끝낸다(kill switch면 위의 중단을 한 뒤).
2. 관측: `af status --board` 한 번, `verifying`·`ready` 항목의 PR 상태, 비용(4 pass마다), 접수 시점이면 이슈 목록.
3. 새 날: 지역 자정이 지났으면 digest를 쓰고 일일 카운터를 지우고 예산 정지를 푼다.
4. 정리: 닫힌 이슈, 닫힌 PR, 끝난 run을 사건으로 바꾼다.
5. 항목 상한: 넘은 항목을 `held(item_budget)`로 보낸다.
6. 항목마다 한 걸음: `plan()`의 효과를 실행하고 결과를 사건으로 적용한다. 순서는 `verifying` → `building` → `queued`다. 열린 일을 먼저 끝낸다.
7. 예산과 연속 실패: 넘었으면 `loop.state = paused`와 사유를 적는다. 정지 중에는 8과 9를 하지 않는다. 진행 중인 항목은 계속 간다.
8. 접수: pass마다 최대 3건.
9. 자리: 빈 자리만큼 `queued`를 `af start`한다. 순서는 사람이 들여보낸 것, 신뢰 작성자의 이슈, 오래된 순이다.
10. 요약을 `factory_loops`에 쓰고 `factory.loop.updated`를 낸다.

`loop.state`는 `stopped`(kill switch) > `paused` > `verifying` > `building` > `idle` 순으로 정한다. `discovering`과 `draining`은 3차 전에는 내지 않는다.

2차의 revert는 새 길을 만들지 않는다. 기본 브랜치 CI가 붉으면 루프를 멈추고 INBOX에 올린 뒤, `--origin`이 revert용인 `af` run을 대기열 맨 앞에 넣는다. 그 run의 결과가 병합 커밋의 정확한 역인지는 두 트리 해시를 견주는 순수 함수로 판정한다. 병합은 여전히 사람이 한다.

### 3.5 데이터 `[제안]`

- 기존 네 표는 그대로 둔다. 처음 제안은 Rust가 `ensure_factory_schema`(`CREATE TABLE IF NOT EXISTS`와 열 추가 가드. 선례: `ensure_self_improvement_schema`, `db:migrate.rs:190-193`)로 다음을 더하는 것이었다. #219(`a7d4e1584`)는 대신 마이그레이션 `server-rs/crates/af-desk-db/migrations/20261205120000_factory_loop_rs`로 아래 넷을 더했다(§3.6).
  - `factory_items.rev INTEGER NOT NULL DEFAULT 0`.
  - 부분 유일 색인 `factory_items(project_id, work_key) WHERE work_key LIKE 'issue:%'`. 같은 이슈를 두 번 접수하지 못한다. 기존 행의 `work_key` 기본값 `"work"`(`server:factory/mod.rs:466-470`)는 건드리지 않는다.
  - `factory_item_events(project_id, item_id, seq, event JSON, at)`. 덧붙이기만 한다. 감사와 지표의 입력이다.
  - `factory_review_gate_reports`(리뷰 게이트 노트 §4.9가 정한 캐시 표).
- `factory_items.item` JSON은 `ItemState`의 직렬화다. `stage` 열은 그 사본이다.
- `factory_loops.loop` JSON에 `worker{attached, reason}`, `pausedReason`, `spendToday`, `consecutiveFailures`, `lastPassAt`, `lastIntakeAt`을 둔다.
- **`CONTRACTS.md:1189-1190`(§20.2)와의 관계.** 항목의 단계는 run 상태의 사본이 아니라 공장의 장부다. run에 달린 판단(`RunDone`, `MergedObserved`, `needs_human`)은 pass마다 board에서 다시 읽고, DB의 값으로 `af` 호출을 정당화하지 않는다. 공장 표를 모두 지우면 이슈를 다시 접수하고 board에서 같은 origin의 run을 찾아 이어 간다. 이 성질을 T6b가 시험한다. 이 해석은 2026-12-06 H2 계약 개정(`CONTRACTS.md` §7.7·§20.2)으로 확정됐다.

### 3.6 마이그레이션 소유권 (결정, #219 `a7d4e1584`)

실제로 된 것: 폴더는 통째로 옮겼고, 시험은 `af_desk_db::test_support::migrations_dir()`를 쓴다. 새 공장 표는 `ensure_*_schema`가 아니라 마이그레이션 `20261205120000_factory_loop_rs`로 넣었다. `CONTRACTS.md` §26.4가 마이그레이션 밖의 `CREATE TABLE IF NOT EXISTS`를 금지하기 때문이다. `find_migrations_dir`는 새 경로를 맨 앞이 아니라 `cwd`·실행 파일 기준 `drizzle` 후보 뒤의 `CARGO_MANIFEST_DIR/migrations`로 더했고 옛 후보는 남아 있다(`server-rs/crates/af-desk-db/src/migrate.rs`의 `find_migrations_dir`). 아래는 처음 제안이다. 둘째 줄(새 경로를 맨 앞에)과 넷째 줄(새 스키마는 `ensure_*_schema`)은 위 결정과 다르다.

- `app/apps/server/drizzle/`을 통째로 `server-rs/crates/af-desk-db/migrations/`로 `git mv`한다. 공장 표만 떼어 옮기지 않는다. 적용은 폴더 이름순이고 적용 여부를 폴더 이름과 SQL의 SHA-256으로 가리므로(`db:migrate.rs:331-356`), 내용을 바꾸지 않고 옮기면 기존 DB에 다시 적용되지 않는다.
- `find_migrations_dir`의 후보 맨 앞에 새 경로를 넣고 옛 경로는 한 릴리스 동안 남긴다. `AFDESK_MIGRATIONS_DIR`은 그대로 둔다.
- 시험은 `af_desk_db::test_support::migrations_dir()` 하나를 쓰게 바꾼다. 경로를 직접 적은 파일이 104개다.
- 새 Rust 전용 스키마는 drizzle 폴더를 늘리지 않고 `ensure_*_schema`로 넣는다.
- 바이너리에 SQL을 넣는 것(런타임에 폴더가 없어도 뜨게)은 다음 PR로 나눈다.
- 작업 트리의 `app/apps/server` 삭제가 이 폴더까지 지우면 소스에서 띄운 서버는 `MigrationsNotFound`로 뜨지 못한다. 그래서 S2는 그 삭제가 커밋되기 전에 들어가야 한다. 삭제된 파일은 건드리지 않는다.

### 3.7 화면과 라우트

| 항목 | 결정 | 이유 |
|---|---|---|
| GPUI | 1차 대상. `ready` 단계 배지와 "작업자 상태" 줄을 더한다 | 네이티브 클라이언트 목표가 GPUI다(`CONTRACTS.md:606` §7) |
| 웹 공장 화면 | 1차에는 "이 서버에서는 공장 화면이 연결되지 않았다"는 안내로 바꾼다. 2차에 Rust 응답 모양을 읽는 어댑터를 둔다 | Rust가 `FactoryStatus`(스키마 파일 1,001줄)를 흉내 내면 TS 시절 계약이 두 번째 계약으로 남는다 |
| `factory/set-type` | 2차(웹 어댑터와 함께). 그때까지 미연결 | 1차의 유형은 표시용이다 |
| `follow-ups/{file,dismiss}`, `spot-check/file-issue` | 3차. 그때까지 미연결 | Desk가 GitHub 이슈를 써야 한다 |
| `POST factory/admit` | `ignored` 항목을 들여보내는 뜻으로 좁힌다. 본문의 `stage`는 받지 않는다 | 지금은 클라이언트가 아무 단계나 쓸 수 있다 |
| `POST factory/scout` | `executed:false`, `reason:"scout_not_implemented"`를 계속 낸다 | 없는 것을 있다고 하지 않는다 |
| `dark_factory` 모드 | 받되 소프트웨어 팩토리와 같게 돌고, 상태에 "스카우트 미연결"을 보인다 | 기존 시험(`dark_factory_integration.rs`)의 기대를 바꾸지 않는다 |
| `autoMerge: true` | `409 auto_merge_unavailable` | `CONTRACTS.md:1042` (§16.6, §7.7) |

## 4. 안전과 예산 `[제안]`

값은 프로젝트의 `limits`(`PUT autonomy`의 본문)에 둔다. "장치의 존재"는 영구(A), "값"은 사람이 정하는 정책이다.

| 장치 | 기본값 | 동작 |
|---|---|---|
| 동시 빌드 | 1 (옛 TS는 2) | `building` 수가 이 값이면 `af start`를 부르지 않는다. 코어의 `max_live_runs`(`CONTRACTS.md:1050-1054` §16.7)가 더 낮으면 `at_capacity`로 돌아오고 항목은 `queued`에 남는다 |
| 열린 PR | 2 | `verifying` + `ready` 수가 이 값이면 새 빌드를 시작하지 않는다 |
| 일일 예산 | **필수, 기본값 없음** | 없으면 `software_factory`·`dark_factory`로 바꾸는 요청을 `409 daily_budget_required`로 거절한다. 오늘 쓴 금액이 넘으면 `paused(daily_budget)`. 새 시작만 막고 다음 지역 자정에 풀린다 |
| 항목 상한 | 꺼짐 | 켜면 넘은 항목을 `held(item_budget)`로 보내고 INBOX에 높은 우선순위로 올린다. 자동 중단은 하지 않는다(§7 H6) |
| 연속 실패 정지 | 3 | `failed`와 `held(ci_red)`가 연속 3건이면 `paused(failures)`. `Resume`이 풀고 수를 지운다. `too_large`, `protected_path`, `diff_incomplete`, `comment_policy`, 일시적 거절은 세지 않는다 |
| 자동 재시도 | 0회 | 실패한 run을 스스로 다시 시작하지 않는다(I4). 일시적 거절(`busy`, `on_hold`, `at_capacity`)은 실패가 아니라서 pass마다 다시 부른다 |
| 리뷰·수정 라운드 | 코어 정책 `review_rounds_max` | Desk는 라운드를 더하지 않는다. `REVIEW.md:5-9`의 상한을 넘는 재리뷰를 열 길이 Desk에 없다 |
| 크기 | 리뷰 대상 줄 1,000, 파일 50 (옛 TS는 5,000줄, 파일 제한 없음; `factory-api.ts:345-347`) | 넘으면 `held(too_large)`. 잠금 파일과 생성물은 `af-review-gate` 정책의 제외 목록을 따른다 |
| 보호 경로 | `.agent-flow/**`, `.github/**`, `LICENSE*`, 프로젝트의 vision 경로, 그리고 `limits.protectedPaths` | diff가 닿으면 `held(protected_path)` |
| diff 완전성 | 켜짐 | 매니페스트가 잘린 diff를 감지하면(`af-review-gate/src/manifest.rs:335`) `held(diff_incomplete)` |
| 주석 금지 정책 (2차 Phase 2) | 프로젝트 `noCommentPolicy` 따름 (기본 `false`) | `noCommentPolicy == true`일 때 `CONTRACTS.md` §7.7이 허용한 읽기 전용 `git diff`(`AfPort::diff`)를 `af-adr-lint` 주석 검사기로 평가해 새 주석 위반이 1건 이상이면 `held(comment_policy)`와 보통 우선순위 INBOX를 낸다. `noCommentPolicy == false` 기존 프로젝트에는 미적용(`af` 호출·계약 변경 0건). 연속 실패 정지에는 세지 않는다 |
| 신뢰 작성자 | `gh`가 로그인한 계정 + `limits.trustedAuthors` | 그 밖의 이슈는 `ignored`. `admit`으로 들어온 것은 `trust = admitted`로 표시가 남는다 |
| 접수 대상 | 공장을 켠 뒤 열린 이슈, 또는 라벨 `af-factory` | 그 전의 이슈는 라벨이 있어야 한다 |
| 접수량 | pass마다 3, 5분마다 | — |
| CI 대기 | CI가 10분 안에 시작하지 않으면 "CI 없음"으로 적고 `ready` | 옛 TS의 유예와 같다 |
| 기본 브랜치 CI 감시 (2차) | 120분 | 붉으면 `paused(regression)`와 INBOX |
| 자동 병합 | 끔. 켤 수 없다 | §3.7 |
| kill switch | — | §3.4 |
| boot-hold, E-STOP | — | pass의 문지기에서 끝난다. 기존 라우트 차단(`server:boot_hold.rs:109`)은 그대로다 |

`verifying(gates)` 실패 시 게이트 우선순위는 **`protected_path` > `diff_incomplete` > `too_large` > `comment_policy`**로 고정한다. `comment_policy`(2차 Phase 2)는 `run.done`과 `af publish`를 막지 않고 PR이 열린 뒤 `ready` 승격만 보류하며, `CONTRACTS.md` §7.7이 이미 허용한 읽기 전용 `git diff`(`AfPort::diff`)만 사용한다(§7.7 개정 없음). `af-factory-core`의 입출력 없는 경량 경계(§3.1)를 유지하기 위해 호스트(`server:factory/loop_task.rs`)가 `noCommentPolicy == true`일 때만 `af-adr-lint`로 평가한 순수 결과(위반 건수·요약)를 `GateEvalInput`으로 넘긴다.

일일 예산의 원본은 `af cost --since <지역 자정>`이다(읽기 전용·무잠금, `af:crates/af-cli/src/cost.rs:1, 40-59, 280-290, 479-485`, 출력 형식 `af-cost/1`, `currency: "USD"`, `valuation: "recorded_estimate_not_billing"`). 스키마상 `summary.{calls, usd, known_usd, usd_missing, total_tokens, known_total_tokens}`를 내보내며 `usd_missing > 0`이면 `summary.usd`는 `null`이 되고 `known_usd`에만 합계가 남는다. Desk의 usage 원장은 쓰지 않는다. 공장의 비용은 `af` run 안에서 생기기 때문이다. 실제 구독 로그인(`claude`/`codex`) run에서 `summary.usd`와 `summary.known_usd`에 어떤 값이 찍히는지와 최종 집계 필드 선택은 S8 첫 작업(R5)으로 실측 확인한다 `[미확인]`.

남는 위험 하나를 적는다. 예산 정지와 항목 상한은 이미 도는 run을 멈추지 않는다. 그 run이 쓸 수 있는 양은 코어 정책(`max_attempts`, `review_rounds_max`, `attempt`의 `budget_usd`; `af:crates/af-decl/src/policy.rs:22-24`, `:188-195`)이 묶는다. 그 묶음이 실제로 run을 끝내는지는 `[미확인]`이다. 동시 빌드 기본값을 1로 둔 이유가 이것이다.

## 5. 시험과 평가

### 5.1 층

| 층 | 대상 | 도구 | 명령 |
|---|---|---|---|
| 0 | `next()`, `plan()`, 검사, 지표 | 단위 시험. 입출력 없음 | `cargo test --manifest-path server-rs/Cargo.toml -p af-factory-core` |
| 1 | 상태 기계의 불변식 I1~I6과 변이 | 모델 검사 | `cargo run --release --manifest-path design/model/Cargo.toml --bin factory_loop_model` |
| 2 | `run_pass()` | `FakeGithub`, `FakeAf`, `FakeClock`. 잠들지 않는다. 시험이 pass를 직접 부르고 시계를 손으로 민다 | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server factory::loop_task` |
| 3 | HTTP부터 프로세스까지 | 가짜 `af` 스크립트(`tools.lock.json`), 가짜 `gh` 스크립트(`AFDESK_TEST_GH_BIN`) | `cargo test --manifest-path server-rs/Cargo.toml -p af-desk-server --test factory_loop_e2e` |

모든 층에서 모델과 네트워크 호출은 0건이다.

### 5.2 시나리오

| # | 시나리오 | 층 | 기대 | 끄면 실패하는 장치 |
|---|---|---|---|---|
| T1 | 신뢰 이슈 → `queued` → `building` → `run.done` → PR → 검사 통과 → `ready` | 2, 3 | `af start` 1회, `af publish` 1회, INBOX "병합 대기" 1건 | `RunDone` 검사를 빼면 `desired:"live"`에서 publish가 나가 실패 |
| T2 | run이 리뷰 상한에 닿아 `failed`로 끝남 | 2 | 항목 `failed`. `af start`가 다시 나가지 않음. 실패 1건 | 자동 재시도 0회 규칙을 빼면 두 번째 `af start`가 기록돼 실패 |
| T3 | (2차) 병합 뒤 기본 브랜치 CI가 붉음 → 정지 → revert run → 트리 역 검사 | 2 | `paused(regression)`. revert run이 대기열 맨 앞. 역이 아니면 `held` | 트리 비교를 빼면 역이 아닌 revert가 통과해 실패 |
| T4 | 일일 예산 초과 | 2 | `paused(daily_budget)`. 새 `af start` 0건. 진행 중 항목은 계속 감. 자정을 넘기면 풀림 | 예산 검사를 빼면 `af start`가 기록돼 실패 |
| T5 | 빌드 중 kill switch | 2, 3 | 새 `af start`·`af publish` 0건. PR 없는 run에 `af abort --cause user` 1회. Resume 전에는 다시 시작하지 않음 | 호출 직전 플래그 확인을 빼면 호출이 기록돼 실패 |
| T6 | 서버가 (a) `af start` 직전, (b) 직후, (c) `run.done`과 publish 사이, (d) publish 직후에 죽고 다시 뜸 | 2, 3 | 네 지점 모두 run 1개, PR 1개 | `request_id`를 미리 적는 것을 빼면 (b)에서 run이 둘 생겨 실패 |
| T6b | 공장 표를 모두 지우고 다시 뜸 | 2 | board의 같은 origin run을 이어받음. 새 `af start` 0건 | origin 조회를 빼면 `conflict_state`가 실패로 세어져 시험 실패 |
| T7 | 신뢰하지 않는 작성자 | 2 | `ignored`. `af` 호출 0건. `admit` 뒤 `queued`, `trust = admitted` | 신뢰 검사를 빼면 `af start`가 기록돼 실패 |
| T8 | 같은 이슈를 두 번 봄(접수 중복, 제목 수정) | 2 | 항목 1개 | 유일 색인을 빼면 항목 2개로 실패 |
| T8b | (3차) 같은 제목의 후속 이슈 | 2 | 열린 이슈에 잇고 새로 만들지 않음 | — |
| T9 | 크기 초과 / 보호 경로 / 잘린 diff | 0, 2 | 각각 `held(too_large)`, `held(protected_path)`, `held(diff_incomplete)`. `ready`가 되지 않음 | 각 검사를 끄면 `ready`가 돼 실패 |
| T9b | (2차 Phase 2) `noCommentPolicy == true` 프로젝트 PR diff에 금지 주석 1건 이상 추가 → 이후 `HeadMoved`로 주석 제거 커밋 반영 | 0, 2 | `held(comment_policy)`, 보통 우선순위 `"conflict"` INBOX(typed `pr`, `"주석 금지 위반"`) 1건, `ready` 미전이, 추가 `af` 쓰기 호출 0건, 연속 실패 카운터 0 증가 → `HeadMoved` 뒤 재검증 통과 시 `ready`·`pr_review` 복구 | `comment_policy` 게이트를 끄면 `verifying(ci)`·`ready`로 통과해 실패; 연속 실패 제외를 끄면 카운터가 올라 실패; `HeadMoved` 복구를 빼면 `held`에 고착돼 실패 |
| T9c | (2차 Phase 2) `noCommentPolicy == false` 프로젝트 PR diff에 금지 주석 추가, 또는 `noCommentPolicy == true`이지만 기존 주석만 존재·허용 예외만 추가 | 0, 2 | `comment_policy` 미발동, `verifying(ci)` 통과(`noCommentPolicy == false` 기존 프로젝트 동작 무변경) | `noCommentPolicy` 가드 또는 diff-only·허용 예외 판정을 끄면 오보류 `held(comment_policy)`가 되어 실패 |
| T9d | (2차 Phase 2) `comment_policy` 위반과 `protected_path`·`diff_incomplete`·`too_large`가 동시 발생 | 0, 2 | 고정 우선순위 `protected_path` > `diff_incomplete` > `too_large` > `comment_policy`에 따라 상위 사유로 `held` | 우선순위 순서를 바꾸면 하위 `comment_policy`가 상위 사유를 가려 실패 |
| T10 | `ready` 또는 `held(too_large\|diff_incomplete\|comment_policy)` 뒤 PR의 head가 움직임 | 2 | `verifying(gates)`로 돌아감 | head 비교를 빼면 `ready` 또는 `held`에 남아 실패 |
| T11 | boot-hold, E-STOP | 3 | pass가 문지기에서 끝남. `af`·`gh` 호출 0건 | 문지기를 빼면 호출이 기록돼 실패 |
| T12 | `af start`가 `at_capacity` | 2 | `queued`에 남음. 실패로 세지 않음 | 일시적 거절 구분을 빼면 `failed`가 돼 실패 |
| T13 | 사람이 터미널에서 그 run을 중단 | 2 | `failed`. Retry 전에는 다시 시작하지 않음 | I4를 빼면 `af start`가 기록돼 실패 |
| T14 | 연속 실패 3건 | 2 | `paused(failures)`. Resume이 풂 | 카운터를 빼면 접수가 계속돼 실패 |

수락 명령은 슬라이스마다 §6에 적었다. PR에는 그 명령의 출력을 붙인다.

### 5.3 결과 지표 (모델 호출 없음)

`af-factory-core`의 `metrics`가 `factory_item_events`와 git 이력에서 계산한다. 판정에는 쓰지 않는다. 연속 실패 정지가 읽는 값만 예외다.

| 지표 | 계산 |
|---|---|
| 14일 revert 비율 | 병합된 공장 PR의 병합 커밋 가운데 14일 안에 기본 브랜치에서 `This reverts commit <sha>`로 되돌려진 비율. `git log`로 센다(`warp-factory-final.md:100`의 약점 1) |
| 변경 크기 | 항목마다 리뷰 대상 줄과 파일 수(매니페스트) |
| 항목당 비용 | `af cost --run <run>` |
| 사람 개입 수 | 병합까지 항목에 달린 `Retry`, `Admitted`, `held` 해제, INBOX 건수 |
| 접수에서 `ready`까지의 시간 | 사건의 시각 차 |
| 첫 시도 통과율 | `Retry` 없이 `ready`에 간 비율 |
| 수정 라운드 | run 안의 라운드 수. board나 `af` 출력에서 읽을 수 있는지 `[미확인]` |

### 5.4 라이브 평가 (CI 밖, 사람이 돌린다)

`tools/skill-eval-loop`의 선례(ADR-0017 D5, `docs/adr/0017-ops-hardening-cache-hygiene-and-eval-boundaries.md:150-156`)와 리뷰 게이트 노트의 Q10 결정을 따른다.

- `tools/factory-eval/`에 작은 고정 저장소 3~5개를 둔다. 각 저장소에 이슈 문안과 숨긴 시험이 있다. 숨긴 시험은 그 저장소 작업 트리 밖에 둔다.
- `af-factory-eval run --live`는 소유자가 직접 돌린다. `CI=true`면 거부한다. 사례 수와 금액 상한이 기본으로 걸린다.
- `af-factory-eval score`는 기록된 결과만 읽어 숨긴 시험 통과율, 변경 크기, 비용, 사람 개입 수를 낸다. 호출 0건이라 CI에서 돌릴 수 있다.
- 리뷰어 판정을 사람의 판정과 견주는 일(`warp-factory-final.md:101`의 약점 2)은 리뷰 게이트의 평가 루프(같은 노트 §6.7)에 맡기고 여기서 다시 만들지 않는다.

## 6. 슬라이스

이슈 하나 = 패키지 하나 = 브랜치 하나 = PR 하나다. 모든 PR은 커밋 전에 `sh tools/lint-diff.sh --staged`가 0 위반이어야 한다. 아래 `cargo test`에는 `--manifest-path server-rs/Cargo.toml`이 붙는다.

| # | 내용 | 사용자가 얻는 것 | 수락 명령 | 의존 |
|---|---|---|---|---|
| S1 | (완료, #216 `a3b28e596`) `GET factory`와 tick 응답에 `worker{attached:false, reason}`. GPUI에 "작업자 미연결: 켜도 실행되지 않는다" 줄. 웹 공장 화면에 미연결 안내 | 켜도 왜 아무 일이 없는지 화면에서 안다 | `cargo test -p af-desk-server --test dark_factory_integration worker_status` 와 `cargo test --manifest-path experiments/desk-gpui/Cargo.toml -p desk-gpui factory_worker_status` | 없음 |
| S2 | (완료, #219 `a7d4e1584`. 공장 표는 `ensure_factory_schema` 대신 마이그레이션 `20261205120000_factory_loop_rs`) 마이그레이션 폴더 이전, `test_support::migrations_dir()`, `ensure_factory_schema` | `app/apps/server`를 지워도 서버가 뜬다 | `cargo test -p af-desk-db` 와 `grep -rl "app/apps/server/drizzle" server-rs experiments tools .github \| wc -l`이 `find_migrations_dir`의 후보 한 곳만 센다 | 삭제 커밋보다 먼저. 파일 104개를 고치므로 크기가 두 배를 넘으면 경로 교체와 스키마 추가로 나눈다 |
| S3 | (완료, #243 `b8a620f59` / `695f745e8`) `af-factory-core`: 상태, 사건, `next()`, `plan()`, 검사, 한도. `factory_loop_model.rs`와 변이 | 없음(토대) | `cargo test -p af-factory-core` 와 §5.1의 모델 명령(반례 0, 변이 18/18 검출) | 없음 |
| S4 | (완료, #250 `5fd24d9c8` / `0a62a09a0`) 포트 트레이트, `GhCli`, `AfInvokerPort`, `FakeGithub`, `FakeAf`, `FakeClock`, `AFDESK_TEST_GH_BIN` | 없음(토대) | `cargo test -p af-desk-server factory::ports` | S3 |
| S5 | (완료, #261 `614a42096`, 후속 #269 `642fb3dfd`; 일일 예산 입력·모드 게이트 #275 `d57b1c50f`) `FactorySupervisor`와 `run_pass()`의 1~4, 8, 10단계. 접수만 한다. `af start`는 부르지 않고 `worker.reason = "build_disabled"` | 신뢰 작성자의 이슈가 공장 화면에 "대기 중"으로, 그 밖은 "무시됨"으로 보인다 | `cargo test -p af-desk-server --test factory_loop_e2e intake_` (T7, T8, T11) | S2, S4, H5 |
| S6 | 빌드: `queued` → `af start` → board 관측 → `run.done` → `af publish` | 이슈가 PR이 된다 | `cargo test -p af-desk-server --test factory_loop_e2e build_` (T1의 앞 절반, T6, T6b, T12, T13) | S5(완료), **H1–H3(`df-h2h3` 계약 개정 PR), H4(A1 `#236`·A2 `#251`·A3 `#256`–`#267` 완료)** |
| S7 | 검사와 `ready`: 매니페스트, 크기, 보호 경로, CI, head 이동, INBOX | "병합 대기"가 INBOX에 온다. 큰 변경과 보호 경로는 사람에게 온다 | `cargo test -p af-desk-server --test factory_loop_e2e ready_` (T1, T9, T10) | S6 |
| S8 | 일일 예산, 항목 상한, 연속 실패, kill switch 중단, Resume | 하루 지출이 묶이고, 멈추면 멈춘다 | `cargo test -p af-desk-server --test factory_loop_e2e safety_` (T2, T4, T5, T14) | S7, H6 |
| S9 | 지표, scorecard 채우기, `af-factory-eval score` | 공장의 품질을 숫자로 본다 | `cargo test -p af-factory-core metrics` 와 `cargo run -p af-factory-eval -- score tools/factory-eval/fixtures` | S7 |
| — | **여기까지가 1차 출하다** | | | |
| S7b (2차 Phase 2) | 주석 금지 게이트 `held(comment_policy)`: `af-factory-core`(`HeldReason::CommentPolicy`, 우선순위, 연속 실패 제외) + 호스트 `loop_task.rs`(`noCommentPolicy == true`일 때 §7.7 읽기 전용 `git diff`로 `af-adr-lint` 평가 후 순수 결과 전달) + `factory_loop_model` 재검증 | `noCommentPolicy`를 켠 프로젝트의 공장 PR이 새 금지 주석을 넣으면 `ready` 승격을 보류하고 사람에게 알린다 | `cargo test -p af-factory-core` 와 `cargo test -p af-desk-server --test factory_loop_e2e comment_policy_` (T9b–T9d) 및 §5.1 모델 명령(반례 0) | S7 (S7 직후 별도 Phase 2 PR; `CONTRACTS.md` §7.7 무변경) |
| S10 | 병합 관측 뒤 기본 브랜치 CI 감시, 회귀 정지, revert run, 트리 역 검사 | 병합이 main을 깨면 멈추고 되돌릴 PR이 준비된다 | `cargo test -p af-desk-server --test factory_loop_e2e regression_` (T3) | S8 |
| S11 | 웹 어댑터, `set-type` | 웹에서도 공장을 본다 | 웹 단위 시험 `[제안: 명령은 그때 정한다]` | S7 |
| S12 | 문서 전용 변경의 자동 병합 | 문서 PR이 사람 없이 병합된다 | T-auto `[제안]` | `CONTRACTS.md` §16.6 개정(Q8), 리뷰 게이트의 `tier`·`eligibility`·`breaker` |
| S13 | 스카우트, 후속 이슈, 승인형 교훈 | 다크 팩토리 | — | S12, Desk의 GitHub 쓰기 결정 |

S6의 실제 run 확인(가짜가 아닌 `af`와 모델)은 시험으로 쓰지 않는다. 사람이 한 번 돌리고 출력을 PR에 붙인다(`IMPLEMENTER-GUIDE.md:65`).

## 7. 계약 변경이나 사람의 결정이 필요한 것

AGENTS.md 3항과 `IMPLEMENTER-GUIDE.md:80-94`에 따라 구현 전에 묻는다. 각각 하려던 것, 막는 것, 길을 적는다.

**H1. 공장을 다시 켜는 결정과 M7 착수.**
- 하려던 것: 이슈에서 일감을 받아 규칙으로 시작한다.
- 막는 것: T9가 공장을 껐다(`DESIGN.md:224`). "이슈에서 일감 받기"의 착수 조건은 "M2가 닫혔다. PM의 분해 품질과 비용을 실제 프로젝트에서 잰 기록이 있다"이다(`DESIGN.md:260`). 조건이 채워졌는지는 `[미확인]`이다.
- 길: (가) 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8)로 T9를 부분 개정하고 이 문서의 1차 범위를 M7의 첫 요소로 연다. S1~S5는 그 결정 없이도 할 수 있다(상태 변경이 없다). (나) 조건이 채워질 때까지 S5에서 멈춘다. 공장은 접수만 보인다.

**H2. 공장 루프가 `af` 동사를 이어 부르는 것.**
- 하려던 것: 루프가 `start` → (board에서 `run.done` 관측) → `publish`를 부른다.
- 막는 것: "조작 하나는 `af` 호출 하나다. `af` 호출을 이어 붙이는 서비스를 만들지 않는다"(`IMPLEMENTER-GUIDE.md:63`). "데스크톱이 결과를 해석해 다른 af 호출을 잇지 않는다"(`CONTRACTS.md:632` §7.2). 한편 호스트의 붙이기·대기열·진행 루프는 board의 안정 필드로 판단할 수 있다(`CONTRACTS.md:1164` §19).
- 길: (가) 계약에 "공장 루프"를 호스트 루프의 하나로 적고, 부를 수 있는 동사를 `start`, `publish`, `abort`, `status`, `cost`로 닫는다. 각 호출의 근거는 직전 호출의 결과가 아니라 board다. §3.5의 "공장 장부는 사본이 아니다"는 해석도 같은 개정에 넣는다. (나) `af publish`를 사람의 조작으로 남긴다. 공장은 `run.done`에서 멈추고 INBOX에 "PR 열기"를 올린다. 계약 변경이 없지만 사람 손이 한 번 더 든다.

**H3. 규칙으로 시작하는 것의 출처와 origin 표기.**
- 하려던 것: 신뢰 작성자의 이슈를 사람의 승인 없이 `af start --origin issue:<번호>`로 시작한다.
- 막는 것: `DESIGN.md:260`은 "사람이(또는 정해진 규칙이) 승인하면"이라고 하지만 `CONTRACTS.md:1111`(§18.4)은 `external` 출처의 시작을 막는다(역할을 깨우는 경우의 규칙이다). 원래 설계가 적은 `issue:<저장소>#<번호>`는 코어의 origin 문법 `^[a-z]+:[A-Za-z0-9_-]{1,64}$`에 맞지 않는다(`af:crates/af-cli/src/start.rs:5886-5894`, `control.rs:47-60`).
- 길: (가) "`software_factory` 모드 + 신뢰 작성자"를 정해진 규칙으로 계약에 적고 origin을 `issue:<번호>`로 정한다(원장이 저장소마다 있다). (나) 1차는 사람이 INBOX에서 항목마다 "시작"을 누른다. 계약 변경이 없고 무인 시작이 없다.

**H4. Rust 서버가 띄운 run을 누가 `run.done`까지 미는가.**
- 하려던 것: `af start` 뒤 run이 스스로 진행한다.
- 막는 것: 계약의 붙이기 루프(`CONTRACTS.md:652-675` §7.3)는 옛 TS에 있었고(`HEAD:app/apps/server/src/af/attach-loop.ts`) 작성 당시 Rust 서버에서는 찾지 못했다(`server:` 아래에 `"IDLE"` 카드 처리나 `scope exec` 호출부가 없다). 지금의 위임 경로가 실제 run을 끝까지 보낸 기록이 있는지는 `[미확인]`이다.
- 길: (가) S6 전에 사람이 실제 `af`로 위임 한 건을 돌려 확인한다. 끝까지 가면 그대로 쓴다. (나) 가지 않으면 붙이기 루프를 Rust로 옮기는 패키지를 S6 앞에 둔다. (다) `--managed`가 되는 Linux 호스트에서만 공장을 연다(`CONTRACTS.md:186`).
- 설계와 슬라이스: `design/SPEC/notes/af-attach-loop-rust.md` (§2·§5 A1/A2. 결정 기록 §10 H4에 따라 길 (나)로 닫혔고, A1 `#236`·A2 `#251`·A3 `#256`–`#267` 병합 완료).

**H5. 헤드리스 호스트에서 `gh` 읽기 자격.**
- 하려던 것: `gh issue list`, `gh pr view`를 서버가 부른다.
- 막는 것: 헤드리스 호스트의 GitHub 자격은 `af publish` 호출에만 실린다(`CONTRACTS.md:627` §7.1, `server:features/af_cli/cli.rs:832-834`).
- 길: (가) 1차 공장은 사용자가 `gh auth login`을 해 둔 기계에서만 켠다. 자격이 없으면 `worker.reason = "gh_unauthenticated"`를 보인다. 계약 변경 없음. (나) 읽기 전용 토큰을 같은 방식으로 `gh` 읽기 호출에 싣도록 §7.1을 넓힌다.

**H6. 예산을 이유로 한 자동 중단.**
- 하려던 것: 항목 상한을 넘은 run을 Desk가 중단한다.
- 막는 것: `af abort --cause`는 `user|hold`뿐이다(`CONTRACTS.md:210`). 비용 천장은 M7의 영구 장치로 코어에 두기로 돼 있고 착수 조건이 "한 달치 `cost.call` 기록"이다(`DESIGN.md:265`).
- 길: (가) 1차는 중단하지 않고 `held`와 INBOX로만 알린다(이 문서의 기본). (나) `--cause budget`을 계약에 더한다. (다) 코어의 비용 천장을 먼저 만든다.

이미 결정돼 있어 다시 묻지 않는 것: 자동 병합의 계약 개정(Q1·Q8), 게이트 결과를 캐시로만 두는 것(Q2), TS를 고치지 않는 것(Q3), 유료 평가는 소유자가 손으로 돌리는 것(Q10), 사람 승인의 증거는 `af` 원장의 사람 주체뿐인 것(Q11).

## 8. Class A/B 분류와 Unship 조건

| 분류 | 항목 | Unship 조건 |
|---|---|---|
| A (영구) | 항목 상태 기계와 I1~I6, kill switch·boot-hold·E-STOP 문지기, 일일 예산과 항목 상한의 존재, 신뢰 작성자와 보호 경로, 크기 검사 및 `held(comment_policy)` 결정적 diff 주석 검사 게이트의 존재(`noCommentPolicy == false` 무영향 보장), `request_id`를 미리 적는 것, `GithubPort`가 토큰을 다루지 않는 것 | 없음 |
| 정책 값 (사람이 정한다) | 동시 빌드 1, 열린 PR 2, 연속 실패 3, 크기 1,000줄·50파일, CI 유예 10분, 감시 120분, 프로젝트별 `noCommentPolicy`(기본 `false`) | 값만 바꾼다. A의 코드는 이 값이 없어도 안전한 쪽으로 닫힌다 |
| B (지울 수 있다) | 30초 폴링 pass | 코어가 사건 흐름(`af status --all --watch --events`, ADR-0025 §4)을 주면 구독으로 바꾼다 |
| B | `gh` 출력 해석(`GhCli`) | 코어가 이슈·PR·CI 상태를 board로 내보내면 지운다. `prs[]`는 이미 있다 |
| B | 키워드 유형 분류 | 이슈 템플릿이나 라벨이 유형을 항상 주면 지운다 |
| B | Desk 쪽 일일 예산 집계 | 코어의 비용 천장(M7)이 들어오면 지우고 코어 값을 읽는다 |
| B | 웹 어댑터(2차) | 웹 공장 화면을 걷어내면 함께 지운다 |
| B | 라이브 평가 실행기 | 프로바이더가 판별 품질 평가를 공식으로 주면 다시 본다 |

B의 코드는 `server:factory/github_gh.rs`, `loop_task.rs`의 주기 부분, `tools/factory-eval/`에만 둔다. `af-factory-core`는 B의 값을 읽지 않는다.

## 9. 위험과 확인하지 않은 것

| # | 내용 | 영향 | 다룰 곳 |
|---|---|---|---|
| R1 | `[미확인]` Rust 서버가 띄운 `af` run이 `run.done`까지 가는지 | 가지 않으면 S6 이후 전체가 붙이기 루프 이식에 묶인다 | H4, `design/SPEC/notes/af-attach-loop-rust.md` (§4.3·A1/A2). S6 전 사람의 확인 |
| R2 | `[미확인]` `af publish`가 만드는 PR 본문에 이슈 번호가 들어가는지(병합 때 이슈가 닫히는지) | 닫히지 않으면 항목이 `merged`인데 이슈가 열려 있다 | S6의 첫날 확인. 안 들어가면 `--title`에 번호를 넣는 것을 묻는다 |
| R3 | `[미확인]` 코어 조합이 리뷰어를 빌더와 다른 프로바이더로 둘 수 있는지 | 옛 TS의 "다른 프로바이더 리뷰"가 약해진다 | 코어 조합 확인. 안 되면 리뷰 게이트 노트의 평가 루프로 보완한다 |
| R4 | `[미확인]` 코어 정책의 `budget_usd`·`max_attempts`가 실제로 run을 끝내는지 | 예산 정지 뒤에도 run 하나가 계속 쓴다 | §4의 남는 위험. H6 |
| R5 | `[미확인]` 실제 구독 로그인(`claude`/`codex`) run에서 `af cost`(`af-cost/1`, `af:crates/af-cli/src/cost.rs:280-290, 479-485`)의 `summary.usd` vs `summary.known_usd` 값(`usd_missing > 0`이면 `summary.usd == null`) | 일일 예산을 금액으로 못 재면 토큰이나 run 수로 바꿔야 한다 | S8의 첫 작업 |
| R6 | `[미확인]` 대상 저장소의 기본 브랜치 CI 상태. 이 저장소는 CI를 켠 뒤 main head 49개 중 36개가 붉었다(리뷰 게이트 노트 `:25`) | PR의 CI가 계속 붉으면 `ready`가 나오지 않고 연속 실패로 멈춘다 | 공장을 켜기 전 기본 브랜치를 초록으로. 켤 때 상태를 보이는 것을 S7에 넣는다 |
| R7 | `[미확인]` `max_live_runs`를 정하지 않은 프로젝트에서 `af start`가 어떻게 답하는지(`CONTRACTS.md:1052` §16.7의 "없으면 2"가 기본값인지 종료 코드인지) | 종료 코드라면 설정 안내가 필요하다 | S6의 첫날 확인 |
| R8 | `[미확인]` 웹 공장 화면이 지금 Rust 서버에서 실제로 어떻게 보이는지 | S1의 웹 안내 범위 | S1에서 실행해 확인 |
| R9 | `[미확인]` 이슈 조회 주기(5분)가 `gh`의 호출 한도에 주는 부담 | 프로젝트가 많으면 조정이 필요하다 | S5에서 호출 수를 기록 |
| R10 | S2가 고치는 파일이 104개다 | 다른 브랜치와 충돌한다 | 다른 작업이 적을 때 한 번에 넣는다 |
| R11 | `dark_factory`·`software_factory` 모드인 기존 프로젝트가 1차 출하 뒤 예고 없이 빌드를 시작한다 | 사용자가 기대하지 않은 지출 | 일일 예산이 없는 프로젝트의 루프는 `paused(daily_budget_required)`로 시작하게 한다 `[제안]`. 기존 행에 예산이 있는지는 `[미확인]` |
| R12 | 이슈 본문이 워커를 유도한다(프롬프트 주입) | 신뢰 작성자만 받으므로 범위가 좁다. `admit`된 이슈는 위험이 남는다 | 신뢰하지 않는 입력 표시, 보호 경로, 사람 병합 |
| R13 | `[미확인]` `comment_policy` 위반 상세(`file:line`, `kind`)의 `GateReport` 저장·GPUI 표시 경로. (S7b는 `CONTRACTS.md` §7.7이 허용한 읽기 전용 `git diff`(`AfPort::diff`)와 `af-adr-lint`의 hunk 폴백(`synthesize_compact_content()`, `server-rs/crates/af-adr-lint/src/lib.rs:170`)만 사용하며 `git show <head_sha>:<path>`를 호출하지 않는다) | 전체 파일 본문 없이 diff hunk만으로 검사하면 문서 주석 위치 판정이 부분 문맥으로 제한될 수 있고(`user-project-no-comment-policy.md` §4.2), GPUI 보류 사유 표시 위치도 S7 배선과 맞춰야 한다 | 위반 상세 저장·GPUI 표시 경로는 S7 및 S7b(2차 Phase 2) 구현 시 확인. 향후 `git show <head_sha>:<path>` 기반 전체 파일 조회가 필요하면 별도 §7.7 결정·개정으로 다룬다 |

## 10. 결정 기록 (2026-12-05, 사용자)

사용자는 공장을 실제로 동작하게 하라고 지시했고("이것도 기능 동작되게 해줘"), 이어서 "권장안대로 진행"을 지시했다. 무인 동작이 목표이므로 각 항목에서 무인 동작을 막지 않는 길을 고른다.

| # | 결정 | 근거 |
|---|---|---|
| H1 | (가) 설계 변경 절차(`IMPLEMENTER-GUIDE.md` §8)로 T9를 부분 개정하고 1차 범위를 M7의 첫 요소로 연다 | (나)는 S5에서 멈춰 공장이 접수만 보인다. 사용자 목표와 맞지 않는다 |
| H2 | (가) 계약에 공장 루프를 호스트 루프의 하나로 적고 부를 수 있는 동사를 `start`, `publish`, `abort`, `status`, `cost`로 닫는다. 각 호출의 근거는 board다 | 호스트 루프가 board의 안정 필드로 판단하는 길은 이미 있다(`CONTRACTS.md:1164` §19). (나)는 PR마다 사람 조작이 필요하다 |
| H3 | (가) "`software_factory` 모드 + 신뢰 작성자"를 정해진 규칙으로 계약에 적고 origin을 `issue:<번호>`로 정한다 | 코어 origin 문법에 맞는다(`af:crates/af-cli/src/start.rs:5886-5894`). (나)는 무인 시작이 없다 |
| H4 | 붙이기 루프를 Rust로 옮기는 설계를 먼저 한다(별도 문서 `af-attach-loop-rust.md`). S6은 그 뒤다 | `CONTRACTS.md` §7.3 붙이기 루프가 Rust 서버에 없다(`server-rs/crates/af-desk-server/src`에 `scope exec`·`"IDLE"` 처리 없음). 옛 TS에는 `attach-loop.ts` 1,146줄이 있었다(`bf7a25fde:app/apps/server/src/af/attach-loop.ts`) |
| H5 | (가) `gh auth login`을 해 둔 기계에서만 켠다. 자격이 없으면 `worker.reason = "gh_unauthenticated"` | 계약 변경 없음 |
| H6 | (가) 예산 초과는 중단하지 않고 `held`와 INBOX로 알린다 | `af abort --cause`는 `user|hold`뿐이다(`CONTRACTS.md:210`). 계약 변경 없음 |

2026-12-06 반영 완료 (`df-h2h3`, 사용자 승인 안 A — 닫힌 5동사 `status`·`cost`·`start`·`publish`·`abort`, `af merge` 등 나머지 금지): H4(Rust 붙이기 루프 A1 `#236`·A2 `#251`·A3 `#256`–`#267`)와 S1–S5(`#216`, `#219`, `#243`, `#250`, `#261`, `#269`)가 병합된 뒤, H1·H2·H3 계약 개정(`CONTRACTS.md` §7.7 신설 및 §1·§7.1·§7.2·§18.4·§19·§20.2·§26.3·§26.4 개정, `DESIGN.md` T9 부분 개정·T11·§0.8·§13, `M1.md`, `IMPLEMENTER-GUIDE.md` §3 규칙 8·§8, `ADR-0002` §2.3, `design/model/factory_loop_output.txt`)을 한 PR로 반영했다. 이 PR이 병합되면 S6(빌드)에 착수한다.

2026-12-06 추가 결정 (`approved-2026-12-06-n.md`, 사용자 승인 안 A — 공장 `held(comment_policy)`): `CONTRACTS.md` §7.7은 개정하지 않는다(§7.7이 이미 허용한 읽기 전용 `git diff`만 사용하고 새 `af` 동사·`af abort`·`run.done` 차단을 도입하지 않으며, 세부 `HeldReason`과 게이트 검사는 이 설계 노트와 `af-factory-core`가 소유한다). 이 설계 노트에 `HeldReason::comment_policy`(§3.3), 전이표 및 고정 우선순위 `protected_path > diff_incomplete > too_large > comment_policy`(§3.3·§4), 연속 실패 정지 제외 및 I5 비대상(§3.3·§4), T9b–T9d 시험 행렬(§5.2), Class A·정책 값 경계(§8)를 확정하고, 코드 구현은 S7 직후 별도 Phase 2 PR(`S7b`)에서 진행한다.
