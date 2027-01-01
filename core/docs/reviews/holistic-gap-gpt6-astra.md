# 설계 전체 공백 리뷰(프로덕트 관점) — GPT-6-astra (Codex CLI 0.164.0, reasoning medium)

대상: 정본 v2.6–v2.7 + 제안서 전부 + 기존 리뷰 + v1 PR·이슈 이력. 처분은 후속 통합 제안서.

**제품화에서 가장 큰 공백은 “상태를 복구할 수 있는가”와 “LLM이 올바른 작업을 계속할 수 있는가” 사이에 있습니다.** 결정론적 제어기는 상당히 구체적이지만, 컨텍스트 용량·provider 장애·측정 유효기간·지원 가능한 진단 자료를 하나의 실행 계약으로 묶는 부분이 부족합니다.

파일 수정·설치·테스트 실행은 하지 않았습니다. 아래는 실행으로 재현한 버그가 아니라 **설계의 공백과 `[추정]` 반례**입니다.

검토 중 `multi-host.md`가 r1로 갱신됐습니다. 최종 확인 당시 정본은 v2.6, `multi-work.md`는 r0였으므로, multi-host r1의 처분도 반영해 중복 지적을 제외했습니다. **R14 별도 제안서는 발견되지 않았습니다.** R14 비교는 사용자께서 명시한 “노드 스킬 결정적 주입”과 정본의 `skills[]`·`prompt_ref` 계약을 대상으로 합니다.

## 제품 관점의 신규 지적

### F01. high / 컨텍스트 용량 / 정본 §8.3·§14.2

**주장:** render 크기를 측정하지만, 너무 클 때 실행을 어떻게 바꾸는지 없다. handoff 16KiB는 전체 모델 입력의 상한이 아니다.

**근거:** [정본:304](docs/design/agent-flow-v2-design.md:304)는 출력 크기 기록만 요구한다. [307줄](docs/design/agent-flow-v2-design.md:307)의 16KiB는 handoff에만 적용되며, [상한 목록:530](docs/design/agent-flow-v2-design.md:530)에 입력·출력 토큰 예산은 없다. `[추정]` 큰 SPEC, 필수 스킬, tool schema가 합쳐져 host가 입력을 잘라도 ledger는 정상이다.

**제안:** 노드별 `context_policy`에 필수 블록·선택 블록·최대 입력·출력 예약량·도구 결과 예약량을 둔다. 필수 블록은 조용히 자르지 않는다. 초과하면 선택 자료를 결정적으로 제외하고, 필수분도 못 담으면 분해·더 큰 컨텍스트 모델 선택이 필요한 상태를 반환한다. tokenizer 식별자와 계산 결과는 제어기가 fact로 기록하고 `next()`는 그 fact만 읽는다. 순수 `render`·읽기 전용 `status`가 측정 때문에 ledger를 쓰지는 않는다.

**배치:** **1a** 크기·누락 없는 예산 계약, **1b** host별 실제 입력 관측.

### F02. high / compact·장기 작업 지속성 / 정본 §1·§8.3

**주장:** 종료 시 handoff만으로는 실행 중 압축·강제 종료 직전의 중요한 판단을 보존하지 못한다.

**근거:** [정본:50](docs/design/agent-flow-v2-design.md:50)는 대화 이력에 의존하지 않는 재진입을 선언하지만, [307줄](docs/design/agent-flow-v2-design.md:307)의 handoff 작성 시점은 worker 종료다. `[추정]` 한 attempt에서 “접근 A는 실패했고 B를 선택했다”는 판단만 대화에 남긴 뒤 compact되면, ledger의 criteria·evidence로는 이를 복원할 수 없다. 이는 기존에 처분한 **chain-next와 resume의 구분**과 다른, 동일 attempt 내부 공백이다.

**제안:** handoff를 종료 전용에서 **명시적 작업 경계의 advisory checkpoint**로 확장한다. `{invocation, attempt, spec_rev, plan_rev, sha, checkpoint_seq, decisions, next_action, refs}`를 결속하고, worker 제안은 untrusted로 수집한다. gate·승인 권한은 상속하지 않는다. checkpoint 없이 죽으면 `context_checkpoint_missing`을 표시하고 작업 상태를 재구성하게 한다. 임의 시점의 무손실 기억은 보장하지 않는다.

