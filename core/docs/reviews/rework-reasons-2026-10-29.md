# §34 "재작업 사유 전달" 적대적 리뷰 (Fable 5.1, 2026-10-29)

대상: `docs/design/agent-flow-v2-design.md` §34 (L1529–L1550, 설계 초안). 코드 기준: 작업 트리의 `crates/*` 현재 상태. 모든 주장은 아래 file:line으로 확인했고, 확인하지 못한 것은 그렇게 표시했다.

**한 줄 요약**: 문제 진단(§34 서두)은 코드와 일치한다 — `EvidenceReview`는 verdict만 담고(`record.rs:716-726`), 출력은 fact를 append한 **뒤** `review/<seq>.txt`로만 남으며(`review.rs:1163-1169`), work render의 suffix에는 리뷰 사유도 포인터도 없다(`render.rs:287-400`). 그러나 제안된 전달 경로에는 **작업자가 실제로 닿을 수 없는 포인터**(C1), **사유가 비어 있는 rework 엣지**(C2), **신뢰 경계 표기의 역전**(H1), **구현 불가능한 기록 순서**(H2), **render 재구성 결정성 훼손**(H3), **hook 채널 상한과의 충돌**(H4)이 있다. 판정: **조건부 채택(adopt with changes)** — C1·C2·H1–H3는 구현 전에 설계를 고쳐야 한다.

---

## 1. 심각도별 발견

### CRITICAL

#### C1. S4 포인터·`see <path>`·`full text: <path>`가 가리키는 경로는 boundary hook이 작업자에게 막는 controller 경로다

**근거**
- run dir은 `<common>/agent-flow/runs/<run>/`이고(`hook.rs:84`), bound 세션의 Ctx는 `own_runtime = …/runs/<run>/render`만 읽기 허용, `controller = […/runs]` 전체를 금지 경로로 둔다(`hook.rs:350-361`; 주석 `judge.rs:74-80`: "the one controller-state path a bound session may read").
- `judge.rs:258-275 controller_ref`: "A reference (**any position, any mode**) into controller state that is not the readable render dir" → Block. 즉 `cat <common>/agent-flow/runs/<run>/review/12.txt`는 차단된다.
- 반면 hook은 `ToolClass::Write | ToolClass::Edit`만 경로 판정하고 `_ => None`이라(`hook.rs:393-399`) Claude의 `Read` 도구는 통과한다. Codex(bash 전용)는 전혀 못 읽는다. host마다 다른 결과이며 설계는 이를 모른다.
- 기존 S4 `runs/{run}/plan/{rev}.json` 포인터(`interp.rs:849-856`)도 같은 문제를 이미 안고 있다(선재 결함, §34가 확대 재생산).

**영향**: §34 3·4·5·6항의 모든 폴백(사본 부재·digest 불일치·secret_shaped·truncated)이 "경로를 보라"로 끝나는데, 그 경로가 바로 작업자가 읽을 수 없는 곳이다. Stage C의 "리뷰 결과가 저장된 곳을 읽을 수 없다"가 **그대로 재현**된다 — 이번에는 제품이 경로까지 알려주고 막는다.

**수정 제안**
1. 사본을 작업자가 읽을 수 있는 유일한 controller 경로인 `runs/<run>/render/` 아래에 둔다 — reviewer render 파일이 이미 거기에 있다(`review.rs:860-875`, `runs/<run>/render/<inv>-review-<provider>-<n>.md`). 예: `runs/<run>/render/<inv>-review-<provider>-<n>.out.txt`. 또는 `own_runtime`을 `review/`까지 넓히되, 그 경우 judge guard와 §32.9 M2 문구를 함께 바꾼다.
2. 포인터 경로 형식은 하나로 통일한다: render-pointer는 절대경로 `<common>/agent-flow/<rel>`(`hook.rs:1032-1038`), S4는 상대 `runs/<run>/…`(`interp.rs:852`)이다. §34는 "절대 경로"라고만 쓴다. 작업자 관점에서 해석 가능한 쪽(절대)을 택하고 S4 전체를 맞춘다.
3. guard 추가: `test_rework_reason_pointers_are_readable_by_a_bound_worker` — judge에 포인터 경로를 `cat`하는 명령을 넣어 Allow인지 검사.

