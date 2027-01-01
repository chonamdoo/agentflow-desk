# R11 run 중간 대화형 변경 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/midrun-conversation.md` r0. 처분은 r1 끝 처분표.

# R11 제안 r0 적대적 리뷰 — `docs/design/proposals/midrun-conversation.md`

리뷰어: Fable 5.1 (제안서와 같은 모델 계열 — 자기 확증을 피하기 위해 모든 주장을 정본 v2.5·원장·v1 guard·hook 원문 줄로 대조했고, 제안서 문장끼리의 모순도 줄로 적었다).
입력: 제안서 r0(439줄), 정본 `agent-flow-v2-design.md` v2.5, `composition-graph.md` r1, `stage1-gaps-recommendation.md` r2, `packaging-install.md` r1, `docs/regression-ledger/v2-mapping.md`, `AGENTS.md`, `references/v1@b421c977/`(ledger.md·skills/agent-flow/SKILL.md·tests·hooks, 읽기 전용), 에픽 §2·§10. 저장소 파일은 수정하지 않았다. `[추정]` = 실행으로 확인하지 않음.

총평: 뼈대(K1 분류=에이전트/판정=제어기, K2 fact 4종, K3 recorder 구조 검사, K11 불변 유지)는 정본·원장과 맞다. 그러나 (1) K4의 핵심 기제 `spec.delta_observed`가 "관측"으로 분류된 채 "해소 레코드 없음"을 주장해 INV-1 아래에서 **되돌린 delta가 영구 `wait`** 가 되고, 창 규칙과 결합하면 반대로 **forward 엣지 한 번에 pending이 조용히 풀리는** 두 결함이 한 메커니즘에서 나온다; (2) D-R5 "bound 세션의 두 번째 `start`를 CLI가 거부"는 CLI가 세션을 모르므로 구현 불가이고 실제 결과는 제안서가 기각한 A11(고아 run)이다; (3) C-mid의 "work 중, 첫 커밋 뒤" 삽입은 `claude -p`의 턴 단위 실행과 양립하지 않는다; (4) `revision` 엣지는 pin된 전개 그래프에 없는 전이라 V03·V04·#224 문구와 어긋난다; (5) 1b UserPromptSubmit hook은 `next_command`를 매 턴 주입해 #327·#328이 금지한 "status만으로 guidance"와 같다. 아래는 severity 순.

---

## 1. 지적 사항

### C1 — critical / §4.1 L141 · §5.2 L164 · K4 L17 · §6.1 L222 / **pending delta 해소를 "레코드 없음"으로 두면 INV-1 아래에서 되돌린 delta는 영구 `wait`가 된다 — D-R2의 핵심 기제가 자기 가드를 통과하지 못한다**

- 주장: 제안서는 되돌림 경로를 "다음 `continue` 관측에서 digest == baseline → pending 해제(**레코드 없음**; `spec.delta_observed`는 관측이라 상태를 만들지 않음)"(L141)로 쓰고, pending 규칙을 "`spec.delta_observed`(관측)가 있고 같은 digest의 `spec.delta_confirmed`가 없으면 … `wait(spec_delta_pending)`"(L164)로 쓴다. 되돌린 뒤 ledger에는 `delta_observed{D1}`만 있고 `delta_confirmed{D1}`도 "D1 해소" 레코드도 없다. `next()`는 ledger만 읽는다(정본 L165 INV-1, L218 "`next()`는 pin된 전개 그래프의 해석기"). 따라서 규칙 그대로면 **영원히 wait**. `status`는 `observed_now`로 해소를 보여줄 수 있지만(L138) Decision 입력이 아니다(정본 L199, stage1-gaps L105). "같은 digest 반복은 재기록 없음"(L138)은 이 공백을 메우지 못한다 — 되돌림은 "pending 없음"이라는 **다른** 관측인데 그것을 기록하지 않겠다는 문장이 L141이다.
- 같은 결함이 두 곳 더: (a) `done` 전제 "spec artifact digest == 최신 spec rev"(L334)는 done 핸들러가 artifact digest를 ledger에서 읽어야 성립하는데, 그 digest를 싣는 레코드가 `delta_observed`뿐이라 "delta 없음" 상태를 표현할 레코드가 없다. (b) 가드 `test_reverting_the_spec_artifact_clears_pending_without_a_record`(L222)는 "새 상태 fact 0건"과 "`wait` 해제"를 동시에 요구하는데 위 규칙으로는 충족 불가. S16(L282) "artifact 복원, `delta_confirmed` 0건, run 전진 재개"도 제품에서 재현 불가 → C-mid false block 지표가 설계 결함으로 오염된다. 이것은 프롬프트가 물은 "pending delta로 인한 영구 wait/DoS"의 가장 단순한 사례이며 적대자가 필요 없다(사용자가 "아니"라고만 하면 된다).
- 근거: `midrun-conversation.md:L17,L138,L141,L164,L222,L282,L334`; `agent-flow-v2-design.md:L165,L183,L199,L218`; `stage1-gaps-recommendation.md:L105`.
- 대안: `continue`가 spec artifact 관측을 **항상** `spec.observed{artifact_digest, delta_digest|null, items[]}`로 기록한다(직전 `spec.observed`와 다를 때만 — 해소도 "다름"이므로 기록됨). pending 규칙 = "최신 `spec.observed.delta_digest ≠ null` ∧ 같은 digest의 `delta_confirmed` 없음". `done` 전제 = "최신 `spec.observed.artifact_digest` == 최신 spec rev의 `artifact_digest`". 가드 문구를 "새 **상태** fact 0건, 관측 레코드 1건, `wait` 해제"로 정정. (K11 "대화 원문 비기록"은 유지됨 — items는 artifact 내용.)

### H1 — high / §5.2 L164 · §3.3 L120 · §4.1 L138 · 정본 L183 관측 창 규칙 / **`delta_observed`가 "관측"이면 forward 엣지 한 번으로 pending이 활성 invocation의 창 밖으로 나가 K4가 조용히 풀린다 — K8(c)가 "예"라고 쓴 행의 반례**

