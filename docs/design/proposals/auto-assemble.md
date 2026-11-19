# `/agent-flow` 자동 조립: 말하면 흐름이 조립된다 (설계, 2026-11-18)

상태: **제안 r2 + 1단계 구현**(브랜치 `claude/agent-flow-auto-assemble`). 병합·PR은 사용자 승인 뒤다. 측정은 하지 않았다(모델 0회). 형제 문서는 `work-type-router.md`(라우팅 표·`--route`·성질 P), `FIX-PLAN-149.md`(브랜치 `claude/fix-149-plan`, §13–§15의 `judge_inputs` start 거부)다.

## 0. 요구와 원칙

- 사용자 요구(2026-11-18 요지): "`af start --composition <흐름> --profile <스택>`, 흐름 id, 기본 흐름 없음, `af composition list --routing` — 너무 불편하다. pstack poteto-mode처럼 `/agent-flow`를 부르고 말하면 안에서 조립되게 해 달라."
- 목표: 사용자는 `/agent-flow`를 부르고 하고 싶은 일을 말한다. 에이전트가 명세(C0) → 스택 확인 → 흐름 선택과 route 기록 → `af start` → `af continue`까지 조립한다. 사용자는 명령·composition id·profile 이름을 몰라도 된다. 사용자에게 묻는 것은 사용자만 정할 수 있는 결정뿐이고, 질문마다 추천 답이 붙는다.
- poteto-mode(cursor/plugins `pstack/skills/poteto-mode/SKILL.md`, 2026-11-18 원문 확인)에서 가져오는 것: 한 번 호출로 과제를 playbook 하나에 맞추고 그 단계를 그대로 따른다. 되돌릴 수 있는 일은 묻지 않고 진행하고, 되돌릴 수 없는 일만 멈춰 묻는다. 에이전트가 직접 돌려 볼 수 있는 확인을 사용자에게 넘기지 않는다. 가져오지 **않는** 것: playbook 선택을 에이전트 판단만으로 끝내는 부분. agentFlow에서는 선택이 `route.recorded`(권고)로 남고, 선택이 맞았는지는 고른 그래프의 gate가 드러낸다(라우터 성질 P).
- 지키는 원칙: (1) 전이는 fact로(에이전트 진술은 증거가 아니다). (2) 측정 없이 기본값 없음 — 흐름을 에이전트가 고르는 것은 기본값 설정이 아니라 run마다 `route.recorded`를 남기는 라우팅이다(`routing.yaml` 머리말, `work-type-router.md` §3.4·§4). `enabled.json`의 `default: null`은 그대로다. (3) 사용자에게 명령을 치게 하지 않는다(SKILL 규칙 10). (4) 팀 pin이 이긴다(`route_conflicts_team_pin`, `composition_conflicts_team_pin`). (5) opt-in 흐름은 기본값·라우팅 표·팀 pin이 되지 않는다(`start.rs` `OPT_IN` 주석).

## 1. 현황: 지금 사용자가 알아야 하는 것과 이미 있는 재료 (main `4543c89`)

| 지금 사용자가 직접 알아야 하는 것 | 위치 | 이미 자동화 가능한 재료 |
|---|---|---|
| `af start --composition <id>` 명령과 흐름 id(기본 흐름 없음, 없으면 `composition_required`) | `start.rs:465–551`, `enabled.json` | 라우팅 표 `af composition list --routing`(kit 내장 4개, `use_when`·`gate`·`wrong_choice`), `--route <route.json>`(`routing.rs:96–225`): 에이전트 선택을 검사·기록(`selected_by: agent`) |
| SKILL C0가 마지막에 `af start --composition <id> --spec`만 안내 — 어떤 id인지, route를 쓰는지 말하지 않는다 | `assets/skills/agent-flow/SKILL.md` C0 | 위 표와 `--route`가 이미 있다. 스킬만 이를 쓰지 않는다 |
| route 파일 형식 `{schema, choice, considered[≤4], reason ≤512 B, supersedes}`와 `--route`가 `--composition`을 대신하지 않는다는 규칙 | `routing.yaml` 머리말, `routing.rs` `read`·`bind` | start가 형식·표·choice 일치·팀 pin·supersedes·비밀 검사를 모두 하고, 거부는 rc 2·쓰기 0 |
| `--profile <id>[:<root>]` | `start.rs:722–895` `select` | 탐지가 exact면 start가 스스로 고른다(`selected_by: auto`). 모호하면 `ambiguous_stacks` 거부 + `candidates`. `af stack detect --json`, `af stack confirm --from-detect --select <profile>[:<root>]`(C11) |
| opt-in 흐름(`parallel@1`·`orchestrate@1`)은 `--composition <id>@1 --managed`로만, 라우팅 표에 없다(`route_not_in_table`) | `start.rs:455–463`, `3002–3010` | 없음(의도: 측정 전 opt-in) |
| 팀 pin이 있으면 다른 흐름은 거부 — pin 값은 메시지 문장에만 있다 | `routing.rs:205–215`, `start.rs:2970–2998` | 거부 자체는 결정적. **기계 판독 필드 없음**(K1) |
| `--managed`·`--model worker=` | `start.rs:1372–1430` | 없어도 시작된다(host 세션 기본) |
| #149 이후: npm 계열 gate가 있는 stack은 `judge_inputs` 선언 없으면 start 거부(후보 제안 포함) | `FIX-PLAN-149.md` §13.8·§13.9·§14 | 미구현. 거부 메시지의 후보 제안이 예정됨(K3) |

