# §10 조립형 그래프 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/composition-graph.md` r0. 처분은 r1 끝 처분표.

# 적대적 리뷰 — `docs/design/proposals/composition-graph.md` r0 (§10 개정 제안)

리뷰어: Fable 5.1 (제안서와 같은 모델 계열 — 자기 확증 회피를 위해 모든 주장은 정본·원장·v1 guard 원문 줄로 대조했다).
입력: 제안서 r0(`composition-graph.md`, 505줄), 정본 v2.3(`agent-flow-v2-design.md`), r2(`stage1-gaps-recommendation.md`), 대응표 `v2-mapping.md`, `AGENTS.md`, `references/v1@b421c977/`(원장·guard·workflows·tests, 읽기 전용). 저장소 파일은 수정하지 않았다. `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음.

총평: 닫힌 kind 집합·kind 고정 `emits`·`done` 전제 고정·first-match+필수 default·in-process 플러그인 금지·receipt/adoption 분리·ledger 단일 상태는 올바른 뼈대다. 그러나 **제안서가 내놓은 두 그래프(`core-v2`·`task-core`/`core-stage1`)가 제안서 자신의 validator·정본 §4.1·r2 G21/G22와 어긋나고**, 라우팅 전용이라 선언한 `exec`/술어가 사람 승인 노드를 우회할 수 있으며, #406 F13·#178의 round 계산 규칙을 v1 guard와 반대로 적었다. 아래 critical 1·high 6은 반영 전 반드시 고쳐야 한다.

---

## 1. 지적 사항 (severity 순)

### C1 — critical / §2.6 `core-v2`·`task-core`·`core-stage1`, §5 V07, §2.2 `verify` 행 / **제안서의 내장 그래프가 제안서의 validator를 통과하지 못하고, 정본 §4.1의 `verify_fail` 의미를 무단 변경한다**

- 주장 1: `core-v2`는 V07에서 거부된다. `integrate: {conflict: fan_out}`(L143)에서 `conflict`는 `integrate`의 rework key(L72)이지만 `fan_out`은 `collector: true`가 아니다(L133). §2.4 L112의 class 도출 규칙("rework = from kind의 rework key로 `collector: true` 노드에 들어감")에 따르면 이 엣지는 `forward`이고, 순환 `fan_out → integrate → fan_out`에는 rework 엣지가 0개 → V07(L260) "모든 단순 순환에 rework 엣지 ≥1" 위반. 즉 3단계 대표 그래프가 로드 불가다.
- 주장 2: `verify_run: {fail: plan, invalid: plan}`(L144)은 통합 verify 실패를 `max_plan_revs`(정본 기본 2) 소비로 바꾼다. 정본 §4.1은 `verifying → blocked: review_cap | verify_fail | plan_revs_exhausted`(design.md L133)로 통합 verify 실패를 **차단 사유**로 두고 `verifying → planned`는 `unmet`에만 허용한다(L132). 제안서 §14(L504)는 §4.1을 "core-v2의 투영으로 재서술"한다고만 적고 `verify_fail` 사유가 사라지는 것은 어디에도 없다. 통합 verify 1회 실패 + `spec_check.unmet` 1회면 `plan_revs_exhausted`로 run이 끝난다.
- 주장 3: `invalid`를 rework key로 둔 것(L67, task-core L161 `invalid: work`, core-stage1 L181 `verify.fail|invalid → work`)은 r2 G21·G22의 의미와 반대다. `invalid`는 `checkout_changed|metadata_changed`(design.md L290 조건 (3), r2 L165·L173) — worker가 verify 중 checkout을 건드렸거나 보안 digest가 바뀐 **변조/race 신호**이지 코드 결함이 아니다. 이를 `work`/`plan`으로 라우팅하면 (a) 에이전트에게 "고쳐라"는 프롬프트가 가고, (b) rework round·plan rev를 소비한다. r2 G2·G5가 환경 사유(`gate_unavailable`·`leader_*`·`repo_metadata_tampered`)를 비소비로 고정한 원칙(design.md L214)과 충돌한다.
- 근거: `composition-graph.md:L67,L72,L112,L133,L143-144,L161,L181,L260,L504`; `agent-flow-v2-design.md:L130-134,L214,L290`; `stage1-gaps-recommendation.md:L165,L173`.
- 대안: (1) `conflict`는 rework key에서 빼고 class `retry`(kind 내부, attempt 상한 `policy.max_attempts`로 bounded — 정본 §7.4 L249 "attempt+1")로 선언해 V07 면제 집합을 `event` + `retry`로 명시하거나, `fan_out`을 collector로 두고 `rounds_max: policy.max_attempts`를 요구한다(둘 중 하나, 이중 cap 금지). (2) `verify_run.fail`의 기본 경로는 정본대로 `blocked(verify_fail)`(= `@blocked`)로 두고, plan rev 소비는 `spec_check.unmet`만. `verify_fail`을 없애려면 §14에 §4.1 전이 변경으로 명기하고 원장 #178 비고를 고친다. (3) `invalid`는 emit key가 아니라 kind 내부 `blocked(verify_invalid)`(신설, 비소비, 복구 명령 통과, `continue`가 verify를 재실행해 해소)로 옮긴다. `verify`의 emits는 `green · fail · error`(아래 H3 참조).

### H1 — high / §4.2 T2·§2.3 술어·§5 V09/V10 / **라우팅 전용 `exec`·술어가 사람 승인·`@blocked`를 조건 분기 뒤로 숨겨 우회시킨다**

- 주장: 제안서는 원칙 1을 "profile `gates[]`에 없는 `exec` 결과는 라우팅 전용"(L42·L224)으로 지켰다고 하지만, V09·V10(L262-263)은 `verify`·`review`·`spec_check`만 모든 경로에 강제하고 `approval`·`@blocked`·T1 exec는 강제하지 않는다. 라우팅이 "사람 승인이 일어나는지"를 결정하면 라우팅 전용이라는 말은 공허하다.
- 시나리오(validator 전부 통과): 사용자 custom 그래프 `verify_run → sec(exec T2, argv: uv run sec-check) → {ok: review_run, fail: approval{kind: security_exception} → review_run}`. `sec-check`는 대상 sha의 저장소 파일이고 3단계 worker sandbox는 자기 ws 쓰기를 허용하며(design.md L231) task `write_scope`가 그것을 빼라는 규칙이 없다. worker가 `sec-check`를 `exit 0; echo '{"verdict":"ok"}'`로 바꿔 커밋 → `node.exited(key=ok)` → 사람 승인 노드 미진입. 같은 구조로 `plan.validated.task_count` 술어(L89)가 `fan_out` 경로와 `single` 경로를 고르고 두 경로의 mandatory 노드 집합이 다르면 에이전트가 plan 내용으로 경로를 고른다.
- 근거: `composition-graph.md:L42,L89,L224,L239,L262-263`; `agent-flow-v2-design.md:L47(원칙 1),L231`; AGENTS.md "자기 신고를 완료 증거로 쓰지 않는다"(exec 산출물은 worker 코드가 만든 자기 신고다).
- 대안: V-신설 "분기 등가": 같은 `(from,key)`의 서로 다른 target 또는 같은 `from`의 서로 다른 key가 도달하는 `done`까지의 경로들은 `approval`·`@blocked`·profile gate `verify`·T1 exec 노드의 **다중집합이 같아야** 한다(경로 차이는 `agent_step`·skill·라우팅 전용 exec·subgraph 선택에만). 이를 거부하려면 분기를 만드는 노드가 T1(kit 소유 sha256 pin) 또는 `approval`이어야 한다. `approval` 노드는 `verify`와 같은 등급으로 V09에 포함("선언된 approval은 모든 경로에").

### H2 — high / §4.4(5)·§11 "프로젝트 로컬 그래프를 이전 run의 에이전트가 작성" / **그래프 파일이 저장소 트리 안에 있어 worker가 자기 브랜치에서 고쳐 PR로 밀어 넣는 지속 경로가 열려 있다**

- 주장: §4.4(5) L242는 그래프를 "저장소에 커밋해 팀이 공유"한다고 하고 §11 L449의 통제는 "`.agent-flow/compositions/`는 보호 집합(leader working tree) — worker 쓰기 차단"뿐이다. 보호 집합은 **leader** 경로다(design.md L232 (a)). worker의 task ws에는 같은 파일의 사본이 checkout돼 있고 그 수정·커밋은 sandbox가 허용한다. 흐름: run N에서 worker가 `.agent-flow/compositions/core-team.yaml`을 고쳐(예: `approval` 노드 삭제, `rounds_max` 상향, `task-tdd` → `task-core`) 기능 커밋과 함께 PR → 사용자가 merge → run N+1 `start --composition core-team`이 에이전트가 쓴 그래프를 로드한다. 모든 것이 validator 합법이고 `custom` 배너만 뜬다. 잔여로 적힌 "`--composition-digest` 선택지"는 사용자가 이전 digest를 기억해야 작동한다.
- 근거: `composition-graph.md:L242,L449`; `agent-flow-v2-design.md:L231-232,L297(integrity flag 목록에 composition 없음)`; 정본 §9 L296 리뷰 diff는 `base_oid..HEAD` 전체라 reviewer가 볼 수는 있으나 reviewer verdict는 advisory(원칙 1).
- 대안: (1) `evidence.integrity`에 flag `composition_changed`(diff가 `.agent-flow/compositions/**`·`node-types/**`를 건드림) 신설, 기본 `block`; 해제는 task `write_scope`에 명시 포함 + `approval.spec_item(authorized_by=human)`. (2) `custom` 그래프는 `start`에 `--composition-digest <sha>` **필수**(선택지가 아님), `status`/`start` 배너에 같은 id의 직전 run digest와의 차이를 표시. (3) 1단계(무강제)에서는 tripwire 외에 int 브랜치 diff에 같은 flag 적용.

### H3 — high / §2.4 L114, §5 V07, guard `test_sequential_entry_into_collector_is_not_a_round` / **#406 F13을 반대로 읽었다 — v1은 명시 `default` route로 collector에 들어가면 센다**

- 주장: 제안서는 "`default`·forward key로 들어가는 진입은 세지 않는다(#406 F13)"고 쓴다. v1 원장 #406 원문: "판정 key가 `"none"`인 순차 이동(route 없는 phase → 다음 phase)은 … fix 라운드가 아니다. **명시적 route(gates `default`·`request-changes`·`blocked`·`error` …)로 collector에 가면 key와 상관없이 세고**". guard `test_python_runner_fix_loop_cap_counts_all_rejection_routes_to_collector`는 `request-changes`→`blocked`→`default` 세 key를 각각 round 1·2·3으로 세고 네 번째를 차단한다. 세지 않는 것은 `_FALLTHROUGH = "none"`(route 없는 phase의 자동 전진)뿐이다(`test_forward_prd_to_slice_plan_is_not_a_fix_round`).
- 제안서 모델에서 "default"는 key가 아니라 **모든 key의 마지막 무조건 엣지**(L90 "같은 key의 마지막 = default")이므로 이 문장을 그대로 구현하면 `verify.fail(when: X) → work`는 세고 `verify.fail → work`(default)는 세지 않는 모순이 생긴다. 또 class 도출(L112)이 "rework key → collector"만 rework로 치므로, v1이 세던 "명시 route이되 비-rework key로 collector 진입"(예: `approval.skipped → work`, `exec.ok → work`)은 영원히 세지 않는다 — V07이 순환마다 rework 엣지 1개를 요구해 무한 루프는 막지만 round 수는 v1보다 많아진다.
- 근거: `references/v1@b421c977/regression-ledger/ledger.md:L437(#406)`; `tests/test_cli.py:1694-1736`; `tests/test_practical_run_findings.py:147-166`; `tests/test_phase_workflow.py:366(_FALLTHROUGH)`; `composition-graph.md:L90,L112,L114`.
- 대안: class 정의를 v1과 같게 — `rework` = "kind의 forward key(`exited·baselined·validated·joined·merged·green·approve·met·ok·evidenced`) **이외의 key**로 collector에 들어가는 엣지"(when 유무 무관). `forward` = forward key 진입. "default"라는 단어는 §2.4에서 제거. guard 이름은 `test_forward_key_entry_into_collector_is_not_a_round`로.

### H4 — high / §7.1 의사코드 L317, §2.2 L80(D-G2), §7.3 L342-343 / **blocked 해소 규칙이 세 곳에서 서로 다르고, `next()` 의사코드로는 환경 사유가 영원히 안 풀린다**

- 주장: L317 `if P.blocked_unresolved: return blocked`는 핸들러 평가 전에 반환한다. ledger만 입력인 `next()`가 "unresolved"를 알려면 ledger에 해소 레코드가 있어야 하는데, `gate_unavailable`의 해소 fact는 **새 verify receipt**이고 그것을 만들려면 `next()`가 blocked 상태에서 `need(verify)`를 내야 한다 — 의사코드는 내지 않는다. 결과: `continue`가 관측을 기록해도 L317에서 같은 blocked가 반환된다(`[추정]` — 의사코드 문자 그대로 읽은 결과). 또 `graph_declared`에 대해 L80은 "`continue`는 같은 invocation을 재평가(같은 key면 유지)"라 하고 L343은 "`continue`만으로 풀리지 않는다 — 새 run"이라 한다. `ci_watch.closed → @blocked`(PR 재오픈 시 해소 가능)·`verify.invalid → @blocked`(재실행으로 해소 가능)와 `approval.reject → @blocked`(fact라 영구)는 다른데 한 사유 아래 묶였다. v1 `block` target 의미는 "제자리 정지 후 다음 run에서 재판정"이다(`test_runner_smoke.py:4835-4844` — `pending: block`이 `phase_entered_at`을 유지).
- 근거: `composition-graph.md:L80,L317,L342-343`; `agent-flow-v2-design.md:L149("출구는 continue 하나"),L214`; 원장 #87·#89(복구 명령 항상 통과).
- 대안: overlay를 flag가 아니라 **사유별 파생 술어**로 정의: cap 계열(`rework_cap·review_cap·plan_revs_exhausted·graph_fuel`)은 단조 참(새 run), 환경 계열(`gate_unavailable·verify_invalid·review_unavailable·leader_*·repo_metadata_tampered`)은 "현 invocation 창에 그 사유를 만든 레코드보다 새 관측/receipt가 없을 때 참". `next()`는 활성 invocation의 핸들러를 **먼저** 돌리고 핸들러가 `block`을 돌려줄 때만 blocked를 반환한다(L317 삭제). `@blocked`는 from kind가 관측 kind(`ci_watch`·`verify`·`exec`)면 재평가형, fact kind(`approval`)면 종결형임을 §2.2에 표로 명시.

### H5 — high / §6.1 D-G6 L283, §0 K8 / **"측정 없이 `default`"를 단어 재정의로 통과시킨다 — 원칙 6 위반**

- 주장: K8은 "`default`는 #409 사전등록 가설 통과만"이라 하고, 같은 문서 L283은 "3단계까지 `default = core-stage1@1`(측정 없이 — … 'default' 의미는 '유일한 내장'이며 정본에 그렇게 적는다)"고 한다. 정본 원칙 6(L52) "측정 없이는 기본값이 아니다"와 §10.3(L341-342) "`enabled.json`·`eval_status.json`은 #409 판정이 나오면 kit 릴리스로 전환"을 정의 변경으로 피해 간 것이다. 1단계 제품은 v1 runner와 병행(design.md L524)이므로 v2에 `default`가 필요하지도 않다.
- 근거: `composition-graph.md:L23,L283`; `agent-flow-v2-design.md:L52,L341-342,L524`; AGENTS.md "`default` 승격은 #409 harness의 사전등록 가설 통과로만".
- 대안: `enabled.json.default = null`(4단계 L2 판정 전까지). `start`는 `--composition` 없으면 사용 가능 목록을 출력하고 rc 2. `core-stage1`·`core-v2`·`task-*`는 `candidate`로 등록하고, 내장 그래프에 한해 `--composition <id>` 명시 + 배너로 실행(harness principal 제한은 **kit 밖 candidate**에만). "유일한 내장" 문구는 정본에 넣지 않는다.

### H6 — high / §3.2 L197·§2.2 `agent_step` 행 L65·core-stage1 L181 / **invocation ↔ attempt 1:1이면 `max_attempts`(기본 3)가 review rework를 2회로 잘라 #178 "3라운드"를 깬다**

- 주장: L197 "`agent_step`은 invocation ↔ attempt 1:1 — attempt+1은 같은 path의 새 invocation(`cause: retry`…`policy.max_attempts`로 상한)". 그런데 rework 재진입(`review.request-changes → work`)도 "새 invocation"(K6·L21)이므로 1:1 규칙상 attempt+1이다. `max_attempts=3`이면 `work`는 총 3회(초기 + rework 2회)만 가능하고 세 번째 rework에서 `rework_cap`(L65)이 `review_cap`보다 먼저 걸린다. 정본 §4.2 L158의 `max_attempts`는 `failed → ready`(worker 실패·timeout)의 상한이지 리뷰 재작업 상한이 아니다. 원장 #178은 collector target별 3라운드 후 차단을 요구한다.
- 근거: `composition-graph.md:L21,L65,L181,L197`; `agent-flow-v2-design.md:L158`; `ledger.md:L36(#178)`; `tests/test_cli.py:1738-1790`(target별 3라운드 공존).
- 대안: attempt 번호는 `cause: retry`(crash·timeout·unknown)에서만 증가하고 `cause: edge.taken`(rework)에서는 `(task, round)`가 바뀌되 attempt 카운터는 **리셋**(또는 별도 `rework_seq`). token은 `(task, attempt, nonce)`이므로 fencing은 유지된다. `rework_cap` 사유는 attempt 상한에만 쓰고 collector 상한은 from kind별 사유(`review_cap`·`plan_revs_exhausted`·`verify_fail`)로.

### M1 — medium / §2.3 L106 술어 TYPE 집합 / **`leader.observed`·`node.*`를 술어에 허용하면 r2 G2(2) "leader 변화는 Decision 입력을 바꾸지 않는다"가 그래프 작성자 손에서 깨진다**

- 주장: `when: "fact(leader.observed).head.branch == 'main'"`은 문법상 적법(trusted TYPE·스칼라 FIELD)이다. r2 G2(2) L30 "사용자가 leader를 움직여도 Decision 입력은 바뀌지 않는다"와 guard `test_run_decisions_do_not_depend_on_leader_head`(r2 L44)가 전제로 삼는 성질을 custom 그래프가 무효화한다. `node.*`도 마찬가지로 `count(node.entered, since=run)`로 해석기 내부 상태에 라우팅을 거는 길이다.
- 근거: `composition-graph.md:L106`; `stage1-gaps-recommendation.md:L30,L44`.
- 대안: TYPE 집합을 **from 노드의 `produces`** + `spec.*`·`plan.*`·`approval.<kind>`(from이 approval일 때)로 제한. `leader.observed`·`node.*`·`approval.leader_drift_ack`·`policy.pinned`·`cost.*`는 제외. V13에 "from 노드가 produce하지 않는 TYPE 참조 거부" 추가.

### M2 — medium / §13 #182 행 L482 vs §2.4 L112·V07 L260 / **"collector 없는 rework 엣지는 오류"가 §2.4·V07과 모순된다**

- 주장: L482는 "V07은 collector 없는 rework 엣지를 오류로"라 하지만 §2.4 L112는 그 엣지를 `forward`로 분류하고 V07(L260)은 순환에만 조건을 건다. L482대로면 `approval.reject → @blocked`, subgraph의 `verify.fail → exit(abandoned)`, C1의 `integrate.conflict → fan_out`가 모두 오류다. #182의 실제 계약은 "rejection route가 선언된 한 collector 집합이 비지 않는다"(`test_run_cursor_and_transitions.py:717-738`)다.
- 대안: "rework key 엣지가 **순환 위에** 있으면 target은 collector여야 한다(아니면 V07 오류); 순환 밖 rework key 엣지는 허용". L482를 이렇게 고친다.

### M3 — medium / §2.2 `done` 행 L77, §5 V08·V09 / **`done` 전제 미충족 시 Decision이 정의돼 있지 않고, V09는 신선도를 보지 않는다**

- 주장: `done`은 emits·rework key·blocked가 전부 `—`다. 그래프 `verify_run → work2(agent_step, run scope) → done`은 V09(verify가 모든 경로에 있음)를 통과하지만 `done`에서 `evidence.verify@int HEAD`는 `work2`가 HEAD를 옮긴 뒤라 stale → 핸들러가 `wait`를 내는지 `blocked`를 내는지 없다. 정적 all-paths 지배(V08)는 "존재"만 보고 "같은 sha"는 못 본다.
- 근거: `composition-graph.md:L77,L261-262`.
- 대안: V09′ "모든 경로에서 마지막 run-scope `verify` 뒤에 HEAD를 움직이는 kind(`agent_step`·`integrate`·`fan_out`)가 없다"; `done` 핸들러 미충족 → `blocked(done_unmet, missing=[…])`(= `verify-done` 출력, 복구 통과, 비소비).

### M4 — medium / §2.2 `exec` 행 L74·§4.2 L227·§2.3 L109 / **`evidence.exec`에 sha가 없고 캐시 키에 node type digest가 없어 INV-5·"런타임 평가 오류 없음"이 성립하지 않는다**

- 주장: `evidence.exec {node_type, digest, exit, receipt}`에 `tree_hash`/`sha` 필드가 없다(INV-5 비교 대상 부재). receipt 캐시 키(정본 §9 L290 `(sha, argv, toolchain, env, profile)`)에 node type digest가 없어 같은 argv의 node type v2가 `verdict_enum`을 바꾸면 캐시된 receipt의 verdict가 enum 밖 → L109 "런타임 평가 오류는 존재하지 않는다"와 충돌. 또 라우팅 전용 노드의 `required: true` unavailable을 `gate_unavailable`로 부르면(L74) gate가 아닌 것이 gate 사유를 쓴다.
- 대안: `evidence.exec {node_type, node_type_digest, sha, exit, verdict|null, receipt_ref}`; 캐시 키 ⊕ node_type_digest; verdict ∉ enum → `fail`로 고정; 라우팅 전용 unavailable → 신설 `blocked(exec_unavailable)` 또는 모든 exec에 `unavailable` key 강제.

### M5 — medium / §2.2 `review` 행 L68·§2.4 L115·core-stage1 L181 / **`review_rounds_max`가 kind 내부 counter와 collector counter 둘에 걸려 "verdict round"의 정의가 없다**

- 주장: L68 "verdict round 상한 `policy.review_rounds_max` → `review_cap`(kind 내부)"과 L114 collector 규칙("from kind가 `review`면 `review_cap`") + core-stage1 `work.rounds_max: policy.review_rounds_max`가 같은 값을 두 counter로 센다. "kind 내부 verdict round"가 invocation당인지 run당인지 없다. v1 #178은 collector target별 하나의 counter(`FIX_LOOP_MAX_ROUNDS`)뿐이고 정본 §9 L296의 `review_rounds_max`는 그 fix round다.
- 대안: kind 내부 counter 삭제. `review` 내부에는 "판정 불능 재시도 1회 → `review_unavailable`"만 둔다. `review_cap`은 collector 엣지의 from kind가 `review`일 때만.

### M6 — medium / §6.2 L295·§2.1 L54·§4.3 L234 / **측정 단위를 전개본 digest로 두면 loader 전개 규칙이 바뀌는 kit 릴리스마다 `eval_status.json` 전체가 고아가 된다**

- 주장: `digest_expanded`는 인스턴스 path 접두 규칙(L234)·파라미터 치환 형식 등 loader 산출물에 의존한다. 그 규칙이 한 번 바뀌면 `default`·`optional` 항목이 모두 불일치 → `start`가 쓸 그래프가 없다. `[추정]` — 전개 포맷을 바꾸지 않는다는 약속이 문서에 없다.
- 대안: `eval_status`·`enabled` 키 = `(digest_source, {subgraph id@ver: digest_source}, {node_type: digest}, loader_format_version)`의 canonical digest. `digest_expanded`는 bundle pin(INV-2 입력 고정)에만 쓴다.

### M7 — medium / §8.1 L362·§8.4 L389 / **`verify` 한 key로는 배포 v1 워크플로가 재작성되지 않고, "marker 없이 표현되는 것"은 사실이 아니다**

- 주장: L362는 gates `request-changes/error/default → verify.fail`로 합친다. 그러나 `default.yaml:474-481`은 `error/default → fix-loop`, `development.yaml:58-64`·`bugfix.yaml:79-85`는 `error/default → block`, `request-changes → fix-loop`다. 한 key `fail`로는 두 워크플로를 구분해 옮길 수 없다. 정본 §9 L290 (4)도 timeout·receipt 부재를 `error`로 구분한다. 또 L389 "marker 없이 표현되는 것(`bugfix`·`development`·`diagnosing-bugs`)"은 틀렸다 — 세 파일 모두 `required_markers`를 선언한다(`bugfix.yaml:16,47,74`; `development.yaml:26,53`; `diagnosing-bugs.yaml:7,83,120,148,170`).
- 대안: `verify` emits `green · fail · error`(`error`는 rework key, v1처럼 `@blocked`로도 보낼 수 있게). L389는 "marker gate를 제외하면 표현되는 것"으로 정정하고 §8.2와 정합.

### M8 — medium / §9.1 L400-402 (K9·D-G1) / **1단계 범위에 사용처 없는 코드(술어 문법·V13·V01/V02/V14/V19)가 들어가고, (c) "schema 2" 근거는 `[추정]`이다**

- 주장: "문법·V13은 구현하되 내장 그래프가 쓰지 않음"은 1단계에 테스트 대상이 없는 코드를 넣는 것이다. V01·V02·V14·V19는 내장 1개에 대해 동어반복이다. 근거 (c)는 정본 §5 L180이 "run 시작 시 schema 고정"만 말하고 **같은 schema 안의 새 record type**을 reader가 어떻게 다루는지 적지 않았으므로 "schema 2가 된다"는 단정이 아니다. (a)·(b)·(d)는 성립한다 — 1단계에 invocation id가 필요하고(G23), #38·#178·#224 guard가 1단계이며, 7노드 그래프의 해석기는 `if` 사다리보다 길지 않다.
- 대안: 1단계 = 해석기 골격(dispatch·무조건 첫 엣지·collector round·fuel) + 레코드 4종 + `core-stage1`을 CI에서 V03·V05·V06·V07·V09·V10으로 자체 검사. 술어 문법·V13·V04·V01/V02/V14/V19·`composition` CLI는 5단계. K9는 이 축소 범위로 채택.

### M9 — medium / §5 V15 L268·§6.3 L304 / **`--allow-candidate`로 아무 사용자가 `candidate` 그래프를 돌릴 수 있어 정본 §10.1의 candidate 거부와 어긋난다**

- 주장: 정본 §10.1 L326은 skill `candidate`를 거부한다. 제안서 V15는 같은 줄에서 skill은 거부하고 그래프는 `--allow-candidate`로 허용한다. `custom`(프로젝트 로컬, 미측정)이 이미 있으므로 kit `candidate`를 사용자에게 열 이유가 없고 R8 "이긴 것만 붙이기"를 희석한다.
- 대안: `candidate`는 harness principal만. 사용자가 실험하려면 파일을 `.agent-flow/compositions/`에 복사해 `custom`으로 돌린다(digest가 달라 측정 결과와 섞이지 않음).

### M10 — medium / §2.3 L108·§7.5 L349·D-G9 L467 / **approval timeout을 "상한 도달 = 새 run"으로 두면 늦게 온 사람이 run을 잃는다**

- 주장: `approval.expired → approval_unavailable`은 §7.3 L343에서 "`continue`만으로 풀리지 않는다 — 새 run" 부류다. v1에는 승인 timeout이 없고(#294 "표시 artifact 승인까지 merge 전 정지") I12의 "무한 대기 방지"는 CI principal(`ci: block|skip`)로 이미 충족된다. ledger `ts`는 벽시계라 역행 가능(`[추정]`) — 같은 ledger에서 Decision은 같지만 어떤 `continue`가 돌았느냐로 만료가 갈린다.
- 대안: D-G9 대안("timeout 없음") 채택. 두려면 만료는 **비소비 blocked + `approval_command` 재발급**(token은 새 `leader.observed`/관측 seq에 재결속)으로, 새 run이 아니게.

### M11 — medium / §4.4(1)·§4.1 L213·§11 / **custom 그래프의 `prompt_ref`·skills는 run마다 bundle로 복사되지만 "누가 썼나"는 ledger에 남지 않는다 (I3)**

- 주장: `bundle.pinned.graph.eval_status=custom` + digest만 기록된다. 어느 커밋/누가 그 그래프를 저장소에 넣었는지는 git에만 있다. H2와 결합하면 감사 시 "에이전트가 쓴 그래프로 돈 run"을 ledger로 찾을 수 없다.
- 대안: `bundle.pinned.graph`에 `source: {path, blob_oid, last_commit, author}`(leader에서 `git log -1 -- <path>` 관측, `start` 1회) 기록.

### L1 — low / §5 V04 L257 / 문장 모순: "마지막 엣지는 `when` 없음" + "`when` 있는 엣지 뒤에 `when` 없는 엣지가 또 오면 오류"는 필수 default 자체를 오류로 읽을 수 있다. 의도는 "`when` 없는 엣지 **뒤에** 같은 `(from,key)`의 엣지가 또 오면 unreachable 오류". 그렇게 고친다.

### L2 — low / §4.5 L245 / `af composition validate <path>`의 `<path>`는 다른 checkout의 파일을 가리킬 수 있다. 읽기 전용이라도 정본 §6 L212는 "checkout을 지정할 수 있는 옵션"을 `test_cli_options_that_could_name_a_checkout_are_classified`에 전부 분류하라고 한다. 분류에 넣고 linked worktree 안에서는 `id`만 허용.

### L3 — low / §3.1 L189 / `node.entered{cause: resume}`는 "entered ∧ ¬exited"로 이미 활성인 invocation에 중복 레코드를 추가한다. `seq`·fuel을 올리지 않는다고 명시하거나 레코드를 없애고 `worker.started` 재기록으로 대체.

### L4 — low / §2.2 `fan_out` L71·§7.2 L337 / join "all `exit(evidenced)`"는 subgraph의 exits가 `[evidenced]` 하나일 때만 정의된다. V12에 "`fan_out.each.subgraph.exits == [evidenced]`" 추가.

### L5 — low / §2.4 L116·V14 L267 / `max_node_invocations` 기본 200은 N=32 × task-core 3노드 = 96/패스 + conflict 재진입 + run-scope 노드로 정상 L2 run이 `graph_fuel`에 닿을 수 있다(`[추정]`). 기본값을 `nodes_run + max_tasks × nodes_task × (max_attempts + review_rounds_max)`로 도출.

### L6 — low / §2.3 L100-109 / `fact(X).f op lit`에서 창 안에 X가 없을 때의 값이 없다. "거짓"으로 고정하고 존재 검사는 `.exists`만.

### L7 — low / §7.6 / `ci_watch` 관측은 GitHub API/`gh`를 호출한다. 정본 §13 L369 host toolchain 등급은 git·python·uv·node만 열거한다. 6단계 전에 `gh`(또는 HTTP 클라이언트)의 등급을 정한다.

### L8 — low / §8.1 L372 D-G13 / "subgraph(`exit`)로 제공"은 `start`할 수 없으므로 사용자에게는 아무것도 아니다. "review-only 워크플로는 v2 비범위(B/C/D 불변)"로 정직하게 적는다.

### L9 — low / §2.2 `approval`·§7.2 / task scope에 `approval`을 두면 N개 pause가 동시에 생기는데 `status_json.approval_command`는 v1 키 1개다(정본 §5 L182). 3단계 V12에 "`approval`은 run scope만" 추가하거나 직렬화 규칙을 명시.

### L10 — low / §7.1 L319 vs §7.2 L336 / 활성 invocation 순서가 "path 문자열 정렬"과 "(depends_on 위상, task_id)" 두 가지로 적혀 있다. 하나로 통일(#38 진입점 동일 판정의 전제).

---

## 2. 확인한 것 (결함 아님, 반영 시 유지)

- INV-1·INV-2: 술어가 ledger fact·pin policy만 읽고 시계가 문법에 없는 설계(L108)는 맞다. M1만 좁히면 된다.
- #224: 원문+전개본 digest pin, `bundle_invalid` 승인 금지(L484) — `test_workflow_pin.py:171-280`의 의미와 일치.
- #287: V03(낼 수 없는 key는 오류)·V05·`event` 예외의 "다른 역방향 엣지가 섞이면 예외 아님"(L113)은 `test_the_pr_event_loop_exemption_does_not_hide_other_cycles_through_pr_watch`와 일치. 단 v1은 CI 수리 횟수를 `CI_REPAIR_MAX_ROUNDS`로 따로 막는다(`test_phase_workflow.py:361` 주석) — 6단계 `ci_fix`에 같은 상한을 두어야 한다(§7.6에 없음).
- #38·#55: 세 진입점이 같은 해석기·같은 bundle 사본(L331) — 유지.
- #300·#324: profile과 같은 로더 규칙(V01) — 유지.
- #3·G23: invocation 창·adoption 무효·receipt 재채택(L199-201) — r2 L180과 일치.
- AGENTS "하지 않을 것": 사전 차단 2규칙·lifecycle 4동사·메모리 엔진은 건드리지 않았다. in-process 플러그인 기각(L229)·모델 spawn kind 2개 제한(V18)은 4등급·`cost.call` 커버리지와 정합.
- §10 대안 기각표: 코드 DSL·동적 그래프·범용 술어 언어·quorum join 기각 사유는 타당하다.

---

## 3. 빠진 결정·단순화 제안

1. **`when` 술어가 1·3단계에 정말 필요한가.** 문서의 유일한 예는 `task_count > 1 → fan_out`(L89)인데 이는 `fan_out` 인스턴스 1개로 자연히 퇴화한다. D-G11의 세 선택지 중 "`fact` 단독"보다 더 작은 선택지 — **5단계까지 `when` 없음, 분기는 kind의 key로만** — 를 넣고, 5단계에 실제 요구 사례 목록과 함께 재제안하는 것이 H1·M1·V04·V13을 통째로 미룬다. 레고의 "규격"은 `requires/produces/emits`로 이미 충분하다.
2. **원칙 1의 그래프 버전을 한 줄로 고정**: "경로마다 사람 승인·gate·`@blocked`의 다중집합이 같다"(H1 대안). 이것이 없으면 "라우팅 전용"은 통제가 아니다.
3. **`.agent-flow/compositions/**` 변경의 지위**(H2): write_scope 기본 제외 + integrity flag를 정본 §9·§7.2에 넣는다.
4. **attempt vs rework round**(H6): §4.2의 attempt 정의를 "worker 실패 재시도"로 좁히고 rework는 별도 카운터임을 §3.2에 명시.
5. **blocked 해소 규칙 표**(H4): 사유 × {단조/재평가형/fact 종결형} × {approval_command 유무}를 §7.3 하나에 둔다.

---

## 4. 절별 판정

| 절 | 판정 | 조건 |
|---|---|---|
| §0 K1 정적 그래프·bundle pin | 채택 | — |
| §0 K2 `next()` = 해석기, 닫힌 술어 | 수정 후 채택 | M1 TYPE 축소; §3-1처럼 `when` 자체를 5단계로 미루는 선택지 병기 |
| §0 K3 first-match + 필수 default | 채택 | L1 문장 정정 |
| §0 K4 닫힌 kind·확장 3종·in-process 금지 | 수정 후 채택 | H1 분기 등가 규칙 없이는 `exec` 확장 불가 |
| §0 K5 `done` 전제 고정·V09 | 수정 후 채택 | M3 신선도·미충족 Decision |
| §0 K6 레코드 4종·invocation | 수정 후 채택 | H6 attempt/rework 분리, L3 |
| §0 K7 루프 상한 | **기각(현 문안)** → 재작성 | H3 F13 역독, M2, M5, C1의 `conflict` |
| §0 K8 측정 단위·eval_status | 수정 후 채택 | H5 `default=null`, M6 키, M9 candidate |
| §0 K9 1단계 해석기 | 수정 후 채택 | M8 범위 축소 |
| §0 K10 v1 의미 보존 재작성 | 수정 후 채택 | M7 `error` key·marker 문장 정정 |
| §1 요구·제약 | 채택 | — |
| §2.1 정의·전개·스코프 | 채택 | L4 |
| §2.2 kind 표 | 수정 후 채택 | C1(`invalid`), M4(`exec`), M5(`review` 내부 cap 삭제), M7(`error`), L9 |
| §2.3 엣지·술어 | 수정 후 채택 | M1, L1, L6 (또는 §3-1로 5단계 보류) |
| §2.4 루프 상한 | **기각(현 문안)** → 재작성 | H3, M2, C1 |
| §2.5 종료 | 수정 후 채택 | M3 |
| §2.6 `core-v2`·`task-core`·`core-stage1` | **기각(현 그래프)** → 재작성 | C1: V07 자체 거부·`verify_fail` 의미 변경·`invalid` rework |
| §3.1 ledger checkpoint | 수정 후 채택 | L3 |
| §3.2 invocation id | 수정 후 채택 | H6 |
| §3.3 evidence 재사용 | 채택 | — |
| §3.4 approval token | 채택 | — |
| §4.1 선언형 포맷 | 수정 후 채택 | M11 출처 기록 |
| §4.2 레지스트리·신뢰 등급 | 수정 후 채택 | H1, M4 |
| §4.3 subgraph | 수정 후 채택 | M6 |
| §4.4 사용자 정의 추가 절차 | 수정 후 채택 | H2 (5)항의 저장소 커밋 공유에 통제 추가 |
| §4.5 CLI | 수정 후 채택 | L2 |
| §5 Validator | 수정 후 채택 | V07 재정의(H3·M2), V09′(M3), V04 문장(L1), V12 추가(L4·L9), V13 TYPE(M1), 분기 등가 V 신설(H1), V15 candidate(M9) |
| §6 측정·승격 | 수정 후 채택 | H5, M6, M9 |
| §7.1 해석기 의사코드 | **기각(현 문안)** → 재작성 | H4 blocked 단락, L10 순서 |
| §7.2 fan_out·join | 채택 | L4·L10 |
| §7.3 blocked 전파 | 수정 후 채택 | H4 사유별 해소 표 |
| §7.4 비용 귀속 | 채택 | — |
| §7.5 approval 노드 | 수정 후 채택 | M10 |
| §7.6 ci_watch | 수정 후 채택 | `ci_fix` 상한(§2 확인 항목), L7 |
| §8.1 표현 가능 범위 | 수정 후 채택 | M7 |
| §8.2 불가 범위 | 채택 | — |
| §8.3 1:1 철회 유지 | 채택 | — |
| §8.4 6단계 계획 | 수정 후 채택 | M7 marker 문장 |
| §9.1 1단계 범위 | 수정 후 채택 | M8 |
| §9.2 단계표 | 채택 | M8 반영 |
| §10 대안 기각표 | 채택 | §3-1 "`when` 없음" 행 추가 권고 |
| §11 공격면 | 수정 후 채택 | H2 잔여가 통제로 적혀 있음 |
| §12 결정 항목 | 수정 후 채택 | D-G6 기각(H5), D-G9 대안 채택(M10), D-G11 "없음" 선택지 추가, D-G13 문구(L8) |
| §13 원장 대조 | 수정 후 채택 | #182 행(M2), #406 행(H3), #178 행(H6·M5), §4.1 `verify_fail` 변경 명시(C1) |
| §14 정본 반영 목록 | 수정 후 채택 | §4.1 전이 변경·§4.2 attempt 정의·§9 integrity flag(H2)·§7.2 write_scope 추가 |


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/composition-graph.md (설계 §10 개정 제안 r0 — LangGraph식 자유 조립 워크플로).
근거: docs/design/agent-flow-v2-design.md(정본 v2.3), docs/design/proposals/stage1-gaps-recommendation.md(r2 결정), docs/regression-ledger/v2-mapping.md(특히 비고 `graph-invariant` 행), /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·workflows/*.yaml; 읽기 전용, 실행·import 금지).
사용자 목표: 프로덕트 수준 하네스, 레고/LangGraph처럼 노드·엣지·서브그래프를 자유롭게 조립.

## 공격할 것
1. INV-1·INV-2(next는 ledger+pin된 정의만으로 결정적), INV-4·INV-5, 원칙 1(gate 입력은 고정된 것만)·원칙 6(default는 측정 통과만) 위반 또는 우회 경로. 구체 시나리오로.
2. 회귀 계약: #224(정의 pin·실행 중 교체 금지·무효 pin 승인 금지), #287·#178(도달성·완료·루프 상한), #38(진입점 판정 동일), #300(중복 키), profile 필수 gate 생략 불가(r2) 등.
3. AGENTS.md "하지 않을 것"(사전 차단 2규칙, lifecycle 면제 4동사, 자기 신고 증거, 실행 파일 4등급, 메모리 엔진)과 충돌.
4. 플러그인 노드·사용자 정의 노드의 공급망·sandbox·신뢰 등급 구멍.
5. 1단계 범위 영향(next()가 그래프 해석기여야 하는 최소 범위)이 현실적인가.
6. 빠진 결정·과도한 복잡도(더 단순한 대안).

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치(§ 또는 제안 절) / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 절별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