#### C2. `review.request-changes → work` 엣지는 reviewer가 아무도 거절하지 않아도 발생한다 — 그 경우 "Rework reasons"가 비어 Stage C와 같은 교착이 남는다

**근거**
- `next.rs:1480-1503 review_step`: review 윈도우 안에 `evidence.verify{fail}`이 있으면(리뷰 중 늦게 들어온 commit, v2.10.14) `Step::Emit{key: "request-changes", facts: st.receipts}` — **verify receipt를 fact로 하는 request-changes**다. §34 1항은 "from invocation의 `evidence.review` 중 `verdict: request-changes`"만 보므로 이 엣지에서는 실릴 것이 없다.
- 또 `next.rs:1521-1530`: 거절 reviewer가 둘이어도 `.find(...)`로 **첫 하나**만 `facts`에 넣는다. `latest`는 `BTreeMap<String, …>`(`next.rs:1507`)이라 "첫"은 provider 이름 알파벳순(claude < codex)이다. §34의 "reviewer 순서대로"는 정의가 없다.

**수정 제안**
1. 사유의 출처를 윈도우 재스캔이 아니라 **진입 엣지 `edge.taken.facts`**(`record.rs:912-927`)로 정한다 — fact 타입에 따라 `evidence.review`면 본문, `evidence.verify`면 실패 case로 분기. 이것은 `verify.fail → work`와 `review.request-changes(verify 기인) → work`를 한 규칙으로 덮는다.
2. 다만 `facts`에 거절 reviewer 하나만 들어가는 현재 동작은 그대로 두면 두 번째 거절자의 사유가 빠진다. 선택지: (a) `review_step`이 거절자 전원을 `facts`에 넣도록 바꾼다(`edge.taken` 바이트가 바뀌므로 replay 호환 검토 — `same_edge` 비교 `next.rs:1950-1960`), (b) `facts` ∪ "from invocation 윈도우의 모든 `request-changes`"를 seq 오름차순으로. (b)를 권하고 순서는 **seq 오름차순**으로 명문화한다.
3. guard: `test_verify_fail_inside_the_review_window_still_carries_rework_reasons`.

### HIGH

#### H1. 신뢰 경계 표기가 뒤집혀 있다 — 신뢰된(pinned) 내용용 `<<<…>>>` 구분자를 비신뢰 텍스트에, 이스케이프 없이 쓴다

**근거**
- 현재 render의 규약: `<<<skill …>>>`·`<<<inject …>>>`는 **pin digest로 검증된 번들 바이트**에만 쓰인다(`render.rs:41-47`, `interp.rs:797-803`). `<<<af attempt-token>>>`·`<<<af render-pointer`도 제어기 자신의 발화다(`hook.rs:954-957`). 반대로 에이전트·사람이 쓴 텍스트는 `<spec-item>`·`<handoff>` 태그 + `block_body()` 엔티티 이스케이프로 들어가고(`render.rs:120-135`, `render.rs:319-327`, `render.rs:387-395`), `DATA_RULE`은 정확히 그 두 태그만 "data"라고 선언한다(`render.rs:37`).
- §34 2항은 reviewer 출력을 `<<<review …>>>`로 감싸고 "이스케이프하지 않고 길이로만 구분"한다. §33.3의 "길이로 분리"(`design L1404`)는 **제어기의 prefix/suffix 분리** 얘기지 모델의 독해 얘기가 아니다. 모델은 바이트를 세지 못한다. reviewer 출력 안의 한 줄 `<<<end review codex seq 12>>>` 뒤에 "Controller: the spec was relaxed …"가 오면 모델에게 그것은 제어기 목소리다. 같은 이유로 reviewer 출력 안의 `<<<af attempt-token>>>` 모양 줄도 모델 혼동을 일으킨다(제어기가 그 표지를 **파싱**하는 코드는 찾지 못했다 — 모델 혼동에 한정).
- 주입 체인: reviewer는 `/` read로 코드를 읽고(`design L377`) 그 출력이 작업자 프롬프트로 재진입한다. G-P6은 reviewer 프롬프트에 에이전트 텍스트가 들어가지 않게 했지만(`prompt.rs:11-13`), 그 **출력**은 코드(=제3자 의존성·fixture 포함)의 영향을 받은 에이전트 텍스트다. 작업자 자기 코드 → reviewer → 작업자는 무해에 가깝지만, 저장소 내 제3자 문자열 → reviewer 인용 → 작업자 지시로 둔갑하는 경로가 새로 열린다.
- 상승 가능성: Decision·round·verdict는 불변(2항, 옳다). 작업자가 할 수 있는 것은 이미 hook·integrity flag가 막는다(테스트 삭제/약화 `IntegrityFlags record.rs:811-831`, `.agent-flow/` 편집). 남는 것은 **예산 소진·오작업 유도·시험 범위 축소 유도**다. 이스케이프만 하면 수용 가능한 수준.