**배치:** **1a** 스키마·복구 의미, **1b** compact/세션 교체 주입·측정.

### F03. medium / 프롬프트 캐시·중복 읽기 / 정본 §8.3·§10.1

**주장:** 결정적 render라도 캐시 친화적인 render라는 보장은 없다.

**근거:** [정본:304](docs/design/agent-flow-v2-design.md:304), [357줄](docs/design/agent-flow-v2-design.md:357)은 구성요소만 정하고 순서·중복 제거·동적 필드 위치를 정하지 않는다. v1은 이미 반복 읽기를 줄인 [원장 #365:367](references/v1@b421c977/regression-ledger/ledger.md:367), [#401:433](references/v1@b421c977/regression-ledger/ledger.md:433)을 갖는다. `[추정]` 앞부분의 attempt·시각·evidence 한 줄 변경이 뒤의 긴 규칙·스킬 prefix 재사용을 방해할 수 있다.

**제안:** render 포맷에 안정 순서를 명시한다.

`프로토콜·역할 규칙 → 노드 필수 스킬 → 결속 SPEC/계획 → 현재 진행·evidence delta → 요청`

시각·nonce·실행 ID는 앞부분에 넣지 않는다. inline으로 제공한 본문을 다시 읽도록 지시하지 않는다. 다만 **캐시 적중을 보장한다고 쓰지 말고**, 실제 host 요청의 prefix·cache usage로 검증한다.

**배치:** **1a** 포맷·golden fixture, **1b** 캐시 효과 측정.

### F04. high / 프롬프트 버전·평가 무효화 / 정본 §10.6·§17

**주장:** 그래프에 연결된 prompt digest만으로는 실제 행동을 바꾸는 프롬프트 전체가 측정 식별자에 묶이지 않는다.

**근거:** [treatment 정의:441](docs/design/agent-flow-v2-design.md:441)는 graph prompts·skills를 포함하지만 공통 render 구현, entry skill, 주입 wrapper를 명시하지 않는다. 반면 [C-mid:576](docs/design/agent-flow-v2-design.md:576)는 entry skill·hook 집합을 별도로 treatment에 포함한다. `[추정]` entry의 확인 규칙이나 render 조립 순서만 변경하면 기존 T의 `default` 자격이 유지될 수 있다.

**제안:** 공통 `prompt_protocol_digest`를 정의해 entry·공통 템플릿·render 포맷 버전·주입 wrapper·구조화 출력 지시를 포함한다. 모델에 전달되는 바이트를 바꾸는 변경은 새 측정 대상으로 한다. golden render와 **정규화된 transcript의 행동 차이**를 별도로 평가한다. 바이너리 변경 전부를 무조건 재측정 대상으로 삼을 필요는 없다.

**배치:** **1a** digest·golden 계약, **1b** 행동 회귀, **이후** default 승격에 강제.

### F05. high / 모델 비결정성·측정 적용 범위 / 정본 §10.6·§11·§13

**주장:** `default`가 특정 모델·effort·host 조건에서 얻은 결과인지 제품에서 판별할 수 없다.

**근거:** [정본:441](docs/design/agent-flow-v2-design.md:441)의 T와 [eval 상태:442](docs/design/agent-flow-v2-design.md:442)는 실행 환경별 자격을 명시하지 않는다. provider CLI 변경은 [501줄](docs/design/agent-flow-v2-design.md:501)에서 관측만 한다. v1 [원장 #282:144](references/v1@b421c977/regression-ledger/ledger.md:144)는 배포 profile의 모델 고정을 금지한다. 따라서 “전부 같은 모델로 pin”은 적절한 해결이 아니다.

**제안:** T와 별도로 평가 적용 범위 `E={requested/observed model, effort, host/adapter, tool schema, context policy, task strata}`를 둔다. `eval_status(T,E)`로 자격을 표시하고, E 밖 실행은 허용하되 “이 환경에서는 미측정”으로 표시한다. 요청 모델과 관측 모델을 구분하고 관측 불가를 일치로 취급하지 않는다.

**배치:** **1a** 실행 provenance, **1b** 표시, **이후** 승격 판정.

### F06. high / provider 장애·재시도 / 정본 §4.2·§8·§14.1

**주장:** 프로세스 실패 복구와 모델 서비스 장애 복구가 충분히 분리돼 있지 않다.

**근거:** [정본:164](docs/design/agent-flow-v2-design.md:164)는 failed retry 상한을 두지만, [장애 행렬:510](docs/design/agent-flow-v2-design.md:510)에 rate limit·overload·인증 만료·부분 응답의 처분이 없다. v1의 실제 선례는 [원장 #318:307](references/v1@b421c977/regression-ledger/ledger.md:307), 그리고 timeout/auth/quota/unavailable에 따라 queued dispatch를 바꾸는 [guard:597](references/v1@b421c977/tests/test_reviewer_launch_policy.py:597)다.

**제안:** provider 결과를 `rate_limited|overloaded|auth_failed|model_unavailable|transport_unknown|response_incomplete|invalid_output|completed`로 정규화한다. 각 결과에 재시도 여부·대기·상한·attempt 소비·작업물 보존 규칙을 붙인다. 대기 시각은 제어기가 관측 fact로 기록하고 `next()`가 시계를 읽지 않게 한다. 부분 응답의 tool 효과는 재실행 전 관측하며, 모델 요청의 exactly-once는 보장하지 않는다. 각 재호출은 별도 비용 identity를 가진다.

**배치:** **1a** reviewer·공통 결과 계약, **이후 3단계** worker 적용.

### F07. high / 복구 루프·비용 상한 / 정본 §6·§9·§10.2

**주장:** “판독 불능 재시도 1회”와 “`continue`로 같은 invocation 재평가”의 결합에서 재호출 상한의 수명이 불명확하다.

**근거:** [review 계약:320](docs/design/agent-flow-v2-design.md:320)은 재시도 1회 뒤 `review_unavailable`, [해소 표:232](docs/design/agent-flow-v2-design.md:232)는 비소비 재실행을 허용한다. [graph fuel:367](docs/design/agent-flow-v2-design.md:367)은 invocation 수를 센다. `[추정]` 매 `continue`마다 1회를 새로 주면 같은 invocation에서 비용이 반복 발생하고, 영구 소진으로 구현하면 장애 해소 후 재개가 막힌다.

**제안:** `(invocation, reviewer slot, recovery generation)`별 제출 횟수를 ledger에서 계산한다. 단순 `continue`는 generation을 초기화하지 않는다. 자동 재시도 상한과 사용자 요청 재시도를 구분하고, 후자도 남은 비용·시간 한도 아래 기록한다. 정상적인 환경 복구는 collector round를 소비하지 않는다.

**배치:** **1a**.

### F08. medium / 구조화 출력·입력 검증 / 정본 §6·§10.5

**주장:** plan의 의미 검증과 JSON 수신 프로토콜이 분리돼 있지 않다.

**근거:** [정본:207](docs/design/agent-flow-v2-design.md:207)은 `plan submit <json>`만 정의한다. [§10.5:412](docs/design/agent-flow-v2-design.md:412)의 strict schema는 주로 composition이다. plan의 중복 JSON key·크기·깊이·unknown field·부분 JSON·재전송 처리 계약은 명시되지 않는다. v1은 미지원 키와 decoding 오류를 실패로 처리하는 [원장 #206:297](references/v1@b421c977/regression-ledger/ledger.md:297)을 갖는다.

**제안:** 버전 있는 닫힌 plan schema와 입력 한도를 정의한다. JSON 문법 오류와 의미적 plan rejection을 구분하고, 오류 출력에 field path·expected type을 제공한다. 자동 prose 추출·LLM 수리로 조용히 접수하지 않는다. 이미 성공한 동일 제출의 재전송과 새로운 무변경 계획 제출도 구분한다.

reviewer는 기존 다중 verdict 거부 계약을 유지한다. JSON으로 바꾸는 것 자체가 개선이라는 가정은 하지 않는다.

**배치:** **1a**.

### F09. high / 비밀정보·간접 모델 호출 / 정본 §9·§13·§16.2

**주장:** `exec`에서 닫은 읽기·유출·비용 우회가 **verify의 프로젝트 테스트**에서는 남는다.

**근거:** 기존 composition 리뷰 E5/E6는 `exec`의 네트워크·읽기를 제한해 처분됐다([처분표:626](docs/design/proposals/composition-graph.md:626)). 그러나 [정본:320](docs/design/agent-flow-v2-design.md:320)의 verify profile은 `/` read를 상속하고, [503줄](docs/design/agent-flow-v2-design.md:503)은 네트워크 기본 `inherit`다. [560줄](docs/design/agent-flow-v2-design.md:560)은 모델 호출 kind가 둘뿐이라는 전제로 회계 커버리지를 설명한다.

**새 반례 `[추정]`:** 테스트가 사용자 파일을 읽어 로그에 출력하거나, 접근 가능한 인증 자료로 모델 API를 호출한다. tree/security digest는 그대로이며 `exec` 제한도 적용되지 않는다.

**제안:** provisioning과 테스트 실행의 권한을 분리한다. 테스트 실행은 checkout·명시 데이터·toolchain·scratch만 읽고, 네트워크 테스트는 profile에 별도 capability로 선언한다. 모델 통합 테스트는 명시된 계측 경로를 쓰거나 비용 완전성에서 제외 사실을 표시한다. 1a에서 강제할 수 없는 범위는 I4 보장에서 제외해 명시한다. 명령별 write-target 표는 추가하지 않는다.

**배치:** **1a** verify 경계·canary guard, **이후** 네트워크 통합 테스트 지원.

### F10. high / redaction·상태 무결성 / 정본 §5·§9·§12

**주장:** SPEC 내용을 마스킹하면서 같은 내용을 delta 계산·digest·render의 정본으로 쓰는 순서가 정의되지 않았다.

**근거:** [정본:318](docs/design/agent-flow-v2-design.md:318)은 requirement 원문으로 항목 집합과 delta digest를 계산한다. [492줄](docs/design/agent-flow-v2-design.md:492)은 그 문자열을 redaction 대상으로 추가했다.

**새 반례 `[추정]`:** artifact의 토큰을 ledger에서는 `[REDACTED]`로 저장하면 다음 관측에서 같은 artifact가 계속 다른 것으로 보일 수 있다. 원문을 먼저 저장하면 비밀이 append-only ledger에 남고, 두 값을 같은 마스킹 문자열로 바꾸면 구별 정보가 사라진다.

**제안:** canonical 상태와 공개 projection의 변환 순서를 명시한다. 상태에 들어갈 비밀은 값 대신 secret reference를 쓰고, 탐지된 원문 비밀은 append 전에 수정 요청한다. redaction된 출력으로 canonical digest를 재계산하지 않는다. 마스킹 여부·버전을 기록하고 SPEC→관측→render→export 왕복 fixture를 둔다.

**배치:** **1a**.

### F11. medium / 장기 drift·도구 루프 / 정본 §10.2·§14.2

**주장:** 그래프 루프 상한은 한 `agent_step` 안의 무한 탐색·반복 도구 호출을 제한하지 않는다.

**근거:** [정본:366](docs/design/agent-flow-v2-design.md:366)의 attempt 상한과 [367줄](docs/design/agent-flow-v2-design.md:367)의 fuel은 노드 바깥 제어다. `[추정]` 같은 파일을 반복해서 읽고 같은 테스트를 계속 실행해도 invocation·attempt 수는 증가하지 않는다. wall timeout까지는 목표 이탈을 구분할 신호가 없다.

**제안:** 제어기가 spawn한 worker에 `max_turns_per_attempt`, 출력·도구 결과 크기, 전체 실행시간을 적용한다. `last_tool_event`와 `last_valid_evidence`를 별도로 표시한다. 무진척 판단은 우선 진단 지표로 두고, 의미를 추측해 자동 완료·실패시키지 않는다. host 세션에서는 강제 가능 범위를 명시한다.

**배치:** **1a** 계약·진단, **이후 3단계** worker 강제.

### F12. medium / 사람 대기·시간 예산 / 정본 §10.1·§14.2

**주장:** 승인 timeout을 없앤 결정이 run wall-time 상한과 어떻게 공존하는지 없다.

**근거:** [approval:346](docs/design/agent-flow-v2-design.md:346)은 timeout 없음으로 확정됐지만 [530줄](docs/design/agent-flow-v2-design.md:530)은 run wall-time 초과를 차단한다. `[추정]` 금요일 승인 대기→월요일 승인에서 작업시간 예산까지 소진된 것으로 처리될 수 있다. 승인 timeout 재도입을 요구하는 지적이 아니다.

**제안:** `elapsed_wall`, `active_execution`, `human_wait`, `provider_wait`를 분리한다. 실행시간 한도에 어느 구간을 산입하는지 pin한다. 사람 대기는 자동 승인·자동 abort를 만들지 않으며, 재개 시 대상 artifact 신선도만 다시 확인한다.

**배치:** **1a** 시간 의미, **이후 5단계** approval 적용.

### F13. medium / 팀 지원·재현 가능한 진단 / 정본 §12·§16.1

**주장:** export가 있다는 것과 동료가 실패 원인을 재현할 수 있다는 것은 다르다.

**근거:** [정본:554](docs/design/agent-flow-v2-design.md:554)는 ledger·evidence·cost·diff, [410줄](docs/design/agent-flow-v2-design.md:410)은 graph·trace를 export한다. 필요한 bundle closure·render 식별자·실제 provider 결과 상태·누락 자료 목록의 완결성 계약은 없다. multi-host r1은 [35줄](docs/design/proposals/multi-host.md:35)에서 기본 redaction을 추가했다.

**제안:** support export에 버전 있는 manifest를 둔다. 최소 항목은 kit/bundle/profile/policy digest, 실패 invocation, 정규화된 provider 결과, render manifest, 재현용 fact fixture, 누락 목록이다. **판정 replay 가능**과 **LLM 행동 재현 가능**을 구분한다. redaction 사본은 원본 ledger hash-chain 검증을 통과한다고 표시하지 않는다. transcript 원문은 계속 opt-in으로 둔다.

**배치:** **1b**.

### F14. medium / 관측성·사용자 경험 / 정본 §12

**주장:** 차단 발생 횟수를 `false block`이라고 부르면 제품 개선 판단을 오도한다.

**근거:** [정본:491](docs/design/agent-flow-v2-design.md:491)은 false block을 “차단 사유별 발생 수·7일 재발”로 설명한다. 정상적으로 위험을 막은 차단도 같은 수치에 들어간다. [에픽:49](docs/epic/origin-agent-flow-468.md:49)은 실제 사용자 차단 보고도 payload 없이 원인을 확정하지 말라고 한다.

**제안:** 자동 집계는 `block_count`, `blocked_duration`, `recovery_count`로 이름을 바꾼다. `false_block`은 사후 판정 출처가 있을 때만 `true|false`, 나머지는 `unknown`으로 둔다. 진행 화면에는 현재 노드 외에 마지막 활동·마지막 유효 증거·대기 주체·사용자가 해야 할 다음 행동을 표시한다.

**배치:** **1a** 명칭·필드, **1b** 집계·지원 UX.

### F15. high / 모델 fallback·deprecation / 정본 §8·§13·§15

**주장:** kit은 그대로인데 모델이 사라지거나 provider가 기본 모델을 바꾸는 상황의 제품 경로가 없다.

**근거:** [정본:501](docs/design/agent-flow-v2-design.md:501)은 provider CLI 경로·버전·digest 관측을 정의하지만 모델 선택·fallback 전이는 정의하지 않는다. [536줄](docs/design/agent-flow-v2-design.md:536)의 bundle 보존은 원격 모델의 지속 가용성을 보장하지 못한다. v1 이슈 #418은 모델 교체 시 스킬 은퇴 평가를 별도 문제로 다룬다.

**제안:** 1a 기본은 **silent fallback 없음**으로 명시한다. `model_unavailable`에는 작업물을 보존하고 가능한 재개 경로를 제시한다. 이후 fallback을 제공한다면 시작 시 pin한 후보 순서·허용 역할·가격/컨텍스트 제한 아래에서만 선택하고, 선택은 fact로 남긴다. 다른 모델의 reviewer 호출을 기존 실패 호출의 재개로 위장하지 않는다. 실행 도중 모델 변경은 F05의 평가 적용 범위를 벗어난 것으로 표시한다.

**배치:** **1a** 실패 의미·표시, **이후** 명시적 fallback·모델 교체 절차.

## compact·컨텍스트 전략 권고

**파일 기반 보존은 유지하는 것이 맞습니다. 다만 “보존한 파일을 매번 전부 읽기”를 복구 전략으로 삼으면 안 됩니다.** 저장은 지속성을 주고, 읽기는 입력 비용을 발생시킵니다. 이 둘을 분리해야 합니다.

현 설계의 좋은 선택은 ledger를 상태 정본으로 둔 것, render를 재구성 가능하게 만든 것, handoff의 검증·권한 비상속, reviewer 비주입입니다. 부족한 것은 **언제 무엇을 얼마만큼 전달하고, 실제로 전달됐는지 어떻게 확인하는가**입니다.

권고 구조는 다음과 같습니다.

| 층 | 내용 | 전달 방식 |
|---|---|---|
| 권위 있는 상태 | SPEC/plan revision, scope, gate, 유효 evidence | ledger에서 결정적으로 재구성 |
| 안정적인 필수 지침 | 노드 스킬·역할 규칙·출력 프로토콜 | 안정 prefix, digest로 중복 식별 |
| 재개 카드 | 현재 목표, 남은 criteria, 최근 결정, 다음 행동 | compact/세션 교체 뒤 재주입 |
| 상세 작업 자료 | 긴 SPEC, 탐색 결과, 로그, 코드 근거 | 내용 digest와 위치를 제공하고 필요 부분만 읽기 |

**R14의 결정적 스킬 주입은 “어떤 스킬을 받는가”를 해결합니다.** 해당 본문이 컨텍스트에 들어갔는지, 압축 뒤 남았는지, 모델이 준수했는지까지 해결하지는 않습니다. `selected → rendered → delivered → behavior`를 서로 다른 측정 단계로 둬야 합니다.

handoff 16KiB는 방어적 최대값으로 유지하되 매번 채울 목표로 삼지 않는 편이 좋습니다. 8개 evidence reference 제한도 요약의 직접 참조 수로 두고, 전체 목록은 content-addressed manifest 하나로 접근하게 할 수 있습니다. 중요 내용을 조용히 잘라내지는 않아야 합니다.

또한 **PreCompact를 유일한 복구 채널로 삼지 마십시오.** multi-host r1은 이미 PreCompact 주입을 미검증으로 내리고 SessionStart의 compact 경로를 우선하도록 정정했습니다([48줄](docs/design/proposals/multi-host.md:48)). 이는 새 지적이 아니라 반영해야 할 기존 처분입니다.

측정은 다음처럼 분리하는 것이 적절합니다.

| 실험 | 비교 | 판정 대상 |
|---|---|---|
| 전달 방식 | 전체 MD 재읽기 / 최소 render / render+선택 읽기 | 누락·재탐색·비캐시 입력·성공당 비용 |
| checkpoint | 종료 시만 / 작업 경계에서도 | compact·kill 뒤 결정 보존·중복 작업 |
| 캐시 배치 | 기존 순서 / 안정 prefix | 실제 cached input·첫 응답 지연 |
| 복구 사건 | 무압축 / 실제 compact / 새 세션 / 강제 종료 | 각각 별도 복구 성공률 |

실험 과제에는 **이미 거절한 접근, negative requirement, 미커밋 변경, 최신 SPEC delta, 다음 검증 명령**을 심어야 합니다. 단순히 “현재 phase를 맞히는가”로는 기억 복구를 측정할 수 없습니다.

기록할 핵심 지표는 다음입니다.

- criteria 누락·금지 요구 위반·이미 거절한 접근 재시도.
- 재개 후 첫 유효 작업까지의 시간·도구 호출 수.
- 동일 자료 재읽기 바이트·render 토큰·실제 입력 토큰·cache usage.
- 성공률·거짓 완료·성공 작업당 총비용.
- compact 미발생·hook 미전달·조건 미도달은 실패와 구분한 `unreached/unobserved`.

**채택 조건은 품질 비열등을 먼저, 비용·지연 개선을 다음으로** 둡니다. margin·표본·중단 규칙은 pilot 뒤 사전등록하고, host/model별로 나눠 보고해야 합니다. 강제 세션 종료 실험을 compact 실험의 대용으로 취급하지 마십시오.

## v1 반복 실패 패턴 → v2 미방어 목록

기존 결함의 재발 단정이 아니라, 같은 실패 유형이 새 실행 경로에 남는 지점입니다.

| v1 근거 | 반복 패턴 | v2에 남는 경로 |
|---|---|---|
| PR #258·#365·#401, 이슈 #346 | 스킬 전달·재탐색 때문에 입력 비용 증가 | render 전체 예산·중복 제거·prefix 계약 부재 — F01·F03 |
| PR #386, 에픽의 compaction 계측 공백 | 계획의 결정·맥락이 다음 작업에서 사라짐 | 동일 attempt 내부의 종료 전 checkpoint 부재 — F02 |
| PR #389 | 템플릿 문구가 정상 모델 출력을 판독 불능으로 만듦 | 템플릿/entry 변경의 측정 무효화·golden 행동 평가 미연결 — F04 |
| 이슈 #308 → PR #318 | 본문의 숫자·오류를 provider 장애로 오분류 | 새 worker까지 포함하는 공통 오류·재시도 계약 부재 — F06 |
| PR #178·#406 | 상한의 계산 단위를 잘못 잡아 과소·과다 반복 | 같은 invocation 안의 복구 호출·도구 루프 — F07·F11 |
| PR #260·#358·#380, 이슈 #418 | 비용·모델·평가 입력이 달라져도 결과 재사용 | T와 실행 환경 E의 자격 분리 부족 — F05·F15 |
| PR #206·#300·#324·#325 | permissive decoding·알 수 없는 키가 조용히 해석됨 | `plan submit`의 구체적인 wire schema 공백 — F08 |
| PR #333·#344·#362 | 프로젝트 내용·환경이 신뢰 경계를 넘어감 | verify 테스트의 광범위한 읽기·네트워크 — F09 |
| PR #381·#383·#388 | 보관 자료에 경로·비밀이 잔류 | canonical SPEC redaction과 지원 export의 재현성 충돌 — F10·F13 |

이 중 #418은 **열린 평가 설계 이슈**이고, 이를 이미 구현된 방어로 계산하지 않았습니다. 마찬가지로 PR 인덱스의 `MERGED`와 기준 커밋 포함 여부를 구분했습니다.

## 우선순위 상위 15개

| 순위 | ID | severity | 먼저 고정할 계약 | 배치 |
|---:|---|---|---|---|
| 1 | F09 | high | verify의 읽기·네트워크·간접 모델 호출 경계 | 1a |
| 2 | F10 | high | canonical 상태와 redaction의 순서 | 1a |
| 3 | F01 | high | 컨텍스트 예산·초과 시 행동 | 1a → 1b |
| 4 | F02 | high | 종료 전 checkpoint·재개 의미 | 1a → 1b |
| 5 | F06 | high | provider 오류 분류·재시도·부분 효과 | 1a → 3단계 |
| 6 | F07 | high | 복구 재호출 상한의 영속 범위 | 1a |
| 7 | F04 | high | 실제 프롬프트 전체의 측정 식별자 | 1a → 1b |
| 8 | F05 | high | 모델·host별 평가 적용 범위 | 1a → 이후 |
| 9 | F15 | high | silent fallback 금지·모델 종료 대응 | 1a → 이후 |
| 10 | F08 | medium | plan 수신 schema·오류·재전송 | 1a |
| 11 | F11 | medium | attempt 내부 turn·도구 실행 한도 | 1a → 3단계 |
| 12 | F13 | medium | redaction된 support bundle의 재현 계약 | 1b |
| 13 | F03 | medium | 안정 prefix·중복 읽기 제거 | 1a → 1b |
| 14 | F12 | medium | 실행시간과 사람·provider 대기시간 분리 | 1a → 5단계 |
| 15 | F14 | medium | 차단 횟수와 false block 판정 분리 | 1a → 1b |

## 프롬프트

```text
너는 agentFlow v2 설계 전체를 **프로덕트 관점에서** 보는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

## 맥락
agentFlow는 Claude Code·Codex·OMP·Pi 등 host 에이전트 위에서 동작하는 결정론적 워크플로 하네스다(Rust 단일 바이너리 `af`, ledger 기반 제어기, 조립형 composition graph). 사용자는 회사 동료들과 쓸 **실제 프로덕트**로 만들려 한다. 지금까지 결정 지점마다 부분 리뷰를 했다 — 이번은 전체를 한 번에 보는 공백 리뷰다.

## 읽을 것
- 정본 docs/design/agent-flow-v2-design.md(최신), docs/design/proposals/*.md 전부, AGENTS.md, docs/regression-ledger/v2-mapping.md.
- **이미 한 리뷰** docs/reviews/*.md 전부 — 이미 지적·처분된 내용은 반복하지 마라. 같은 주제라도 새 반례·새 근거가 있을 때만.
- v1 이력: references/v1@b421c977/pull-requests.md(PR 368건), references/v1@b421c977/issues.md(104건), references/v1@b421c977/regression-ledger/ledger.md, docs/epic/origin-agent-flow-468.md(부록 A·B 포함). 읽기 전용, 실행·import 금지.

## 사용자가 명시한 질문
1. **안정성**, **확장성**, **결정론적 워크플로** 외에, LLM을 쓰는 하네스 기준으로 무엇이 더 추가돼야 하는가.
2. **compact(컨텍스트 압축)**: v1에서는 압축되면 작업 내용이 날아가서 phase마다 MD 파일을 계속 넘기게 했다. 파일 기반으로 저장해 놓고 읽게 하는 것이 매번 컨텍스트를 소비하는 면에서 맞는가? v2의 `render(ledger, node)`·handoff 16KiB·SessionStart/PreCompact 재주입·R14 노드 스킬 결정적 주입과 비교해 최선의 전략은? 측정 가능한 형태로.
3. v1에서 PR·이슈로 반복된 실패 패턴 중 v2 설계가 아직 막지 못하는 것.

## 반드시 검토할 LLM 하네스 축(근거가 있을 때만 지적)
- 프롬프트 캐시 친화 구조(render 출력의 안정 prefix 순서, 스킬·SPEC·규칙 배치), 노드별 컨텍스트·토큰 예산과 초과 시 동작, render 크기 측정의 결정 연결.
- 모델·provider 장애: rate limit·overload·timeout·부분 응답, 재시도 정책과 멱등성, 모델 fallback이 결정성·측정(#409)·비용에 주는 영향, 모델 deprecation.
- 프롬프트·render 템플릿·entry skill의 버전 pin과 회귀 평가(골든 시나리오, transcript diff), 템플릿 변경이 측정 결과를 무효화하는 규칙.
- 구조화 출력 검증(plan submit JSON, reviewer verdict 스키마), 판독 불능 처리.
- 저장소 내용·이슈 본문·도구 출력을 통한 프롬프트 주입, 비밀정보가 프롬프트·transcript로 새는 경로.
- 장기 작업 drift(목표 이탈·거짓 완료·과잉 범위), 무한 도구 루프·turn 상한, human-in-the-loop 지연.
- 관측성: 프롬프트/응답 추적(redaction), 실패 원인 분류, 사용자에게 보이는 진행 상황.
- 비결정성 관리: 같은 입력에서 다른 결과가 나올 때 제품이 보장하는 것과 보장하지 않는 것의 경계.
- 동료 팀 운영: 업그레이드 롤아웃, 설정 drift, 지원·디버깅(버그 리포트에 첨부할 번들), 문서·온보딩.

## 출력 (한국어, 마크다운)
- 지적마다 `severity(critical|high|medium|low) / 축 / 위치(정본 § 또는 제안서) / 주장 / 근거(파일:줄·v1 PR/이슈 번호) / 제안(구체적, 정본에 옮길 수 있는 수준) / 1a·1b·이후 배치`. 추정은 `[추정]`.
- 별도 절: "compact·컨텍스트 전략 권고"(현 설계 평가 + 측정 계획).
- 별도 절: "v1 반복 실패 패턴 → v2 미방어 목록".
- 마지막: 우선순위 상위 15개 표.
근거 없는 일반론·체크리스트식 나열 금지. 이미 처분된 지적 반복 금지.
```
