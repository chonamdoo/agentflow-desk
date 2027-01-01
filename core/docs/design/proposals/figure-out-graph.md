# 작업 유형 플레이북 → 그래프: 세 번째 대상 figure-out(조사) (설계, 2026-11-11)

> **필요성 판정 (2026-11-12, 기존 데이터, 모델 0회): 현재 데이터로는 만들지 않는다.**
> 근거는 비공개 실험 저장소의 `need-analysis/`(사전 고정 METHOD → RESULTS → 성공·포기 기준 `CRITERIA-features.md`)이고, 요약은 #12 댓글(2026-11-12 05:50 UTC)이다.
> - 실패 run 118개(Stage C v2 · S5 · pilot · 3b) 중 유형에 맞는 다른 그래프가 결과를 바꿨을 실패: **0**
> - 정답 diff에서 코드 묶음이 2개 이상인 과제: **0 / 244**, 단축 상한 중앙값 **0**
> - 과제 유형 라벨(독립 코더 κ 0.894): 기능·혼합뿐, 버그·리팩터·탐색 **0**
> 이는 "필요 없다"가 아니라 "이 corpus로는 필요가 보이지 않는다"이다. 아래 진입 조건을 만족하는 과제 corpus가 생기면 같은 스크립트로 다시 계산하고, 넘을 때만 구현한다.
> - 진입 조건: 탐색 라벨 과제 ≥ 10개 ∧ 그 과제를 코드 그래프로 돌렸을 때 거짓 완료 ≥ 1건.