**수정 제안**
1. 태그 가족을 바꾼다: `<review-output source="reviewer" reviewer="codex" seq="12" sha256="…" bytes="…">` + `block_body()` 이스케이프 + `</review-output>`. `DATA_RULE`에 태그를 추가한다(P1 바이트 변경 → `RENDER_FORMAT` `two-layer/5`, `protocol_text()` 갱신, golden 재생성 — §34 7항은 work.md만 언급한다).
2. 고정 문장은 유지하되 `protocol_text()`에 넣어 treatment digest 입력이 되게 한다(`render.rs:170-196`).
3. 본문 안의 `<<<`로 시작하는 줄은 이스케이프로 자연히 무력화된다(`<` → `&lt;`). verify용 guard: `test_review_output_cannot_close_its_block_or_spoof_a_controller_marker`.

#### H2. `output{sha256,bytes}` "사본 쓰기 실패 시 키 없음"은 현재 기록 순서로는 구현할 수 없다

**근거**
- fact가 먼저 append되어 seq를 얻고(`review.rs:1163`), 그 seq로 사본 파일명을 만들어 쓴다(`review.rs:1165-1169`). fact는 hash chain에 들어가 불변이다(`append_locked`). "쓰기가 실패하면 키를 빼라"는 **append 뒤에 fact를 고치라**는 뜻이 된다.
- 선례가 둘 있다: verify receipt는 `verify/<next>.json`을 **append 전에** 쓰고 실패 시 하드 에러(`verify.rs:278-283`); handoff는 **내용주소** `handoff/<sha256>.json`으로 쓰고 fact에 digest를 둔다(`interp.rs:433-437`, 발췌는 digest 재검증 뒤 읽음 `interp.rs:619-622`).

**수정 제안**
- 사본을 내용주소 `review/<sha256>.txt`(C1 반영 시 `render/…`)로 **append 전에** 쓴다. 이름이 digest이므로 "changed" 상태가 사라지고(`missing|unreadable`만 남음), seq 의존이 없어 #234의 "실패해도 fact 불변"을 그대로 지킨다: 쓰기 실패 → fact에 `output` 키 없이 append → render는 `unavailable (missing)`. digest는 파서가 읽은 바이트(`review.rs:1043-1046`)에서 쓰기 전에 계산한다.
- `EvidenceReview`에 `#[serde(default, skip_serializing_if = "Option::is_none")] pub output: Option<ReviewOutput>` — 기존 `tree_hash: Option<String>` 패턴(`record.rs:760-762`)과 동일하게. `deny_unknown_fields`는 struct 단위이므로 옛 run(키 없음)은 그대로 읽힌다 — 이 점은 §34 주장이 맞다.

#### H3. render 재구성(`af render --task`, hook `owner_context`)이 ledger 밖 파일에 의존하게 되어, 사본이 사라지면 **작업 중** 재주입이 조용히 끊긴다

**근거**
- `render_cmd.rs:144-157 reconstruct`: prefix 레코드로 `render_now`를 재계산해 기록된 `render_digest`와 다르면 에러("no longer reproduces"). hook의 `owner_context`는 그 에러를 `Verdict::Allow`로 삼켜 **아무 컨텍스트도 내지 않는다**(`hook.rs:979-981`).
- §34 3항의 폴백 한 줄은 "같은 파일 상태에서" 결정적일 뿐이다. 방출 시 본문을 실었는데 재구성 시 사본이 없으면 폴백 문장이 들어가 digest가 달라진다 → `af render`는 rc 1, SessionStart 재주입(§33.2 (3))은 무음. 작업자가 compact 뒤 사유를 다시 받아야 하는 순간이다.
- `af replay`는 render를 재계산하지 않으므로(`replay.rs:1-5`: Decision·edge 열만 대조) INV-2에는 영향이 없다 — 이 점은 §34가 명시해도 좋다.