정리: **결정적 재료는 거의 다 있다.** 빠진 것은 (i) 스킬이 이 재료를 쓰는 절차, (ii) 거부를 사용자 질문 하나(또는 질문 없는 재시도)로 바꿀 수 있는 기계 판독 필드다.

## 2. 설계안 비교

r2(2026-11-18, 조정 세션 근거 반영): 외부 벤치마크(플러그인 5종 vs 순정: 통과율 같고 비용 +8%~+397%, 스킬 다수 로드 시 시작 컨텍스트 23.8K→52.8K)와 우리 측정(Stage P·C·C v2: agentFlow on 비용 1.5–2.8배·성공률 동등, skill-compaction-20261108)이 같은 방향이므로 **진입 스킬 본문을 늘리지 않고, 결정적 단계는 제어기로 옮기는 안을 먼저 본다.** r1의 추천((c) 스킬 표 + 거부 필드)은 아래 (c)로 남기고 (d)로 대체한다.

| | (a) 스킬 문서만 | (b) 단일 동사 `af go "<요청>"` | (c) r1: 스킬 거부 표 + 거부 필드 | **(d) r2: 제어기 플래그·안내 필드 (추천)** |
|---|---|---|---|---|
| 모양 | C0에 route.json 형식·거부별 대응을 쓴다 | 제어기가 요청문에서 유형 판정·stack·start를 한 번에 | (a) + `team_pin`·`select_options` 필드 | `af start --flow <id>@<v> --reason "<why>"`(제어기가 route를 만든다), `af composition list --routing --brief`(한 줄 표), 거부 보고의 일반 안내 필드 `ask{question, options, recommended, then}`·`next_command`. 스킬은 "거부에 `ask`가 있으면 그 질문 하나, `next_command`가 있으면 그것" 한 규칙 |
| 전이는 fact로 | 지킨다 | 제어기는 모델이 없어 유형을 결정적으로 판정할 수 없다(모델 호출=진술, 키워드 규칙=근거 없는 기본값) | 지킨다 | 지킨다(흐름 판단만 에이전트, 기록은 권고 `route.recorded`) |
| 측정 없이 기본값 없음 | 지킨다 | 판정 불가 시 흐름이 사실상 기본값 | 지킨다 | 지킨다. `ask.recommended`는 질문의 추천 답이지 자동 적용이 아니다 |
| 사용자 명령 0 | 예 | 예 | 예 | 예 |
| 팀 pin | 문장 해석 | 제어기 | 필드 + 스킬 표 | 필드 + `next_command`(pin으로 바꾼 같은 start) |
| 거부 → 질문 | 문장 해석 | 제어기 | 스킬의 코드별 표 | 제어기가 거부마다 `ask`/`next_command`를 낸다. #149 `judge_inputs` 거부도 같은 필드로 붙는다(스킬 변경 0) |
| 스킬 본문 | 증가(약 +2 KB 추정) | 감소 | 증가(약 +2 KB 추정) | **8,239 B 이하 유지(시험으로 고정)** |
| 계약 변경 면적 | 0 | 새 동사·스키마 전부 | 거부 키 2개 | start 플래그 2개, list 플래그 1개, 거부 키 4개(`team_pin`·`select_options`·`ask`·`next_command`). 기존 `--composition`·`--route` 불변 |

**추천 (d).** route 형식·거부별 대응·스택 확인 명령 조립은 결정적이므로 제어기가 한다. 에이전트에게 남는 것은 흐름 하나와 이유 한 줄을 고르는 판단, 그리고 제어기가 건넨 질문을 사용자에게 옮기는 일이다. (b)를 고르지 않는 이유는 그대로다: 유형 판단에는 모델이 필요하고, 그것은 제어기가 할 일이 아니다.

### 2.1 읽는 바이트 (전/후)

| 항목 | 전(main `4543c89`) | 후(r2, 이 브랜치) |
|---|---|---|
| 진입 스킬 `SKILL.md` 전체 | 8,239 B | **8,197 B**(r5; r4 8,199 B, r3 8,217 B, r2 8,156 B, −42 B; ≤ 8,239 B를 시험으로 고정) |
| 그중 규칙 부분(`<!-- rules end -->` 앞, 압축 뒤 다시 붙는 부분) | 7,297 B | **8,000 B(+703 B, r5; r4 7,870 B, r3 7,846 B, r2 7,718 B)** — C0 증가분을 규칙 1–4·9, C2·C4·C6·C7·C9–C11 문장 압축과 frontmatter·Reference 축소로 상쇄했지만 규칙 부분만 보면 늘었다 |
| 그중 C0 | 1,313 B | **2,485 B(+1,172 B, r5; r4 2,270 B, r3 2,246 B, r2 2,118 B)**: 흐름 고르기, `--flow`, 거부 `ask`·`next_command` 일반 규칙, 시작 뒤 계속 |
| 흐름 선택에 읽는 표 | `af composition list --routing` 3,158 B(주석 포함 전체; 지금 스킬은 이를 읽으라고 하지 않는다) | **`--routing --brief` 348 B**(4줄) |
| 매 run 에이전트가 읽어야 하는 텍스트 합(스킬 + 표) | 지금 스킬만: 8,239 B(흐름은 사용자가 고른다). 같은 일을 표 전체로 하면 11,397 B | **8,545 B**(r5; r4 8,547 B, r3 8,565 B, r2 8,504 B): 지금보다 +306 B, 표 전체 안보다 −2,852 B. 거부 시에만 보고 JSON에 `ask`·`retry`·`team_pin`·`select_options`가 더해진다(각 수백 B, run당 0–2회) |
| route 형식·거부별 대응 지침 | (해당 없음 — 지금은 사용자가 흐름을 고른다) | 0 B(제어기 보고에 들어 있다) |

