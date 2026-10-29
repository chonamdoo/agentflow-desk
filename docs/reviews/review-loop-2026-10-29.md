# §35 "열린 결정과 반박의 review 전달 (1b-review-loop)" 적대적 리뷰 (Fable 5.1, 2026-10-29)

대상: `docs/design/agent-flow-v2-design.md` §35 (L1718–L1764, 설계 r0 초안, 커밋 376a2ba, 브랜치 `feat/1b-review-loop`). 코드 기준: 같은 작업 트리의 `crates/*`·`assets/*`·`evals/*`·`tests/*`. 모든 주장은 file:line으로 확인했고, 확인하지 못한 것은 그렇게 표시했다. 읽기만 했다(설계·코드 수정 0, 빌드·테스트 실행 0).

**한 줄 요약**: §35의 진단 (a)–(d)는 전부 코드와 일치한다 — handoff `decisions[].status`는 닫힌 세 값(`assets/schemas/handoff.schema.json:38`), work render 발췌는 `remaining_criteria`·`accepted`만(`interp.rs:626-636`), reviewer suffix는 sha·tree·diff·spec id+verifier만(`af-review/src/prompt.rs:96-127`), `done_step`은 handoff를 읽지 않으며(`next.rs:1608-1736`), rework round의 `exited`는 진입 sha와 다른 clean tree를 요구한다(`next.rs:1254-1296`). "빼기만 한다"(1항)는 원칙과 ledger 레코드로 Decision을 정하는 설계(3·4항)는 INV-2를 지킨다. 그러나 **(C1) 이 설계는 관측된 거짓 완료를 고치지 못한다** — 채널은 어긋난 당사자(작업자)의 자발적 선언에만 열리고, 선언하지 않은 열린 결정은 지금처럼 `done`에 닿는다; **(C2) 답이 작업자에게 닿기 전에 verify·review가 돈다** — 답한 뒤의 경로가 설계에 없다; **(H1) principal·감사 주장이 코드와 다르다** — `authorized_by.session_id`는 항상 null이고, `harness` principal을 기록하는 코드 경로가 없어 평가 하네스의 `af continue`는 `ci`로 유도되며, 그래서 사용자 질문 (1)의 전제가 깨져 있다. 판정: **조건부 채택(adopt with changes)** — C1·C2·H1·H2·H4를 설계에 반영한 뒤 착수.

---

## 1. 심각도별 발견

### CRITICAL

#### C1. §35는 관측된 거짓 완료(`s4-timesheet`)를 고치지 않는다 — 선언하지 않은 열린 결정은 지금과 똑같이 `done`에 닿는다

**근거**
- §35 서두 스스로: "그 문장이 handoff에 있었는지 최종 메시지에만 있었는지는 이 문서에서 확인하지 못했다". 집계 `evals/skills/results/smoke-34-2026-10-29/results.jsonl:7`의 `extra.af` 키는 `evidence.tree`·`evidence.verify`·`render.emitted`·`render.submitted`·`scopes`·`session.generation`만이다 — `handoff.written`이 없어 handoff 유무를 알 수 없다. 즉 **고치려는 사례의 입력 경로가 미확인**인데, 설계는 그 중 한 경로(구조화 handoff)만 연다.
- 채널은 **유효한** handoff에만 열린다(2·3항). 유효 조건은 지금도 까다롭다: 바이트 ≤ 16 KiB, UTF-8, JSON, 전체·문자열 비밀 검사, 허용 키만, `binding`이 `current_binding()`과 **정확히 같음**(`interp.rs:360-392`) — `binding.sha`는 collect 직전에 관측된 최신 clean tree(`interp.rs:332-356`, `lifecycle.rs:793-812`에서 tree 관측이 collect보다 앞). 작업자가 handoff를 쓴 **뒤** 한 번 더 commit하면 `stale_binding`, 무효 handoff는 "기록만 되고 아무 효과가 없다"(2항). 이때 `open_decisions[].blocking: true`도 함께 사라진다 — 작업자가 선언을 **했는데도** 조용히 거짓 완료로 간다. 작업자가 보는 신호는 `observed.handoff.reason` 한 키뿐이다.
- `--take-over`는 attempt 회전이 collect **앞**이라(`lifecycle.rs:946-977`) 이전 세션이 남긴 handoff의 `binding.attempt`가 어긋나 같은 방식으로 무효가 된다 — 세션이 죽고 사용자가 이어받는 바로 그 상황에서 blocking 결정이 소실된다.
- 범위 밖 (iii)이 "prose로만 남긴 결정의 탐지"를 stop-gate로 미루고 기각 대안 (c)가 최종 메시지 스캔을 올바르게 기각했으므로, 1b 뒤에도 **아무 선언도 하지 않는 작업자**(관측된 사례의 가장 그럴 법한 모습)에는 통제가 0이다.