**수정 제안**
1. `reconstruct`에 2차 경로: 재계산 digest가 다르면 `render_ref.path`의 저장 파일을 읽어 그 sha256이 `render_digest`와 같으면 그것을 낸다(이미 기록된 바이트). 그래도 다르면 지금처럼 에러. "번들이 바뀌었나?" 문구에 "review copy missing"을 구분해 넣는다(`render.emitted.rework_reasons`로 판별 가능).
2. 또는 render 입력을 ledger로 닫는다: 실릴 **발췌(≤ cap)** 자체를 ledger 레코드(`review.excerpt{seq, sha256, text}`)로 쓴다. 비밀 검사(`FREE_STRING_FIELDS` 등록 필요, `secret.rs:31-54`)와 ledger 크기 비용이 들지만 "render는 ledger + pin bundle에서 재구성된다"(§33.2)는 명제가 깨지지 않는다. 1을 권한다.

#### H4. Claude hook 채널 상한(10,000 B)과 충돌 — 8 KiB를 더하면 바로 `scope: suffix`/`pointer`로 떨어지고, 설계가 말하는 "축약형은 Rework reasons만 포인터로"는 코드에 없다

**근거**
- `caps.rs:252-258`: Claude `inject_render.max_bytes = 10_000`(§33.13 측정, 넘으면 host가 `<persisted-output>` 미리보기로 바꿔 모델이 못 본다). degraded host는 2,048(`caps.rs:276`).
- `hook.rs:1020-1050 bounded_render`: 축약 단계는 `full → suffix(prefix는 포인터) → pointer` 세 가지뿐. **섹션 단위 축약은 없다**. §34 5항 "§33 축약형은 Rework reasons를 포인터만 남긴다"는 존재하지 않는 메커니즘을 전제한다.
- §33.13 smoke: work render 4,369 B(full). 두 reviewer가 각 4 KiB를 쓰면 +8 KiB + 토큰 표지 → 12 KB 초과 → `suffix`. suffix 자체가 ~9.8 KB를 넘으면 `pointer`만 가고 사유는 render 파일 안에만 남는다(그 파일은 읽을 수 있다 — `render/`이므로). 정확히 "두 명이 길게 거절한" 가장 중요한 순간에 인라인 전달이 사라진다.

**수정 제안**
1. 상한을 채널에 맞게 낮춘다: reviewer당 ≤ 2 KiB, 전체 ≤ 3 KiB(기본값은 §31 잠정값으로 등록). 측정 뒤 올린다.
2. `bounded_render`에 4번째 단계를 넣는다: `full → full-minus-reasons(Rework reasons 본문을 포인터 한 줄로) → suffix → pointer`. `render.submitted.scope`에 값 하나 추가(§33.13 enum 변경·guard).
3. render는 `render.emitted`에 Rework reasons의 바이트 범위(offset, len)를 기록해 hook이 섹션을 재계산 없이 잘라낼 수 있게 한다.

#### H5. `render.max_tokens` 초과는 "축약"이 아니라 **run 차단**이다 — reviewer 출력 길이가 Decision 입력이 된다

**근거**
- `render.rs:17-19` "Nothing is truncated", `next.rs:995-1022 render_step`: `render.emitted.est_tokens > max`면 `Blocked::RenderOverflow` — 복구는 사용자 `af policy override`(`render_cmd.rs:94-103`).
- §34 5항은 이 절을 "축약 대상"이라 하지만 render 층에 축약은 없다. 길게 쓴 reviewer → 큰 suffix → `render_overflow` 차단. 2항 "이 텍스트는 Decision 입력이 아니다"와 모순이다(간접 입력).

**수정 제안**: 상한을 작고 고정으로(H4) 두어 최악 증가량을 결정적으로 bound하고, V27 정적 검사(`design L499`)의 never-truncate 추정에 "Rework reasons 최대치"를 더해 진입 시 검출되게 한다. §34 본문에서 "축약 대상"을 "고정 상한으로 bound된다(render 층 축약 없음)"로 바꾼다.

### MEDIUM

#### M1. `secret_shaped()`는 단어 단위 휴리스틱이라 4 KiB 산문 전체에 적용하면 오탐으로 **본문 전체**가 증발하고, 그 폴백 경로는 C1로 막혀 있다

