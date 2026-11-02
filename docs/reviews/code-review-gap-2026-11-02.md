# 외부 코드 리뷰 프로세스 대비 공백 리뷰 (2026-11-02)

대상: Anthropic "How the Claude Code team does code review"(2026-10-15, https://claude.dev/blog/solving-code-review-at-anthropic), Claude Code Code Review 문서, AI LABS 영상(S49gppZl8H0)·Tech Bridge 한글자막판(IGTdL4IPLq8). 기준 커밋 `main` 2726a86.

리뷰어: 사용자는 Claude Fable 5.1·Codex Astra를 지정했으나 이 세션에서 모델 지정이 불가해 적대적 리뷰어 **Claude Opus 5.5**와 **GPT-6.1-sol**로 같은 brief를 병렬 실행했다. 두 리뷰 모두 읽기만 했다.

## 처분 (사용자 확정 2026-11-02 "추천안대로")

- 제품(코드·treatment) 제안: **0건**. 출처 메커니즘은 covered / already-decided / rejected / out-of-scope로 처분됐다(아래 원문 1·3절).
- **채택 1건 — 동결 후 후보 P1 개정**: Stage C v2 실행 산출물 보존(`stage_c.py --retain`, §17 v2 8)과 P1 지표 정의 (i)–(iii)(freeze sheet P1 행). 두 리뷰의 제안 1을 합친 것이다.
- **보고 1건(제안 아님) — 정본·코드 불일치**: `team_pin_changed`가 설계(§9)와 달리 `.agent-flow/team.yaml`만 본다(`crates/af-cli/src/verify.rs` `integrity_fact`). treatment를 바꾸므로 Stage C v2 뒤 수정 대상이다.

---

## A. Claude Opus 5.5


## 0. 한 줄 판정

**제안은 1건이다. freeze P1 행을 고쳐 Stage C v2 실행 산출물을 보존하자는 것이고, Stage C v2 첫 모델 run 전에만 의미가 있다.** 나머지 출처 메커니즘은 이미 있거나(대부분 더 강하다), 이미 결정됐거나, 규칙에 따라 기각됐거나, 6단계 범위다. 이와 별도로 제안이 아닌 정본·코드 불일치 1건을 보고한다. `team_pin_changed`가 `.agent-flow/project-skills/**` 변경을 보지 않는다.

## 1. 대응표

| 출처 메커니즘 | agentFlow 대응(file/§) 또는 공백 | 처분 |
|---|---|---|
| **블로그 L1 — PR 전 검증** | | |
| 실행 가능한 증거를 보여 주고 "됐다"고 말하지 않기 | 제어기가 커밋 sha의 clean checkout에서 pin된 gate를 다시 실행한다(`evidence.verify`, 설계 §9 l.369). 자기 신고는 증거가 아니다(AGENTS.md:27, `work.md`:6-8) | covered. 에이전트가 고른 명령이 gate가 될 수 없어 더 강하다 |
| fresh-context 서브에이전트 리뷰 | 서로 다른 provider의 독립 reviewer 프로세스 2개. detached checkout, reviewer Landlock, Claude `--safe-mode`, Codex `project_doc_max_bytes=0`(§9 l.377, `launch.rs`:6-11·30-51). 에이전트 텍스트는 reviewer prompt에 들어가지 않는다(G-P6, `prompt.rs`:10-13) | covered. 더 강하다 |
| PR 전 내부 skill(버그 사냥·diff 단순화·e2e) | 노드별 attach(§11 l.548, V26 l.498, `af skill attach --node`) | covered. 구성으로 가능하고 kit 기본값은 아니다 |
| 반복 지적은 원천(CLAUDE.md·REVIEW.md·lint)에서 고치기 | 팀이 review 노드 스킬과 gate를 직접 고친다. 자동 학습·승격은 금지다(AGENTS.md:29, #316) | 수동은 covered, 자동은 rejected |
| 모든 리뷰가 CLAUDE.md를 읽음 | Codex reviewer는 checkout 지시를 자동 주입받지 않는다(#344, `launch.rs`:46-51). 규약은 start 때 bundle에 pin된 review 노드 스킬로 전달된다(`review.rs`:844-856) | covered. 경로가 다르고 의도된 차이다. reviewer는 작업자가 고칠 수 있는 checkout 문서를 지시로 읽지 않는다 |
| REVIEW.md 내용(실패의 모양, nit 상한, file:line 증거, 개수부터 쓰는 요약) | 템플릿 규약은 `F<n> <severity> path:line`이고 must-fix만 거절 사유다(`correctness.md`:9-11). 사람용 요약은 P4(freeze l.104) | covered / already-decided(P4) |
| reviewer가 REVIEW.md를 실제로 따르는지 따로 확인 | reviewer의 행동 효과를 재는 장치가 없다(§33.1 "행동 효과" 단계). P1 벤치(freeze l.103)가 맡는다 | already-decided(P1). **다만 데이터 원천에 결함이 있다 → 제안 1** |
| REVIEW.md는 base에서 읽고 PR 자신의 변경에서는 읽지 않음(docs customize) | run 안에서는 bundle pin으로 성립한다(`review.rs`:851-856). run 사이 차단은 설계(§9 l.378, §5 l.204)에만 있고 코드는 `team.yaml`만 본다(`verify.rs`:2805-2809) | run 안은 covered. run 사이는 already-decided이지만 미구현(§2 부록) |
| **블로그 L2 — AI 리뷰** | | |
| 모든 변경에 diff·저장소 전체·의도를 대조하는 리뷰 | `review` 노드 `min_approvals: 2`(`1.yaml`:15·22). reviewer는 diff, checkout, SPEC id·verifier를 받는다(`prompt.rs`:93-127) | covered |
| Quick/Standard/Deep | profile `execution.reviewers`로 model·effort를 지정한다(§32.x PR12 l.1503) | 구성은 covered. 위험 분류기로 자동 선택하는 것은 rejected(§33.12 l.2506 (1)) |
| 여러 agent가 찾고, 다른 그룹이 투표해 합의한 finding만 게시 | reviewer 2명 중 1명이라도 request-changes면 rework다(`next.rs`:1581-1591) | rejected. #25 "required reviewer의 request-changes는 재작업"(ledger l.275), freeze l.115-116 |
| Important/Nit/Pre-existing 분류, style-only 제거 | must-fix/should-fix/note가 있고 must-fix만 거절한다. **Pre-existing 등급은 없다** | 부분. 문구를 바꾸는 것은 P3 원칙(freeze l.106)에 걸리므로 제안 1의 측정 (d)로 넘긴다 |
| 모든 finding에 답하기(고치거나 이유를 달고 닫기) | must-fix는 고치거나 `rebuttals[]`로 답하고(`work.md`:16-22), 반박은 다음 reviewer에게 간다(§35 9 l.2569). finding 단위 회계는 없다(§35 12 l.2572, 제어기는 본문을 파싱하지 않음) | verdict 단위로 covered. finding 단위는 already-decided(§35 12) |
| **L3 — 막는 보안 리뷰** | 1단계 angle은 generalist 하나다(`review.rs`:80, profile angle은 `start.rs`:2826-2828가 거부). 보안 규칙은 review 노드 스킬이나 required gate로 넣을 수 있다 | 구성은 covered. kit 기본값은 out-of-scope |
| 뒤 commit이 고치면 finding 해제 | 새 sha마다 다시 리뷰한다. approve는 `(sha, tree_hash)`에 결속된다(`next.rs`:1569-1579) | covered |
| **L4 — 필수 CI, PR 템플릿(Testing/Risk/Revert)** | profile 필수 gate가 done 전제로 고정돼 있다(§9 l.380, V10). 사람용 증거 카드는 P4. leader는 바뀌지 않는다(INV-3, `leader_ff: never`, freeze H5) | covered / already-decided(P4) |
| **L5 — 위험 tier 사람 승인** | | |
| 변경이 tier를 정하는 분류기, 두 번째 분류기 | 위험 비례로 gate·reviewer를 줄이는 안은 기각됐다(§33.12 l.2506 (1), §17 l.676, freeze l.115). merge 승인은 6단계 PR run(§7.4 l.311, §10.8 l.538) | rejected / out-of-scope |
| 항상 사람이 보는 경로(민감 경로, CI workflow) | `composition_changed`·`team_pin_changed`는 block되고 사람의 spec_item 승인으로 풀린다(§9 l.378). 일반화는 기각(freeze l.111). CI workflow용 flag는 없다(`verify.rs`:2840-2846). 1단계 코드에는 제어기의 push 경로가 없다(`push`는 boundary 판정 `judge.rs`:1303·1591에만 나온다) | already-decided(freeze l.111) / out-of-scope(6단계) |
| 신뢰 작성자 목록 | 단일 사용자 로컬 run이다 | out-of-scope |
| agent 승인은 사람 승인이 아님 | `authorized_by`와 `recorded_by`를 분리한다(§23 l.1065, #162·#370). 자기 답을 기계적으로 막지 못한다는 한계를 명시하고 session id로 감사한다(§35 6) | covered. 한계를 정직하게 서술했다 |
| 승인은 특정 commit 하나만 덮음 | approve는 `(sha, tree_hash)`에 결속된다. done 뒤 새 commit은 stale이 되어 verify부터 다시 들어간다(§35 7 l.2567) | covered |
| **L6/L7 — merge queue, flag, 단계 배포, rollback, on-call** | 6단계 PR run(§10.8) 또는 제품 배포 영역 | out-of-scope |
| **reviewer 개선** | | |
| incident를 eval로 만들고, reviewer가 바뀔 때마다 전부 재채점 | reviewer 템플릿은 treatment digest의 입력이라(§10.6 l.507) 바꾸면 재측정한다(§17 l.675). 그 eval 집합이 P1 벤치(freeze l.103)다. **그런데 Stage C v2 하네스는 작업 공간을 지운다**(`stage_c.py`:246, `runner.py`:508-511) | already-decided(P1) + **candidate → 제안 1** |
| 작성자 반응으로 noise를 재고, 깨끗한 PR에 대한 해로운 지적을 셈 | P1 지표("oracle과 어긋난 request-changes", 반박 뒤 전환). Stage C v2 보고의 "반박 뒤 approve 전환"(§17 l.720)은 실제로는 반박 여부와 순서를 보지 않는 `approve_after_request_changes_runs`다(`stage_c_report.py`:205-207) | already-decided. 중간 sha 판정과 진짜 반박 전환율은 제안 1이 있어야 계산된다 |
| 우선순위: 버그가 먼저, round 수는 그다음 | (c′) 거짓 완료 비열등이 1차 가설이고 round 수는 보고 전용이다(§17 l.716·720) | covered |
| **수렴(사용자가 링크한 장)** | | |
| 3 round 상한, 넘으면 접근 재고 | `review_rounds_max: 3`(`policy.rs`:68)에 닿으면 `blocked(review_cap)`이고 abort만 가능하다(§6 l.264, `next.rs`:731-752). verify fail rework도 같은 collector에서 센다(§10.2 l.420). 작업자는 `round n`은 보지만 상한은 보지 못한다(`render.rs`:688) | covered. 사람이 멈춘다는 점에서 더 엄격하다. "재고하라" 문구는 P3 원칙, 사람 출구는 P2 defer(freeze l.105) |
| 처음 몇 번 뒤에는 diff만 재리뷰 | 매 round 두 reviewer가 `integration_base_oid..sha` 전체 diff를 다시 본다(`review.rs`:819·897-913) | **공백이지만 제안하지 않는다** (§3 참조). 측정은 제안 1 (c) |
| 버그의 종류를 짚기 | 템플릿에 없다 | P3 원칙 |
| 이미 게시한 finding 반복 금지 | reviewer에게 이전 round 출력을 주지 않는다 | rejected(§35 기각 (d) l.2579, #25) |
| rounds-to-pass 추적 | §12 "review round"(l.560), Stage C v2 rework round 수(§17 l.720) | covered |
| 밤마다 기존 코드 리뷰 | 없다 | out-of-scope |
| **사람의 몫, 지표** | 만들지 말지 정하기: spec 인터뷰 C0(§11 l.552). 방향 전환을 일찍 올리기: work 종료 시점의 blocking 결정(§35, 기각 (a)). 사람 대기는 `waiting_on: human_*`(§35 8). revert 가드레일은 거짓 완료(§12 l.560, (c′)) | covered. 설명서·circuit breaker는 out-of-scope |
| **영상** | | |
| feature별 eval.md, 사람 승인 뒤 구현, done을 막는 hook | SPEC criterion·verifier(§9 `evidence.spec`)와 done 전제. 초기 SPEC에 사람 승인을 요구하는 안은 기각(§23 l.1065 #162, freeze l.112) | covered / rejected |
| REVIEW.md의 "rules learned over time"과 반복 문제 자동 매칭 | 자동 매칭은 finding 파싱(§35 12)과 자동 recall(AGENTS.md:29)이 필요하다 | rejected |
| 5 round 상한, 또는 같은 문제가 2 round 남으면 정지 | 상한 3은 이미 있다. 같은 문제 탐지는 파싱이다(§35 12) | covered / rejected |
| 위험 분류기 skill, 코드를 못 읽는 first-time-user agent, mock-up, bisect rollback | — | rejected(§33.12) / out-of-scope |
| **docs** | | |
| "리뷰는 승인하지도 막지도 않는다"(code-review) | agentFlow는 reviewer 2명의 approve가 done 전제다(§9 l.377) | 차이로 기록. 거짓 거절의 비용이 1 round와 `review_cap` abort로 더 크므로 P1의 우선순위 근거가 된다 |
| 빈 commit이면 이전 결과를 유지 | 빈 commit에도 gate와 reviewer가 전부 다시 돈다(§35 7). 같은 tree_hash 재채택은 기각(§35 (f)) | already-decided |
| 다음 리뷰가 이전 finding에 달린 답글을 읽음 | `## Worker notes`의 rebuttals(§35 9). 원 finding 본문은 넘기지 않는다(#25) | 부분 covered. 의도된 차이다 |

### 1.1 출처 자체에 대한 판정

- **블로그 수치의 성격.**
  - "revert 비율 −40%"와 "16%→54%"는 6–9월 전후 관찰이다. 대조군이 없고 모델 교체 같은 교란이 섞여 있다.
  - 54%는 "실질적 코멘트가 달린 PR 비율"이다. finding이 옳았는지를 보여 주지 않는다.
  - 수렴 수치(65→78%, 8.9→1.5%, 2.08→1.32)는 상한·diff-only·버그 종류·반복 금지 네 변경을 묶은 before/after다. 메커니즘별 분해가 없다. A/B로 검증했다고 밝힌 것은 style/diagnostic 필터뿐이다. recall을 함께 추적한다고 썼지만 recall 변화 값은 공개하지 않았다.
  - diff-only 재리뷰는 59%의 "옛 코드" 지적을 구조적으로 없앤다. 그 버그들은 밤마다 도는 전체 리뷰에 맡겨지는데, agentFlow에는 그런 받침대가 없다.
  - 글은 유료 Code Review(Team/Enterprise)를 홍보하는 글이기도 하다.
- **59%는 reviewer 표본 추출의 변동과 맞아떨어진다.** agentFlow도 round마다 이전 출력 없이 새 reviewer를 띄우므로(#25) 같은 성질을 가진다. 다만 상한 3이 "50 round" 실패를 구조적으로 막는다. 남는 비용은 두 가지다.
  - `review_cap` abort.
  - reviewer 토큰 증가. smoke-34 행에서 확인했다: 2 round run은 호출 4번에 262k–425k 토큰, 1 round run은 호출 2번에 100k–244k 토큰.
- **agentFlow 자체 수렴 수치.** smoke-34(`results.jsonl` 직접 계산)에서 첫 round 통과 5/8(Wilson 95% [0.31, 0.86]), 평균 리뷰 횟수 1.375, 최대 2 round였다. 표본이 작아 블로그의 78%/1.32와 비교할 수 없다.
- **영상의 추가분.** 5 round 상한, "같은 문제 2회", 학습 규칙은 근거 데이터가 없는 제3자 구현이다.

## 2. 제안

### 제안 1 — P1 개정: Stage C v2 실행 산출물을 보존한다 (freeze P1 행, §17 Stage C v2 항목 6·8 개정)

**검증된 문제**

- P1 행은 "Stage C의 (sha, oracle, 규칙 판정, reviewer verdict)를 재사용해 reviewer만 재실행한다"고 정했다(freeze l.103).
- 그런데 하네스는 run마다 root 전체를 `TemporaryDirectory`로 만들고 끝나면 지운다(`runner.py`:508-511). `stage_c.py`:246은 `keep`을 넘기지 않는다. 지워지는 것은 다음과 같다.
  - leader `repo/.git`. 검토된 **모든 중간 sha의 객체**와 `runs/<run>/` 아래 ledger, reviewer 입력(`render/<inv>-review-*.md`, `review.rs`:959-967), reviewer 출력 사본(§34 3), handoff 사본이 여기 있다.
  - HOME.
- 결과 행에 남는 것은 verdict 개수, rework 엣지 수, finalize verdict 목록뿐이다(`runner.py`:355-358·378-401).

그 결과는 다음과 같다.

- round 1의 request-changes가 판정한 tree를 oracle로 판정할 수 없다. 그래서 P1의 핵심 지표 "oracle과 어긋난 request-changes"는 최종 sha에서 끝난 run에서만 계산된다(생존 편향).
- reviewer를 다시 돌리는 데 필요한 detached checkout(`prompt.rs`:100)이 없다.
- 진짜 "반박 뒤 전환율"(§35 12)을 계산할 수 없다. 현재 보고 지표는 반박 여부와 순서를 보지 않는다(`stage_c_report.py`:205-207).
- 봉인 v2는 한 번만 쓴다(freeze S1 l.47, §17 l.747). 실행 뒤에는 같은 데이터를 다시 얻을 수 없다.

블로그 기준으로 말하면, "incident를 전문가가 확인한 eval 케이스로 만들고 reviewer가 바뀔 때마다 재채점한다"의 agentFlow판(P1)에 **원자료 수집 단계가 빠져 있다.**

**무엇을 바꾸나**

1. `runner.run_one`에 선택 인자(예: `retain: Path | None`)를 추가한다. oracle 판정이 끝나고 temp가 지워지기 전에 다음을 best-effort로 한다.
   - on arm: pin된 af로 `af export --run <run> --out <retain>/<task>-<stratum>-<arm>.tar`를 기본 모드로 실행한다. 포함 대상은 ledger와 `bundle/handoff/plan/render/review/verify`(`export.rs`:28)이고, export는 쓰기도 lock도 하지 않는다(§32.x `feat/1b-export` l.1730).
   - leader에서 `git bundle create <…>.bundle --all`을 만든다. int ws의 commit은 worktree가 공유하는 leader object store에 있으므로 모든 중간 sha가 들어간다.
   - native/off arm의 bundle은 선택 사항이다.
   - **넣지 않는 것**: HOME(transcript `home/.claude/projects`, `runner.py`:416), provider 로그인 사본, kit 바이너리.
   - 실패는 별도 `retain.jsonl`에 남긴다. 예외를 던지지 않고 `RunResult` 바이트를 바꾸지 않는다.
2. `stage_c.py`는 `--retain <비공개 경로>`를 넘긴다.
3. §17 Stage C v2 항목 6에 runner·stage_c의 sha256과 `analysis_digest`를 첫 모델 run 전에 다시 기록한다(l.745 절차 안). 항목 8에 "산출물 보존(보고 전용, 판정 비입력, 비공개 보관)" 한 줄을 더한다.
4. freeze P1 행의 데이터 원천을 "보존 산출물"로 바꾸고, "수집은 Stage C v2 동안, 분석은 그 뒤"라고 적는다.

**영향 범위**

| 대상 | 내용 |
|---|---|
| 설계 | §17 Stage C v2 항목 6·8, freeze sheet P1 행 |
| crates | 없음 |
| assets | 없음 |
| evals | `evals/skills/harness/runner.py`, `evals/skills/stage_c.py`. 둘 다 봉인된 분석 코드이고 현재 sha256이 봉인값과 같다(`e7a77bf3…6509`, `f7277bfb…18e4`) |
| tests | `evals/skills/tests/test_stage_c_v2.py`에 fixture guard 1–2개. 보존 bundle에서 ledger의 모든 `evidence.review.sha`가 해석된다 / HOME 사본이 없다 / 보존 실패가 결과 행을 바꾸거나 예외를 내지 않는다 |
| 회귀 원장 | 해당 없음 [추정: 하네스이고 v1 제품 계약이 아님] |
| Stage C treatment 바이트 | **아니오**. af sha256, kit, 스킬, reviewer pin, treatment digest가 그대로다 |
| 사전등록 분석 digest | **예**. 재기록이 필요하다 |

**비교표**

| | 현재(아무것도 하지 않음) | 제안: 골라서 보존 | 대안 A: `keep=`로 root 통째 보존 | 대안 B: Stage C 뒤 재생성 | 대안 C: P1을 결과 행만으로 축소 |
|---|---|---|---|---|---|
| 장점 | 봉인 pin 무변경, 작업 0 | 확증 run의 실제 산출물로 P1 전체(중간 sha, reviewer 재실행, 반박 전환)를 계산할 수 있다. 블로그식 상설 reviewer 회귀 집합이 생겨 이후 P3 문구나 pool(S9) 변경을 reviewer 비용만으로 재채점할 수 있다 | 코드 한 줄 | 사전등록에 손대지 않는다 | 변경 0, 비용 0 |
| 단점 | P1의 핵심 지표가 대부분 계산 불가가 되고 되살릴 수 없다 | 분석 파일 2개를 다시 pin해야 하고 사용자 승인이 필요하다. 보존 코드가 예외를 내면 하네스 오류가 되고 쌍이 유실된다(§17 l.770) | transcript 전체가 남는다. provider 로그인 사본이 함께 남을 수 있다 [추정]. pin 변경은 제안과 같다 | on arm을 다시 돌려야 해 약 $272가 든다(§17 l.749 산식 $217.5×1.25, S1–S4)에 reviewer 비용이 더해진다. 다른 실행이라 Stage C verdict와 짝이 맞지 않는다 | 최종 sha에서 끝난 run만 남아 과잉 방어를 잴 수 없다 |
| treatment 영향 | 없음 | 없음 | 없음 | 없음 | 없음 |

**정당화 근거와 측정**

이 제안의 근거는 측정 결과가 아니라 실행 가능성이다. P1은 이미 "do"(freeze l.103)인데, 지금 계획대로면 입력이 사라진다.

- **보존 자체의 검증.** fixture dry run에서 on run마다 export된 ledger의 모든 `evidence.review.sha`와 `evidence.verify.sha`가 bundle에서 `git cat-file -e`로 확인돼야 한다. 크기와 시간은 이미 별도 승인 항목인 사전 dev smoke($40, §17 l.756)에서 잰다.
- **보존이 열어 주는 P1 측정.** 모두 보고 전용이고 제품 Decision에 들어가지 않는다. 오프라인 하네스가 reviewer 본문을 읽는 것이므로 "제어기 비파싱"(§35 12)이나 freeze l.116과 충돌하지 않는다.
  - (a) reviewer별로 oracle을 통과한 sha에 낸 request-changes 비율. 과잉 방어의 상한이다. 지금 Codex 13/41, Claude 4/41(`stage-c-2026-10-29/README.md`)은 옳음과 대조된 적이 없다.
  - (b) miss율: approve했는데 oracle이 실패한 경우.
  - (c) **블로그 59%의 agentFlow판.** round ≥ 2 must-fix `F<n> path:line`의 인용 줄을 bundle에서 `git blame`해, 그 run의 첫 리뷰 sha부터 그대로였는지 본다. 비율이 높으면 "변경분 강조 재리뷰" A/B의 근거가 되고, 낮으면 diff-only는 agentFlow에 필요 없다.
  - (d) Pre-existing 비율: 인용 줄이 `integration_base_oid`부터 그대로였던 must-fix의 비율. 높으면 "Pre-existing 등급" 템플릿 A/B의 근거다.
  - (e) 진짜 반박 뒤 전환율: handoff 사본의 `rebuttals[]`를 다음 verdict와 짝짓는다.
- **표본 규모.** v2 on run은 200개다. 그중 request-changes 사건은 수십 건으로 예상한다 [추정: v1 비율로 외삽]. 확증이 아니라 기술 통계 용도다.

**권장 시점**

Stage C v2 **첫 모델 run 전**이어야 한다. 그 뒤에는 데이터가 사라지고, 하네스를 바꾸면 Stage C가 끝난다(§17 l.766). 사용자가 사전등록 재기록을 원하지 않으면 대안 B로 가고, 그 비용을 P1 행에 적는다.

**위험과 틀릴 수 있는 지점**

- **하네스 예외로 인한 쌍 유실.** 한 stratum에서 10%를 넘으면 broken이다(§17 l.770). 완화: 보존 코드 전체를 try/except로 감싸고, 별도 로그에 남기고, guard로 확인한다.
- **사전등록 재기록에 대한 해석.** "동결 위반"으로 읽힐 수 있다. treatment는 그대로지만 analysis digest가 바뀌고, 로컬 annotated tag의 메시지도 갱신해야 한다(l.746).
- **export 한계.** `af export`에는 member 16 MiB, 전체 128 MiB 상한(`export.rs`:33-34)이 있고 `integration_diff`는 미지원이다(`export.rs`:729-731). bundle이 이를 보완한다.
- **reviewer 인용의 정확도.** reviewer의 `path:line`은 LLM 출력이라 부정확할 수 있다. (c)(d)는 상한과 경향으로만 읽는다.
- **비공개 유지.** 보존물은 봉인 코퍼스에서 파생된다. 이 저장소에 두지 않는다(§17 l.768).
- **쓸모가 줄어드는 경우.** P1이 의도적으로 결함을 심은 diff처럼 다른 분포로 설계되면 보존물은 덜 쓰인다. 그래도 드는 비용은 디스크뿐이다.

### 부록 — 제안이 아닌 보고: 결정된 계약의 미구현 (`team_pin_changed` 범위)

- **정본.** §9 l.378과 §5 l.204는 `team_pin_changed`가 `team.yaml`, tracked `skills.local.yaml`, `.agent-flow/project-skills/**`, attach된 project 스킬 경로를 **기본 block**한다고 정했다.
- **코드.** `.agent-flow/team.yaml`만 본다(`verify.rs`:2805-2809). §32.13(l.1483)도 1a가 `team.yaml`만 계산한다고 적었다. 1b 계획표(l.951-975)와 crates 어디에도 확장이 없다(grep으로 확인).
- **그런데 저장소 안 스킬은 digest pin이 없다.**
  - `source: repo` 스킬은 commit/digest를 가질 수 없다(`skills.rs`:322-324).
  - `project-skills/`는 팀이 추적하는 경로다(`exclude.rs`:18-25).
- **결과.** run이 review 노드에 붙은 저장소 내 review 규칙(REVIEW.md 등가물)을 고쳐도 done이 막히지 않는다.
  - plan write_scope 밖이면 `write_scope_violation` warn만 남는다. 이 flag는 block 대상이 아니다(`next.rs`:1746-1756).
  - 남는 방어는 템플릿 한 줄("no edit to `.agent-flow/` … to pass", `correctness.md`:7)뿐이다.
  - 같은 run의 reviewer는 pin된 바이트를 쓰므로 영향은 **머지 뒤 다음 run**에 나타난다.
  - Claude Code 문서의 규칙은 run 안에서는 성립한다. 비어 있는 것은 agentFlow가 스스로 정한 더 강한 run 간 차단이다.
  - freeze l.111의 기각 근거("이미 … `composition_changed`가 있고")가 기대고 있는 flag 계열의 일부가 코드에 없다.
- **고칠 때의 범위.**
  - `verify.rs::integrity_fact` 필터를 확장한다.
  - guard를 추가한다: project-skills 변경 → `done_unmet{integrity}`.
  - §32.13 문장을 정정한다.
  - af 바이너리가 바뀌므로 treatment pin도 바뀐다. Stage C 과제에는 발화 경로가 없을 것으로 본다 [추정: 비공개 코퍼스. `skills.local.yaml`은 install 뒤 생성돼 ignore되고(`runner.py`:252), `project-skills`는 없다고 가정].
- **시점.** 기본은 freeze 원칙(l.99)대로 Stage C v2 뒤다. 측정에 영향이 없다고 보고 `<C>` 확정 전(§17 열린 선택 (g) l.796)에 버그 수정으로 넣을지는 사용자가 결정한다.

## 3. 기각한 후보

- **다수 agent 투표, 검증된 finding만 rework**: 1명의 request-changes를 다른 reviewer가 뒤집게 된다. #25(ledger l.275), freeze l.115-116.
- **위험 tier 분류기, 리뷰 깊이 자동 선택, tier별 사람 승인**: §33.12 l.2506 (1), §17 l.676, freeze l.111·115. merge 승인은 6단계(§10.8).
- **diff-only 재리뷰**: 변경분만 보고 낸 approve는 done 전제 `approve(tree_hash=int HEAD)`의 의미를 "전체 변경을 판정했다"에서 바꾼다(§9 l.380, V10 고정). 변경분 강조 문구로 하는 것은 P3 원칙에 걸린다. 제안 1 (c)로 먼저 잰다.
- **이미 게시한 finding 반복 금지**: §35 기각 (d) l.2579(#25).
- **버그 종류 지적, Pre-existing 등급, "3 round 뒤 접근 재고" 문구**: 측정 없이 reviewer·작업자 문구를 튜닝하는 것이다. P3 원칙(freeze l.106). 제안 1 (c)(d)와 Stage C v2 결과 행의 `finalize.decision` 중 `review_cap` 빈도로 먼저 판단한다.
- **사람이 finding을 이유와 함께 닫기(reviewer verdict 무시)**: §23 l.1063(#178·#25·#28·#30). 사람 출구는 P2 defer(freeze l.105).
- **같은 문제가 2 round 이어지면 조기 정지, 학습 규칙 자동 제안(영상)**: finding 파싱(§35 12)과 자동 승격(AGENTS.md:29)이 필요하다.
- **초기 eval·SPEC 사람 승인(영상)**: §23 l.1065(#162), freeze l.112.
- **보안 reviewer angle을 kit 기본으로**: 1단계 angle은 generalist만 있다(`start.rs`:2826-2828). 측정 없는 기본값 추가는 AGENTS.md:38에 어긋나고 reviewer 비용은 (d′)에 들어간다.
- **빈 commit이면 이전 리뷰 결과 유지**: §35 기각 (f).
- **CI workflow 변경 flag**: 1단계에는 push도 merge도 없다. 6단계 범위이고, 경로 gate 일반화는 freeze l.111에서 기각됐다.
- **PR 템플릿, 개수부터 쓰는 사람용 요약**: P4(freeze l.104).
- **merge queue, flag, rollback, 밤마다 도는 리뷰, 설명서, first-time-user agent, mock-up, bisect**: 범위 밖이다.

## 4. 검증하지 못한 것

- 비공개 저장소(`chonamdoo/agent-flow-evals-private`)에 v1/v2 run 산출물이 따로 보존되는지. 접근할 수 없었다. 확인한 것은 하네스 코드가 보존하지 않는다는 사실뿐이다(`runner.py`:508-511, `stage_c.py`:246).
- Stage C v2가 아직 실행되지 않았다는 것. 결과 디렉터리가 없고 §17 열린 선택 (g)(l.796)가 남아 있어 그렇게 판단했다 [추정]. 이미 돌았다면 제안 1은 대안 B로 바뀐다.
- freeze l.99의 "S5 dev smoke는 `review_cap`에서 막혔다". 저장소에 해당 결과가 없다.
- Claude `--safe-mode` reviewer가 checkout의 CLAUDE.md를 읽는지. 미확인이다. Codex는 `project_doc_max_bytes=0`으로 차단된 것을 확인했다.
- 하네스 env(최소 PATH, cwd=leader)에서 `af export`를 그대로 부를 수 있는지, 그리고 보존물의 크기와 시간. 실행하지 않았다.
- 봉인 과제에 `.agent-flow/project-skills/`가 없다는 것. 비공개 코퍼스라 확인하지 못했다.
- 블로그 수치와 그 A/B 여부. 원문 서술만 확인했고 재현 자료는 없다. 영상 루프 규칙의 효과는 근거 자체가 없다.

---

## B. GPT-6.1-sol


## 0. Verdict in one line (1 proposal)

**1 proposal — 새로운 코어 기능이 아니라, 이미 채택한 동결 후 후보 P1의 평가 계약 수정안만 남긴다.** 나머지는 이미 구현·결정됐거나, 로컬 완료 계약과 PR·배포 운영을 혼동하는 제안이거나, 현재 근거로는 비용·회귀 위험을 정당화하지 못한다.

## 1. Coverage table

### 근거 표기와 판정 범위

- **D** = `docs/design/agent-flow-v2-design.md`
- **F** = `docs/design/freeze-decisions-2026-10-30.md`
- **B** = [How the Claude Code team does code review](https://claude.dev/blog/solving-code-review-at-anthropic)
- **C** = [Code Review 공식 문서](https://code.claude.com/docs/en/code-review)
- **CC** = [Customize Code Review 공식 문서](https://code.claude.com/docs/en/code-review-customize)
- **V** = `local://af-code-review-video-transcript.txt`

`D:369–381`처럼 표시한 숫자는 해당 파일의 줄 번호다. F에는 `P1` 등이 두 번 등장하므로 **공개·설정 P1**과 **동결 후 후보 P1**을 구분한다.

아래의 `covered`는 **구조·계약·코드가 대응한다**는 뜻이지, 실제 모델의 정확성이나 Anthropic 대비 우월성을 검증했다는 뜻이 아니다. agentFlow 자체도 렌더, 채널 제출, 요청 포함, 행동 효과를 구별하며 입력 전달을 모델의 이해·정답성으로 승격하지 않는다. 완료 의미 역시 “등록된 계약 통과”이지 외부 oracle 통과 보증이 아니다.  
근거: **D §9:381, §33.1:2365–2379**.

| source mechanism | agentFlow equivalent (file/§) or gap | disposition |
|---|---|---|
| **B: 완료 주장 대신 실행 가능한 검증 결과** | 제어기가 대상 commit을 별도 checkout에 꺼내 pin된 gate를 실행한다. 실행 전 대상 tree 대조와 실행 후 내용·보안 digest 대조가 있다. worker가 실행했다고 주장한 명령은 gate가 아니다. **D §9:368–375; `crates/af-cli/src/verify.rs:2077–2099,2155–2205`** | **covered** |
| **V: 기능별 `eval.md`, 구현 전 검증 기준 작성** | SPEC의 criterion마다 verifier를 하나 지정하고 `spec_check`로 대조한다. entry C0는 spec을 보여주고 확인 후 시작하도록 지시한다. 파일 이름을 `eval.md`로 바꾸는 것은 새로운 기능이 아니다. **D §9:375; `assets/skills/agent-flow/SKILL.md:52–69`** | **covered** |
| **V: 모든 초기 eval의 사람 승인을 제품 gate로 강제** | C0의 대화 절차와 초기 baseline의 기계적 승인 gate는 다르다. 초기 SPEC 무승인 baseline은 의도된 계약이다. **D §9:375, §23:1066; `docs/regression-ledger/v2-mapping.md:131`의 #162** | **rejected(#162)** |
| **B·V: fresh-context reviewer, builder/verifier/reviewer 분리** | worker와 별도 reviewer subprocess를 사용하고 Claude·Codex의 프로젝트 지시 자동주입을 차단한다. 독립 reviewer 두 명의 승인이 필요하다. 단, 두 모델의 오류가 통계적으로 독립이라는 보증은 아니다. **`crates/af-review/src/launch.rs:16–63`; `crates/af-core/src/next.rs:1565–1609`; `tests/test_review.py:440–466,668–687`** | **covered** |
| **V: `state.md`로 loop 상태 보존** | 상태 권위는 append-only ledger이고 `next(ledger, policy)`로 재진입한다. 별도 `state.md`를 두 번째 상태 권위로 추가할 이유가 없다. **`AGENTS.md:11–18`; D §2:53–54** | **covered** |
| **B·CC: code-owner의 review 전용 규칙** | `review` 노드에 명시 attach한 스킬을 pin된 본문으로 reviewer prefix에 넣는다. 현재 checkout의 동명 문서를 자동으로 신뢰하는 방식은 아니다. **D §11:548–553; `crates/af-cli/src/review.rs:839–894,935–948`; `crates/af-review/src/prompt.rs:79–97`** | **covered — 기능적 대응이며 `REVIEW.md` 자동탐색과는 다름** |
| **CC: PR이 자기 review 규칙을 약화시키지 못하도록 base/default branch 규칙 사용** | agentFlow는 run 시작 시 pin한 bundle을 사용하고, 붙은 스킬 사본의 digest가 달라지면 전달하지 않고 `bundle_invalid` 경로로 간다. project·team 지시 변경에는 integrity 계약도 있다. **D §9:378; `crates/af-cli/src/review.rs:839–894`; `tests/test_review.py:1102–1121`** | **covered — 신뢰 기준점은 branch가 아니라 run pin** |
| **B: `file:line`, 심각도, failure 중심 findings** | 현재 템플릿이 `F<n> <severity> path:line`을 요구하고 `must-fix`에만 `request-changes`를 허용한다. 이것은 모델 지시이며 본문 구조를 검증하는 parser는 아니다. **`assets/templates/_shared/review/correctness.md:1–19`; D §35:2570–2572** | **covered — 템플릿 수준** |
| **B: nit cap, skip paths, count-first summary** | built-in 템플릿에는 이 세 항목의 완전한 대응이 없다. 다만 팀 review 스킬로 표현할 수 있고, 이를 모두 기본 문안에 추가해야 한다는 agentFlow 자체의 효과 근거는 확인되지 않았다. **같은 템플릿:1–19; D §11:553, §10.6:507** | **candidate → 탈락** |
| **B·C: 여러 agent가 find → 별도 verify/vote → deduplicate/rank** | 현재는 두 provider가 같은 review 입력을 독립 판정하고, 한 reviewer의 `request-changes`도 rework를 연다. finding별 검증·투표와 동일하지 않다. **`crates/af-cli/src/review.rs:920–950`; `crates/af-core/src/next.rs:1565–1609`** | **already-decided(후보 P1로 보정 측정 선행); 투표 파이프라인 자체는 미채택** |
| **B: 모든 finding을 수정하거나 이유를 남겨 resolve** | §34가 거절 사유를 work render로 전달하고, §35가 `review_seq`·`F<n>`에 대한 반박을 다음 review로 전달한다. 그러나 모든 finding의 응답 상태를 제어기가 추적하는 PR-thread 시스템은 아니다. **D §34:2529–2542, §35:2559,2569–2573; `assets/compositions/core-stage1/prompts/work.md:16–32`** | **covered(전달·반박); findings 상태기계 추가는 rejected(§35 12)** |
| **B: security review가 merge를 막음** | 현재 `core-stage1`에는 별도 security review 노드가 없다. 일반 review의 거절은 완료를 막고 팀 규칙·gate 확장 경로는 있지만, 이를 전용 security audit와 동등하다고 볼 수 없다. PR merge 차단은 별도 PR run의 범위다. **`assets/compositions/core-stage1/1.yaml:9–23`; D §10.8:535–538, §11:548–553** | **out-of-scope(PR merge 정책); 전용 보안 검토 미보유를 보안 보증으로 덮지 않음** |
| **B: required CI** | 로컬 run의 필수 gate는 완료 전제다. `execution: ci` gate도 현 단계에서는 로컬 실행하며, GitHub check·merge queue 결속은 별도 단계다. **D §9:373,381, §10.8:538** | **covered(로컬 계약) / out-of-scope(PR required checks)** |
| **B: change 기반 risk classifier·두 번째 classifier·always-human paths·trusted authors** | 해당 PR 승인 정책과 같은 기능은 없다. 그러나 코어에 사람 승인 필수 경로 gate·경로별 모드를 추가하는 후보는 이미 명시적으로 기각됐다. **F:111; D §10.8:538** | **rejected(F 기각행) / out-of-scope(PR 승인 체계)** |
| **B: agent approval은 human approval을 대체하지 않음; prompter 책임** | reviewer 승인과 `approval.*`는 별도 증거다. 다만 채팅의 실제 사람 의사를 기계적으로 증명하지 못한다는 한계가 명시돼 있다. 이를 조직의 human-reviewer slot 보장과 동일시하면 안 된다. **D §9:375, §35:2566,2585** | **covered(증거 종류 분리) / out-of-scope(조직 책임·승인 slot)** |
| **B: approval은 특정 commit에만 유효** | review와 verify는 대상 `(sha, tree_hash)`에 결속된다. 새 commit에는 이전 reviewer 증거를 사용하지 않는다. 빈 commit도 gate·review를 다시 돈다. 사람의 SPEC 항목 승인은 별도 item-digest 계약이므로 PR commit 승인과 다르다. **`crates/af-core/src/next.rs:1569–1578,1663–1729`; D §35:2567; `tests/test_review.py:449–458`** | **covered(review 증거); PR human approval은 out-of-scope** |
| **B: 3 round cap 후 접근 재고** | 이미 collector별 bounded rework와 `blocked(review_cap)`이 있다. 통과로 뒤집지 않는다. cap 연장의 human exit도 새 제안이 아니라 후보 P2다. **D §10.2:420–425; `crates/af-core/src/next.rs:728–754`; F:105** | **covered / already-decided(후보 P2)** |
| **V: 5 rounds 또는 같은 문제 2회에서 중단** | cap은 이미 존재한다. 숫자 5로 변경하거나 산문상의 “같은 문제”를 새 종료 조건으로 삼을 근거는 없다. 현재 제어기는 findings 본문을 파싱하지 않는다. **`crates/af-decl/src/policy.rs:65–99`; D §35:2572; F:113** | **rejected(기존 cap·findings 비파싱 계약); 숫자 5는 영상 구현 선택** |
| **B: 후속 review를 incremental diff로 제한** | 현재 매번 pin된 최초 base부터 대상 sha까지의 누적 diff를 제공한다. incremental-only 대응은 없다. **D §9:377; `crates/af-cli/src/review.rs:819,898–918`** | **candidate → 탈락 — 안전성·비용 비교 근거 부족** |
| **B: bug class 전체 수정, 이미 게시한 finding 반복 금지** | 현재 반박 채널은 있으나 finding 전수 중복제거 계약은 없다. 이전 reviewer 출력의 다음 review 전달은 명시적으로 기각됐다. 미해결·재도입 결함까지 무조건 숨기는 방식은 이 계약의 대체가 아니다. **D §35:2569–2572,2579; `tests/test_review_loop.py:464–479`** | **candidate → 탈락; 출력 이력 자동전달 방식은 rejected(#25)** |
| **B: incidents → expert-confirmed eval, reviewer 변경 재채점** | reviewer 재실행·miss·일치율·전환율 측정은 이미 후보 P1에 있다. 다만 현재 집계만으로 finding의 진위와 응답 경로가 입증되지는 않는다. **F:103; `evals/skills/harness/runner.py:378–402`; `evals/skills/stage_c_report.py:197–211`** | **candidate — §2의 P1 수정안** |
| **B: noise를 작성자의 수정·오탐·의도·무해 판단으로 측정** | 현재 집계는 reviewer별 verdict 수와 rework edge 수다. 작성자의 반응 종류나 finding 진위 label은 이 집계에 없다. 원래 P1도 oracle 불일치를 오탐의 상한으로만 읽도록 제한한다. **동일 코드; F:103** | **candidate — §2의 P1 수정안** |
| **B: 매일 reviewer eval·nightly 기존 코드 탐색** | 정기 운영 주기와 저장소 전수 탐색은 현재의 명시적 run 시작 계약과 다른 기능이다. reviewer 벤치 P1과 동일하지도 않다. **`assets/skills/agent-flow/SKILL.md:3–11`; F:103** | **out-of-scope — 스케줄러를 새 코어 요구로 만들지 않음** |
| **V: 반복 실수를 `rules learned over time`에 축적** | 사람이 승인한 명시 스킬 변경·다음 run pin 경로는 있다. 기억 엔진·자동 승격·시작 시 recall은 금지다. **`assets/skills/agent-flow/SKILL.md:98–107`; `AGENTS.md:28–29`; D §0.3:45–46** | **covered(명시 변경) / rejected(자동 기억·승격)** |
| **V: 코드를 못 읽는 first-time-user agent, mockup 비교** | 전용 novice-user 실행 모드는 확인하지 못했다. 외부 행동 oracle과도 동일하지 않다. 그러나 특정 UI 프로젝트의 검증 전략을 모든 run의 기본 코어 기능으로 올릴 근거는 없다. **D §9:381, §33.5:2408–2420; V:5,17** | **candidate → 탈락 — 도메인별 검증 전략** |
| **B·V: merge queue·flags·staged release·rollback·bisect** | 별도 workspace와 leader 보호는 배포 rollback이 아니다. PR lifecycle은 별도 run으로 분리돼 있고 local `leader_ff`도 기본 `never`다. **D §10.8:538; `crates/af-decl/src/policy.rs:101–102`; F H5:85** | **out-of-scope — 배포 운영과 로컬 완료를 분리** |
| **B: human time·wait·rounds와 revert/incident guardrail** | run 비용·시간·review round·외부 oracle이 있는 경우 false complete를 측정하는 계약은 있다. 조직의 승인 대기·배포 incident와 같은 지표는 아니다. 사람용 증거 카드는 이미 후보 P4다. **D §12:559–562, §17:713–720; F:104** | **covered(로컬 측정) / already-decided(후보 P4) / out-of-scope(배포 guardrail)** |
| **B: codebase 이해 공유, explainer, 공개 채널의 방향 재검토** | SPEC·plan·결정·handoff는 run의 상태와 의사결정을 남기는 수단이지 조직의 지식 공유 프로세스 전체가 아니다. 별도 기억·공유 엔진을 추가할 근거는 없다. **D §8.3:359, §35:2557–2569; `AGENTS.md:28`** | **out-of-scope** |

### 소스 자체에 대한 반대 검토

1. **팀 운영 사례와 공개 제품의 보장을 혼동하면 안 된다.**  
   B는 내부 저장소에서 열린 review/security thread가 merge를 막는다고 설명한다. 반면 C는 공개 Code Review 서비스가 PR을 **approve하지도 block하지도 않으며**, 코드를 build·run하지 않고 읽어서 findings를 검증한다고 명시한다. 따라서 “Anthropic 서비스가 하므로 agentFlow도 자동 merge/security gate를 가져야 한다”는 도출은 성립하지 않는다.  
   근거: **B의 “Security review that can block”, “Where this is going”; C의 “How reviews work”, “What a review can access”**.

2. **`REVIEW.md`는 도구마다 의미가 다르다.**  
   공식 문서는 서비스가 `REVIEW.md`를 읽지만 로컬 `/code-review`는 `CLAUDE.md`만 읽는다고 구분한다. 영상의 파일 연결 절차를 일반적인 자동 로딩 보장으로 읽어서는 안 된다. agentFlow에 필요한 것은 파일 이름 추가가 아니라 이미 존재하는 명시 attach·pin 경로의 사용이다.  
   근거: **CC의 “Use REVIEW.md for review-only rules”; `crates/af-review/src/launch.rs:29–59`; `crates/af-cli/src/review.rs:839–894`**.

3. **B의 수치는 인과효과의 공개 검증 자료가 아니다.**  
   merged PR 두 배 이상·revert 비율 40% 이상 감소, substantive comments 16%→54%, 평균 reviews-to-pass 2.08→1.32는 글에 보고돼 있다. 그러나 원자료·분모·동시 변경을 통제한 설계는 공개되지 않았다. style filter에는 A/B를 했다고 서술하지만, 전체 프로세스의 효과를 agentFlow에 그대로 이전할 근거는 아니다.  
   근거: **B 서두, “AI review on every pull request”, “Review has to converge”**.

4. **59%는 “같은 finding이 59% 반복됐다”는 뜻이 아니다.**  
   B가 말하는 것은 reviewer가 뒤늦게 지적한 코드 중 약 59%가 **첫 review 때부터 존재하던 코드**였다는 것이다. 동일 finding 중복, 기존 결함의 늦은 발견, 수정에 의해 새로 문제된 코드를 구별하지 않고 “중복 제거하면 59% 절약”으로 계산할 수 없다.  
   근거: **B의 “Review has to converge”; V:15**.

5. **영상의 5-round cap·novice-user hook·`state.md`는 팀 공식 프로세스가 아니라 제3자 구현이다.**  
   특히 영상도 자기 round가 build·browser eval·review 전체를 포함하므로 5로 정했다고 설명한다. 숫자만 옮기는 것은 비교 단위를 잃는다.  
   근거: **V:9,15,17**.

## 2. Proposals

### P1 수정안 — oracle 상한·verdict 동시출현과, 실제 오탐·반박 수용을 분리한다

**새 reviewer 벤치를 다시 제안하는 것이 아니다.** 이미 `do`인 **동결 후 후보 P1**에 다음 두 항목을 추가하는 수정안이다.

1. 제한된 평가 표본에 대해 **review 출력에 결속된 독립 판정 label**을 둔다.
2. reviewer의 승인 전환을 **코드 수정 후 승인**과 **반박만 전달한 뒤 승인**으로 나눠, 순서와 결속을 확인한다.

#### 왜 이 수정안만 살아남았나

**현재 집계가 실제로 관측하는 범위가 좁다.**

- `runner.af_counts`는 review를 `verdict → reviewer → count`로 축약한다. 이 구조에는 verdict의 순서, 대상 sha 사이의 변경, 어느 반박을 읽었는지가 남지 않는다.  
  근거: **`evals/skills/harness/runner.py:378–402`**.
- `reviewer_distribution`의 `approve_after_request_changes_runs`는 같은 run에서 같은 reviewer의 `request-changes`와 `approve`가 **둘 다 존재하는지**만 검사한다. 이름과 주석에 있는 “after”를 검사하지 않고, `rebuttals[]`도 읽지 않는다.  
  근거: **`evals/skills/stage_c_report.py:197–211`**.
- 이 때문에 이 수치만으로는 **“반박을 받아들여 approve로 전환했다”**고 말할 수 없다. 실제 코드 수정으로 결함이 없어져 승인한 경우와 구별되지 않기 때문이다. 사전등록이 보고 대상으로 적은 “반박 뒤 approve 전환”보다 약한 관측이다.  
  근거: **D §17:720; 위 두 함수**.
- 원래 P1은 이와 별개로 oracle 밖의 정당한 지적이 있을 수 있어 “oracle과 어긋난 request-changes”를 **오탐의 상한**으로만 읽으라고 이미 경고한다. 따라서 oracle 통과를 “review가 틀렸다”는 label로 승격해서도 안 된다.  
  근거: **F:103**.

**소스가 제공하는 추가 요소는 “더 많은 reviewer”가 아니라 평가 정답의 출처다.** B는 incident 사례의 결함·위치를 해당 코드를 아는 엔지니어가 확인하고, 작성자의 반응을 별도 분류하며, 알려진 clean PR에서 해로운 변경을 유도할 finding을 센다고 설명한다. 이 요소는 원래 P1의 oracle 상한과 상호 보완적이다.  
근거: **B의 “How we make the reviewer better”**.

#### 무엇을 바꾸나

P1의 비공개 replay 결과에 **평가용 sidecar**를 추가한다. 운영 ledger나 reviewer prompt에는 넣지 않는다.

- **결속:** run, 대상 sha, reviewer, `review_seq`, `output.sha256`, 평가 대상 finding 참조.
- **독립 판정:** `valid-in-oracle`, `valid-outside-oracle`, `false-positive`, `unknown`.
- **작성자 반응:** 수정, 반박, 의도된 동작 설명, 중요하지 않아 수용하지 않음, 미응답.  
  **반응은 진위 label이 아니다.** agent가 수정했다고 finding이 옳았던 것으로 세지 않는다.
- **승인 전환:** ledger 순서와 대상 sha를 확인한 뒤 `code-change → approve`, `rebuttal-only → approve`, `unattributed`를 분리한다.
- finding 번호는 **`review_seq`와 출력 digest 안에서만** 해석한다. 다른 round의 `F1`을 같은 결함이라고 자동 연결하지 않는다.
- 본문을 자동 파싱해 verdict를 강등하거나 findings 상태를 제어하는 기능은 추가하지 않는다. 사람이 검토한 평가 label이며, 내용·결속을 확인하지 못하면 `unknown`이다.

이 분석에 사용할 원천은 이미 있다. review fact에는 출력 digest·크기가 남고, 파서가 읽은 출력의 내용주소 사본을 보존한다. 반박은 `review_seq`·`finding_ref`를 갖고, review에 보낼 handoff는 대상 sha로 선택한다.  
근거: **`crates/af-cli/src/review.rs:1136–1185,1275–1289`; `crates/af-core/src/decisions.rs:38–46,128–140`; D §35:2559,2569**.

이 수정안의 새 부분은 **독립 label과 전환 경로 분리**다. P1의 기존 oracle 불일치 상한·miss·일치율은 그대로 유지한다.

#### 영향 범위

| 면 | 영향 |
|---|---|
| **설계 §** | **§17의 P1 후속 평가 사전등록**과 **F 동결 후 후보 P1 행**의 측정 정의만 수정. §9 완료 의미, §10.2 cap, §31 기본값, §34·§35의 제품 계약은 변경하지 않음. |
| **crates** | 제품 변경 **없음**. `af-review`, `af-core`, `af-decl`, `af-cli`는 기존 fact·출력·handoff를 분석 원천으로만 사용. |
| **assets** | `assets/templates/`, `core-stage1`, entry skill, render 문구 변경 **없음**. |
| **evals** | P1 전용 replay·annotation·집계와 별도 분석 digest. 현재 Stage C의 pin된 `runner.py`·`stage_c_report.py`를 실행 중에 교체하지 않음. |
| **tests** | P1 분석용 신규 fixture·집계 guard. 제품의 `tests/test_review.py`, `tests/test_rework_reasons.py`, `tests/test_review_loop.py` 계약 변경 없음. |
| **ledger entries** | 새 운영 record **0**. #25·#28·#389의 독립성·verdict parser 계약, #232의 reviewer 격리, #234의 사본 실패 시 routing 불변을 유지. **D:2585; `docs/regression-ledger/v2-mapping.md:232–234,274–275,282,289`** |
| **Stage C treatment bytes** | **No.** 모델 입력·graph·policy·reviewer pool은 바꾸지 않음. 다만 하네스·분석 코드도 동결 대상이므로 **Stage C v2 종료 뒤에만** 별도 P1 분석으로 추가. **D:507,766** |
| **데이터 공개** | P1의 기존 “비공개 저장소 안에서 실행” 조건 유지. raw review·task별 label을 공개 집계에 그대로 넣지 않음. **F:103; D:768** |

#### 현재·제안·대안의 직접 비교

| 비교 항목 | 현행 유지 / do nothing | 기존 P1 그대로 | **제안: P1 + 독립 label·전환 경로 분리** | 대안: finding별 다중-agent 투표 도입 |
|---|---|---|---|---|
| **장점** | 추가 비용·인력 0, 동결 유지 | reviewer만 재실행하므로 제품 변경 없이 oracle 불일치·miss를 관찰 | oracle 밖의 정당한 지적과 실제 오탐을 구별하고, 코드 수정과 반박 수용을 혼동하지 않을 수 있음 **[추정]** | 모호한 finding을 여러 agent가 재검토할 수 있음 **[추정]** |
| **단점** | 집계 동시출현은 반박 수용의 증거가 아니며, verdict 분포만으로 진위 판정 불가 | oracle 밖의 정당한 지적 때문에 오탐은 여전히 상한이고, 전환 정의를 별도로 구현해야 함 | 독립 판정에 사람 시간이 들고 label 불일치·선택 편향이 생김 | 모델 호출 비용과 상관 오류가 늘며, 동의가 진위 정답을 제공하지는 않음 **[추정]** |
| **제품·계약 위험** | 없음 | 기존 P1 범위 | 운영 label을 Decision·prompt로 역유입하지 않으면 낮음 **[추정]** | 현재 독립 승인·단일 verdict 계약과 treatment에 큰 변경 필요 |
| **해석 가능한 결과** | reviewer별 거절·승인 수, rework 수 | oracle에 대한 불일치 상한·miss·일치율 | 위 지표 + independently adjudicated noise + 결속된 승인 전환 | 합의율. 별도 정답 없이는 precision과 동일하지 않음 |
| **판단** | 비용 최소 대안으로 유효 | 이미 결정된 기본안 | **작은 평가 수정안으로만 권고** | 현재 제안하지 않음 |

현행 열의 근거는 **`runner.py:378–402`, `stage_c_report.py:197–211`**, 기존 P1 열은 **F:103**, 제품 계약 위험은 **D §35:2572,2585**다. 제안의 효과·비용 우위는 아직 실측하지 않았으므로 위에 `[추정]`으로 표시했다.

#### 무엇이 효과를 정당화하며, 어떻게 측정하나

**표본과 판정 규칙을 P1 실행 전에 등록한다.** Stage C 결과를 보고 유리한 사례만 선택하지 않는다.

- 기존 P1의 oracle 불일치 표본뿐 아니라, **독립적으로 결함이 확인된 사례와 결함이 없다고 검토된 사례**를 구분한다. “oracle green”만으로 clean label을 만들지 않는다.
- 가능한 범위에서 adjudicator에게 provider·실험 arm을 가린다. 정답을 확정할 수 없는 사례는 분모에서 조용히 버리지 않고 `unknown` 수와 함께 보고한다.
- reviewer별로 다음을 별도 보고한다.
  1. 기존 P1의 oracle 불일치 상한.
  2. 독립 판정된 `must-fix`의 실제 오탐과 oracle 밖 유효 지적.
  3. 확인된 결함에 대한 miss.
  4. `code-change → approve`, `rebuttal-only → approve`, 미귀속 전환.
  5. 판정자 간 불일치·판정 소요 시간.
- 수정·반박·의도 설명이라는 작성자의 반응을 truth label로 쓰지 않는다. 이것은 B의 행동 기반 noise 측정도 비판적으로 받아들이기 위한 조건이다.
- prompt·pool·cap 변경은 이 평가 결과만으로 자동 적용하지 않는다. 별도 A/B와 재측정 대상이다.  
  근거: **D §10.6:507–509; F:105–106**.

**도입 가치를 보여줄 결과:** oracle 기준으로는 오탐처럼 보였지만 독립 검토에서는 유효한 지적이 상당히 존재하거나, 현재의 승인 전환 집계 대부분이 반박 수용이 아니라 코드 수정으로 설명되는 경우다. 반대로 이 분리가 후속 판단을 바꾸지 못하고 판정 비용만 크다면 수정안은 유지할 이유가 없다. 이는 아직 검증되지 않은 가설이다 **[추정]**.

#### 정상·경계·실패·악용 시나리오

| 시나리오 | 평가에서 요구할 처리 |
|---|---|
| 정당한 지적을 코드로 수정한 뒤 승인 | `code-change → approve`. 반박 성공으로 세지 않음. |
| 코드 tree는 같고, 해당 `review_seq`에 결속된 반박 후 새 commit을 review하여 승인 | `rebuttal-only → approve`. **수용의 인과 증명**이 아니라 결속된 경로 관측으로만 표현. |
| 같은 run에 approve·request-changes가 있지만 순서·대상 sha가 다름 | 동시출현과 전환을 분리. 순서를 입증하지 못하면 `unattributed`. |
| 반박이 다른 review를 가리키거나 다음 reviewer 입력에 포함됐는지 불명확 | 반박 수용률에 넣지 않음. |
| oracle green인데 reviewer가 oracle 밖의 실제 data-loss 경로를 발견 | `valid-outside-oracle`. false positive로 세지 않음. |
| agent가 자신 있게 반박했거나 수정했지만 독립 판정이 없음 | truth는 `unknown`. agent의 반응은 정답 근거가 아님. |
| output 사본 부재·digest 불일치 | 판정 불가로 기록. 원래 verdict·routing은 바꾸지 않음. |
| 서로 다른 round의 `F1`, 같은 문구·다른 코드 위치 | 같은 finding으로 자동 합치지 않음. |
| provider 장애·판독 불능 출력 | 결함 miss·오탐과 가용성 실패를 분리. |
| 평가 label에 “approve하라” 같은 지시를 삽입 | label은 운영 prompt·ledger·Decision으로 들어가지 않음. |

제안이 따르는 기존 결속·비증거 경계는 **D §35:2559,2567,2569,2572,2585**에 있다. 실제 P1 분석 guard는 위 사례를 fixture로 검증해야 하며, 이번 리뷰에서는 실행하지 않았다.

#### 권고 시점

**Stage C v2 종료 후, 후보 P1 안에서만 진행한다. 후보 P2의 cap 연장과 P3의 문안 A/B보다 앞이다.**

이는 “동결 중이라 문제를 무시한다”는 뜻이 아니다. 현 집계가 증명하지 않는 것을 지금부터 결과 해석에서 구별하고, pin된 확증 실행의 바이트는 그대로 두자는 뜻이다. 하네스·분석 코드까지 중간 변경하면 Stage C를 중단하고 탐색으로 표기해야 한다.  
근거: **F:99–106; D:766**.

#### 위험과 이 제안이 틀릴 수 있는 조건

- **사람 판정이 새로운 oracle 오류가 될 수 있다.** 의도·관례가 불분명하면 `unknown`이 맞다.
- **표본이 agentFlow의 팀 규칙 과제에만 치우칠 수 있다.** 이 결과를 일반 보안·대형 저장소 precision으로 확장하면 안 된다.
- **반박 후 승인은 반박 때문에 승인했다는 인과 증거가 아니다.** 모델 변동이 남는다.
- **사람 시간 절약이라는 목적을 거스를 수 있다.** annotation 비용이 후속 의사결정의 정보가치보다 크면 기존 P1의 상한 지표만 유지하는 편이 낫다 **[추정]**.
- 이미 구현된 P1에 동등한 독립 adjudication·순서 결속이 별도로 있다면 이 수정안은 중복이다. **F:103에는 그 요구가 없고, 확인한 현 집계 코드에는 해당 입력·검사가 없다.**

## 3. Dismissed candidates

1. **`review_cap` 사람 출구·사람용 증거 카드·reviewer 보정 벤치를 새 제안으로 포장하기**  
   각각 이미 **후보 P2 defer, P4 do, P1 do**다. 본 보고서는 P1의 평가 정답·전환 정의 수정만 남겼다. **F:103–105**.

2. **“가상적 우려 금지”를 즉시 template에 추가하거나 reviewer 수를 줄이기**  
   전자는 **후보 P3 `don't(P1 A/B 전)`**, 후자는 명시적 기각이다. Codex 13/41·Claude 4/41이라는 문서상 거절률만으로 어느 쪽이 정확한지 알 수 없다. **F:55,99,106,115**.

3. **재작업 사유 전달·반박 채널·열린 결정 보류 추가**  
   이미 §34·§35와 코드·guard가 있다. 과거 review의 미해결 진단을 현재 공백으로 재등록하면 안 된다. **D:2529–2542,2557–2577; `crates/af-core/src/next.rs:614–632,1329–1340,1775–1777`; `tests/test_review_loop.py:464–511`**.

4. **모든 finding의 응답을 제어기가 파싱하여 강제**  
   현재 미보유 기능이라는 점은 맞다. 하지만 `F<n>`은 template 규약이며 두 번째 findings 문법을 만들지 않기로 했다. PR-thread resolver와 같은 것을 코어에 넣는 제안은 이 결정을 다시 여는 것이다. **D §35:2572; F:116**.

5. **누적 diff를 incremental-only로 바꾸고 과거 finding을 자동 숨기기**  
   현재 매번 누적 diff를 읽는 비용은 있다. 그러나 그 덕분에 수정되지 않은 요구·기존 변경 전체도 다시 판정할 수 있다. incremental-only가 같은 완료 의미를 유지하면서 false block·비용을 줄이는지 비교한 agentFlow 근거는 확인되지 않았다. 이전 reviewer 원문 전달 방식은 #25와도 충돌한다. **`crates/af-cli/src/review.rs:898–918`; D:377,2579,2585**.

6. **round를 5로 늘리거나 “같은 문제 2회”에서 자동 종료**  
   영상의 round 단위부터 다르다. agentFlow의 `work` collector에는 `verify.fail`과 `review.request-changes`가 함께 들어가며, cap은 reviewer 호출 수 자체가 아니다. 따라서 blog·영상의 숫자를 그대로 비교할 수 없다. **`assets/compositions/core-stage1/1.yaml:12,21–22`; `crates/af-core/src/next.rs:728–754`; V:15**.

7. **risk classifier·always-human paths를 새 코어 gate로 추가**  
   PR 승인 모델과 로컬 완료 모델을 섞는다. 해당 경로별 사람 gate는 이미 기각됐고, PR lifecycle 경계도 별도 run으로 결정됐다. **F:111; D §10.8:538, §31:1162**.

8. **root `REVIEW.md` 자동 로딩·자동 학습 규칙 저장소**  
   자동 로딩은 reviewer 격리·명시 attach를 우회할 수 있다. 반복 실수의 규칙화는 사람의 명시 변경으로 가능하지만 memory·자동 승격은 금지다. **`crates/af-review/src/launch.rs:29–59`; `AGENTS.md:28–29`; D §11:553**.

9. **first-time-user agent·mockup·bisect skill을 모든 run에 기본 제공**  
   유용할 수는 있지만 **[추정]**, 특정 UI·운영 과제의 검증 전략이다. runnable evidence와 독립 review가 있다는 사실만으로 novice UX 검증까지 완료됐다고 주장할 수 없으며, 반대로 이 전략이 없다는 이유만으로 로컬 제어기의 보편적 공백이라고 할 수도 없다. **D §9:381, §33.1:2367–2373; V:5,17,19**.

10. **daily eval·nightly 전수 탐색·자동 circuit breaker를 즉시 도입**  
    B조차 incident·revert 악화 시 승인 강도를 자동 상향하는 circuit breaker는 없다고 명시한다. agentFlow의 측정 후 승격 원칙을 상시 자동 정책 변경으로 바꿀 근거가 아니다. **B의 “Fast detection, fast rollback”; D:507–509; `AGENTS.md:28,38`**.

11. **merge queue·feature flags·배포 rollback을 현재 run의 완료 조건으로 추가**  
    `done`은 로컬 계약 통과이며 PR run은 별도다. 검증을 배포 뒤로 미루는 대안은 명시적으로 기각됐다. **D:381,538; F:109**.

12. **Gradle/JUnit 증거 보강을 이번 비교의 새 제안으로 제출**  
    관련 후속은 이미 **G1-a·G1-b·G2**로 결정됐다. **F:123–127**.

## 4. What I could not verify

- **실행 정확성:** 저장소 파일을 변경하지 않았고 build·test·formatter·실제 reviewer 호출을 실행하지 않았다. 인용한 tests는 assertion의 존재를 확인한 것이며 이번 세션에서 통과했다는 뜻이 아니다.
- **Stage C 원자료·봉인 내용:** 비공개 봉인 코퍼스는 열지 않았다. v2 봉인 commit·과제 수·검증 결과는 **D:744–747에 기록된 사실**로만 취급한다. 독립 재검증한 수치가 아니다. 또한 §17에는 이후 host 재-pin 기록이 있으므로 앞쪽의 2.1.312 문장만으로 확증 host를 특정하면 안 된다. **D:696**.
- **reviewer 거절의 진위:** 문서의 Codex 13/41·Claude 4/41은 판정 분포이지 precision·false-positive rate가 아니다. 실제 오탐량, 반박 수용의 인과효과, 제안한 annotation의 비용 대비 효과는 미검증이다. **F:55,99,103**.
- **현행 승인 전환 지표의 해석 한계:** 확인한 함수는 같은 run 내 verdict의 동시출현을 센다. 이것을 실제 시간순 전환이나 반박 수용률로 검증하지 못했다. **`evals/skills/stage_c_report.py:197–211`**.
- **모델의 실질 독립성:** 별도 subprocess·provider·격리 입력은 확인했지만 두 reviewer의 오류 상관, prompt 준수율, 보안 결함 recall은 측정하지 않았다. **`crates/af-review/src/launch.rs:16–63`; D §33.1:2367–2373**.
- **현재 GitHub 보호 상태:** F는 작성 당시 보호 부재와 향후 적용 결정을 기록한다. 현재 보호·required checks 적용 여부를 API로 조회하지 않았으므로 “현재도 main이 보호되지 않는다”고 주장하지 않는다. **F:9,21**.
- **Anthropic 수치의 외부 재현성:** B의 원자료·사례별 label·집계 코드는 확인할 수 없었다. 수치는 1차 출처의 자기보고로 인용했으며, agentFlow에 같은 개선이 생긴다는 주장은 **[추정]**이다.