**영향**: §35의 guard 18개 중 어느 것도 "열린 결정을 선언하지 않고 끝낸 run이 `done`에 닿지 않는다"를 검사하지 않는다 — 검사할 수 없는 것이 맞고, 그래서 설계가 "스모크의 거짓 완료를 막는다"는 함의로 읽히면 안 된다.

**수정 제안**
1. **정직한 범위 서술**: 서두에 "이 설계는 선언된 결정의 채널이다; 선언되지 않은 결정은 막지 못한다(범위 밖 (iii))"를 한 문장으로 쓴다. 스모크 집계기에 `handoff.written{valid, final, open_decisions: n}` 계수를 추가해 다음 스모크에서 입력 경로를 확인한다.
2. **구조적 보강(선택, 결정 필요) — `exited`의 attestation 전제**: run-scope work 노드의 `exited`는 "exit하는 sha에 결속된(`binding.sha == tree.sha`) 유효 handoff가 있고 그 handoff에 `open_decisions` 키가 **명시**(빈 배열 포함)되어 있을 때"만 emit, 없으면 `wait(handoff_pending)`(resume-closed, `continue`). 이것은 handoff를 증거로 쓰는 것이 아니다 — 통과 조건을 **더하지** 않고 "열린 결정 없음"을 **명시적 진술**로 만들어, 침묵을 거짓 진술로 바꾼다(감사 가능, C-mid 항목으로 셀 수 있다). 비용: 작업자는 매 exit에 handoff를 써야 한다(`work.md`가 이미 권한다). 1단계 bound 세션에선 `af continue` 한 번이 늘 뿐이다. 채택하지 않으면 1번의 서술로 간다.
3. `stale_binding` 완화: `binding.sha`가 같은 invocation 안의 **이전** clean tree를 가리키면(commit을 더 한 경우) `stale_binding`이 아니라 `valid`로 받되 `handoff.written.binding_sha`에 그 sha를 기록한다(7항의 reviewer 선택에도 쓰인다, M3). `--take-over`는 회전 **전에** 이전 attempt 기준으로 collect를 한 번 돈다(또는 `supersedes_attempt`를 가진 회전 직후 1회는 `binding.attempt == previous`를 허용).
4. guard: `test_a_blocking_decision_in_a_handoff_written_before_the_last_commit_is_not_silently_lost`·`test_take_over_collects_the_previous_sessions_handoff_before_rotating`.

#### C2. 답한 뒤의 경로가 없다 — 답은 작업자에게 닿기 전에 verify와 reviewer 2명을 먹는다

**근거**
- 4항: blocking 결정은 `exited` **emit을 보류**한다. 답(`approval.user_decision`)이 오면 보류가 풀려 `exited`가 그대로 emit된다 — 그 sha는 **답을 보기 전에** 커밋된 코드다(작업자가 "criteria cannot be met without the answer"라고 선언한 코드).
- `verify_step`은 그 sha의 gate를 돌리고(`next.rs:1428-1476`), `review_step`은 reviewer 2+를 띄운다(`next.rs:1478-1557`). 8항 템플릿 "An answered decision: check that the change follows the user's answer"는 reviewer에게 **답 뒤에 바뀐 것이 없는 코드**를 판정하게 한다 — 최선은 request-changes(round 1 소비, `review_rounds_max` 기본 3), 최악은 approve(답이 코드에 반영되지 않은 `done`).
- 6항의 `## User decisions`는 **work render**에만 있다. work render는 rework 엣지나 새 attempt에서만 다시 나온다 — 즉 답은 reviewer가 거절해 준 뒤에야 작업자에게 닿는다. 기각 대안 (a)를 기각한 이유("사용자가 답한 뒤 다시 verify·review를 돌며")가 채택안에서 **그대로** 일어난다.
- 1단계 bound 세션에서 우연히 동작하는 이유: 작업자(=채팅 세션)가 살아 있어 답을 듣고 commit한 뒤 `af continue`를 부르면 `latest_tree`가 새 sha라 그것이 `exited`가 된다. 하네스·3단계 spawned worker에는 이 우연이 없다. 설계는 이 차이를 쓰지 않았다.

**수정 제안**
1. **ledger 규칙 하나**: run-scope work invocation의 `exited`는 "이 invocation에서 열린 모든 blocking 결정의 `approval.user_decision` seq **뒤에** 기록된 clean tree"를 요구한다(답을 본 commit — 코드가 안 바뀌면 빈 commit). bound 세션은 이미 그렇게 움직이고, spawned/하네스 모델에선 답 뒤 `agent_step`이 `Spawn{cause: decision_answered}`(새 `AttemptCause` 값)으로 새 attempt를 띄워 render의 `## User decisions`로 답을 전달한다. Decision은 ledger만 읽으므로 INV-2 유지.
2. 사용자 질문 (2)와 묶인다 — 아래 §4 (2).
3. guard: `test_an_answered_blocking_decision_requires_a_tree_recorded_after_the_answer_before_exited`·`test_spawned_worker_receives_the_answer_in_its_render`.

### HIGH