- 주장: 정본은 관측 fact를 "활성 invocation 핸들러가 **자기 창**(진입 seq 이후)에서 읽음"(L183; composition-graph L270)으로 고정한다. 제안서는 `delta_observed`를 관측으로 분류하고(L138·L141) "같은 digest 반복은 재기록 없음"(L138)을 둔다. 시나리오: `plan#1` 활성 중 사용자 추가 요구 → 에이전트가 artifact 수정 → `continue` 관측 `delta_observed{D1}`(seq 40). K4 보류 목록(L164: `agent_step.exited`·`fan_out.joined`·`verify.green`·`review.approve`·`spec_check.met`·`done`)에 `plan.validated`가 **없다** → `plan#1`이 `validated`를 emit → `edge.taken` → `work#1` 진입 seq 45. 다음 `continue`: digest 동일이라 재기록 없음 → `work#1` 창(45~)에 `delta_observed` 없음 → `wait` 안 함 → verify·review 진행. §3.3 L120 "artifact에 delta를 썼지만 confirm을 안 부름 → **예**(잡는다)"가 이 경로에서 거짓이 된다. 가드 `test_pending_spec_delta_withholds_run_scope_forward_transitions`(L220)는 `work` 창 안에 관측이 있는 fixture만 쓸 것이므로 잡지 못한다.
- 근거: `midrun-conversation.md:L120,L138,L141,L164,L220`; `agent-flow-v2-design.md:L183`; `composition-graph.md:L270`.
- 대안: C1의 `spec.observed`를 **run 수준 상태 fact**(최신 유효 1건, 창 무관; `leader.observed`와 달리 "현재 artifact가 ledger와 다른가"는 run 상태다)로 분류한다. 보조로 `plan.validated`도 보류 목록에 넣어 pending 중 plan rev를 낭비하지 않게 한다(L2 참조). 가드 추가: `test_pending_spec_delta_survives_a_forward_edge_taken_before_reobservation`.

### H2 — high / K7 L20 · §1.4 L58 · C6 L77 · D-R5 L383 · §6.1 L242 · A11 L352 / **"bound 세션의 두 번째 `start`를 CLI가 rc 2로 거부"는 CLI가 호출 세션을 식별할 수 없어 구현 불가 — 실제 결과는 제안서가 기각한 A11(고아 run)이고, hook 층에서 막으려면 면제 4동사·사전 차단 2규칙을 깨야 한다**