## 3. 1단계 범위 (r2)

### 3.1 스킬(SKILL.md) C0

1. `af status`. 설치가 없다고 보고되면(규칙 4) 설치 여부를 한 번 묻는다. run이 있으면 C1–C11.
2. 사용자만 정할 결정만 묻는다(기존 C0 라운드 규칙 그대로).
3. `af composition list --routing --brief`에서 흐름 하나를 고른다. 사용자에게 흐름 id·profile을 묻지 않는다. `parallel`·`orchestrate`는 사용자가 이름을 말할 때만, managed(유료) worker에 대해 한 번 묻는다(3.3).
4. 명세와 **고른 흐름·이유 한 줄**을 함께 보여 주고 확인 한 번(D2).
5. `af start --flow <id>@<v> --reason "<자기 말, 비밀 금지>" --spec .agent-flow/spec.md`. `--profile`·`--managed`·`--model`은 사용자가 말했을 때만.
6. 거부: `ask`가 있으면 그 질문 하나를 추천 답과 함께 묻고, 답으로 `then`을 실행한 뒤 같은 start를 다시. `next_command`가 있으면 이유를 알리고 실행. 그 밖은 메시지를 읽는다.
7. 시작되면 처음 요청이 그 run을 계속하라는 요청이다(`af continue`, 사람 결정이 필요한 멈춤에서만 묻는다).

### 3.2 제어기 계약 변경