상태: **제안**(#12 T). 채택·작업 공간 선택·`done` disposition·approval 단계 앞당김·병합은 사용자 결정이다. 이 문서는 구현도 측정도 뜻하지 않는다. **이 기능이 필요한지는 비공개 저장소의 필요 분석(need-analysis)에서 따로 측정 중이며, 성공·포기 기준은 구현 전에 사전등록한다. 이 설계는 기능이 만들어진다고 가정하지 않는다.** 형제 문서는 `bugfix-evidence-graph.md`, `refactor-contract-graph.md`(브랜치 `claude/final-design-review-cgmhu6`), `work-type-router.md`다.

## 0. 질문과 판정 규칙
- 사용자 요구(2026-11-11 취지): 코드를 고치기 전에 "무엇이 어떻게 돌아가는지"를 알아내는 흐름. 산출물은 보고서이고 PR이 아니다.
- **결정적 증거가 없다는 것을 먼저 적는다.** "올바르게 이해했다"를 제어기가 판정할 방법은 없다. 보고서의 내용이 맞는지는 모델 진술(작성자든 reviewer든)이고 제어기 관측이 아니다. 그래서 이 그래프는 gate를 지어내지 않고 **사람의 결정에서 끝난다.**
- 제어기가 확인할 수 있는 것은 형식과 결속뿐이다: 보고서가 있다, 이 run의 특정 commit에 결속돼 있다, 그 commit이 코드를 바꾸지 않았다, 사람이 **그 바이트**를 보고 결정했다.
- 근거로 인정하는 것은 `bugfix-evidence-graph.md` §0과 같다.

## 1. 사실 (main `7d3ab7d`에서 확인)

| 사실 | 위치 |
|---|---|
| `agent_step`의 `exited`는 "이 invocation 창에서 기록된 clean tree이고 시작 commit과 다른 sha"일 때만 난다. 코드를 바꾸지 않는 조사도 commit 하나는 있어야 노드를 떠난다 | `crates/af-core/src/next.rs` `agent_step`(1367–1439행) |
| 1단계 `agent_step`은 `workspace: integration`만 허용한다(V12). 1단계 bound host 세션에는 OS 쓰기 제한이 없다. Landlock 경계는 managed worker(`af start --managed`)에만 있다 | `graph.rs` 1147행, 설계 §7.1a "Managed CLI 첫 단위" |
| run의 spec artifact `.agent-flow/spec.md`는 worker가 커밋하는 제어기 고정 파일이고, write_scope 검사에서 암묵 포함이다 | `crates/af-evidence/src/write_scope.rs` `IMPLICIT`(10행) |
| `evidence.tree`는 `diff{base_oid, target_oid}`·`changed_paths[]`·`changed_paths_truncated`를 기록한다(제어기 관측) | `crates/af-core/src/record.rs` `EvidenceTree`(929행) |
| V09(run verify가 `done` 지배)·V10(`done` 전제 고정, review·spec_check 지배)은 disposition과 무관하게 모든 그래프에 걸린다. `done` 전제는 tree·verify·spec·review 2·integrity다 | `graph.rs` 1391·1427행, `next.rs` `done_step`(1762행) |
| `done.disposition`은 노드 파라미터로 받지만 값은 `pr` 하나만 쓰인다. 의미를 가진 다른 값이 없다 | `graph.rs` `kind_params`(384행), `core_stage1`(1573행) |
| `approval` kind는 5단계다. emits `approve`·`skipped`(forward), `reject`(rework). 파라미터 `display`·`authorized_by_allowed`·`ci`는 `kind_params`에 아직 없다(V01이 거부) | `graph.rs` 106·122·167·384행, 설계 §10.5 V11 |
| 1b에는 사람 결정 채널이 있다: `decision.opened`·recorder `af decision answer`·`approval.user_decision`. 답 없는 blocking 결정은 forward를 보류한다 | 설계 §35, `record.rs` `ApprovalUserDecision`(1176행) |
| INV-3: v2 프로세스는 run 동안 leader에 쓰지 않는다. 그래서 "leader에 코드 변경 없음"은 모든 run에서 이미 참이다. figure-out이 따로 약속할 것은 **int ws의 commit에 코드 변경이 없음**이다 | `AGENTS.md` INV-3, 설계 §7.2 |
| V21: run scope `spec` 정확히 1개, `plan`은 0 또는 1개. plan 없는 그래프는 `plan submit`을 거부한다 | 설계 §10.5 V21 |

## 2. 증거 vs 라우팅

| 단계 | 증거(제어기 확인) | 라우팅(지시) | 이번 범위 |
|---|---|---|---|
| 질문 고정 | `spec.baselined`(기존) | "질문과 범위를 spec에 적어라" | 예(기존) |
| 탐색 | 없음(무엇을 읽었는지는 증거가 아니다) | "읽고, 실행하고, 실험은 커밋하지 마라" | 예(라우팅만) |
| 보고서 존재·결속 | `.agent-flow/findings.md`가 HEAD sha의 tree에 있다. blob digest·크기·UTF-8·비밀 검사 | "보고서를 이 경로에 쓰고 커밋하라" | **예** |
| 코드 변경 없음 | base..HEAD의 `changed_paths` ⊆ {`.agent-flow/spec.md`, `.agent-flow/findings.md`}, 잘림 없음, tree clean | "코드·테스트·설정을 바꾸지 마라" | **예** |
| 이해가 맞는가 | **없음** | — | 사람 결정 |
| 사람 결정 | `approval.findings`의 token이 보고서 blob digest에 결속 | 사용자가 보고서를 읽는다 | **예** |
| 인용 경로 실재(선택) | 고정 문법 `[[path:line]]`의 path가 base sha에 있고 line ≤ 줄 수 | "근거를 이 문법으로 인용하라" | 아니오(§9 결정) |

## 3. 그래프 `figure-out@1`

```
spec → explore → findings → decide(approval) → done(report)
```

```yaml
id: figure-out
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec, phase: spec_pending}
  explore:  {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/explore.md,
             collector: true, rounds_max: policy.review_rounds_max}
  findings: {kind: findings, phase: verifying}
  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}
  done:     {kind: done, disposition: report}
routes:
  spec:     {baselined: explore}
  explore:  {exited: findings}
  findings: {bound: decide, unbound: explore}
  decide:   {approve: done, reject: explore, skipped: '@blocked'}
```

- plan 노드가 없다(V21 허용). 조사는 task 분해가 없다. `plan submit`은 거부된다.
- 순환은 `explore → findings → explore`(rework `unbound`)와 `explore → findings → decide → explore`(rework `reject`) 둘이다. 둘 다 collector `explore`로 들어가는 rework 엣지에서 끊긴다. 잔여는 선형이다(V07). round 상한은 `review_rounds_max`(기본 3)를 쓴다. 상한 도달은 `rework_cap`(abort-only)이다.
- `ci: block`이므로 `skipped`는 나지 않는다. V04가 모든 emit key에 엣지를 요구하므로 `skipped: '@blocked'`를 둔다. CI principal의 run은 `approval_unavailable`로 멈춘다.

### 3.1 새 kind `findings` (설계 §10.1 표에 행 추가)
실행 주체 제어기, requires `evidence.tree`, produces `evidence.findings`, forward `bound`, rework `unbound`, 단계 1(이 그래프 한정, §5).

`af continue`에서 활성 invocation이 `findings`이고 결속된 `evidence.findings`가 없을 때(`wait{no_handler}`) 제어기가 한 번에 판정하고 레코드 한 건을 쓴다. 입력은 전부 제어기 관측이다.
1. **HEAD**: 최신 `evidence.tree`의 sha·`clean: true`. 아니면 `not_clean`.
2. **변경 범위**: `changed_paths`(base..HEAD) ⊆ {spec, findings}. 밖의 경로가 있으면 `code_changed`. `changed_paths_truncated: true`면 판정하지 않고 `code_changed`(fail-closed).
3. **존재**: HEAD tree에 `.agent-flow/findings.md` blob이 있다. 없으면 `missing`.
4. **형식**: 크기 1 B ~ kit 상수 `FINDINGS_MAX`(제안 64 KiB), UTF-8, `secret_shaped()` 거짓. 아니면 `too_large`·`not_utf8`·`secret_shaped`.
- 스키마: `evidence.findings{node_invocation, sha, blob_oid, bytes, sha256, outside_paths: <수>, unbound: [not_clean|code_changed|missing|too_large|not_utf8|secret_shaped]}`. `unbound`는 닫힌 enum이고 경로·본문은 ledger에 넣지 않는다(수만 센다). 본문은 ledger 밖 run archive에 사본으로 두고 digest로 재검증한다.
- 해석기: `unbound`가 비었고 `sha`가 최신 `evidence.tree`의 sha일 때만 `bound`. 그 밖은 `unbound`(rework → `explore`). rework render의 `Rework reasons`에 `- findings seq N: unbound — <코드>` 한 줄을 넣는다.

### 3.2 작업 공간 선택: int ws + "보고서만" 규칙
| 안 | 내용 | 판정 |
|---|---|---|
| (i) int ws, 보고서 commit, 변경 범위 검사(**추천**) | 지금의 1단계 경로 그대로. 보고서는 commit에 결속되고, 코드 변경은 `changed_paths` 한 번의 집합 비교로 드러난다 | `exited`의 commit 요구와 맞는다. 판정이 결정적이다. 쓰기를 **막지는 않고 드러낸다** |
| (ii) 읽기 전용 ws(OS 쓰기 거부) + scratch | managed worker의 Landlock profile을 읽기 전용으로 | 1단계 host 세션에는 OS 경계가 없다. managed 경로에서만 가능하고, 테스트 실행이 만드는 빌드 산출물 쓰기까지 막혀 조사 자체가 깨질 수 있다. 3단계 이후 재검토 |
| (iii) scratch 전용(untracked 파일) | `.agent-flow-scratch/findings.md`를 커밋하지 않고 수거 | 보고서가 sha에 결속되지 않는다. `exited`가 나지 않는다(새 commit 없음). 기각 |

- (i)에서 ignored 파일(빌드 산출물)은 tree 판정에 들어가지 않으므로 허용된다. untracked 비-ignored 파일이 남으면 tree가 clean이 아니라 `exited`가 나지 않는다(지금 규칙).
- leader는 INV-3으로 이미 보호된다. "코드 변경 없음"의 대상은 int ws commit이다.

### 3.3 `done(report)`: disposition별 고정 전제
지금의 `done` 전제(V10)는 코드 완료 계약이다(verify·spec·review 2·integrity). figure-out에 verify를 붙이면 base와 같은 코드를 다시 검증할 뿐이고 이해의 증거가 되지 않는다. 그래서 disposition을 **닫힌 enum** `pr | report`로 만들고 전제를 disposition에 고정한다.

| disposition | 고정 전제(그래프가 편집 불가) | 지배 요구 | run 밖 효과 |
|---|---|---|---|
| `pr`(지금) | tree·verify·spec·review 2·integrity | V09·V09′·V10·V21 | push·PR·`leader_ff` |
| `report`(신규) | tree·`evidence.findings{bound}`(그 sha)·`approval.findings{approve}`(token digest == 그 blob sha256) | `findings`·`approval`이 `done`의 지배자. HEAD를 움직이는 kind(`agent_step`)는 `findings` 앞에만 | **없음**. push·PR·`leader_ff` 0. status는 `done`, `disposition: report` |

- V09·V10은 "`disposition: pr`인 `done`"에 걸린다고 고쳐 쓴다. `report` 그래프는 새 규칙 **V10r**로 검사한다: (a) `findings`와 `approval`이 `done`의 지배자, (b) 마지막 `findings` 뒤에 HEAD를 움직이는 kind 없음(V09′와 같은 모양), (c) `verify`·`review`·`spec_check`·`fan_out`·`integrate`가 없다(코드 완료 kind를 섞지 않는다).
- **이 변경이 V09를 약하게 만드는 길이 되면 안 된다.** `disposition: report` 그래프는 내장(`figure-out@1`·`doc-stage1@1`)과 `afdesk/12` 커스텀 `disposition: report` 조합뿐이며 모두 V10r(지배자·rework 포함 비생성 경로 HEAD 이동 금지·`approval`/`done` 진입 및 `reject`/`unbound` 대상 제한)를 통과해야 하고, 시험이 "report 그래프는 코드를 결과로 내지 않는다"(push·PR·ff 경로 0)를 고정한다.
- 하네스·통계: `done(report)`는 코드 완료가 아니다. 결과 행 `completed: false, outcome: report`.

### 3.4 사람 결정: `approval` kind를 이 그래프에만 앞당긴다
- 토큰은 `(run, invocation, display artifact digest)`(설계 composition-graph §3.4)이고 display는 `evidence.findings.sha256`이다. 사람은 **그 바이트**에 대해 결정한다. 보고서가 바뀌면(새 explore 라운드) 옛 token은 무효다.
- 명령: `af continue --worktree int-<run> --approve <token>`·`--reject <token> [--text <사유>]`. 사유 텍스트는 공통 비밀 검사 뒤 기록하고 다음 explore render의 `Rework reasons`에 들어간다.
- `authorized_by_allowed: [human]`, `ci: block`. 하네스 principal은 답하지 않는다(§35 사용자 결정 3과 같다). timeout 없음.
- 대안: 1b의 §35 결정 채널(`decision.opened` + `af decision answer`)을 재사용한다. 장점은 새 kind 활성이 없다는 것이다. 단점은 결정이 handoff에서 열리는(에이전트가 여는) 구조라 "끝은 항상 사람 결정"을 그래프 위치로 강제할 수 없다는 것이다. 추천은 `approval` kind다(§9 결정 3).
- "이 조사를 바탕으로 코드를 고쳐라"는 이 run의 일이 아니다. 사용자는 `done(report)` 뒤 새 run을 시작한다(라우터가 쓰이면 `route.recorded.reason`에 앞 run id를 적을 수 있다. 결속은 하지 않는다).

### 3.5 실패 모드
| 모드 | 예 | 처리 |
|---|---|---|
| 그럴듯하지만 틀린 보고서 | 존재하지 않는 함수 설명 | **제어기는 잡지 못한다.** 사람 결정이 유일한 방어선이다. 인용 경로 검사(§2 마지막 행)를 채택하면 없는 파일 인용만 잡는다 |
| 조사 중 코드 수정 | "고치는 김에" 커밋 | `code_changed` → explore. 코드를 되돌린 새 commit이 필요하다(base..HEAD 범위 비교라 되돌리면 통과) |
| 실험 파일 커밋 | `scratch.py` 커밋 | `code_changed` |
| 보고서 없음·비어 있음 | 결론을 채팅에만 씀 | `missing`·`too_large`(0 B) |
| 비밀 포함 | 로그를 붙여넣다 토큰 포함 | `secret_shaped` → explore. ledger에는 digest·수만 있다 |
| 사람 부재 | 하네스·CI | `approval_unavailable`(CI) 또는 대기(`waiting_user_decision` 결과) |
| 무한 반복 | 사람이 계속 reject | `rework_cap` → abort-only |
| 큰 변경 목록 | `changed_paths_truncated` | fail-closed `code_changed` |

## 4. 필요한 레코드 kind
| 레코드 | 쓰는 쪽 | 내용 | Decision 입력 |
|---|---|---|---|
| `evidence.findings` | 제어기 probe | §3.1 스키마 | 예(`findings` 핸들러) |
| `approval.findings` | 제어기(사람의 `continue --approve/--reject`) | `{decision: approve\|reject, token, display_sha256, authorized_by: human, text_sha256?}` | 예(`approval` 핸들러, `done(report)` 전제) |
| `run.done{disposition: report}` | 제어기 | 기존 `run.done`에 disposition | 종단 |
| `findings` 사본 | 제어기 | run archive의 바이트(ledger 밖) | 아니오(render·표시 입력, digest 재검증) |

## 5. V-rule 검사와 V19
- 새/변경 규칙: V10r(§3.3), V09·V10의 적용 범위를 `disposition: pr`로 한정, `disposition` 값 enum 검사(V01), `findings` kind의 V03·V04(emit `bound`·`unbound`), `approval`의 V11(`authorized_by_allowed ⊆ {human}`·`ci ∈ {block}`·`display`가 그래프의 `findings` 노드를 가리킴·`reject` 엣지 존재).
- V12: `approval`(5단계)·`findings`(신규)를 1단계에서 허용하는 범위는 단일 `done`이 `disposition: report`인 그래프(`figure-out@1`·`doc-stage1@1` 및 `afdesk/12` 커스텀 report 그래프)다. `disposition: pr` 커스텀 그래프에서는 계속 거부하고, `fan_out`·`integrate`·`ci_watch`·`subgraph`·`exec`·`exit`·`scope: task`·`workspace: task`도 커스텀 그래프 전체에서 계속 거부한다(`chonamdoo/agentflow-desk#2874` 개정, 정본: `docs/design/agent-flow-v2-design.md` §10.5).
- V19: `bugfix-evidence-graph.md` §4 (a)와 같다. `graph::builtin`에 `figure-out@1`, `assets/compositions/figure-out/1.yaml`·`prompts/explore.md`. 내장 YAML과 데이터 동일성은 kit 시험이 고정한다.

## 6. 위험·한계
- **핵심 한계: 품질 gate가 없다.** 이 그래프의 `done`은 "사람이 이 보고서를 받아들였다"이다. "이해가 옳다"가 아니다. 제품 문구·status에 이 차이를 그대로 적는다.
- 사람이 읽지 않고 approve하는 것을 막을 수 없다(§35 원장 #162·#291과 같은 한계: 자기 답은 기계적으로 못 막는다). 감사용으로 `recorded_by.session_id`를 남긴다.
- int ws 규칙은 쓰기를 **막지 않는다.** 1단계 host 세션은 조사 중에도 파일을 바꿀 수 있다. 커밋하지 않은 변경은 tree가 clean이 아니라 `exited`가 나지 않는 것으로, 커밋한 변경은 `code_changed`로 드러난다.
- `approval`을 1단계에 앞당기는 것은 5단계 기능 일부를 먼저 짓는 것이다. `continue --reject`·token 재발급·`approval_unavailable` 경로가 함께 들어온다.
- `done.disposition` enum 도입은 V09·V10 문구를 바꾼다. 잘못 구현하면 `pr` 그래프의 verify 지배가 빠지는 길이 된다(§7 M2가 그것을 잡는다).

## 7. 모델 0회 검증 계획
guard(fixture host, 모델 호출 0):
1. `af composition validate figure-out` → 발견 0건. `findings` 노드를 우회하는 변형(`explore → decide`)은 V10r(a)로 거부되고, 내장과 달라 `load`에서도 거부된다.
2. 정상: spec commit → findings만 커밋 → `bound` → approval 대기(status `next_command`·`approval_command`) → `--approve <token>` → `done(report)`. leader 바이트 불변, push·PR·`leader_ff` 시도 0.
3. 코드 커밋 → `code_changed` → explore, decide·done에 닿지 않는다. 되돌린 commit → `bound`.
4. 보고서 없음 → `missing`. 비밀 모양 → `secret_shaped`, ledger 전체에 원문 0.
5. explore 2라운드 뒤 첫 라운드의 token으로 approve → 거부(digest 불일치).
6. CI principal → `approval_unavailable`. 하네스 → 결과 `waiting_user_decision`.
7. reject × (`review_rounds_max` + 1) → `rework_cap`.
8. 하네스 집계: `done(report)`는 `completed: false, outcome: report`.

고장 변형(각각 위 guard가 실패해야 한다):
- (M1) probe가 `changed_paths` 비교를 건너뛴다 → guard 3.
- (M2) V09 면제가 disposition과 무관하게 적용된다(예: `core-stage1@1`에서 verify를 빼도 통과) → validator 반례 시험과 guard 1.
- (M3) approval token이 display digest에 결속되지 않는다 → guard 5.
- (M4) `done(report)` 전제가 approval 없이 충족된다 → guard 2의 "approval 전 done 0".
- (M5) `changed_paths_truncated`를 통과로 읽는다 → 잘림 fixture.

## 8. 측정 계획 (사전등록은 비공개 저장소에, 실행은 승인 뒤)
- 이 그래프의 결과에는 숨은 채점기 S가 없다. 직접 지표는 사람 결정뿐이다. 그래서 측정은 **하류 효과**로 한다.
- 과제: 조사 뒤 코드 변경이 필요한 과제 쌍(질문 + 이어지는 수정 과제, 수정에는 숨은 채점기 S).
- 비교: (i) 수정 과제를 바로 코드 그래프로, (ii) `figure-out@1` 뒤 그 보고서를 입력으로 같은 코드 그래프. 같은 빌더·리뷰어·예산.
- 주 지표: 수정 run의 S 통과율과 거짓 완료율. 보조: 과제당 총비용·wall time(조사 포함), 사람 reject 비율, (채택 시) 인용 경로 실패 수.
- 판정 숫자·표본 수는 사전등록에 적는다. 이 문서는 숫자를 정하지 않는다.

## 9. 사용자 결정 항목
1. 채택 여부와 이름(`figure-out@1`).
2. 작업 공간: (i) int ws + 보고서만 규칙(추천) / (ii) managed 읽기 전용 ws(3단계 이후).
3. 사람 결정 수단: `approval` kind 앞당김(추천) / §35 결정 채널 재사용.
4. `done.disposition: report`와 V09·V10 적용 범위 변경(V10r) 승인.
5. 보고서 형식 검사 범위: 존재·크기·UTF-8·비밀(추천) / + 필수 절 제목 / + 인용 경로 실재 검사.
6. findings review(reviewer 2명이 보고서를 읽음)를 둘지. 모델 진술이라 이해의 증거가 되지 않고 비용이 든다. 추천은 두지 않음.

## 10. 구현 기록 (2026-11-12, 브랜치 `graph-figure-out`, 첫 단위)
§9 결정(사용자 지시): 1 kit 내장 `figure-out@1`·`eval_status: candidate`(refactor@1과 같이 `eval_status.json`에 없으면 candidate) · 2 안 (i) · 3 `approval` kind(이 그래프만) · 4 `done.disposition: pr | report` + V10r · 5 존재·크기·UTF-8·비밀 · 6 reviewer 없음.

설계와 다르게 정한 것(`pr` 경로 보장 유지·새 그래프 fail-closed 원칙):
- **V12 예외의 범위**: `approval`·`findings`는 전개본이 내장 `figure-out@1`의 전개와 **바이트까지 같을 때만** 1단계에서 허용한다(id·version만 같은 사본도 V12). 일반 그래프의 `approval` 거부 문구는 그대로다.
- **disposition 판독**: `report`라고 정확히 선언한 `done`만 report다. 그 밖(키 없음 포함)은 `pr`로 읽는다(더 엄한 계약). 선언 값은 V01이 `pr|report`로 닫는다.
- **token 결속**: §3.4의 `(run, invocation, digest)` 대신 `(run, 노드 경로, 표시 digest)`로 결속한다. invocation은 `approval.findings.node_invocation`에 남고 그 invocation 창 안의 기록만 센다. 이유: 라운드마다 invocation이 바뀌어 invocation 결속만으로도 옛 token이 거부되므로, §7 M3(digest 미결속)을 guard 5가 잡을 수 없다. 이 결속에서는 digest가 유일한 라운드별 요소라 M3가 관측 가능하다. 같은 바이트를 다시 제출하면 같은 token이 그 바이트를 승인한다(사람은 바이트에 대해 결정한다).
- **`approval.findings`에 token을 기록하지 않는다**: 기존 ack 레코드(`approval.leader_drift_ack` 등)와 같이 digest만 둔다. 사유 텍스트는 비밀 검사·512 B 상한 뒤 run 디렉터리 `render/reason-<sha256>.txt` 사본으로 두고 ledger에는 `text_sha256`만 둔다.
- **대기 Decision**: 새 `wait.on`을 만들지 않고 `wait{user_decision_pending}`을 쓴다(복구 행렬·하네스 `waiting_user_decision`·stop-gate가 그대로 맞는다). `approval_command`는 figure-out 표시가 있을 때만 붙는다(§35 결정 대기는 그대로 token 없음).
- **`done(report)`의 stale**: 승인된 보고서가 HEAD에 없으면(HEAD가 움직였으면) `done_unmet`의 막다른 길 대신 kind 고정 `stale`로 최신 `findings`에 되돌아간다(explore collector의 round를 쓴다).
- **RENDER_FORMAT·`protocol_text`는 올리지 않는다**: refactor@1은 rework 줄을 더하고 `two-layer/8`로 올렸지만, 이 단위는 기존 그래프의 golden render를 바이트 그대로 둔다(브리프). 새 줄(`findings seq N: unbound — …`, `decide seq N: reject — …`)은 figure-out render에서만 나온다.
- **bounded `--command` approve**: figure-out 승인은 받지 않는다(기존 검사대로 거부 — fail-closed). `continue --approve|--reject`만 받는다.
- **guard 8(하네스 집계)**: 집계 코드 `evals/skills/harness/runner.py`는 이 저장소에 있지만 Stage C v2 pin(`stage_c_v2_pins.json`의 `analysis_files`)에 묶인 동결 파일이고(AGENTS.md "Stage C v2 동결 … 핀에 새 변경을 넣지 않는다"), 하네스는 `core-stage1`만 시작한다. 이 단위는 고치지 않는다. 제어기 쪽은 `run.done.disposition: report`로 구별 가능하게 남긴다. 측정 단위가 재등록과 함께 넣어야 한다.
- **작은 정함**: `run.done.disposition`은 `report`일 때만 쓴다(`pr` run의 `run.done` 바이트는 그대로). reject 사유는 §35 답과 같은 512 B 상한. `af status`의 run 행은 `report`로 끝난 run에 `disposition: report`를 단다(v1 `status_json` 키는 그대로). 보고서 상한 `FINDINGS_MAX`는 제안값 64 KiB.
- **표시 문구**: `continue`의 stderr `rework:` 줄은 figure-out에서 원인(`the report is not bound (<코드>)`·`the user rejected the report`)을 말한다. 다른 그래프의 문구는 그대로다.

검증(로컬, 모델 0회): §7 guard 1–7(`tests/test_figure_out.py`)이 구현 전 base에서 전부 실패하고(그래프 부재·validator 거부) 구현 뒤 전부 통과한다. 고장 변형은 각각 이름 붙은 guard를 실패시킨다 — M1(probe가 밖 경로 비교를 건너뜀) → guard 3 `unbound == ["code_changed"]`; M2(V09를 disposition과 무관하게 면제) → `core-stage1` 무-verify 변형에 `V09` 없음(V08만); M3(token이 digest에 결속되지 않음) → guard 5 두 라운드 token이 같음; M4(`done(report)` 전제에서 승인 제외) → fixture ledger가 `done_unmet{approval}` 대신 `done`; M5(잘린 목록을 통과로 읽음) → 잘림 fixture가 `code_changed` 대신 `bound`. guard 2의 e2e 부분은 M4에 둔감하다(그래프가 `decide`를 거쳐서만 `done`에 들어간다) — M4는 같은 guard의 fixture ledger 부분이 잡는다.