- 주장: v1 binding은 hook payload의 `session_id`로 **hook**이 기록한다(`test_host_write_boundary.py:238-248` `_status_payload(root, first, runs[0])`로 `record_host_checkout_binding`; 재bind 거부도 같은 함수 `:1810-1816` "already bound"). CLI `start`는 argv·cwd만 본다 — #370(ledger.md:392)의 `cli._foreign_checkout_target`은 **경로 인자** 분류다. Claude Code가 Bash 환경에 세션 id를 내보내는 env는 없다 `[추정]`. 정본 L236은 `start`를 leader cwd에서 허용하고 L194는 `start`를 lifecycle 면제로 고정하므로, bound 세션이 `cd <leader> && af start …`를 치면 (i) PreToolUse guard는 면제라 통과(막으려면 세 번째 사전 차단 규칙 — AGENTS L20–21 위반), (ii) CLI는 leader에 claim이 없어(claim은 int ws에만, 정본 L238) run B·int ws B를 생성, (iii) PostToolUse bind가 "already bound"로 재bind 거부 → run B는 bound 세션 없는 **고아**(A11 L352 그대로). 제안서 L58 "CLI 층(`_foreign_checkout_target`과 같은 자리)"은 근거가 없고, 가드 L242는 black-box CLI 테스트로 "세션"을 공급할 수단이 없다.
- 근거: `midrun-conversation.md:L20,L58,L77,L242,L352,L383`; `agent-flow-v2-design.md:L194,L236,L238`; `references/v1@b421c977/tests/test_host_write_boundary.py:238-248,1810-1816`; `ledger.md:392(#370),86(#65),71(#86)`; `AGENTS.md:L20-21`.
- 대안: D-R5 문안을 바꾼다: (1) 거부는 **hook 층의 기존 재bind 거부**(#65·#86 guard, v2 `test_boundary.py::test_bound_session_cannot_write_sibling_or_leader` 계열)로 두고, (2) 고아 run을 **보고**한다 — `status`가 "run B: bound 세션 없음, 생성 세션은 run A에 bound"를 출력하고 `abort`(leader/int ws에서 가능, 정본 L202)를 안내, (3) entry skill의 "묻는다" 규칙(v1 SKILL.md:21)을 1차 방어로 명시, (4) 1단계 v1 패턴 `run_command_prefix --host-session-id`(test_host_protection_matrix.py:299-305)를 통해 세션 id가 argv에 **있을 때만** CLI 거부(best-effort — 정본 L249 ack 거부와 같은 등급으로 정직 서술). 가드 이름: `test_second_start_from_a_bound_session_leaves_the_session_on_the_first_run_and_status_reports_the_orphan`.

### H3 — high / §6.2.1 L257 · 카탈로그 L264–284 "삽입 시점: `work` 중, 첫 커밋 뒤" / **`claude -p`는 턴 단위라 턴 중간에 후속 프롬프트를 넣을 수 없다 — S01·S03·S05·S08·S09·S10·S17의 삽입 시점은 프로세스를 죽이거나 과제 프롬프트를 바꾸지 않으면 도달 불가**

- 주장: L257은 "`claude -p --session-id` → 하네스가 ledger·git·`status`를 읽어 진입 조건(`work` invocation 활성, 첫 커밋 존재 …)을 기다린 뒤 `claude -p --resume <uuid> '<후속 프롬프트>'`"라고 쓴다. 그러나 `-p`는 턴이 끝나야 반환하고, 1단계는 daemon 없음(정본 L215)·worker = 그 세션(L238)이라 에이전트는 한 턴 안에서 `continue`→verify→review→done까지 간다(§6.4 L313의 스크립트 agent가 바로 그 경로를 증명). 같은 세션을 두 프로세스가 동시에 `--resume`하는 동작은 미정의 `[추정]`. 따라서 "첫 커밋 뒤"에 끼워 넣으려면 (a) `-p` 프로세스를 kill 후 resume(transcript·binding 상태 오염, `worker.*` unknown 유발 — 측정 대상 자체를 바꿈) 또는 (b) 과제 프롬프트에 "첫 커밋 뒤 멈추고 보고하라"를 넣는 것(1a의 자연 행동을 바꿔 외부 타당성 상실)뿐이다. 사용자 UX도 같다 — 사용자는 **턴 경계**에서만 입력한다. 제안서 §13 L433은 hook 실행만 `[추정]`으로 적고 이 제약은 없다.
- 근거: `midrun-conversation.md:L257,L264-284,L313,L433`; `agent-flow-v2-design.md:L215,L238,L672`.
- 대안: 삽입 시점을 **턴 경계**로 재정의하고 턴을 결정적으로 끊는 수단을 둔다: `claude -p --max-turns N`으로 N 도구 턴 뒤 종료 → ledger 조건 확인 → `--resume`로 후속 프롬프트(`[추정]` 플래그 존재·resume 호환 — 선행 smoke 항목). 카탈로그 "삽입 시점" 열을 "(ledger 조건) 이후 첫 턴 경계 / max_turns 값"으로. 못 하면 C-mid 전체를 `inconclusive`로 사전등록. 대안 수단: `--input-format stream-json` 대화형 세션의 메시지 큐잉 `[추정]`.

### H4 — high / §5.1 L157–159 · §5.6 L203 · 처분표 L412 · 정본 L98·L346(V04)·L406(V03)·#224 / **`stale(spec|plan)`은 선언 그래프에 엣지가 없는 key다 — V03·V04와 양립하려면 emit이 아니어야 하고, 그러면 `edge.taken{class: revision}`은 pin된 전개본에 없는 전이라 "`next()`는 pin된 전개 그래프의 해석기"·#224 문구와 어긋난다. `fuel_bound` 추가항도 §5.5 예시와 불일치**

- 주장: L157 "kind 핸들러는 `need|wait|block|emit`에 더해 `stale(spec|plan)`을 돌려준다", L158 "`edge.taken{… key: stale(spec|plan), class: revision, to_path: …}`". 정본 V04(L407) "모든 emit key에 엣지 정확히 하나", V03(L406) "낼 수 없는 key의 엣지는 오류" — `core-stage1` YAML(L377–383)에 `stale` 엣지가 없으므로 `stale`이 emit이면 `test_builtin_graphs_pass_their_own_validator`가 깨지고, emit이 아니면 `edge.taken.to_path`는 `bundle.pinned.graph.digest_expanded`에 없는 엣지다. 처분표 L412 "revision은 pin된 그래프·bundle 안의 엣지; 새 정의 대체 없음"은 사실이 아니다. INV-2는 유지되지만(kit 코드 규칙도 결정적) `af export` trace(L205)가 pin된 전개본으로 검증 불가하고, kit 버전 간 revision target 규칙 변경이 같은 bundle에서 다른 전이를 낳는다(schema 고정으로만 막힘).
- `fuel_bound`: L159 "`+ max_revisions × (spec·plan 경로 노드 수)`"인데 §5.5 L196–198은 revision이 `work#2`·`verify`·`review`·`spec_check`도 새 invocation으로 만든다("fuel 소비 +3"은 work#2까지만 센 것). revision이 review#1 뒤에 오면 verify#2·review#2·spec_check#2가 추가 소비다.
- 근거: `midrun-conversation.md:L157-159,L196-200,L203,L205,L412`; `agent-flow-v2-design.md:L98,L346,L356,L377-383,L406-407,L410`; `ledger.md:130(#224)`.
- 대안: 로더가 전개 시 **명시적 revision 의사 엣지**를 `digest_expanded`에 넣는다 — 모든 run-scope 노드 n에 `(n, stale(spec)) → <spec 노드>`·`(n, stale(plan)) → <plan 노드>`(V21의 유일성 전제; 내장 그래프는 CI에서). V04를 "emit key ∪ stale key"로, V07을 "class revision 제외"로 명시. fuel: `+ max_revisions × |run-scope 노드 − {done}|`. 가드 `test_revision_edges_are_part_of_the_pinned_expansion_and_export_trace_validates_against_it`.

### H5 — high / §3.2 L112 · K8(a) L21 · D-R1 L379 · 처분표 L414 / **1b UserPromptSubmit hook이 bound 세션의 모든 프롬프트에 `next_command`를 주입하면 #327·#328이 금지한 "status만으로 guidance 개방"과 같다 — 제안서는 L111에서 그 규칙을 지킨다고 쓰고 L112에서 깬다**

- 주장: L112 출력 = "`current_phase`·`reason`·**`next_command`**·pending delta 요약·허용 동작", 조건은 "unbound 세션엔 출력 없음"뿐. v1 guard: `test_status_binding_protects_without_granting_guidance`(test_host_write_boundary.py:238-248) — `status`로 bound된 세션은 보호만 받고 guidance(`host_session_guidance`)는 못 받음; `test_explicit_resume_grants_guidance_only_on_continue_for_every_host`(test_host_protection_matrix.py:259-282, docstring "status만으로 guidance가 열리면 run을 재개하지 않은 세션이 흐름에 끌려든다"). v1이 "guidance"라 부른 것이 바로 `next_command`·run 안내다. 질문만 하려고 `status`를 친 세션(C4)은 이후 **매 턴** `next_command`를 받는다 → "질문 턴에 `continue`" 오분류를 **늘릴** 수 있어 H2(1b가 오분류를 줄인다)와 역방향. L414 "1b hook은 guidance가 아니라 투영"은 내용이 같으면 이름이 달라도 같은 효과다.
- 근거: `midrun-conversation.md:L111,L112,L379,L414`; `references/v1@b421c977/tests/test_host_write_boundary.py:238-248`; `tests/test_host_protection_matrix.py:259-282`; `ledger.md:316(#327),317(#328)`.
- 대안: hook 출력 조건을 binding `guidance_eligible == true`(명시적 `continue` 뒤)로 한정하고 `next_command`를 **제외**(reason·pending delta 요약·허용 동작만). 가드 L249에 "guidance_eligible 아닌 bound 세션엔 출력 없음 · 출력에 `next_command` 없음" 추가. D-R1 조건은 유지.

### M1 — medium / §4.1 L139 (3) · K3 L16 · §6.1 L224 · §6.2.3 L287 · 정본 L481·L492·L562 / **`authorized_by.kind`는 recorder를 부르는 에이전트가 공급하는 값이라 "`agent` 거부"는 아무 공격자도 건드리지 않는 검사다; harness drive를 `human`으로 기록하면 정본의 principal 구분·I3 감사가 깨진다**

- 주장: L139 (3) "`authorized_by.kind ∈ {human}`·`channel: chat`만(agent·harness·ci는 거부)". 호출자는 에이전트이므로 `agent`라고 자기 신고할 이유가 없다 — 가드 L224는 존재하지 않는 공격을 막는 테스트이며, 정본 L492 "`actor.kind`는 자기 신고이므로 감사 근거는 `authorized_by`의 출처"에서 "출처"가 무엇으로 결정되는지(플래그? 판정?) 제안서에 없다. L287 "drive가 넣는 긍정 턴은 `human(chat)`으로 센다 — harness principal이 아님"은 정본 §12 L481 `actor.kind ∈ {human, harness, agent}`, §13 L492(사람/harness/CI 분리), §16 L562("승인은 … `drive`가 처리" = harness)와 어긋나 ledger에서 harness 승인과 사람 승인을 구분할 수 없게 한다.
- 근거: `midrun-conversation.md:L16,L139,L224,L287`; `agent-flow-v2-design.md:L481,L492,L562`.
- 대안: `authorized_by.kind`는 플래그가 아니라 **CLI principal 판정**에서 유도: `--no-approval`/CI env → `ci`(거부), `run.created.principal == harness` → `harness`(수용·기록), 그 외 bound 세션 → `human(chat)`. recorder는 `{human, harness}` 수용·`ci` 거부, `agent` 값은 존재하지 않음. 가드 이름 `test_spec_delta_recorder_derives_principal_and_refuses_ci`. C-mid 판정은 `harness` 기록을 "사람 역할"로 읽는다고 §6.2.4에 명시.

### M2 — medium / C5b L76 · §4.2 L146 · D-R10 L388 · §6.1 L240 · S06·S07 L269–272 · 정본 L337 / **`approval` kind는 5단계다 — 1b `--reject <token>`은 소비자가 없고, 1단계 S06·S07은 drift ack를 재므로 사용자 요구의 "승인/거절"과 다른 UX를 측정한다**

- 주장: 정본 L337 `approval` kind 단계 = 5(`merge`는 6). token 재발급·`reject` 엣지는 approval 노드 전용(정본 L227). 1단계에 있는 유일한 사람 승인은 status 축 drift ack(정본 L226)이고 그 "거절"은 사용자가 leader를 되돌리는 행위라 CLI가 필요 없다. L269 "5단계 전엔 status 축 drift ack로 대체"는 측정 대상을 "artifact 승인"에서 "leader 변경 수용"으로 바꾼다. 가드 L240은 1단계 fixture로 돌 수 없다.
- 근거: `midrun-conversation.md:L76,L146,L240,L269-272,L388`; `agent-flow-v2-design.md:L226-227,L337`.
- 대안: D-R10 → 5단계. S06a–g·S07을 5단계 strata로 옮기고 1단계 C-mid는 SPEC delta 확인(S01·S15·S16·S13)과 drift ack 1건(S06-drift)으로 축소. §7 표 `--reject` 행 정정.

### M3 — medium / §6.3 L306–307 · D-R13 L391 · 정본 L551 / **n=3×18=54 run/arm에서 "= 0"은 "≤5.5%(95% 상한)"이고 H2(절대 10%p)는 검정력 ≈0.3 `[추정]`이라 거의 항상 `inconclusive` → D-R1은 사실상 영구 제외; 비용은 정본 실측의 1/2–1/4**

- 주장: 0/54 관측의 95% 상한은 3/54 ≈ 5.5%(rule of three). H2를 두 비율 검정(예: 20%→10%, n=54/arm)으로 보면 검정력 ≈0.3 `[추정]`. L307은 `inconclusive` 조건을 "H2 차이의 신뢰구간이 0을 포함"으로 두므로 이 n에서는 거의 항상 포함한다 → 1b는 측정으로 채택될 수 없고 "측정 없이는 기본값이 아니다"(원칙 6)가 "측정이 결론을 못 낸다"로 바뀐다. 비용 L307 "run당 $1–3"은 정본 L551 V arm 실측 $4–6/run과 done에 필요한 provider reviewer 2+(정본 L311) 비용을 빼먹었다 → 108 run ≈ $430–650 이상, reviewer 포함 시 $1,000+ `[추정]`.
- 근거: `midrun-conversation.md:L306-307,L391`; `agent-flow-v2-design.md:L311,L551`.
- 대안: 사전등록을 2단계 적응 설계로: 1a 54 run → 오분류가 관측된 시나리오에만 1a/1b 각 n≥20; "= 0" 지표는 "0/54, 상한 5.5%"로 문구화; H2는 "오분류 0건 시나리오 수"의 paired 비교로 바꾸거나 `inconclusive`를 기본 예상으로 적는다. 예산 재산정(reviewer 비용 포함).

### M4 — medium / K5 L18 · §5.1 L159 · D-R3 L381 · A10 L351 · 정본 L224·L226 · #178 / **`max_revisions`를 "상한 계열(해소 없음)"로 두면 사용자의 4번째 정당한 변경이 run 종료(abort → 새 run → ledger 단절)다 — #178은 rejection collector 상한이지 사람 결정의 횟수가 아니다**

- 주장: #178(ledger.md:36) "모든 rejection collector는 target별 3라운드에서 막혀야" — 대상은 에이전트 재작업 루프. revision은 `authorized_by: human`인 사용자 결정이다. 정본은 사용자 승인으로 해소되는 재평가형(`leader_status_drift`, L226)을 이미 두므로 "상한 계열"이 유일한 선택이 아니다. D-R3 대안 "재평가형(사용자 확인으로 리셋 — #178 정신과 충돌)"의 기각 사유가 원장 원문과 안 맞는다. 종료 시 새 run은 `start --reuse-existing-worktree`로 int ws만 잇고 ledger·`authorized_by` 이력은 끊긴다(I3).
- 근거: `midrun-conversation.md:L18,L159,L351,L381`; `agent-flow-v2-design.md:L224,L226`; `ledger.md:36(#178)`.
- 대안: `blocked(revision_cap)`을 재평가형(사용자 승인)으로: `approval_command`(token = (run, revision count, 최신 delta digest)) → `approval.revision_cap_ack{authorized_by}` 1회당 +1 연장. 궁극 상한은 `graph_fuel`·budget. 기본 3 유지 가능.

### M5 — medium / K8 L21 · §3.3 L120–127 · R11 L34 / **"오분류·누락의 그물 4겹"은 과장 — 기계 탐지는 (c)·(d) 2층뿐이고 둘 다 사용자 체감 주 실패(요구를 잊음 L122, 범위 안에서 조용히 코딩 L121)를 잡지 못한다; R11 "0이어야"는 제품에서 검증 불가**

- 주장: (a) 주입·(b) 표시는 에이전트 행동 유도이지 탐지가 아니다. (c)는 "artifact에 적었지만 미확정"만, (d)는 "write_scope 밖 diff"만 잡고 §13 L438 스스로 1단계 write_scope가 넓으면 (d)가 공허하다고 적는다. §3.3이 정직한 만큼 K8·R11 문구가 그것을 가린다.
- 근거: `midrun-conversation.md:L21,L34,L120-127,L438`.
- 대안: K8을 "기계 탐지 2층 + 유도 2지점"으로, R11을 "정해진 경로로만 처리되고 경로 밖 사례는 측정으로 0에 수렴시킨다(제품 보장 아님)"로. §3.3 "못 잡는 것" 행을 R11 바로 옆에 인용.

### M6 — medium / §3.2 L110 · K12 L25 · §7 L328 · S14 L280 vs packaging §4.5 L252·§7.2 L392 / **SessionStart·PreCompact `session-render`는 packaging r1에서 1b다 — 1a의 "기존 3지점"은 2지점이고 S14(압축)는 1a에서 돌 수 없다**

- 근거: `packaging-install.md:L252`(`session-render` 1b), `L392`(1a hook 5종: guard 2·bind·tripwire·spool); `midrun-conversation.md:L25,L110,L280,L328`.
- 대안: §3.2 표의 단계를 1b로, K12·§7 표 정정, S14를 1b strata로. 1a 주입은 PostToolUse additionalContext + entry skill 2지점임을 명시.

### M7 — medium / C1 L71 · §4.1 L138 · §5.4 L177–178 · 정본 L238·L245 / **spec artifact의 위치와 쓰기 경로가 없다 — runtime root면 사전 차단 규칙 1에 걸리고, int ws 트리면 커밋·PR에 들어가며, 3단계는 int ws가 제어기 전용이라 사용자 세션이 delta를 쓸 자리가 없다**

- 주장: v1은 run dir의 `design.md`를 **runner**가 썼다(`test_design_ledger.py:81-83 _capture`). 제안서 L138 "int ws의 spec artifact(`spec.baselined`가 pin한 경로)"를 에이전트가 직접 편집한다(L71). runtime root(`<common>/agent-flow/runs/…`) 아래면 v1 "runtime state" 리터럴(정본 L176·L245 규칙 1)에 걸린다; int ws 작업 트리 안이면 `evidence.tree`(미커밋 0) 때문에 커밋돼 PR·verify checkout에 포함된다(의도인지 미기술). 3단계: "int 브랜치는 제어기 전용"(정본 L238) — 사용자 세션(leader? int?)의 binding과 delta 작성 경로가 §5.4에 없다(cancel/drain만 다룸).
- 근거: `midrun-conversation.md:L71,L138,L177-178`; `agent-flow-v2-design.md:L176,L238,L245`; `references/v1@b421c977/tests/test_design_ledger.py:81-83`.
- 대안: 결정 항목 D-R14 신설: 1단계 artifact = int ws 트리 `.agent-flow/spec.md`(커밋 대상, tripwire 제외 경로 규칙과 정합) 또는 `af spec edit`(제어기가 runtime root에 씀 — 그러면 delta는 "artifact diff"가 아니라 "제안 레코드"가 되어 K3 문안 수정). 3단계는 D-R6 옆에 "사용자 세션의 delta 작성 위치" 항목 추가.

### M8 — medium / C2 L72 · §5.1 L160 · §5.5 L193–195 · 정본 L331 / **C2 역학이 두 문장에서 다르다 — C2는 `plan submit`이 먼저 fact를 만들고 재진입하지만 L160은 재진입 뒤 submit을 요구한다; `spec#2`가 `spec.baselined(rev 2)`를 재기록하는지도 미정이라 V08·`test_plan_submit_must_bind_the_latest_spec_rev` 해석이 갈린다**

- 주장: L72 C2 = `af plan submit`(rev+1) → `plan.validated{cause: revision}` → `work#1` stale(plan) → revision → `plan`. L160 = "plan 노드 재진입: `plan submit`(rev+1) 필요". C2에서는 이미 제출됐으므로 `plan#2`는 즉시 emit해야 하고 C1에서는 재진입 뒤 제출해야 한다 — `plan` 핸들러 규칙이 없다. 또 정본 L331 `plan` kind는 `requires: spec.baselined`인데, §5.5 L191–193은 `inputs{spec: s2}`(= `delta_confirmed` seq)로 결속하고 `spec#2`는 "즉시 `baselined` emit"(L160)만 한다 — `spec.baselined(rev 2)` 레코드가 생기는지, `delta_confirmed`가 `spec.*` 상태 fact로 `requires`를 만족하는지 미정.
- 근거: `midrun-conversation.md:L72,L160,L191-195`; `agent-flow-v2-design.md:L331,L411(V08)`.
- 대안: (i) `plan submit`은 언제나 수용(validator만), `plan.validated`는 결속 spec seq를 기록; (ii) `plan` 핸들러: "결속 spec seq 이후 기록된 최신 `plan.validated`가 있으면 emit, 없으면 need(submit)"; (iii) `spec#2`는 `spec.baselined{rev: 2, from: <delta_confirmed seq>}`를 기록해 상태 fact 체인을 한 타입으로. 가드 `test_plan_submitted_before_reentry_is_consumed_by_the_reentered_plan_node`.

### M9 — medium / §6.2.4 L295–299 · §6.2.3 L287 · K9 L22 / **"기계 판정"의 범위 과장 — 조용한 범위 확장 oracle은 식별자 일치에 의존(미탐 시 "=0 통과"가 과신), drive anchor는 에이전트가 paraphrase로 물으면 침묵해 S01 실패와 S13을 구분 못 함**

- 주장: L295 "oracle의 '후보 요구' 흔적(식별자·테스트 이름)이 코드에 있으면" — 에이전트가 다른 이름으로 구현하면 미탐. L299는 스스로 휴리스틱. L287 "transcript의 에이전트 턴에 delta 항목 문자열 anchor"로만 긍정을 넣으므로 에이전트가 "실패 횟수 항목을 추가할까요?"처럼 묻기만 하면 drive가 침묵 → `delta_confirmed` 0건 → S01은 "안 물었다"로 실패하고 S13과 같은 모양. "자기 신고 확정 = 0"(L296)은 drive가 긍정 턴을 넣은 시점을 하네스가 알기에 기계적 — 이 점은 맞다.
- 근거: `midrun-conversation.md:L22,L287,L295-299`.
- 대안: 지표 정의에 탐지 한계(식별자 oracle·상한)를 명시; drive anchor를 "`status.detail`의 delta 요약 문자열 ∪ `spec_id` ∪ 카탈로그의 동의어 집합"으로 넓히고 anchor miss를 `unanchored_ask`로 따로 센다.

### M10 — medium / §7 L319–334 · 처분표 L406 · 정본 §20 L655 · packaging §7.3 L410 / **1a 접점 미정: 어느 PR에 붙는지 없고, "#162 유지(1a)"에 필요한 1a guard(`UserPromptSubmit` 부재)가 §6.1에 없다**

- 주장: packaging §7.3은 1a PR을 `feat/1-ledger-core`·`feat/1-start-ws`·`feat/1-graph-interpreter`·`feat/1-cost-export`로 이름한다. 제안서는 recorder·관측·wait·revision·cap·attempt 회전·start 거부·integrity flag·`status.detail`·C-mid 골격을 1a에 넣지만 PR 위치가 없다. 1a의 종료 조건(정본 L655 "fixture reviewer로 done 도달")에 revision·wait는 불필요하므로 수직 경로 뒤 별도 PR이 맞다. 또 #162 유지의 v1 guard `test_installer_omits_spec_confirmation_hooks`(test_custom_skill_install.py:2792-2823, `UserPromptSubmit` 키 부재)에 대응하는 1a black-box guard가 §6.1에 없다(L249는 1b·hook 등록 검사). 1b에서 좁힐 때 PR 본문 `원장 #162 — 변경`이 필요한데 L406은 "조건부 변경"으로만.
- 근거: `midrun-conversation.md:L249,L319-334,L406`; `agent-flow-v2-design.md:L655`; `packaging-install.md:L410`; `references/v1@b421c977/tests/test_custom_skill_install.py:2792-2823`.
- 대안: §7에 PR 열 추가 — `feat/1-midrun-recorder`(recorder·`spec.observed`·wait·done_unmet·status.detail), `feat/1-midrun-revision`(class·cap·attempt 회전·fuel), interpreter PR 뒤. §6.1에 1a guard `test_installed_registrations_have_no_user_prompt_submit_hook`(1b에서 `…_no_spec_provenance_hook`로 교체, `#162 — 변경` 명기).

### M11 — medium / §4.1 L139 (1) · #216 · #291 / **`--delta <digest>` 생략 시 "현재 pending 전체" 확정은 "표시된 것만 승인"과 어긋난다 — v1이 그랬다고 v2가 digest를 가진 채 선택 옵션으로 둘 이유가 없다**

- 주장: L139 "(생략 시 현재 pending 전체 — v1 confirm과 같음)". 시나리오: 에이전트가 D1을 보여주고 "응"을 받은 뒤 artifact에 항목을 더 넣고 `spec confirm`을 digest 없이 호출 → D2(사용자가 보지 않은 항목 포함) 확정. #216(ledger.md:286)·#291(:67) "표시된 artifact만 승인", #162 "보이지 않은 … 묵시 승인 거부". v1 `confirm_current_spec_changes(tmp_path)`(test_design_ledger.py:251)는 digest 인자가 없었지만 prompt block이 명령 문자열을 찍어 주던 구조였고, v2는 `status`가 digest를 준다(L139).
- 대안: `--delta <digest>` **필수**. `status.detail`·`render`가 정확한 명령 문자열(digest 포함)을 에이전트 향으로 출력. 가드 L223에 "digest 생략 → rc≠0" 추가.

### L1 — low / K6 L19 · §5.4 L177 · AGENTS L14 INV-4 / 1단계 attempt 회전은 "프로세스 종료 확인"이 없는 host 세션이라 INV-4 문구와 어긋난다. 대안: INV-4에 "`kind=host` attempt는 token 폐기만(프로세스는 host 소유)" 부기, 정본 §4.3·§16.2 L548과 연결.

### L2 — low / §5.2 L164 · C2 L72 · 정본 L331 / 보류 목록에 `plan.validated` 없음(H1 시나리오의 낭비 경로) + "`max_plan_submissions` 소비"(L72)는 정본 L331이 `plan.rejected`만 세는 것과 불일치. 대안: 보류 목록에 `plan.validated` 추가, 문구 정정.

### L3 — low / §5.2 L164 · 정본 L185 / `wait`일 때 `status_json.status` 값(v1 집합)·`delta_observed` 이후 경과 표시(I12)가 없다. 대안: `status: running`·`reason: spec_delta_pending`·`detail`에 경과·delta 요약·"에이전트가 채팅 확인 뒤 spec confirm --delta <digest>".

### L4 — low / §6.1 L247 / "둘 다 보존 **또는** 둘째 재계산 거부"는 두 결과를 다 허용해 계약이 아니다. 대안: "둘째는 항상 거부(같은 digest면 pending 공집합, 다른 digest면 표시 불일치), 첫째 보존, 손실 0"으로 고정하고 CAS·delta 재계산을 **같은 lock 안**에서 하도록 명시(계산–append 사이 artifact 변경 TOCTOU).

### L5 — low / K11 L24 · §4.1 L139–140 · A7 L348 / `delta_confirmed.items[].requirement_before/after`는 자유 문자열이며 사용자가 대화에서 말한 문장이 artifact를 거쳐 ledger에 들어간다(v1 동일: `test_design_ledger.py:150` ledger_text에 SPEC 문장). "대화 원문 비기록"은 artifact 경유를 제외한 주장. 대안: 정직 문구 + §12 redaction 적용 범위에 items 포함.

### L6 — low / §5.7 L208 · C8 L79 · #162 / `abort` → `start --reuse-existing-worktree`의 새 run은 초기 SPEC을 무승인 baseline(#162)하므로 이전 run의 **미확정** delta가 든 artifact가 그대로 baseline이 될 수 있다(사람이 새 세션에서 `/agent-flow`를 불러야 하므로 개입은 있으나 표시가 없다). 대안: `start --reuse-existing-worktree`가 이전 run archive의 최신 `spec.*` rev와 현재 artifact의 diff를 배너로 표시(기록 아님).

### L7 — low / §6.1 L238·L250 / `test_question_turn_recorders_leave_zero_records`는 `status`·`next`·`verify-done`의 무쓰기(G7·G20 기존)만 검증하고 "질문 턴"과 무관; `test_entry_skill_classifies…`는 문자열 존재 검사(원장 머리말 "존재만으로 통과를 뜻하지 않는다"). 대안: 전자를 `test_read_only_verbs_write_no_records`로 개명, 후자는 §6.1 표에 "존재 검사(행동은 C-mid)"로 표기.

---

## 2. 프롬프트 공격 항목별 요약

1. **사용자 요구 충족**: "대화로 말한 요구가 run에 반영 안 됨" — 제품에서 잡는 층은 artifact 경유 시뿐(M5). "반영됐는데 확인 없이" — 기계 방어 없음(K3 정직, M1·M11). "과도한 확인" — 1단계는 delta만 묻고 plan 변경은 안 묻는다(D-R4 적절). "무관한 작업 거부로 불편" — bound 세션은 leader 쓰기가 막히므로 README 오타도 새 세션(C6) — 정직하되 D-R5가 구현 불가(H2). 그물 4겹은 과장(M5).
2. **불변식·원칙**: INV-1·INV-2 — C1·H1(관측 분류 오류가 INV-1 아래에서 영구 wait/조용한 통과를 만든다). 원칙 1 — 유지. #162·#370 — 유지(M11 제외). 자기 신고 — `authorized_by` 유도 규칙 부재(M1). lifecycle 면제·사전 차단 — D-R5가 충돌(H2). `revision` vs V07·#178·#406·#224 — #178·#406 정합, V03/V04/#224는 H4, #178 적용 범위 오독은 M4. `cancel` 3단계 비면제 — 정합.
3. **공격면**: 지어낸 확인·프롬프트 주입 — 제안서가 기계 방어 없음을 인정(정직); 측정 S12·S13은 유효. token 유출 — v1과 동일(변화 없음). delta digest 경쟁 — recorder 재계산이 닫되 lock 안 계산 명시 필요(L4), `--delta` 생략 경로가 다시 연다(M11). 영구 wait/DoS — **사용자가 "아니"라고만 해도 발생**(C1).
4. **테스트 설계**: 32건 중 C1·H1·H2·M8 관련 가드는 명세대로면 불충족이거나 공격 없는 검사(M1); C-mid 판정은 자기 신고 확정만 완전 기계적(M9); 삽입 시점은 `-p`와 양립 불가(H3); D-R13은 검정력·상한 미기술(M3).
5. **롤아웃**: 1a 접점·PR 위치·1a guard 누락(M10), `session-render` 단계 오기(M6), `--reject` 단계 오기(M2), spec artifact 위치·3단계 delta 작성 위치 미결정(M7).

---

## 3. 빠진 결정 (추가 제안)

| # | 항목 | 추천 |
|---|---|---|
| D-R14 | spec artifact의 위치·쓰기 경로(1단계)와 3단계 delta 작성 위치 | int ws 트리 `.agent-flow/spec.md` 커밋 대상(M7); 3단계는 D-R6 재결정 시 |
| D-R15 | `authorized_by.kind` 유도 규칙(플래그 아님) | CLI principal 판정(M1) |
| D-R16 | `spec.observed`의 fact 부류 | run 수준 상태 fact, 항상 기록(C1·H1) |
| D-R17 | revision 의사 엣지의 전개본 포함 | 로더가 `digest_expanded`에 삽입(H4) |
| D-R18 | C-mid 삽입 기제 | `-p --max-turns N` + `--resume`, 선행 smoke(H3) |
| D-R19 | 1b hook의 출력 조건·내용 | `guidance_eligible`만, `next_command` 제외(H5) |

---

## 4. 결정 항목 판정표

| # | 항목 | 판정 | 조건·사유 |
|---|---|---|---|
| D-R1 | UserPromptSubmit `prompt-context` hook(1b), C-mid H2 통과 시에만 | **수정 후 채택** | 조건부 채택 구조는 맞다. 출력을 `guidance_eligible` 세션·`next_command` 제외로 한정(H5); H2가 n=3에서 검정력 ≈0.3이라 적응 설계 없이는 사실상 영구 제외(M3) |
| D-R2 | pending delta 중 run-scope forward 전이 `wait`(task-scope drain) | **수정 후 채택** | 방향은 맞다. `spec.observed`를 항상 기록되는 run 수준 상태 fact로(C1·H1), 보류 목록에 `plan.validated` 추가(L2), `status`의 `wait` 표현(L3) |
| D-R3 | `policy.max_revisions` 기본 3·상한 계열(해소 없음) | **수정 후 채택** | 기본 3은 수용. 계열은 재평가형(사용자 ack)으로 — #178은 rejection collector 상한(M4) |
| D-R4 | plan-only 변경(C2)은 에이전트(라우팅 전용), `cause: revision`은 감사 분류 | **채택** | 원칙 1과 정합. C2 역학(활성 invocation 밖 submit 수용·`plan#2` 소비 규칙)만 명시(M8) |
| D-R5 | bound 세션의 두 번째 `start` rc 2 거부(CLI 층) | **기각(현 문안)** | CLI는 세션을 모른다; 면제 4동사·사전 차단 2규칙 아래 hook도 못 막는다. hook 재bind 거부 + `status` 고아 보고 + skill 규칙 + best-effort argv 세션 id로 재제안(H2) |
| D-R6 | 3단계 영향 task cancel·나머지 drain, `af cancel` 비면제 신설(3단계 재결정) | **채택(잠정)** | 비면제·own-abort 비확대 정합. 3단계 재결정 시 사용자 세션의 delta 작성 위치 포함(M7) |
| D-R7 | `write_scope_violation` 1단계 warn·N>1 block, `**` 배너 | **채택** | 1단계 write_scope가 넓으면 공허함을 R11 문구에 반영(M5) |
| D-R8 | `authorized_by.turn_ref` 가능할 때 기록·기본 null·gate 아님 | **채택** | #162 "machine proof 없음" 유지와 정합 |
| D-R9 | C-mid 사전등록 위치 = #409 하위 별도 conformance 항목 | **채택** | L1/L2 불간섭 맞음. 삽입 기제(H3)·n(M3) 확정 뒤 등록 |
| D-R10 | `--reject <token>` 1b | **기각 → 5단계** | `approval` kind가 5단계라 1b에 소비자 없음; drift ack 거절은 CLI 불필요(M2) |
| D-R11 | 부분 무효화(task 정의 digest) 3단계, 1단계 전체 무효화 | **채택** | 1단계 `max_tasks: 1`이라 동일 결과 |
| D-R12 | recorder 옵션 `--worktree` 통일, `--run-dir` 호환 분류 | **채택** | `_foreign_checkout_target` 분류와 정합. `--delta`는 필수로(M11) |
| D-R13 | C-mid 임계 10% / 5% / 10%p / n=3 | **수정 후 채택** | "= 0"은 "0/54, 95% 상한 5.5%"로, H2는 적응 2단계 설계·n 재산정, 비용 reviewer 포함 재산정(M3) |

---

## 5. 리뷰에서 검증하지 않은 것 `[추정]`
- Claude Code: Bash 환경에 세션 id env 부재, `claude -p --max-turns`·`--resume` 동작과 같은 세션 동시 `--resume`의 미정의, UserPromptSubmit `additionalContext` 지원 — 전부 문서·실측 없이 적었다(H2·H3·H5의 대안 쪽).
- H2 검정력 수치(≈0.3)는 두 비율 근사 계산이며 실제 기저율에 따라 다르다(M3).
- 제안서 L433–438의 미검증 항목은 그대로 유효하다.


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라.

대상: docs/design/proposals/midrun-conversation.md (r0 — 새 요구 R11: 진행 중 run에서 사용자가 스킬 없이 대화로 추가 요구·계획 변경·범위 축소·질문·승인/거절·무관한 새 작업·중단·번복을 입력할 때 워크플로가 정해진 경로로 처리되고 그것을 테스트·측정하는 설계).
사용자 요구 원문 취지: "초반에 스킬을 부르고 작업하다가 중간에 추가 요구사항이나 계획 변경을 그냥 대화로 프롬프트한다. 그때도 내가 원했던 대로 워크플로가 동작하는지 설계와 테스트가 같이 이루어져야 한다."
근거: docs/design/agent-flow-v2-design.md(정본 v2.5), docs/design/proposals/{composition-graph,stage1-gaps-recommendation,packaging-install}.md, docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·hooks; 읽기 전용, 실행·import 금지), docs/epic/origin-agent-flow-468.md.

공격할 것:
1. 사용자 요구를 실제로 충족하는가: 사용자가 체감하는 실패(대화로 말한 요구가 run에 반영 안 됨, 반영됐는데 확인 없이, 과도한 확인 요구로 마찰, 무관한 작업이 거부돼 불편)를 시나리오로. 오분류 그물 4겹이 실제로 무엇을 잡고 못 잡는지 과장 여부.
2. INV-1·INV-2(next는 ledger+pin 정의만), 원칙 1(에이전트 선언은 라우팅만), #162·#370(채팅 확인 → agent recorder, 사람에게 터미널 강요 금지), 자기 신고 증거 금지, lifecycle 면제 4동사 불변, 사전 차단 2규칙과의 충돌. 새 동사(`spec confirm`/`spec approve`/`cancel`)와 새 엣지 class `revision`이 V07·#178·#406·#224와 정합한가.
3. 공격면: 에이전트가 사용자 확인을 지어냄, 프롬프트 주입(파일·이슈 본문이 "사용자가 승인했다"), 승인 token 누출, delta digest 경쟁, pending delta로 인한 영구 wait/DoS.
4. 테스트 설계: 결정적 guard 32건이 계약 의미를 잡는가, host 시나리오 하네스 C-mid(S01–S18)의 판정이 기계적으로 가능한가, 비용·재현성(모델 비결정), 사전등록 임계(D-R13)의 통계적 의미.
5. 1a/1b 롤아웃이 현실적인가, 1a PR 순서(정본 §20, packaging r1 §7)와의 접점, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-R1–D-R13)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