- **F1** `af start --flow <id>@<v> --reason <text>`: 둘은 함께만, `--composition`·`--route`와 배타(위반은 usage rc 2). 제어기가 `{schema: 1, choice: <flow>, considered: [], reason: <text>, supersedes: null}`을 메모리에서 만들어 기존 `--composition <flow> --route` 경로와 **같은 검사·같은 거부 코드**로 처리한다(`route_invalid`·`route_not_in_table`·`route_conflicts_team_pin`·비밀 검사, `selected_by: agent`, `route.recorded`). 재선택(`supersedes`)은 기존 `--route`로만.
- **F2** `af composition list --routing --brief`: 표 순서대로 `<id>\t<ends_in>\t<use_when>` 한 줄씩, 쓰기 0. `--routing` 출력은 바이트 불변.
- **K1** `route_conflicts_team_pin`·`composition_conflicts_team_pin` 거부에 `team_pin: {label, routable}`(`label` = `routing::pin_label`, `routable` = 표의 id인가). `--flow`로 시작했고 `routable`이면 `next_command`: flow만 pin으로 바꾼 같은 `af start …`(POSIX 인용).
- **K2** `ambiguous_stacks` 거부에 `select_options: ["<profile>:<root>", …]`(모호 후보, 후보 순서)와 `ask: {question, options: select_options, recommended: <신호가 가장 많은 후보, 동률은 앞>, then: "af stack confirm --from-detect --select <answer>"}`.
- **F4** `dirty_leader` 거부: 더러운 경로가 정확히 하나이고 그것이 `--spec` 파일이면(양쪽 canonicalize 비교) `next_command` = 같은 start + `--allow-dirty`. 그 밖의 더러움에는 없다. 이유: 설치가 `.agent-flow/spec.md`를 추적 대상으로 남기므로(`af-install/src/exclude.rs` `!/.agent-flow/spec.md`) C0이 쓴 명세가 leader를 더럽히고, 지금까지의 C0 안내(`--spec .agent-flow/spec.md`)는 항상 `dirty_leader`로 거부됐다(기존 결함, 이번 시험에서 발견). "명세만 더럽다"는 판단은 제어기가 한다(에이전트가 안전 검사 우회를 스스로 판단하지 않는다).
- **F5** `next_command`는 `--reason`이 비밀 모양이면 내지 않는다(거부 출력은 genesis 비밀 검사보다 먼저다).
- **K3 (예약, #149에서 구현)** `judge_inputs` 선언 누락 거부도 같은 `ask` 모양을 낸다: `options`/`recommended` = base 트리 후보(비신뢰 제안), `then` = #149가 정할 선언 동사(C11 모양, `--dry-run` 미리보기 가능, 결정 D5). 스킬은 바꾸지 않는다 — 이것이 일반 안내 필드를 둔 이유다.

거부는 run 전이므로 Decision·원장·bundle은 바뀌지 않는다(INV-9 대상 아님). `ask`·`next_command`는 제안이다. 실행 여부는 에이전트·사용자가 정하고, 실행된 명령은 다시 제어기 검사를 거친다.

### 3.3 opt-in 흐름과 managed·모델

- opt-in(`parallel@1`·`orchestrate@1`)은 자동 선택 대상이 아니다(라우팅 표 밖 → `--flow parallel@1`은 `route_not_in_table`). 사용자가 이름을 말할 때만 "managed worker(유료 모델 호출)로만 돌고 측정되지 않은 후보" 질문 한 번(추천: 아니오). 예면 `af start --composition <id>@1 --managed --spec …`(`selected_by: explicit`).
- managed·모델은 묻지 않는다(host 세션 기본).

### 3.4 스킬 묶음 attach 연결 지점 (이번 범위 아님)

v1 스킬 77개 탑재 계획(감사 세션 `research/thin-harness-audit`, 기본 0개 로드 + 흐름·스택·노드별 attach)과 만나는 곳은 하나로 둔다: `start`가 composition을 푼 뒤 부르는 `start::overlay`(`crates/af-cli/src/start.rs` `fn overlay`) → `skillset::overlay(leader, decls, skills_staging, "<id>@<v>")`. 이 지점은 이미 고른 흐름(`--flow`든 `--composition`이든 같은 `Composition`)을 key로 attach 집합을 풀고 bundle에 pin한다. 나중에 "흐름·스택 → 스킬 묶음" 매핑 표를 끼운다면 이 함수가 그 표를 읽는 유일한 곳이 되어야 하고, 입력에 pin된 stack 목록을 더하는 것이 필요한 변경의 전부다(`--flow`·라우팅 표·스킬 본문은 손대지 않는다). 이번 단계는 스킬 로딩을 더하지 않는다. `--flow`는 `Composition`을 만드는 경로만 바꾸므로 attach 결과는 `--composition` 같은 흐름과 바이트 같다.

### 3.5 시험(모델 0회, 가짜 에이전트 = 시험 코드)

RED 먼저. `tests/test_auto_assemble.py`(바이너리)와 `tests/test_skills.py`(스킬 계약):
1. 버그: `--flow bugfix@1 --reason … --spec .agent-flow/spec.md` → rc 0, `route.recorded{choice: bugfix@1, considered: []}`, `selected_by: agent`, stack은 탐지 pin.
2. 질문형: `--flow figure-out@1` → rc 0, 표의 `ends_in: report`.
3. 팀 pin(`core-stage1@1`) + `--flow bugfix@1` → rc 2, `team_pin{label, routable: true}`, `next_command` 실행 → rc 0. `--composition` 충돌은 `team_pin`만(`next_command` 없음). 잔류 0.
4. 모호 스택 → `ambiguous_stacks` + `select_options` + `ask`; `then`에 `recommended`를 넣어 실행 → 같은 start 재시도 rc 0.
5. opt-in: `--flow parallel@1` → `route_not_in_table`; `--composition parallel@1`(managed 없음) → `managed_required`; 표에 opt-in id 없음.
6. 인자: `--flow`와 `--composition`/`--route` 함께 → rc 2. `--routing --brief` 줄 = 표 항목. `--routing` 바이트 불변.
7. 스킬: C0에 `--flow`·`--reason`·`--routing --brief`·`ask`·`then`·`next_command`, 흐름 id·profile을 묻지 않는다는 문장, 시작 뒤 계속 진행 문장. `SKILL.md` 전체 ≤ 8,239 B.

### 3.6 r3 — Codex cx-auto1(`0de16b77`) 반영: 이 절이 §3.1–§3.2와 충돌하는 곳을 대체한다

Codex blocking 3건·should-fix 4건을 받았다(원문은 조정 세션 보관). 요지와 처리:

| 지적 | 처리 |
|---|---|
| B1 spec 판정이 canonicalize라 symlink를 오판(깨끗한 spec을 가리키는 미추적 `alias`만 더해도 참) | **F4 삭제.** 아래 D8 근본 수정으로 대체: 판정은 Git 경로 문자열의 어휘 비교 + 경로 구성요소 전부 `lstat` 비-symlink. canonicalize하지 않는다 |
| B2 `--allow-dirty` 재시도가 첫 검사 범위에 묶이지 않음(거부와 재시도 사이 다른 파일이 바뀌어도 통과) | **dirty 재시도 제안 자체를 없앤다.** 면제는 같은 start, 같은 snapshot 안에서만 판정된다(거부→재시도 사이 창이 없다). `--allow-dirty`는 사람이 직접 줄 때만의 기존 의미 그대로 |
| B3 모호 스택 안내를 따르면 확정 스택이 빠짐(confirm은 선택 집합 전체로 staging을 바꾼다, `stack_staging.rs` `confirm_ops`). 추천이 루트를 가로질러 계산됨 | `ask`를 루트별 선택지로 바꾸고, `then`에 **확정(exact) 후보 전부의 `--select`를 함께** 넣는다. 추천은 루트 안에서만(신호 최다, 동률 앞) |
| S1 opt-in 승인 뒤 명령이 스킬에 없음, 시험은 거부만 | 스킬 C0에 `af start --composition <id>@1 --managed --spec …` 한 구절, 성공 경로 시험 |
| S2 `ask.then` 답 치환에 인용 계약 없음 | `then`·`retry`를 **argv 배열**로. 치환은 원소 단위(`"{c1}"` 원소 하나 = 답 하나) |
| S3 원문 argv 재구성이 `--reason '--flow'` 같은 값을 플래그로 오인 | `retry`는 파싱된 Options에서 재구성 |
| S4 비밀 억제가 reason 하나뿐(`--model worker=codex:<token>` 등) | `retry`·`then`의 **모든 원소**에 공통 비밀 검사, 하나라도 걸리면 그 필드를 내지 않는다 |
| note: 팀 pin 재시도가 report↔code 전환도 자동 실행(성질 P 밖) | D6 수정: 코드↔코드는 `retry`, report↔code 전환은 `ask`(선택지 `[<pin>, "stop"]`, 추천 `stop`) |
| note: D8 표현 | "설치 결함"이 아니라 **C0 절차와 `start` 더러움 검사의 연결 결함**이다. 설치가 `spec.md`를 추적 대상으로 두는 것은 팀이 명세를 커밋할 수 있게 한 의도된 설계다 |

**D8 비교**

| | (i) 우회 제안 유지(`retry` + `--allow-dirty`, B1·B2를 경로 digest 결속으로 보강) | **(ii) 근본 수정 (추천)** |
|---|---|---|
| 동작 | 첫 start 거부 → 제어기가 `--allow-dirty` 재시도 제안. 재시도 시 기대 dirty 경로·digest를 새 플래그로 결속해 재검사 | `start`가 더러운 경로가 **정확히 하나**이고 그것이 `--spec`으로 준 파일일 때만 그 경로를 더러움 검사에서 뺀다. 그 밖은 지금처럼 `dirty_leader` |
| 판정 | 두 번(거부, 재시도) + 결속 플래그 | 한 번, 같은 snapshot. `--spec`을 cwd 기준 어휘 정규화(`.`·`..` 처리, symlink 미추적) → leader 기준 상대 Git 경로 → status 경로와 바이트 비교. 경로의 모든 구성요소를 `lstat`해 symlink가 하나라도 있으면 면제하지 않는다. 대상은 일반 파일이어야 한다 |
| 기록 | 재시도 run의 `--allow-dirty` 사실 | `spec.baselined`에 선택 필드 `leader_dirty_exempt: "<leader 기준 경로>"`(면제가 적용된 run에만; 내용은 이미 있는 `artifact_digest`가 같은 바이트의 sha256). 면제 없는 run의 원장 바이트는 그대로 |
| 새 계약 | 결속 플래그(새 인자), `retry` | 원장 선택 필드 1개, 거부 조건 완화(명세 파일 하나만 더러운 경우) |
| 왕복 | run마다 거부 1회 | 0 |
| 위험 | 플래그·digest 결속 계약이 하나 더 생기고, 에이전트가 우회 플래그를 다루는 경로가 남는다 | `--spec`이 leader 안의 **다른 추적 파일**(예: `README.md`)을 가리켜도 그것만 더러우면 면제된다 — 그 바이트는 명세로 원장에 들어가고 run의 작업 트리는 커밋된 HEAD에서 만들어지므로 미커밋 내용이 코드로 새지 않는다 |

추천 (ii). 이유: 판정이 한 snapshot 안에서 끝나 B1·B2가 구조적으로 사라지고, 우회 플래그를 에이전트에게 건네는 경로가 없다. strict xfail로 고정했던 시험은 이 수정으로 통과하므로 표지를 지운다.

**r3 계약(대체본)**

- `retry: [argv…]`(거부 보고, 선택): 그대로 실행하면 되는 다음 명령. `af start`의 파싱된 Options에서 재구성한다. 팀 pin 충돌이 코드↔코드(둘 다 `ends_in: pr`)이고 `--flow`로 시작했을 때만 낸다. 어떤 원소든 비밀 모양이면 내지 않는다. r2의 `next_command`(문자열)는 없앤다(상태 출력의 `next_command:` 줄과 이름이 겹친다).
- `ask: {question, choices: [{key: "c<n>", label, options: [..], recommended}], then: [argv…]}`(거부 보고, 선택): `question`과 각 choice를 사용자에게 한 번에 묻는다. `then`에서 원소가 정확히 `"{c<n>}"`이면 그 choice의 답으로 바꾼다(원소 단위, 셸 인용은 실행하는 쪽 몫). 답 `"stop"`이 고를 수 있는 선택지면 그 답은 `then`을 실행하지 않고 멈춘다는 뜻이다. `then`의 비밀 검사는 `retry`와 같다.
  - 모호 스택: 모호 루트마다 choice 하나(`label` = 루트, `options` = 그 루트의 `<profile>:<root>`, `recommended` = 그 루트 안에서 신호 최다). `then` = `["af","stack","confirm","--from-detect", "--select", <exact 후보 각각>…, "--select", "{c1}", …]`. 답을 받은 뒤 같은 start를 다시.
  - 팀 pin report↔code: choice 하나(`options` = `[<pin label>, "stop"]`, `recommended` = `"stop"`), `then` = pin으로 바꾼 같은 start(argv).
  - #149 `judge_inputs`(K3, 예약): 같은 `ask` 모양.
- `select_options`·`team_pin`은 r2 그대로.
- 구현 메모(r3): 면제는 `--spec`이 어휘상 leader 안으로 풀릴 때만이다(leader 밖·다른 철자의 cwd 경유면 면제 없이 기존 거부, fail-closed). 사용자가 직접 `--allow-dirty`를 주면 면제 판정을 하지 않고 `leader_dirty_exempt`도 쓰지 않는다. 면제된 명세는 판정한 경로에서 읽고 읽기 직전에 다시 `lstat`한다.
- 스킬 C0 6단계 문장은 "`ask`면 `question`과 choices를 묻고 `then`을 답으로 채워 실행한 뒤 같은 start, `retry`면 이유를 알리고 실행"으로 바꾼다. 바이트 상한 8,239 B는 유지.

### 3.7 r4 — Codex cx-auto2(`4810210a`) 반영: §3.6과 충돌하는 곳을 대체한다

cx-auto2: closed B1·B2·B3, opt-in 명령 부재, `then` 인용, `--reason '--flow'`, D6, D8 표현. 새 blocking 3·should-fix 5·note 1. 조정 세션 위임 방향 A–F로 처리한다.

| 지적 | 처리(r4) |
|---|---|
| B1 status 파서가 경로를 `from_utf8_lossy` 뒤 map에 넣어 `spec\xff.md`와 `spec\u{fffd}.md`가 한 키로 합쳐짐 → 2개인데 면제 | (B) snapshot이 원시 status 항목 수와 "비UTF-8 경로 있음"을 함께 낸다(`Snapshot`의 메모리 필드, 원장·digest 무변경). 면제 조건: 원시 항목 정확히 1개 ∧ 비UTF-8 0개 |
| B2 재-`lstat` 뒤 `fs::read`가 경로를 다시 풀어 그 사이 교체로 leader 밖 파일 읽기, `report_digest`(A)와 `artifact_digest`(B) 불일치 가능 | (C) 면제 파일은 leader 디렉터리 fd에서 구성요소마다 `openat(O_NOFOLLOW|O_DIRECTORY)`, 마지막은 `openat(O_NOFOLLOW)` + `fstat` 일반 파일로 **한 번** 읽는다. 그 바이트의 sha256이 같은 snapshot의 status 값(`<xy>:<sha256>`)과 다르면 거부(`dirty_leader`, 잔류 0). 그래서 원장의 A와 B는 같은 바이트에서 나온 값만 남는다 |
| B3 팀 pin `ask.then`이 이미 `af start`인데 스킬은 모든 `ask` 뒤 원래 start를 재실행 → 추가 run 시도 | (E) `then`을 **명령 목록**(argv 배열의 배열)으로 바꾸고 스킬은 "차례로 실행"만 한다. 모호 스택: `[[confirm …], [원래 start …]]`. 팀 pin: `[[pin start …]]`. 원래 start 재실행 규칙은 스킬에서 지운다 |
| S 질문·라벨·옵션·후보·메시지에 비밀(예: 루트 이름) 그대로 | (E) 안내가 붙는 거부(`ambiguous_stacks`·`route_conflicts_team_pin`·`composition_conflicts_team_pin`)는 보고의 모든 문자열(메시지·`candidates`·`select_options`·`team_pin`·`ask`·`retry`)을 공통 비밀 검사한다. 하나라도 걸리면 안내 필드와 `candidates`를 빼고 메시지를 "값 하나가 비밀 모양이라 세부를 생략"으로 바꾼다(코드·rc·잔류 그대로) |
| S 리터럴 `{c1}`과 치환 표지 구분 불가 | (E) 치환 표지는 문자열이 아니라 객체 원소 `{"answer_of": "c1"}` |
| S 옵션 밖 답 검증이 시험 helper에만, `confirm_ops`가 전체 후보에서 찾아 루트 하나를 빠뜨리고 다른 루트를 두 번 고를 수 있음 | (E) `af stack confirm --from-detect`에 `--each-root` 추가: 감지된 모든 루트(확정·모호)가 정확히 한 번씩 선택되어야 하고 아니면 거부(`selector`, staging 무변경). 플래그 없는 기존 동작은 그대로. 모호 스택 `then`의 confirm은 `--each-root`를 쓴다 |
| S opt-in 명령이 명세 확인(5)보다 먼저 실행되고, 실행 뒤 `--flow` 경로를 건너뛰라는 지시 없음 | (F) 스킬 순서: 명세 확인 → start **하나만**(opt-in이면 `--composition <id>@1 --managed`, 아니면 `--flow`) |
| S `.agent-flow/` 안에서는 D8 근거 불성립(추적 `SKILL.md`를 고쳐 `--spec`으로 주면 면제되고 overlay가 같은 미커밋 바이트를 pin) | (A) 면제 대상을 C0 고정 경로 **`.agent-flow/spec.md` 하나**로 한정(상수). `--spec`이 어휘상 그 경로로 풀릴 때만 면제, 그 밖은 기존 거부 |
| note 원장 단방향: 새 필드 `leader_dirty_exempt`는 옛 kit에서 `ledger_corrupt` | (D) **새 필드를 넣지 않는다**(원장 스키마 불변). 면제 사실은 기존 레코드에서 도출된다: genesis `leader.observed.status_paths == [".agent-flow/spec.md"]` ∧ `spec.baselined` 존재. 바이트 결속도 검증 가능하다: `leader.observed.report_digest == sha256(canonical({".agent-flow/spec.md": "<xy>:" + spec.baselined.artifact_digest}))`(status 값이 `<xy>:<sha256(bytes)>`이므로, `af-boundary/src/snapshot.rs` `digest`·`digest_content`). 사용자가 직접 `--allow-dirty`를 준 run과 구별되지 않지만 둘의 효과(그 더러움을 안고 시작)는 같다 |

**r4 계약(대체본, §3.6의 `ask`·`retry` 정의를 대체)**

- `retry: [argv…]` — §3.6과 같다(코드↔코드 팀 pin, 파싱된 Options에서 재구성).
- `ask: {question, choices: [{key, label, options, recommended}], then: [[argv…], …]}` — 사용자에게 `question`과 choices를 한 번에 묻고, `then`의 명령을 차례로 실행한다. argv 원소가 객체 `{"answer_of": "<key>"}`이면 그 choice의 답으로 바꾼다. 답이 `"stop"`이면(선택지에 있을 때) 아무것도 실행하지 않는다. 원래 start를 다시 부르는 일은 `then`에 들어 있을 때만 한다.
- 스킬 C0 6단계: "`ask`면 question과 choices를 묻고 `then`의 명령을 차례로 실행(`answer_of` 원소를 답으로, `stop`이면 멈춤), `retry`면 이유를 알리고 실행, 그 밖은 메시지". 바이트 상한 8,239 B.

**r4 RED 시험**: 비UTF-8 두 경로, 판정과 읽기 사이 교체(내용 교체 → 거부·잔류 0; symlink 교체는 `openat` 단위 시험), 성공한 `then` 뒤 원래 start 재실행 없음(`then` 목록에 원래 start가 없음과 같은 질문 재발 없음), reason이 정확히 `{c1}`, 옵션 밖 답(`--each-root` 거부), 질문 속 비밀(루트 이름), `.agent-flow/` 안 다른 추적 파일을 `--spec`으로 → 거부, 옛 reader(새 원장에 새 필드 없음 — `spec.baselined` 키 집합이 main과 같음), 도출식으로 면제·바이트 결속 검증.

### 3.8 r5 — Codex cx-auto3(`2a3c189b`, blocking 0) should-fix 반영

| 지적 | 처리(r5) |
|---|---|
| `then` 실패 시 중단 규칙이 시험 helper에만 있음, confirm 성공 뒤 start 실패 시 남은 staging 처분 미정 | 스킬·이 절: `then` 명령은 차례로 실행하고 **첫 nonzero에서 멈추고 그 출력을 보고한다**. confirm이 성공하고 뒤의 start가 거부되면 staging은 남는다(되돌릴 수 있는 staging이고 다음 start가 pin한다). 에이전트는 되돌리지 않고, 새 거부를 처음부터 같은 규칙(`ask`·`retry`·메시지)으로 다룬다. 사용자에게 staging이 남았음을 한 줄로 알린다(`af stack list`). |
| `stack confirm --select <비밀 모양>`이 selector 오류 메시지에 원문 출력 | confirm 경로의 모든 오류 보고(메시지·`candidates`)에 같은 재귀 비밀 검사, 걸리면 세부 생략 |
| 새 reader `read_to_end`·snapshot `fs::read` 무제한 | 면제 쪽: 상한 `SPEC_EXEMPT_MAX` = 1 MiB. `fstat` 크기가 넘거나 읽기가 상한+1에 이르면 면제 없음(`dirty_leader`). snapshot 쪽: 크기 한도로 관측 의미를 바꾸지 않고, 파일 digest를 스트리밍 sha256으로 바꿔 메모리를 제한한다(출력 hex 동일) |
| D 도출 시험이 `??`만 증명 | 도출 절차는 원장에 `xy`가 없으므로 허용 상태 코드 후보(`??`, ` M`, `M `, `MM`, `A `, `AM`)마다 `sha256(canonical({path: xy + ":" + artifact_digest}))`를 재계산해 `report_digest`와 같은 것이 정확히 하나인지 본다. 시험은 미추적(`??`)을 끝까지 도출한다. **구현에서 확인한 한계**: 추적된 `.agent-flow/spec.md`를 고친 경우(` M`)와 staged(`M `)는 면제를 통과해도 기존 integration workspace guard가 "spec.md already exists and is never overwritten"(rc 1, run 미생성)로 멈춘다 — workspace는 HEAD에서 만들어지고 HEAD에 이미 명세가 있기 때문이다. 그래서 두 경우는 "run이 생기지 않음·잔류 없음"으로 고정하고, 도출 후보 6개가 서로 다른 digest를 낸다는 것만 함께 시험한다. 팀이 명세를 커밋하는 저장소에서 C0 흐름이 막히는 것은 기존 동작이며 별도 결정 후보다(D9) |
| note: drift 경로의 lossy map 비교(`snapshot.rs` 76·94·489·650·927) | **기존 결함, 이번 범위 밖.** 별도 이슈 후보로 기록만 한다(비UTF-8 경로 두 개가 한 키로 합쳐지면 drift 관측이 한 파일을 놓칠 수 있다) |
| note: "잔류 0" 표현 | 거부 시 run·claim·worktree·bundle·원장은 생기지 않는다. 다만 snapshot의 digest cache(`snapshot.rs` `store`)는 관측 단계에서 먼저 저장될 수 있다. 이 문서의 "잔류 0"은 앞의 것만 뜻한다 |
| note: 비밀 생략문 | 생략문 끝에 값 노출 없이 한 줄: "fix the secret-shaped value in the repository or declaration and start again" |

### 3.9 r6 — Codex cx-auto4(`ef47866b`, blocking 0) 반영과 기록

- `stack confirm` 비밀 검사를 이미 조립된 오류 보고가 아니라 **confirm의 모든 반환 경계**(조기 `?` 반환 포함, 예: `team.yaml`의 비밀 모양 unknown key가 선언 오류 문장에 원문으로 실리는 경로)에서 한 번 적용한다.
- 스킬 규칙 4의 압축이 "설치 제안"을 "설치 실행"으로 바꾼 것을 되돌린다(제안 동사 복원, 시험 고정).
- **D9는 실제 사용 제한이다(회귀 아님).** 커밋된 `.agent-flow/spec.md`를 고쳐 새 작업을 시작하는 일반 반복 경로는 integration workspace의 기존 예외(`start.rs` "spec.md already exists and is never overwritten", 내용이 같을 때만 통과)를 넘지 못해 rc 1로 멈춘다. 이 브랜치 이전 main에서도 같은 경로가 막혀 있었다. PR 본문에 적고 별도 이슈 후보로 둔다.
- **fanout flake**(`test_fanout_revision::test_r1_a_plan_revision_during_fan_out_waits_for_the_running_generation_before_a_new_attempt`): main 바이너리 + main 시험 파일에서도 6회 중 2회 재현했다. 이 브랜치는 공용 관측 경로(snapshot digest를 스트리밍으로)도 바꿨으므로 **이번 변경의 영향을 배제하지는 못한다**("무관 확정"이 아니다). 이 브랜치 바이너리로는 6회 중 0회 실패였지만 표본이 작다. 별도 이슈 후보.
- 기존 drift 경로의 lossy map 비교(§3.8 note)도 별도 이슈 후보로 남는다.

## 4. 위험·한계

- **라우터 사용 빈도가 커진다.** 라우터는 candidate이고 need-analysis는 "현재 데이터로는 만들지 않는다"였다(`work-type-router.md` 머리말). 자동 조립은 모든 `/agent-flow` 시작을 라우터 경유로 만든다. 성질 P 때문에 코드 그래프 사이의 잘못된 선택은 조건을 더할 뿐이고, 최악(과소 라우팅 → `core-stage1@1`)은 지금의 명시 선택과 같다. `figure-out@1` 오선택은 코드 없이 사람 결정에서 끝난다. 비용 위험은 잘못된 `bugfix@1`·`refactor@1`이 `rework_cap`까지 도는 것이다(`work-type-router.md` §6).
- 선택 이유는 진술이다. 정확도는 측정 전이다.
- 스킬 절차는 행동 시험(실제 모델)이 아니라 문장 존재 검사와 가짜 에이전트 시나리오로만 시험한다. 실제 에이전트가 절차를 따르는지는 측정 대상이다.
- K3는 #149 구현 전까지 실제 거부가 없다.
- `ask.recommended`(신호가 가장 많은 후보)는 결정적 휴리스틱이다. 질문의 추천 답일 뿐이며 사용자 답 없이 적용되지 않는다.

## 5. 사용자 결정 항목 (조정 세션 경유)

| # | 결정 | 추천 | 이유 | 비추천안의 위험 |
|---|---|---|---|---|
| D1 | 설계안 | (d) 제어기 플래그·안내 필드 | 스킬 본문 무증가, 결정적 단계는 제어기, #149도 스킬 변경 없이 연결 | (a)·(c) 스킬 본문 증가와 문장 해석. (b) 유형 판정에 모델 호출이나 숨은 기본값 필요 |
| D2 | 흐름 선택 확인 | **(사용자 결정 2026-11-18: 추천안 수용)** 명세 확인 메시지에 흐름·이유 한 줄, 같은 확인으로 진행 | 질문 수 최소, 사용자가 선택을 본다 | 별도 질문: 질문 증가. 무확인: 사용자가 모르는 흐름으로 비용 발생 |
| D3 | opt-in 흐름 | **(사용자 결정 2026-11-18: 추천안 수용)** 자동 선택 제외, 명시 요청 시 managed 비용 질문 1회 | 측정 전·유료 managed | 표에 넣으면 측정 없는 기본 후보가 된다 |
| D4 | managed·모델 | **(사용자 결정 2026-11-18: 추천안 수용)** 묻지 않음, host 세션 기본 | 사용자가 모르는 결정을 묻지 않는다 | 매번 물으면 poteto식 흐름이 깨진다 |
| D5 | #149 `judge_inputs` 선언 주체 | #149가 C11 모양의 선언 동사(`--dry-run` 미리보기)를 두고, 에이전트는 확인 뒤 그 동사만 | 신뢰 입력은 팀 확인 + 제어기 경유(스택 파일 직접 편집 금지와 같은 규칙) | 에이전트 직접 작성: 판정 입력을 worker 쪽이 쓰는 경로가 생긴다 |
| D6 | 팀 pin 충돌 | **(r3, 조정 세션 결정)** 코드↔코드는 묻지 않고 pin으로 재시도(`retry`), report↔code 전환은 `ask`(추천 stop) | 팀 pin이 이긴다. report↔code는 성질 P 밖이라 결과 종류가 바뀐다 | 전부 자동: 질문이 코드 변경으로 바뀐다. 전부 질문: 사용자가 바꿀 수 없는 것을 묻는다 |
| D8 | 명세 파일만 더러운 leader(C0 절차와 start 연결 결함) | **(r4) (ii) 근본 수정**: 고정 경로 `.agent-flow/spec.md` 하나만 더러우면 같은 snapshot에서 면제, 한 번 읽은 바이트가 snapshot digest와 같아야 함, 원장 필드 추가 없이 기존 레코드에서 도출(§3.7) | 판정 1회·왕복 0·우회 플래그 없음, Codex B1·B2가 구조적으로 사라진다 | (i) 우회 유지: 결속 플래그 계약이 늘고 에이전트가 우회 플래그를 다룬다 |
| D9 | 추적된 `.agent-flow/spec.md`가 있는 저장소에서 C0 명세를 고쳐 시작(실제 사용 제한, main에서도 막힘 — 회귀 아님) | 이번 범위 밖, 기존 workspace guard(rc 1, run 미생성) 유지 후 별도 과제 | 명세를 덮어쓰는 규칙은 workspace 쪽 계약이라 이번 변경과 분리하는 편이 안전 | 이번에 guard를 완화: 원장·workspace 계약 변경이 자동 조립에 섞인다 |
| D7 | 라우터 사용 빈도 증가 위험(§4) 수용 | **(사용자 결정 2026-11-18: 추천안 수용)** 수용(candidate 표시 유지, 과소 라우팅 최악 = 현행) | 성질 P | 불수용이면 C0이 항상 `core-stage1@1`을 고르고 표는 참고만 |