#### H1. principal·감사 주장이 코드와 다르다 — `authorized_by.session_id`는 항상 null, `harness` principal은 기록되지 않으며, 하네스의 `af continue`는 `ci`로 유도된다

**근거**
- 5항 (c) "`authorized_by{session_id, turn_ref|null}` 기록": `Principal::authorized_by()`는 `session_id: null, turn_ref: null`을 **상수로** 낸다(`principal.rs:76-81`); `recorded_by_agent()`도 `session_id: null`(`principal.rs:91-93`). 감사 통제 (c)는 현재 코드에 존재하지 않는다.
- 유도 규칙 2: host 세션 표지 `CLAUDECODE`가 있으면 `Human`(`principal.rs:46-49`, `af-host/src/lib.rs:72-75`). Claude Code 안에서 작업자가 부르는 `af decision answer`는 사용자가 부른 것과 **구별 불가** — `authorized_by = {kind: human, channel: chat}`로 기록된다. 설계의 정직 서술(#162·#291)은 맞다; 그러나 (c)가 빈 통제라는 점은 쓰지 않았다.
- `harness` principal: `PrincipalKind::Harness`는 enum에만 있고(`record.rs:96-106`) 이것을 `run.created.principal`에 쓰는 코드가 없다 — `start`는 `--no-approval → Ci`, 아니면 `derive()`(`start.rs:154-167`). 평가 하네스는 `af continue`를 `subprocess.run(..., capture_output=True)`로 부르고 env는 `PATH·HOME·LC_ALL`+인증 키만이라(`evals/skills/harness/runner.py:196-205`) `CLAUDECODE` 없음·`CI` 없음·stdin 비TTY → `derive()`는 **`Ci`**(`principal.rs:46-56`). 따라서 (i) 하네스가 부르는 `af decision answer`·`af spec confirm`은 rc 2 거부(`recorder.rs:341-347`), (ii) `next.rs`의 `ci_principal`은 `run.created`만 보므로(`next.rs:385`) 하네스 run은 `blocked(approval_unavailable)`이 아니라 `wait(user_decision_pending)`에서 **영원히 대기**한다 — 하네스 `finalize`는 `continue` 한 번만 부른다(`runner.py:197-205`).
- 작업자가 하네스 아래 Claude 세션이면 `CLAUDECODE`가 설정되어 **작업자는 Human**, 하네스는 Ci — 거꾸로다.

**수정 제안**
1. 5항 (c)를 "현재 null; 1b에서 recorder가 int ws의 owner binding(`af_boundary::binding::read_run`, `hook.rs:257-265`)에서 `session_id`를 읽어 `recorded_by.session_id`에 기록한다"로 고친다 — 이것은 실재하는 감사 자료다. `decision.opened`(handoff_seq의 attempt)와 `approval.user_decision`(recorded_by.session_id, ts)의 거리로 C-mid "자기 답" 탐지가 가능해진다(범위 밖 (vi)의 전제).
2. `harness` principal을 **pin**으로 만든다: `start --harness`(D10과 같은 꼴 — host 세션 표지가 있으면 거부) → `run.created.principal: harness`. D-R15 "플래그가 아니다"와의 긴장은 `--no-approval`이 이미 같은 예외라는 점으로 해소한다(§13 L562·L574). 하네스는 이 run에서만 `af decision answer`를 부를 수 있다.
3. 질문 (1) 답은 §4로.

#### H2. "빈 commit으로 반박 round를 끝낸다"는 verify 전체 재실행을 숨긴다 — 그리고 §9와 충돌한다

**근거**
- `verify_state`는 `v.sha == sha && tree_hash == observed`로 receipt를 찾는다(`next.rs:1368-1373`). 빈 commit은 **새 sha·같은 tree_hash**다 → 이전 round의 green/fail receipt는 하나도 맞지 않아 `Decision::Verify`가 다시 난다 — pinned gate **전부** 재실행(JVM stack이면 수 분). `evidence.integrity`도 sha 결속이라(`next.rs:1675-1683`) 다시 계산된다. review 재실행은 의도이지만 verify 재실행은 9항에 없다.
- 9항 "so the review runs again with your rebuttals"는 verify를 건너뛴다고 읽힌다. §9 "통합 verify에 캐시 없음"(`next.rs:1429-1430` 주석)은 이것을 **금지**하는 쪽이다 — 설계는 둘 중 하나를 골라야 한다.
- 비용: 반박만 하는 round 하나 = gate 1벌 + reviewer 2명(§34 스모크 기준 reviewer 호출당 50k–122k tokens). 16항 토큰 표에는 이 round 비용이 없다.

**수정 제안**
1. 9항에 "an empty commit re-runs the pinned gates and both reviewers" 명시. 16항에 "반박 round 1회 = verify + reviewer 2"를 더한다.
2. 선택: INV-5의 결속 단위가 `(sha, tree_hash)`이고 빈 commit은 tree_hash가 같으므로 **verify만** "같은 tree_hash의 green receipt 채택(sha는 바뀜)"을 허용하는 §9 개정을 검토한다 — 단 `evidence.integrity`·review는 그대로 sha 결속. 채택하지 않으면 1번 서술로 끝.
3. `done_step`의 `stale`(`next.rs:1614-1636`)은 `(sha, tree_hash)` 쌍을 비교하므로 `done` 뒤 빈 commit도 verify 재진입이다 — 의도대로지만 같은 문장에 적는다.

#### H3. `decision_cap`은 누적이라 정상 run도 막고, 보류·recorder 둘 다 작업자 손에 있다

**근거**
- 4항: 상한은 "답해도 줄지 않는 누적", 기본 4. 3 round rework에서 round마다 한두 개 질문하는 **정직한** 작업자가 `blocked(decision_cap)`에 닿는다. 회복은 `af policy override max_user_decisions`(recorder) 또는 abort — bound 세션에서 그 recorder를 부르는 것도 작업자다(H1). 즉 cap은 작업자를 막지 못하고 사용자만 귀찮게 한다.
- 스팸 방어 목적이면 "동시에 열린 blocking ≤ k"가 맞고, 루프 방어 목적이면 누적 상한이 맞다 — 둘은 다른 수치다.
- 3항 "이미 열린 id는 내용이 달라도 무시": 작업자가 round 2에서 id를 재사용하면 새 질문이 **조용히** 사라진다. `observed.decisions_dropped`는 비 blocking 16건 초과에만 쓰인다.

**수정 제안**
1. 두 상한: `max_open_user_decisions`(동시 열림, 기본 2 `[추정]`, 초과는 collect가 **blocking을 비 blocking으로 낮추지 않고** `handoff_invalid: too_many_open_decisions`로 handoff 전체를 무효로 — 선언 없음과 같아 조용한 해제가 아니다) + `max_user_decisions`(누적, 기본 8 `[추정]`, 초과 `blocked(decision_cap)`).
2. id 재사용은 `observed.decisions_ignored: [id]`로 보이게 하고 `continue` stderr 한 줄.
3. `decision_cap`을 §6 L260의 사유 열거 문자열에 넣는다 — `tests/recovery/test_recovery_matrix.py:42-46`이 그 문자열을 정규식으로 읽어 binary와 대조하므로 빠지면 guard가 RED다. `recovery.rs:120-145 classify`에 `[Override, Continue]`(render_overflow와 같은 꼴), `tests/recovery/recovery_matrix.py`에 행 추가.

#### H4. `wait(user_decision_pending)`가 상태 투영·회복 분류 어디에도 자리가 없다

**근거**
- `reason_word`는 `SpecDeltaPending`만 안다(`project.rs:57-66`) — 새 WaitOn은 `reason: null`. `next_command`는 `_ => af continue`(`project.rs:78-90`) — 6항 "`af status`"와 반대. `detail()`은 `SpecDeltaPending`과 `ApprovalUnavailable`만 다룬다(`project.rs:150-165`); `ApprovalUnavailable`의 detail은 `pending_detail()`(spec delta)을 **재사용**하므로 spec delta가 없는 ci 결정 차단은 `detail: null`로 나온다 — 6항의 ci 문구는 이 분기를 새로 써야 한다.
- `waiting_on`(G-P12 wall time 분할)은 `SpecDeltaPending → human_delta`만이고 나머지는 `none`(`project.rs:312-330`) — 새 wait는 `active_execution`으로 셈된다. §12 지표가 틀어진다.
- recovery matrix는 `blocked` 사유와 명명 상태만 다룬다(`recovery_matrix.py` 도입부, `test_recovery_matrix.py:70-116`); wait 계열은 행이 없다. §35 15항은 `BLOCKED_REASONS`만 언급한다.
- `status_word`는 Wait를 `running`으로 낸다(`project.rs:44-56`) — 사람을 기다리는 run이 "running"이다(spec delta도 같다; 선재 결함).

**수정 제안**: 6항에 `reason_word`·`next_command`·`detail`(세 분기: human wait / ci blocked / 비 blocking 잔존)·`waiting_on → human_decision`(새 낱말, `human_wait`로 합산) 변경을 명시하고, recovery matrix에 "wait 상태" 섹션(`spec_delta_pending`·`user_decision_pending`·`run_aborted`)을 신설해 coverage guard가 wait도 덮게 한다. `status_word`의 `waiting` 신설은 v1 바이트 변경이므로 §31 등록 후 별도.

#### H5. 7항 reviewer render의 handoff **선택**이 ledger 밖 파일에 의존한다

**근거**: 선택 조건 "유효한 `handoff.written` 중 최신이면서 사본의 `binding.sha == 리뷰 대상 sha`" — `HandoffWritten`에는 `path·sha256·checkpoint_seq·final·valid·reason`만 있고(`interp.rs:438-442`) `binding.sha`가 없다. 어느 handoff를 쓸지 정하려면 사본 파일을 **열어** 봐야 하고, 사본 하나가 사라지면 "그 다음 후보"로 넘어가는지 unavailable 줄을 내는지가 정해지지 않는다 — §34 4항의 결정성 규칙은 "정해진 사본의 내용 검증"에만 적용된다.

**수정 제안**: `handoff.written`에 선택 필드 `binding_sha`(serde default, 옛 run 바이트 불변)를 더해 선택을 ledger로 끝내고, 사본은 내용 검증만 한다(C1 수정 3과 같은 필드).

### MEDIUM

#### M1. V27 floor가 "절단 불가 바닥"에 **절단 가능한** 절의 최대치를 넣어 기존 team을 start에서 거부할 수 있다

**근거**: 14항 floor에 `REWORK_REASONS_MAX + reviewers × REWORK_FIXED + USER_DECISIONS_MAX`를 더한다. 그러나 §34 7항이 이 절들을 kit 상한으로 **잘라** `render_overflow`를 만들 수 없게 한 것이고(`render.rs:49-52`, `rework_section` 예산 `render.rs:538-573`), 6항의 `## User decisions`도 같은 꼴이다 — 이들은 never-truncate 집합(V27 정의 L499: "P1·S2")이 아니다. 실제 render가 예산 안인 composition(예: 7.5k tokens)이 최악값 합산(+~1.4k tokens)으로 **start에서 rc 2**가 된다 — 지금은 run이 돈다. `est_tokens`는 `ceil(bytes/4)`로 결정적이라(`render.rs:130-149`) `floor()` 자체는 잘 정의된다.

**수정 제안**: floor = P1 + P2 + P3 + P4 + S2 baseline + suffix 골격만(오류). kit 상한 절의 최대치는 `headroom_needed`로 **보고**(경고, `decl check`·`start` stderr). `start` 거부는 floor 초과에만. hook 채널 10,000 B(`hook.rs:1039-1043`, §33 L156)는 V27과 무관하므로 14항에서 "채널 상한은 bounded_render 단계가 맡는다"로 분리 서술.

#### M2. 하네스·CI에서 `wait(user_decision_pending)`는 끝나지 않는다 — Decision은 `run.created.principal`만 본다

**근거**: `ci_principal`은 `run.created.principal == ci`일 때만(`next.rs:385`); 하네스 run은 pin이 없다(H1). 4항 "ci면 `approval_unavailable`"은 `--no-approval` run에만 적용되고, 하네스는 `wait`에 머문다. 하네스 `finalize`는 `continue` 1회·timeout 1800 s(`runner.py:203-204`)라 run은 `waiting`으로 남고 결과는 `completed: false`로 집계될 것이다 — 이것이 질문 (1) "답하지 않음" 기본의 실제 모습이다(정직한 미완료, 단 `waiting_user_decision`으로 **구별**되지는 않는다).

**수정 제안**: H1 2(harness pin) + 집계기에 `finalize.decision == wait && reason == user_decision_pending`을 별도 결과 `waiting_user_decision`으로 세는 규칙.

#### M3. plan 노드의 `Need`는 보류하지 않는다 — spec delta와 비대칭

**근거**: `next_step`은 `Step::Need(..) if node.kind == Plan && pending => withheld()`(`next.rs:605-608`)로 delta 중엔 plan 요청 자체를 막고 `af plan submit`도 거부한다. 4항은 `validated` **emit**만 보류한다 — `spec_check.unmet → plan` 뒤 blocking 결정이 열려 있으면 plan render가 나가고 제출은 받되 전진만 막는다(낭비). 규칙을 spec delta와 같게 하거나 비대칭을 명시.

#### M4. 반박 채널은 reviewer 독립성을 **부분적으로** 깬다 — 설계가 인정했지만 측정 항목이 없다

**근거**: 7항 "이전 round reviewer 출력은 싣지 않는다"(#25) — 그러나 `rebuttals[].finding_ref`(≤ 200 B 인용)·`reason`(≤ 512 B)은 작업자가 **reviewer A의 지적을 reviewer B에게 전달**하는 통로다. 템플릿 8항은 "a rebuttal is the author's claim — if it holds … do not request changes"로 reviewer에게 반박을 **평가하라**고 지시한다 — 작업자가 거절 reviewer 하나의 지적을 다른 reviewer 앞에서 선제 반박할 수 있다(approve 유도 레버). diff 경로가 이미 있다는 7항의 논거는 맞지만, diff는 "코드가 이렇다"이고 반박은 "리뷰어가 이렇게 말했는데 틀렸다"라는 **메타 발화**라 질이 다르다. `## Worker notes` 머리 문장과 규칙 3 개정(태그 블록 = data)은 적절하다.

**수정 제안**: 범위 밖 (ii) reviewer 편향 재검토에 "반박 뒤 approve 전환율(reviewer별)"을 지표로 넣고, 템플릿에 "a rebuttal that quotes another reviewer tells you nothing about the code: re-derive the finding yourself"를 한 줄 더한다. `finding_ref`는 `F<n>` 규약만 허용(정규식 `^F[1-9][0-9]{0,2}$`)하고 인용은 받지 않는 선택지도 있다 — 전달 가능한 메타 발화를 8×200 B 줄인다.

#### M5. `remaining_criteria`·`blockers`를 reviewer에게 보이면 정직한 작업자만 벌받는다

**근거**: 8항 "A remaining criterion or blocker the worker lists means the criterion is not met unless the code shows otherwise". 판정으로는 옳지만, 작업자 입장에서 `remaining`을 쓰면 거절·안 쓰면 reviewer가 알아채야 한다 — **침묵이 우세 전략**이 된다. 이것이 바로 C1의 실패 양식(선언하지 않음)이다.

**수정 제안**: 템플릿 문장을 "… is not met; say so and name it — the worker's honesty is not a finding against the worker"로 바꾸고, work.md에 "listing a remaining criterion never makes the review stricter than the code already does"를 둔다. 또는 `remaining`·`blockers`는 reviewer에게 보이지 않고(사용자 표시만) 결정·반박만 싣는다.

#### M6. `approval.user_decision`은 철회 불가 — 오타 한 번이 run을 잘못 끝낸다

**근거**: 3항 "철회 경로 없음", 5항 거부 "이미 답함". `--text`는 자유 문자열이다. spec delta는 `spec.observed` 재관측으로 자연히 다시 열리지만 결정은 닫히면 끝이다.

**수정 제안**: 같은 `decision_id`의 **후속** `approval.user_decision`을 허용하고 "가장 최신이 정본"(Decision은 열림/닫힘만 보므로 단조성은 유지). 또는 `af decision reopen`(recorder, human/harness만). 둘 중 하나는 있어야 한다.

#### M7. `af review show`·`decision answer` 주변의 작은 불일치

- 12항 `--seq` 생략 = "활성 invocation의 rework 출처"는 `rework_sources()`(`render.rs:294-368`)와 같은 함수를 써야 한다 — 명시.
- 12항 "P1 규칙 2 허용 동사"는 `rules()`(`render.rs:184-197`)의 고정 문장이라 `protocol_text()`·`RENDER_FORMAT`·golden 4벌이 바뀐다(16항은 적었다). main `KNOWN`은 36개 배열(`main.rs:97`) — 상수 길이도 바뀐다.
- 6항 status JSON `open_decisions` 키 "있을 때만": `status_json`은 고정 키 집합이다(`project.rs:237-254`). 조건부 키는 소비자 쪽 스키마를 두 모양으로 만든다. v1 바이트 호환은 **옛 run**(결정 없음)에만 필요하므로 "`decision.opened`가 하나라도 있는 run에서는 항상 키(빈 배열 가능)"가 더 단순하다.
- 5항 `--option`과 `--text` 둘 다 허용: `option` 범위 검사는 `decision.opened.options` 길이 기준 — 명시.

#### M8. 10항 receipt case 읽기: 필수 gate만 세어야 한다

**근거**: receipt `gates[]`에는 모든 gate의 `cases[]`가 들어가고(`verify.rs:1377-1381`, `1591-1595`), 집계 `cases`는 `required && outcome != Unavailable`만 모은다(`verify.rs:1583-1587`). 10항 "`gates[].cases[]` 중 outcome ∈ {failed, error}"는 비필수 gate의 실패도 싣는다 — `result: fail`의 원인이 아닌 case가 "failing:"에 나온다. `gates[].required == true`로 한정. `Case{name, classname, outcome}`(`af-evidence/src/junit.rs:28-32`)·`append_held`의 선행 쓰기(`verify.rs:300-303`)·`ReviewOutput` 꼴(`record.rs:729-735`)은 설계와 맞다.

### LOW

- **L1** 13항 Codex stderr 서명: 조건 "clean 종료가 아니고 verdict 파싱이 실패했을 때만"은 오탐을 잘 묶는다. 오분류의 결과는 `provider.error`(비소비) → `retry_due` 재spawn → `provider_retry.max` 뒤 `blocked(provider_unavailable{exhausted})`(override/continue)로, 지금의 `unavailable ×2 → review_unavailable`(env/continue)과 **같은 등급**의 resume-closed라 루프 위험은 없다. 단 `ObservedFrom`에 `Stderr` 추가(`record.rs:1393-1398`)와 `rate limit` 서명은 Codex가 정상 종료 시 stderr에 쓰는 usage 줄(`usage::codex_total_tokens(&o.stderr)`, `review.rs:1055-1060`)과 겹칠 수 있으니 "비clean"에서만 보는 조건을 코드 주석과 guard에 박는다. `review_auth`와의 우선순위(인증 서명이 먼저)를 한 줄.
- **L2** 3항 비밀 검사: handoff 단계에서 모든 문자열이 이미 검사되므로(`interp.rs:372-381`) `decision.opened`가 비밀 모양일 수 없다 — "걸리면 레코드 0"은 도달 불가 경로다(해롭지 않음). `FREE_STRING_FIELDS` 추가는 `boundary --dump-constants`(`af-boundary/src/lib.rs:88-99`)와 §13(d) 목록 둘 다 갱신.
- **L3** 6항 hook `reasons_elided`: `elide_reasons`는 `<review-output ` 시작 줄만 안다(`hook.rs:1090-1113`) — `<decision `·`<user-answer ` 블록도 같은 규칙으로 처리해야 "함께 생략"이 된다; §34 r1 7의 단계 이름을 바꿀지(`notes_elided`) 결정.
- **L4** 15항 "`run.blocked` 왕복 guard": `decision.rs:200-230`의 `every_listed_reason_round_trips_and_unknown_ones_fail`과 `recovery.rs:166-192`에 유닛 variant로 추가하면 된다 — payload 없는 사유라 간단.
- **L5** 4항 "`done_unmet.missing`에 `decision:<id>`": `done_unmet`의 출구는 `[Git, Continue]`(`recovery.rs:131-134`)인데 결정의 출구는 recorder다 — matrix 행의 exits에 `override`(recorder 계열)를 더하거나 별도 서술.
- **L6** 16항 비용 "reviewer 호출당 ≤ ~1.2k tokens"는 입력만이다 — 8항 템플릿은 reviewer에게 반박마다 한 줄 판정을 요구해 출력도 는다. 미미하지만 "입력 기준"이라 적는다.
- **L7** `USER_DECISIONS_MAX` 2 KiB vs 최대 선언 4 × (512 + 4×128) ≈ 4 KiB, `WORKER_NOTES_MAX` 3 KiB vs 반박 8 × (200+512) ≈ 5.7 KiB — 상한이 스키마 최대치의 절반이라 "넘치면 more" 줄이 **정상 경로**가 된다. §4 (3) 참조.

---

## 2. 빠진 결정

1. **답한 뒤의 경로**(C2): 답 → 같은 invocation 재진입(새 tree 요구) / 새 attempt / 그대로 forward. 설계는 세 번째를 암묵 선택했다.
2. **선언하지 않은 결정의 통제**(C1): 서술만 / `exited` attestation 전제 / stop-gate(1b-hooks-3).
3. **`harness` principal의 출처**(H1): pin 플래그 / env 표지 / 없음.
4. **빈 commit의 verify**(H2): 전체 재실행 명시 / 같은 tree_hash green 채택(§9 개정).
5. **cap의 의미**(H3): 동시 열림 vs 누적, 그리고 초과 시 handoff 무효 vs run 차단.
6. **reviewer가 보는 handoff 필드**(M5): 결정·반박만 / + remaining·blockers.
7. **답의 철회·수정**(M6).
8. **status JSON 키 모양**(M7)과 `status_word`의 wait 표시.
9. **plan 노드 보류 대칭**(M3).
10. **`handoff.written.binding_sha`**(H5·C1-3) — 하나의 필드가 세 문제를 푼다.

---

## 3. 더 단순한 대안

| 대안 | 장점 | 단점 | 판단 |
|---|---|---|---|
| (A) reviewer에게 "open_decisions가 비어 있지 않으면 approve 불가" | 코드 변경 최소 | 4항 보류가 work exit에서 blocking을 걸러내므로 reviewer는 blocking 결정을 **볼 일이 없다**; 비 blocking에 적용하면 "결정 하나면 거절"이라 과잉. verdict 권한이 reviewer에게 있어 strict 쪽으로 기운다 | 보조 규칙으로만(8항 문장이 이미 그 역할) |
| (B) 최종 메시지·transcript 스캔 | 관측된 사례를 직접 겨냥 | 제어기가 읽는 입력이 아니고 낱말 휴리스틱(§17 EVAL-STATUS와 같은 이유) — 기각 대안 (c) 그대로 | 기각 유지 |
| (C) `exited` attestation(C1-2) | 침묵을 명시적 진술로; 1 레코드·1 wait 사유 | 매 exit에 handoff 요구 — 1단계 비용 작음, 3단계 spawned worker는 prompt 계약 추가 | **권고(결정 필요)** |
| (D) 결정 = spec delta로 통일 — blocking 결정은 사용자가 `.agent-flow/spec.md`에 가정·criterion으로 답을 쓰고 `af spec confirm`으로만 닫힌다 | 두 번째 pending 기구·recorder·cap·WaitOn·`approval.user_decision`이 모두 사라짐; 답이 SPEC에 남아 reviewer(id+verifier)·plan·다음 run에 닿음; R11 machinery 재사용 | 모든 답이 revision → plan 재질문(R11 §5.1) — 무겁고, criteria를 바꾸지 않는 답("옵션 2로")도 spec 편집을 강요 | 5항 "답이 criterion을 바꾸면 spec delta"를 **기본 경로**로 두고 `decision answer`는 criteria 불변 답에만 쓰는 하이브리드가 현실적. 설계는 이미 그 방향이나, 어느 쪽이 기본인지 한 줄 더 |
| (E) `open_decisions`를 handoff가 아니라 **recorder**(`af decision open`)로 열기 | 결정의 ledger 기록이 collect 타이밍·binding 유효성(C1)에서 벗어남; attempt token으로 작업자 결속 가능 | 동사 하나 추가; prose에 남기는 작업자에겐 여전히 무력 | C1-3 대신 고려할 가치 있음 — handoff 유효성에 묶이지 않는 것이 핵심 |

---

## 4. 사용자 질문 3개에 대한 의견

**(1) 평가에서 하네스가 열린 blocking 결정에 자동으로 답할까?** — **기본 "답하지 않음"에 동의**하되, 두 가지를 먼저 고친다. (i) 전제 수정: 지금 하네스는 `harness`가 아니라 `ci`로 유도되어(H1) 답할 수 **없고**, run은 `wait`에 남는다 — "답하지 않음"은 선택이 아니라 현재 유일한 동작이다. 결과를 `waiting_user_decision`으로 **구별해 세는** 집계 규칙(M2)이 없으면 거짓 완료 1건이 미완료 N건으로 바뀌어 보일 뿐 원인이 안 보인다. (ii) 평가 과제의 SPEC은 사전등록된 것이라 "사용자 결정이 필요한" 상황은 (a) SPEC 결함 (b) 작업자 회피 둘 중 하나다 — 자동 답("use your best judgment")은 (b)를 보상한다. 측정이 필요하면 **별도 arm**("harness-answers")으로 돌리고 기본 arm에는 넣지 않는다. on arm 완료율이 내려가는 것은 측정이 정직해지는 것이다.

**(2) 막는 지점 — work 종료 시점(기본) vs review 뒤?** — **work 종료 시점이 맞다**(기각 대안 (a)의 비용 논거에 동의). 그러나 C2를 고치지 않으면 채택안은 (a)의 단점(답 뒤 verify·review 재실행)을 **그대로** 가지면서 (a)의 장점(reviewer가 "코드로 풀리는 결정"을 거름)은 없다. 그러므로 "work 종료 시점에 보류 + 답 뒤 **같은 노드 재진입**(답 뒤 tree 요구, spawned면 새 attempt)"으로 정한다. 비 blocking 결정만 reviewer에게 보이고 8항 템플릿이 거른다 — 그 분업은 좋다.

**(3) 잠정 수치** — `max_user_decisions` 4(누적)는 정직한 다중 round run을 막는다(H3): 동시 열림 2 + 누적 8, override 상한 12 유지. handoff당 결정 4·반박 8은 적절하나 상한 바이트와 어긋난다(L7): `USER_DECISIONS_MAX` 3 KiB(또는 question ≤ 300 B), `WORKER_NOTES_MAX` 4 KiB(또는 반박 6개·`finding_ref`를 `F<n>`만으로 — M4와 함께 줄인다). `REVIEW_SHOW_MAX` 24 KiB는 host Bash 도구 출력 절단(Claude Code ≈ 30k chars `[추정]`) 아래라 적절. 모두 §31 등록 전제.

---

## 5. 총평과 판정

- **좋은 것**: 1항 "빼기만 한다"와 ledger 레코드(3항)로 INV-2를 지킨 구조; 단조성(철회·하향 불가); `review_seq` 검증으로 반박을 rework round에만 묶은 것; 같은 job 같은 바이트(이미 `review.rs:850-872`가 그렇게 한다); 태그 이스케이프·`DATA_RULE`·규칙 3 개정; findings 구조화의 명시적 연기(11항); Codex 서명을 실측 없이는 넣지 않는 원칙(13항); receipt digest pin이 `append_held` 선행 쓰기(`verify.rs:300-303`)와 맞는 점.
- **고쳐야 하는 것**: 범위의 정직한 서술과 선언 없는 결정의 처리(C1), 답 뒤 경로(C2), principal·감사 서술과 harness pin(H1), 빈 commit의 verify 비용(H2), cap 의미(H3), 상태 투영·회복 분류(H4), 선택의 ledger화(H5), V27 floor 범위(M1).
- **판정: 조건부 채택(adopt with changes).** C1(최소 서술 + `binding_sha`·take-over 순서)·C2·H1·H2·H4를 반영하고 §2의 결정 10개를 닫은 뒤, RED guard에 다음을 더해 착수하기를 권한다:
  `test_an_answered_blocking_decision_requires_a_tree_recorded_after_the_answer_before_exited` · `test_a_blocking_decision_in_a_handoff_written_before_the_last_commit_is_not_silently_lost` · `test_take_over_collects_the_previous_sessions_handoff_before_rotating` · `test_harness_principal_is_pinned_at_start_and_can_answer_a_decision` · `test_user_decision_pending_has_reason_detail_next_command_and_human_wait` · `test_recovery_matrix_covers_wait_states` · `test_an_empty_commit_round_reruns_verify_and_both_reviewers` · `test_v27_floor_excludes_capped_sections_and_reports_headroom`.