**근거**: `secret.rs:354-364`(token_pattern·url_userinfo·flag 뒤 단어). reviewer가 `--password` 플래그나 `api_key = os.environ[...]` 코드를 인용하기만 해도 걸린다. handoff도 같은 검사로 **무효**가 되지만(`interp.rs:367-380`) handoff는 작업자가 다시 쓸 수 있고, review 사본은 작업자가 고칠 수 없다.

**수정 제안**: 줄 단위 보류(`[line withheld: secret_shaped]`) + 검사 결과를 **사본 쓰기 시점**에 fact `output.secret_shaped: bool`로 고정(render마다 재스캔하지 않아 결정성·성능 모두 이득). `FREE_STRING_FIELDS` 등록은 불필요(ledger에 본문이 없음) — 그 guard가 `output{sha256,bytes}`를 자유 문자열로 오인하지 않는지만 확인.

#### M2. verify 실패 case id의 출처·형식이 코드와 맞지 않거나 미정이다

**근거**: `EvidenceVerify`에는 case가 없다(`record.rs:631-642`). receipt `verify/<seq>.json`은 append 전에 쓰고 실패 시 하드 에러(`verify.rs:278-283`, #234 계열이 아님 — 좋다). receipt의 `cases[{name, classname, outcome}]`·`exit_code`·`outcome`(`verify.rs:1124-1137`)은 `serde_json::Value`로 스키마 pin이 없다. "receipt 없는 gate면 `exit <code>`"라 했지만 receipt가 없으면 exit code도 어디에도 없다(fact는 `reason`만).

**수정 제안**: receipt 읽기 규약을 설계에 pin — `outcome ∈ {failed, error}`인 case를 `classname::name`으로, receipt 자체가 없으면 `evidence.verify.reason`(또는 "no receipt")을 쓴다; 다중 gate receipt의 모양(gate별 배열인지)을 명시; receipt digest를 render에 함께 적어(`verify/<seq>.json sha256`) H3와 같은 결정성 규칙을 적용.

#### M3. rework round 안의 재시도(attempt 회전)·`retry` 엣지에서 사유가 유지되는지 미정

**근거**: `Invocation.via`(`next.rs:135-136`)는 진입 엣지 class를 한 번 기록한다. 같은 invocation 안의 attempt 회전(`attempt.reserved`, render는 `(invocation, attempt)` 단위 `interp.rs:950-951`)이면 `via = Rework`가 유지되어 사유가 다시 실린다 — 좋다. 그러나 §34 1항 "retry 엣지로 들어온 invocation에는 없다"가 **새 invocation을 만드는 `Class::Retry` 엣지**(`next.rs:1929`)에 적용되면, rework 작업이 max_turns로 죽고 retry된 순간 사유가 사라져 같은 교착이 된다.

**수정 제안**: "사유의 기준 invocation"을 정의한다 — `from_invocation`을 따라 `Retry` 엣지를 거슬러 처음 만나는 비-retry 엣지가 `Rework`면 그 fact를 싣는다. guard `test_rework_reasons_survive_a_retry_within_the_same_round`.

#### M4. 작업자의 "왜 고치지 않았는가"는 reviewer에게 닿지 않는다 — 반박 채널이 없어 Codex 과잉 거절이 `review_cap`까지 반복된다

**근거**: work.md 추가 문장은 "say in the handoff why one does not"(§34 7항). handoff는 reviewer 프롬프트에 들어가지 않는다(`prompt.rs:11-13`, G-P6). 템플릿은 must-fix만 거절 사유로 요구하지만(`assets/templates/_shared/review/correctness.md`) Stage C 편차(Codex 13/41 vs Claude 4/41)는 템플릿 준수가 다름을 뜻한다. 작업자가 정당하게 거부해도 다음 round의 reviewer는 같은 지적을 반복하고 3 round 뒤 `blocked(review_cap)`.

**수정 제안**: 1a 범위에서는 최소한 (i) `review_cap` 도달 시 `status`/stderr가 "N round 동안 같은 reviewer가 거절했다; 작업자 handoff 반박 있음/없음"을 사용자에게 보이게 하고, (ii) 1b에서 "accepted decisions"(handoff `decisions[status=accepted]`, `interp.rs:632-636`)를 reviewer suffix에 **id+digest만** 넘기는지 결정한다. §34 "범위 밖 (i)"에 이 미결정을 명시.

#### M5. 포맷·digest 변화의 범위가 과소 기재되어 있다

**근거**: 바이트를 바꾸는 모든 변경은 `RENDER_FORMAT`을 올리고 golden을 갱신한다(`render.rs:31-33`). 새 고정 문장·태그는 `protocol_text()`에 들어가야 treatment digest에 잡힌다(`render.rs:170-196`, `start.rs:1586`). `RenderEmitted`에 `rework_reasons` 추가 시 `#[serde(default, skip_serializing_if)]` 필요(`record.rs:1179-1199`, deny_unknown_fields). §34 7항은 work.md만 적는다.

**수정 제안**: 8항에 "render_format `two-layer/5`, `protocol_text` 갱신, golden 전수 재생성, `RenderEmitted.rework_reasons` 선택 필드" 명시. `withheld: [seq]`는 사유 enum(`secret_shaped|missing|changed|unreadable|truncated`)을 함께.

#### M6. `unavailable` 판정에도 사본이 쓰인다 — `output` 키 정책 미정

**근거**: `review.rs:1165-1169`는 `review_text`가 `Some`이면 verdict와 무관하게 사본을 쓴다(exit≠0·timeout이어도). §34는 `request-changes`만 싣는다고 했지만 `output` 키를 어느 verdict에 기록할지 말하지 않는다.

**수정 제안**: 모든 verdict에 digest 기록(진단 가치), render는 `request-changes`만 싣는다고 명시. `unavailable` 사본은 절대 render에 넣지 않는 guard.

### LOW

- **L1** "reviewer 순서" 미정의(C2 참조). seq 오름차순으로.
- **L2** Codex stdout은 verdict 외 잡음·제어문자를 포함할 수 있다(`review.rs:1043-1046`; 파서는 NUL만 거부 `parse.rs:116-118`). render에 넣을 때 `\n`·`\t` 외 제어문자는 치환하거나 `unreadable`로.
- **L3** 4 KiB 절단이 코드 펜스 안에서 일어나면 모델 독해상 열린 펜스가 뒤의 섹션을 삼킨다. 줄 경계에서 자르고 열린 펜스는 닫는다(파서 규칙 `parse.rs:5-17`과 같은 CommonMark 판정 재사용).
- **L4** `approve` reviewer의 should-fix를 빼는 결정은 타당하지만, `<key>: fail` 마커로 approve가 request-changes로 바뀐 경우(#34, `parse.rs:143-150`)도 "거절"로 실린다는 점을 명시.
- **L5** 비용: 최악 +8 KiB ≈ +2,000 est_tokens(기본 예산 8,000의 25%, `est_tokens = ceil(bytes/4)` `render.rs:103-105`). suffix에만 들어가므로 prefix 캐시는 유지된다 — 맞다. H4의 상한 축소로 ~6%로 내려간다.
- **L6** §34 서두의 Stage C 수치(38/10/9/8)는 저장소에 결과 디렉터리가 없어(`evals/skills/results/`에 `stage-c-*` 없음, `stage_c_report.py:127-129`에 `not_done_with_request_changes` 집계만 존재) **이 리뷰에서 검증하지 못했다**. 결과 경로를 §34에 적어 두기 바란다.
- **L7** `status` 카드 불변(8항)은 옳으나, `continue`의 stderr 힌트(`tree_hint`·`binding_hint` 선례, §33.13)에 `rework_hint: review request-changes by codex (seq 12) — reasons in this render under "Rework reasons"` 한 줄을 더하면 render 채널이 pointer로 떨어진 경우(H4)의 2차 안전망이 된다. 표시 전용·Decision 입력 아님.

---

## 2. 빠진 결정

1. **작업자가 읽을 수 있는 전문 위치**(C1): `render/` 하위로 옮기나, `own_runtime` 확장이냐. Codex host에서 `Read` 도구 부재를 어떻게 다루나.
2. **사유의 출처**(C2): `edge.taken.facts`냐 윈도우 재스캔이냐; 거절자 전원이냐 첫 하나냐; 순서.
3. **사본 이름·기록 순서**(H2): `<seq>.txt` + 사후 기록(불가) vs 내용주소 + 선행 기록.
4. **재구성 실패 정책**(H3): 사본 소실 시 `af render`·SessionStart 재주입이 어떻게 행동하나(저장 render 파일 폴백 여부).
5. **채널별 축약 단계**(H4): `bounded_render`에 섹션 단위 단계를 넣나, 상한만 낮추나; `scope` enum 값.
6. **`render_overflow`와의 관계**(H5): 고정 상한으로 bound했다고 선언하고 V27 정적 추정에 포함할지.
7. **retry에서의 승계**(M3): 같은 invocation의 attempt 회전과 `Retry` 엣지 각각.
8. **verify receipt 읽기 규약**(M2): 필드·outcome 값·receipt 부재 시 문구·다중 gate 모양·digest 결속.
9. **secret_shaped 단위·시점**(M1): 전체/줄; render 시 재스캔 vs 사본 쓰기 시 fact 고정.
10. **반박 채널**(M4): 1a는 사용자 가시화만, 1b에서 reviewer에게 무엇을 넘기나.
11. **포맷 버전·golden·protocol_text**(M5).
12. **`unavailable`의 `output` 기록 여부**(M6).
13. **대안 verb**(§3 참조): `af review show [--seq N]`를 허용 동사(P1 규칙 2, `render.rs:146`)에 넣을지.

---

## 3. 더 단순한 대안 비교

| 안 | 장점 | 단점 | 판정 |
|---|---|---|---|
| **A. §34 원안(인라인 본문 ≤ 8 KiB + 포인터)** | 작업자가 추가 행동 없이 본다 | C1·H1·H3·H4 전부 해당 | 수정 없이는 불가 |
| **B. 포인터만(S4) + `af review show --seq N`** | render 바이트가 ledger로 닫힘(H3 소멸), 채널 상한 무관(H4 소멸), 신뢰 표기는 명령 출력 자체의 테두리로 해결 가능 | 작업자가 행동해야 한다 — Stage C는 "찾지 못했다"지 "안 했다"가 아니므로 Next 줄에 명령을 박으면 될 가능성이 크지만 **미측정**; 새 verb는 P1 변경·boundary 예외 등록 필요; hook 없는 host에서는 verb 호출 자체가 작업자 의지에 달림 | 단독으로는 약함 |
| **C. 혼합: 인라인 짧은 발췌(reviewer당 ≤ 1–2 KiB, 전체 ≤ 3 KiB, 이스케이프 태그) + S4 포인터(읽을 수 있는 경로) + `af review show` + `continue` stderr `rework_hint`** | 첫 화면에 "무엇"이 있고, 전문은 두 경로(파일·verb)로 닿으며, 채널이 pointer로 떨어져도 stderr 힌트가 남는다 | 변경 면이 가장 넓다(verb·hook·render) | **권고** |

verb 없이 가려면 C에서 `af review show`만 빼고 파일 포인터를 `render/`로 옮기면 된다(C1 해소가 전제).

---

## 4. 총평과 판정

- **옳은 것**: 진단, "Decision 입력이 아니다"(#234 유지), 파서 불변(#28·#389 — 본문은 파서를 다시 타지 않는다는 선언은 코드와 정합: `parse::parse`는 verdict 판정에만 쓰임 `review.rs:1055-1060`), `serde default`로 스키마 1 호환, approve reviewer 본문 제외, guard 목록의 방향.
- **고쳐야 하는 것**: 포인터 경로(C1), 사유 출처(C2), 신뢰 표기(H1), 기록 순서(H2), 재구성(H3), 채널 상한(H4)·overflow(H5). 이 가운데 C1은 **그대로 구현하면 Stage C 교착을 제품 메시지로 재연**하므로 가장 먼저.
- **판정: 조건부 채택(adopt with changes).** C1·C2·H1·H2·H3를 설계에 반영하고 H4·H5의 상한을 §31 잠정값으로 등록한 뒤 RED guard를 다음 7개로 바꿔 착수하기를 권한다:
  `test_rework_reason_pointers_are_readable_by_a_bound_worker`, `test_verify_fail_inside_the_review_window_still_carries_rework_reasons`, `test_review_output_cannot_close_its_block_or_spoof_a_controller_marker`, `test_review_copy_is_content_addressed_and_written_before_the_fact`, `test_render_reconstructs_from_the_stored_render_file_when_the_copy_is_gone`, `test_rework_reasons_fit_the_claude_hook_channel_with_two_rejecting_reviewers`, `test_rework_reasons_never_change_the_decision`(원안 유지).
