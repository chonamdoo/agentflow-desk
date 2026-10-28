# R15 제안 — 스킬 프로비저닝(스택 탐지 → 제안 → 확정 → pin → 노드 단위 선택)과 형식 검증 통합(Anthropic·Theorem OSS Verify 사실 확인 포함) (§0.1·§3·§5·§6·§7.1·§9·§10.1·§10.4·§10.5·§11·§12·§13·§16·§17·§18·§18.2·§19·§20·§21 보강)

상태: **r1 (r0 + 리뷰 반영, 채택).** 사용자 승인("추천대로, 알아서 진행")에 따라 정본(`docs/design/agent-flow-v2-design.md`)을 **v2.9**로 개정하고(§9) 대응표(`docs/regression-ledger/v2-mapping.*`)의 비고(`R15 r1`)를 맞췄다. 리뷰 원문: **A** = `docs/reviews/skill-provisioning-verification-r0-gpt6-astra.md`(GPT-6-astra critical 2·high 8·medium 3 + D 판정표; 이 제안의 유일한 리뷰). 처분표는 §12. r1은 **정본 v2.8**(R14 r1 반영본: `team.yaml` v2.7 형태·쓰기 동사 staging/적용 두 층·V22–V28·`render.emitted`·entry skill C10)과 `skill-sources.md` r1 스키마에 맞춘다 — r0가 R14 r0를 전제로 쓴 곳(쓰기 동사 등급·routed 입력·validator 번호 V28–V33·C10)은 r1에서 재배정했다(validator **V29–V34**, 경고 W-P1–W-P5, 대화 분류 **C11**, 공백 GP1–GP3 → 정본 §18.2 G37·G38). 번호 체계는 r0 그대로(K-P/K-F·D-P/D-F; r1 추가 K-P10·K-F9·D-P11–D-P13·D-F8–D-F10). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음, `[미확인]` = 찾지 못함, `[리뷰 확인]` = 리뷰어 A가 직접 읽었다고 보고한 외부 사실(이 세션은 재열람하지 않음). `references/`는 읽기 전용이며 실행·import하지 않았다.
입력: 정본 v2.7 초안(§1 원칙 1·6·§3·§4.3 INV-1~6·§5·§6·§7.1 `start` 1회 pin·§7.2·§9·§10.1 kind 표·§10.4 T0–T3·exec profile·§10.5·§10.6·§11·§13 4등급·§15·§16·§16.2·§17·§18.2 G4·G5·G8·G15·§20), 제안 `skill-sources.md` r0(R14: K-S1–K-S15, §2.1 tier·§2.6 `routed`·§3 네 경로·§5 staging·§7 공급망)과 그 리뷰(`docs/reviews/skill-sources-r0-gpt6-astra.md` #1 treatment 식별·#3 detach 취소·#11 예산·#15 1a 축소, `skill-sources-r0-fable51.md` M-6 review angle 집합의 profile 의존 — R15가 전제로 받음)·`packaging-install.md` r1(§4.3 kit.json `profile`·§4.5·§5.1 (6) profile 감지·P15)·`composition-graph.md` r1(§4.2 T1/T2·exec profile·D-G5·D-G15)·`stage1-gaps-recommendation.md` r2(G4·G5·G8·G15)·`multi-host.md` r1(§3.2 `register`·§5.2 `team.yaml`)·`multi-work.md` r1(§3.3 공유 입력)·`midrun-conversation.md` r1(§2.1 분류표·§3.2 주입 지점), `AGENTS.md`, 대응표 `docs/regression-ledger/v2-mapping.md`(profile·skills-prompt·gates 행), 원장·guard 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` #10·#47·#49·#51·#69·#71·#81·#95·#98·#109·#130·#135·#138·#147·#148·#150·#158·#166·#174·#182·#220·#223·#227·#233·#236·#238·#255·#273·#286·#325·#333·#377·#378·#382; `profiles/_schema.yaml`·`python.yaml`·`android.yaml`·`generic.yaml`; `tests/test_cli.py` `detect-profile` 11건·`test_profiles.py` 탐지 fixture·`gate_variants`·`test_custom_skill_install.py` 재설치 선택 보존·다중 profile union·`test_profile_routing.py`), 외부 문서(§0.1 표). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음. `[미확인]` = 이번 라운드에 찾지 못함. v1 코드는 실행·import하지 않았고 외부 저장소는 읽기만 했다(설치·실행 0).

**사용자 요구(원문 취지)**:
- **A.** "agentFlow는 프로젝트에 설치할 때 프로젝트의 형태(스택)를 보고 스킬이 설치되는 형태다(v1: profile 자동 탐지 → 스킬 설치·라우팅). 더 좋은 방법이 있을지 고민해 달라."
- **B.** "Anthropic·Theorem이 LLM(Claude)으로 형식 검증을 수행해 수조 번의 테스트로도 못 찾은 버그를 수학적으로 증명해 냈다(특정 입력에서 절대 크래시 나지 않음 증명, RISC-V 실행 환경 모델링, 123개 라이브러리·239개 버그, 저장소 theorem-labs/oss-verify-proofs, Claude Code면 proof-skills·Codex면 agent-formal-verify 스킬 사전 설치). 이것도 포함해 더 좋은 방법이 있을지." — 전해 들은 요약이므로 **사실 확인이 먼저**다(§0.1). 확인되지 않은 스킬을 kit 기본에 넣는 결정은 하지 않는다.

판단 기준의 우선순위(R14와 같다): (1) 붙었다고 믿은 것이 그 노드에서 전달되지 않는 것 — R14가 닫았다(K-S2·K-S3); (2) **무엇이 선택됐고 왜인지 보이지 않는 것** — R15 A의 중심(탐지는 제안, 선택은 선언, pin은 fact); (3) 마찰(설치마다 재탐지·오탐지 수정 경로 부재·동료 간 불일치). B는 "증거가 될 수 있는 조건"(원칙 1)과 "공급망·비용·단계"로만 답한다.

**r1의 가장 큰 변화 셋**: (1) 1a를 "단일 스택 실행 + staging 층 확정 명령"으로 정직하게 좁히고 다중 선언·다중 exact 후보는 rc 2로 둔다(A#9 — "선언은 받는데 실행은 못 하는" 1a를 없앤다); (2) 형식 검증의 **검증 신뢰 집합**(wrapper·판정 parser·허용 가정 allowlist·build 지시·속성·semantics)과 **결속 사슬**(source sha → build recipe → binary digest → statement fingerprint → proof)을 receipt 계약에 넣고, 1단계(무강제)에서는 결과를 일반 gate 관측으로만 기록해 "형식 검증 보증"으로 표시하지 않는다(A#2·#3·#4·#12); (3) 팀 선언이 있으면 env는 진단이고(A#7), 영향 집합은 역방향 의존 폐쇄 + 미분류 경로 → `all`, 기본 `policy.verify.stacks: all`(A#5·#6).

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 § |
|---|---|---|
| K-P1 | **탐지는 제안이고 선택은 선언이다.** 스택 탐지기(`af stack detect`)는 읽기 전용으로 후보 `{root, profile, signals[], confidence}` 목록을 **증거와 함께** 내고 아무것도 기록하지 않는다. 선택의 정본은 팀 pin 파일 `team.yaml.stacks[]`(tracked; R12 r1 `profile:` 한 줄은 `stacks: [{id: default, profile, root: .}]`의 sugar)이며, 팀 선언·확정이 없는 상태에서만 `auto`가 exact 제안을 그대로 적용하되 `selected_by: auto` + 배너 W-P1로 **보이게** 한다. 모호(후보 ≥2 같은 루트·신호 충돌)는 `start` rc 2 + 후보 목록 + 확정 명령(잔류 0, #81). **r1**: 확정 명령 `af stack confirm --from-detect`는 1a부터 **staging 층**(R14 K-S10 동형 — 쓰기는 runtime root `stacks-staging.json`뿐)으로 존재한다(A#9) | §2.2·§2.3 |
| K-P2 | **pin은 `start` 1회, Decision 입력은 ledger뿐(G8 확장).** `bundle.pinned.profile.stacks[{id, profile, digest, root, provision_root, depends_on[], gates_always, selected_by: env\|explicit\|team\|local\|staging\|auto\|fallback, overrides_team, signals[], disagreement\|null, local_override_digest\|null}]` + `policy{verify.stacks, require_gates}` + `detect_rules_digest`(영향 규칙의 입력 전부가 pin에 있다 — A#6). **r1 선택 순서(A#7, D-P1)**: `team.yaml.stacks[]`가 **있으면** 그것이 정본이고 env `AGENT_FLOW_PROFILE`은 진단(배너 W-P5 "env 무시 — 팀 pin")이며 `--profile`·`stacks.local.yaml`·staging은 팀이 `policy_envelope.stacks.allow_override: [explicit\|local\|staging]`에 열거한 종류만 허용(기본 `[]`; 허용된 override는 `overrides_team: true` + 배너); **없으면** env → `--profile` → staging(`af stack confirm`) → `stacks.local.yaml` → `auto`(exact 후보만) → `generic`(`fallback_reason`). `status`·`continue`·`verify-done`은 재탐지하지 않는다(INV-1, #236·#238). 탐지와 pin이 다르면 배너·`doctor` finding(W-P2)이지 차단이 아니다(#295) | §2.3·§2.4 |
| K-P3 | **스택 = (profile, root, provision_root).** `root`는 gate cwd·`test_paths`·`activation_roots`·`path_globs` 기준이고, `provision_root`(기본 = root; checkout 안; **상위 자동 탐색 없음**)는 lockfile·provisioning 기준이다(A#8 — 중앙 lockfile 모노레포는 `provision_root: .`로 선언; #286의 핵심 "대상 sha의 환경"은 유지). 같은 `provision_root`의 스택은 provisioning 1회·캐시 공유, gate는 스택마다 자기 root에서. 모노레포는 `stacks[]` 여러 항목(루트가 다른 같은 profile 허용, 중첩 허용, 같은 `(profile, root)` 중복 거부). 한 루트의 build tool 충돌(`pom.xml`+`build.gradle.kts`)은 v1 `gate_variants` 규칙 그대로 local gates 강제(`test_server_build_tool_and_local_gate_precedence`) | §2.4 |
| K-P4 | **영향 스택 규칙은 pin된 입력만의 결정적 함수다(A#5·#6).** 입력 = `bundle.pinned.profile.stacks[]`(`root`·`depends_on`·`gates_always`) × `evidence.tree.changed_paths[]`(제어기가 collect 때 `(base_oid, target_oid)`에서 고정 git 옵션으로 계산한 fact, §2.4). 정의: `touched = {s : ∃p ∈ changed_paths, p ⊆ root(s), root(s) ≠ .} ∪ {s : gates_always}`; `affected = lfp(A ↦ A ∪ {s : depends_on(s) ∩ A ≠ ∅})(touched)`(**역방향** 의존 폐쇄 — `web depends_on shared`에서 `shared` 변경은 `web`을 포함); `unclassified = changed_paths ∖ ⋃{root(s) : root(s) ≠ .}`; `unclassified ≠ ∅ ∨ touched = ∅ ∨ changed_paths_truncated` → **`all`**. `policy.verify.stacks ∈ {all, affected}`, **기본 `all`**(D-P5 r1); `affected`는 팀이 `policy_envelope.verify.stacks: affected`를 선언했을 때만. 노드가 부분집합을 고르는 것이 아니라 규칙이 집합을 정한다(원칙 1·V09; #130·#138 유지 — 적용 집합의 완전성 조건이 위 `all` 폴백이다) | §2.4 |
| K-P5 | **노드 단위 선택은 R14 `routed` 출처(5단계)에 스택 축을 더한 것이다.** 입력 = pin된 stacks × pin된 profile 라우팅 표 × pin된 plan rev(`write_scope`·planned paths·**`tasks[].concerns[]`** — `plan submit`의 구조화 필드, A#10) × `evidence.tree.changed_paths[]`뿐(INV-1). **task 산문은 입력이 아니다**(D-P7 r1: 제외는 자연어 prose만, 명시 concern은 유지 — v1 `test_skill_matching.py:617` 승격 계약 보존). `path_globs`는 스택 root 상대, 다른 스택의 스킬은 라우팅되지 않는다. `render.emitted.reason: routed:<stack>:<profile>:<group>`. concern은 스킬 선택만 바꾸고 gate 자격은 바꾸지 않는다. 1~4단계에는 노드 단위 선택이 없다 | §2.5 |
| K-P6 | **숨은 기본값 셋을 보이는 상태로 바꾼다.** (i) `generic`은 `selected_by: fallback` + 사유 기록, (ii) 필수 gate 0인 run은 배너 W-P3 + `status` 카드 "verify 공허" + 사유 `unsupported_stack`(fallback) / `declared_no_gates`(profile이 명시로 `gates: []`) 구분(A#7); `policy.require_gates: warn\|refuse`(기본 `warn`), **팀 envelope `refuse`는 CLI로 낮출 수 없다**(r0 `--allow-no-gates` 삭제 — §16 "pin이 이김"), (iii) 아키텍처 contract·`local-skills` 배치는 R14 처분(#233 이관·#109 변경) 그대로이고 확정 미리보기가 `skills.install`·contract·review angles를 한 표로 보여준다 | §2.7 |
| K-P7 | **오탐지 수정은 R14 네 경로·두 층과 같은 API로 수렴한다.** 대화(entry skill **C11** "스택 확정·수정"; R14 C10은 스킬) · 선택기(1b) · 파일 편집(`team.yaml.stacks[]` → `af stack check`) · 발견성(`status` 카드·`doctor`). 쓰기 동사는 R14 K-S10 두 층 그대로: **staging** `af stack confirm --from-detect\|set\|remove`(1a, 일반·비면제, runtime root `<common>/agent-flow/stacks-staging.json`만, `expected_declaration_digest` CAS, 다음 `start`가 자기 bundle에만 반영 + 배너 "pending — `af stack apply`로 확정") / **적용** `af stack apply`(1b, 설치 등급·활성 run 0·`team.yaml` 관리 블록 바이트 보존 편집·journal) | §2.6 |
| K-P8 | **측정 축에서 스택은 strata이지 treatment가 아니다.** `bundle.pinned.profile`은 run 비교의 층화 키(§16.2 `af cost --since`·#409 strata)이고 treatment digest에는 들어가지 않는다(§10.6 불변). routed 스킬은 invocation 데이터다(R14 K-S12). 탐지기 정확도는 모델 없는 결정적 corpus(`tests/fixtures/stack-detect/`, v1 fixture 이관 + 모노레포 사례)로 kit CI가 잰다 | §2.8 |
| K-P9 | **1a 범위(D-P10 r1, A#9)**: `stacks[]` 스키마(sugar 포함)·V29–V31·`af stack detect\|list\|check`(읽기)·`af stack confirm\|set\|remove`(**staging 층**)·`bundle.pinned.profile.stacks[]`·선택 순서·모호 rc 2·W-P1–W-P5·`evidence.tree.changed_paths[]`·affected 순수 함수. **실행은 단일 스택**: pin 결과 `stacks[]`가 2개 이상이면 `start` rc 2 "multi-stack verify는 1b"(잔류 0; 선언·탐지 둘 다 — 1a는 여러 exact 후보를 자동 선택하지 않는다). 다중 스택 verify(cwd=root·provision_root·affected)·`af stack apply`·`doctor` 불일치·선택기는 1b. 수용 기준은 네 흐름(K-P10)의 실제 명령·gate 실행 결과 | §5 |
| K-P10 | **1a 수용 흐름 넷(A#9)**: (1) 처음 설치 — `start`가 exact 후보 1개를 `auto`로 pin, W-P1 배너, verify가 그 root에서 돈다; (2) 모호 — rc 2 + 후보 + `af stack confirm --from-detect --select <profile>[:<root>]` 또는 `set` → staging → 다음 `start`가 pin(`selected_by: staging`); (3) 동료 clone — `team.yaml.stacks[]` 1개를 가진 두 clone의 `bundle.pinned.profile.stacks[]` 바이트 동일, env를 둔 동료는 W-P5만; (4) 스택 추가(run 안 새 매니페스트) — 그 run의 pin 불변, 다음 `start`가 W-P2 + 1a에서는 후보 2개 → rc 2 안내(1b에서 다중 pin). 각 흐름이 guard다(§4.4) | §5 |
| K-F1 | **사실 확인(§0.1, r1 정정)**: 발표는 실재한다(Anthropic 2026-10-22, Theorem 공동). 수치는 **123개 라이브러리 · 239개 fuzz 진입점**이며 "239개 버그"는 혼동(원문 "hundreds of bugs"). 공개 저장소 `theorem-labs/oss-verify-proofs`(MIT)는 부분집합(26개 라이브러리 61개 진입점)과 checker(`oft check`, Docker)이고 **증명 생성 파이프라인은 비공개**다. Theorem 스킬은 `add-project`(서비스 등록)·`adding-a-proof`(기여 위생) 둘뿐. **"proof-skills"·"agent-formal-verify"는 Theorem 저장소가 아니라 동명의 제3자 저장소로 존재한다 `[리뷰 확인]`**: `r-irbe/proof-skills`(Lean 4·Mathlib 스킬 모음 + 지식 저장·MCP 구성, Apache-2.0)·`michael-denyer/agent-formal-verify`(Claude Code·Codex·Pi용 TLA+/TLC·Lean·Kani 워크플로, GPL-3.0-only). 사용자가 지칭한 대상과의 동일성·Theorem 연관성은 `[미확인]`(A#1·D-F6). 세 갈래(연구 성과 / Theorem 서비스·checker / 독립 검증 스킬)를 §3.1에서 따로 비교한다 | §0.1·§3.1 |
| K-F2 | **코어 kind를 늘리지 않는다.** 형식 검증은 §10.1 `exec` kind의 node type `proof-check`(T2, 프로젝트 선언)과 subgraph `task-proof@1`(5단계, `candidate`)로 들어온다. 증명 **작성**은 `agent_step`(R14 attach 스킬)이고 증명 **검사**는 제어기가 exec profile 안·대상 sha clean checkout에서 띄우는 checker다. `formal_verify` kind·in-process 플러그인은 두지 않는다(§10.4) | §3.2 |
| K-F3 | **gate 자격 조건(원칙 1, r1)**: (a) checker argv가 4등급 중 하나로 분류되고 — Rocq/rocqchk/dune = (ii) host toolchain 경로 pin + digest 관측, 프로젝트 wrapper·LPS·stdpp = (iii) 대상 sha lockfile provisioning — (b) **검증 신뢰 집합**(K-F9)이 profile `verification.targets[]`에 digest로 pin되고 그 run의 diff 밖이며, (c) 제어기가 지정한 receipt(닫힌 JSON)를 선기록 `incomplete`·전후 bracket 아래 관측하고, (d) 제어기가 **기대 statement 집합과 receipt의 정확 일치**(빈 배열·누락·중복·초과·다른 fingerprint는 `proved` 불인정)를 검사하며, (e) profile `gates[]`에 같은 argv가 선언돼 있을 때만 gate다. `assumptions ⊄ pin된 allowlist`·`admitted > 0` → `lint_fail`, parse 실패·unsafe kernel 설정·logic 변경 → `fail`(A#4 — "가정 0"이 아니라 allowlist 차집합). **Docker 경유(`oft check` 기본 경로)는 현 4등급 어느 것에도 분류되지 않으므로 gate가 될 수 없다** — 기존 미분류 거부 규칙의 적용이지 새 등급·낱말 blacklist가 아니다(D-F3 r1, A#11; r0의 `docker`·`podman` 낱말 거부 집합은 철회). native checker 절차(ELF hash·statement 생성·wrapper 타입 검사·가정 감사·1 GiB stack limit·Rocq/LPS provisioning)를 (ii)/(iii) 안에서 재현하는 것은 **5단계 probe**이며 그 전에는 "통합 가능 확장점"으로만 표시한다 | §3.3 |
| K-F4 | **신뢰 근거는 checker이지 LLM이 아니다 — 단 statement·semantics·patch는 여전히 신뢰 대상이고, statement는 현재 코드에 결속돼야 한다(A#3).** 사람이 승인하는 **속성·semantics**(`verification.targets[].properties_dir`·`semantics_lock`·allowlist·wrapper = 신뢰 집합)와 코드에서 **기계적으로 파생되는 statement**(checker가 대상 sha의 build recipe로 빌드한 바이너리에서 생성)를 분리한다. receipt는 결속 사슬 `{source_sha, build_recipe_digest, toolchain_digest, binary_digest, statements[{fingerprint…}], proof_digest}`를 담고 제어기는 `source_sha == 대상 sha`·`binary_digest == 그 sha에서 checker가 빌드한 값`을 검사한다; 사슬이 없으면 verdict는 `external_binary_check`로 표시되고 "현재 코드 검증"으로 읽히지 않는다. 신뢰 집합 경로는 task write_scope 밖(3단계 Landlock, 1단계 `write_scope_violation` warn)이고 diff가 건드리면 `evidence.integrity.verification_target_changed` 기본 `block`(해제 = write_scope 명시 + 사람 승인, `composition_changed`와 동형); 파생 statement는 sha마다 재생성되므로 이 flag의 대상이 **아니다**(매 코드 변경이 승인 대상이 되지 않음). 코드 patch(trivialization)는 기존 verify·review 2+·advisory 각도가 본다 | §3.4 |
| K-F5 | **실패·timeout·unavailable은 §9·G5 그대로, exec kind에 `error` key를 더한다(A#12)**: timeout·receipt 부재 = `error`(정본 §10.1 exec 행 개정 — `verify`와 동형; `task-proof@1`에서 `proof_check.error → @blocked`, 환경 사유 비소비), 실행 파일 부재·provisioning 실패·자원 요구 미충족 = `unavailable`(선택 노드 무영향·필수 노드 `exec_unavailable` 비소비), `open`·`refuted`·`lint_fail` = rework. **`not_applicable`은 제어기가 확정한 적용 집합이 ∅일 때만**(실행 없이 기록) — receipt 누락(`error`)과 구별. **필수성의 정본은 profile `gates[]`뿐**(D-G5): r0의 `verification.targets[].required`는 삭제; 같은 argv가 `gates[]`에 있으면 run-scope `verify`는 `proof_check` receipt(같은 sha·argv·캐시 키)를 **채택**하고 재실행하지 않으며, 없으면 exec는 라우팅 전용이다. 전이표 전체는 §3.3 | §3.3 |
| K-F6 | **비용·시간·자원(A#13)**: 증명 작성 토큰은 `cost.call`(3단계 spawn worker; 1단계 host 세션은 transcript 관측 또는 `null` — product-gaps G-P11), 반복은 `rounds_max`·`max_attempts`, run `--budget`·wall time. 자원은 셋으로 구분: `resources.required{mem_gb, cpus, disk_gb}` = 시작 전 여유 검사 + **동시 admission**(제어기 spawn 경로의 `max_parallel` 아래 요구량 합산 ≤ 호스트 여유; 1단계 host 세션에는 적용 불가), `resources.limit` = 강제 상한(backend `cgroup v2`/`RLIMIT_*` `[추정]`; 미지원이면 `evidence.exec.resources{enforced: false}` 기록 — 보장으로 쓰지 않음), `resources_observed` = 관측치. **chain 전체 비용 상한은 없다**(run 단위 예산뿐 — 정직 서술); 발표문 규모의 증명 task는 별도 run(chain) 안내. 측정은 C/C++/Rust strata 뒤 #409 사전등록, `inconclusive` 정식 | §3.5 |
| K-F7 | **스킬 배포·kit 기본 포함 금지(D-F5 r1).** 후보 비교(§3.6 표): Theorem `add-project`(서비스 등록)·`adding-a-proof`(기여 위생)·`r-irbe/proof-skills`(Lean 4 — 지식 저장·MCP 구성을 포함하므로 **전체 패키지 반입 금지**, proof 스킬만 선별; AGENTS.md 메모리 엔진 금지)·`michael-denyer/agent-formal-verify`(TLA+/Lean/Kani — GPL-3.0이라 kit 동봉 불가, team tier pin은 가능). 전부 R14 `team` tier source pin(`skill_sources[{kind: git, url, commit}]` + 트리 digest, 1b)으로만, `custom` 배너, host export는 명시 호출 전용. kit `assets/skills/`에 넣지 않는다(원칙 6·제3자 유지·라이선스·본문이 외부 서비스 등록·네트워크 빌드·`apt`·외부 PR을 지시 — worker 명령이지 gate 경로가 아니다, R14 K-S13) | §3.6 |
| K-F8 | **배치: 1a·1b·3단계 밖, 5단계 이후.** 1a가 막지 않는지 점검표(§3.8)로 확인: `exec` kind 예약 + **exec 행에 `error` rework key 추가(정본 개정, 코드 0)**·4등급·exec profile 네트워크 차단(checker는 오프라인)·`evidence.exec` 스키마·`blocked` enum(신설 없음)·profile strict 스키마의 `verification:` 키 추가 경로(kit 릴리스, G15 규칙)·`evidence.tree.changed_paths[]`(K-P4가 1a에 넣음). 배포 profile 11종에 C/C++/Rust fuzz target 스택이 없어 **당장 붙일 프로젝트가 없다** — "확장 지점만 열어 둔다" | §3.8 |
| K-F9 | **검증 신뢰 집합과 receipt 계약(A#2·#3·#4)**: 신뢰 집합 = {checker 바이너리((ii) pin), wrapper·판정 parser·build 지시(대상 트리에 있으면 `verification.targets[].trusted_paths[]`에 경로+digest pin), 허용 가정 allowlist(`allowed_assumptions_digest`), 속성·semantics}. wrapper가 대상 sha 트리의 스크립트이면 그 경로는 신뢰 집합이라 worker 변경은 `verification_target_changed` block이고, 제어기는 실행 전 pin digest와 checkout 바이트를 대조한다(불일치 = `fail(trust_set_changed)`, `unavailable` 아님). receipt 스키마 `proof-check/1`은 §3.2; 제어기 유도: 기대 집합(pin된 statements 디렉터리에서 그 sha에 대해 생성된 fingerprint 집합)과 receipt 집합이 **정확 일치**하고 전부 `proved` → `proved`; 하나라도 `assumptions ⊄ allowlist`·`admitted > 0` → `lint_fail`; `refuted` → `refuted`; 그 외 `open`; 누락·중복·초과·parse 실패·unsafe 설정 → `fail`. **정직 서술**: 1단계(무강제)는 신뢰 집합의 OS 보호가 없으므로 결과를 `evidence.verify`의 일반 gate로만 기록하고 "형식 검증 보증"으로 표시하지 않는다(D-F7 r1); 보증 표시는 3단계 Landlock + 5단계 `verification.targets[]` 이후 | §3.3·§3.4 |

---

## 0.1 이 라운드에서 확인한 외부 사실 — B의 사실 확인

| 대상 | 확인한 것 | 출처 |
|---|---|---|
| **발표 원문** | Anthropic 연구 글 "LLMs are making formal software verification feasible at a much larger scale", **2026-10-22**, Frontier Red Team(저자에 Keane Lucas·Nicholas Carlini·Jason Gross 등), 협력사 Theorem(theorem.dev). 핵심 주장: "**239** fuzz-test entry points across **123** OSS-Fuzz libraries"에 대해 "won't crash for *any* input less than **64 MB**"를 Rocq로 기계 검증. 증명 총량 약 1.8억 줄(전형적 증명 약 60만 줄), 바이너리 중앙값 1.8만 RISC-V 명령. 발견 버그는 "**hundreds of bugs**"(정확한 수 없음). 사례: 한 라이브러리의 카운터 underflow → 압축 해제 중 OOB write; libexpat 기지 취약점 재발견 | https://www.anthropic.com/research/formal-verification |
| **정정 1(수치)** | 사용자 요약 "239개 버그"는 **239개 진입점**의 혼동. 라이브러리 123은 맞다 | 위 |
| **정정 2(범위)** | 증명 대상은 소스가 아니라 **컴파일된 static riscv64 musl 바이너리**(clang 20.1.8), 단일 스레드·고정 메모리 예산·Linux 프로세스 모델(LPS). 발표문 자신의 한계: "'Formally verified' does not mean 'bug-free'"; glibc·동적·x86/ARM 배포본에는 적용되지 않음; ASan이 못 잡는 메모리 오류·검증 안 된 진입점·dead code·호출자 오염은 밖; 보상 해킹(프로그램을 trivial하게 만들어 증명 가능하게 하는 patch)을 감점·감사했다고 기술 | 위 |
| **trusted base** | "RISC-V·Linux 프로세스 semantics, 정확한 theorem statement, Rocq proof checker"(각주: checker는 하드웨어·OS·OCaml 컴파일러에 의존). 즉 **증명을 쓴 LLM은 신뢰 대상이 아니다**(K-F4의 전제) — 단 statement가 현실과 맞는지는 사람·사양의 몫 | 위 |
| **공개된 것** | (1) `theorem-labs/oss-verify-proofs`(**MIT**, ★169, 커밋 8): "61 entry points in 26 libraries have proofs"; OSS-Fuzz 1,381 프로젝트 중 427 빌드 가능, harness 2,148, statement 20,164 중 **proved 202**·known false 5·blocked 229·open 19,728; Rocq **9.2.0**; statement 종류 agreement(sanitizer 빌드 == plain 빌드, 오류 0)·halts(허용 종료); 검사는 `./oft fetch` + `./oft check`(Docker, `--network none`, checker 이미지 sha256 pin, **최대 20 GiB 메모리·16코어**); 증명 규칙: axiom·parameter·`Admitted`·plugin·timeout 금지(`oft lint`), 허용 라이브러리 Corelib/Stdlib/Ltac2/LPS/stdpp/Flocq/rocq-read-file; `--rocqchk` 독립 재검사는 "hours for one proof". 최상위에 `AGENTS.md`·`.claude/skills/adding-a-proof/`. (2) `theorem-labs/rocq-linux-process-semantics`(MIT) — LPS. (3) `theorem-labs/oss-verify`(**Apache-2.0**, ★78) — 서비스 등록 저장소, `.claude/skills/add-project/SKILL.md`, `AGENTS.md`. (4) 보조: `rocq-structured-output-print-assumptions`(MIT), `static-asan` | https://github.com/theorem-labs/oss-verify-proofs , https://github.com/theorem-labs/oss-verify , https://github.com/theorem-labs (33개 저장소 전수 열람) |
| **공개되지 않은 것** | 증명을 **생성**한 파이프라인(LLM 에이전트 하네스·탐색·보상)은 어느 저장소에도 없다(`docs/proving.md`는 디렉터리 형식·허용 라이브러리·검사 절차만; "`check:` data … written by CI or a maintainer, never by the author"). 미패치 버그를 드러낼 증명은 비공개. 따라서 공개 자산으로 제3자가 할 수 있는 것은 "기존 증명 **검사**"와 "손으로(또는 자기 에이전트로) 쓴 증명의 기여"이지 "Theorem의 증명 생성기 실행"이 아니다 | 위 |
| **스킬 이름** | **"proof-skills"·"agent-formal-verify": `[미확인]`** — theorem-labs org 33개 저장소 이름·발표문·`oss-verify`/`oss-verify-proofs` README·웹 검색(두 이름 정확 일치) 어디에도 없음. 검색이 돌려준 것은 무관한 제3자 스킬(`petekp/agent-skills/formal-verify`·pstack `create-formal-verification-skill`·Lean 4 스킬팩). 발표문이 말하는 "Claude skill"은 `oss-verify/.claude/skills/add-project/SKILL.md`(이름 `add-project`) | §0.1 검색 결과·org 열람 |
| **두 스킬의 실제 동작** | `add-project`: 유지관리자에게 "무엇이 올바른가"(진입점·신뢰/비신뢰 입력·최대 입력 크기·malformed 기대·속성)를 **묻고**, fuzz target 작성 규칙(`abort()`로 속성, `-1` 반환 금지, coverage witness·mutant 확인 — `clang`·`llvm-cov`·`qemu-riscv64` 필요), 빌드 이식(`Dockerfile`·`build.sh`), `project.yaml`, `tools/validate.py`·`tools/check --no-shell --twice`(**"builds the Dockerfile with network access, so read the Dockerfile first"**), PR 준비(유지관리자가 직접 열고 "I am a core maintainer"·terms 수락). 지원 언어 c/c++/rust/python/go, **Python·Go는 statement 보류**. `oss-verify/AGENTS.md`: 저장소를 대상 프로젝트 **옆에 clone**해 거기서 작업, `projects/<name>/`만 변경. `adding-a-proof`: 증명 디렉터리 배치·불필요 파일 제거·라이선스 줄·`./oft generate`·`oft lint`·`oft check`·`git commit -s`. **둘 다 증명을 생성하는 스킬이 아니다** | 두 SKILL.md·AGENTS.md 원문(raw.githubusercontent.com) |
| **서비스** | OSS Verify: Theorem이 등록된 OSS 프로젝트의 fuzz target을 자기 파이프라인으로 증명하고 결과(버그·patch)를 `primary_contact`에 **비공개 이메일**로 보냄(공개 일정 없음, "AI-generated findings and patches can be wrong"). 자격: core maintainer·OSI 라이선스·공개 git·fuzz target ≥1. 비용 미기재(스폰서 언급). 제어기가 관측할 수 있는 API·CI check는 `[미확인]` | `oss-verify` README |
| **v2 배포 profile과의 교집합** | v1/v2 배포 profile 11종(android·flutter·generic·ios·ktor·nextjs·node·python·react-native·spring·typescript; capability 선언 `_react-web`·`_webview-json-rpc`는 profile이 아님) 중 C/C++/Rust 정적 fuzz target 스택은 **0개**. Python은 Theorem 쪽에서 보류 | `references/v1@b421c977/profiles/` |

**결론(B)**: "Claude Code라면 proof-skills, Codex라면 agent-formal-verify를 사전 설치하라"는 **발표문에 없다**. 공개 스킬 2개는 Theorem **서비스 등록·기여** 절차이고 증명 생성기는 비공개다. agentFlow가 가져올 수 있는 것은 (i) "checker가 kernel로 검사하므로 LLM이 쓴 증명을 신뢰할 필요가 없다"는 **구조**(제어기 관측 gate와 정확히 같은 모양), (ii) statement·semantics를 pin하고 에이전트 쓰기 밖에 두는 **보호 규칙**, (iii) 제3자 스킬을 team tier로 pin해 붙이는 **R14 경로**다. kit 기본 포함·이름이 확인되지 않은 스킬 참조는 하지 않는다.

---

## 1. 요구·제약

### 1.1 정본 §0.1에 추가할 R15 문안(제안)
| # | 요구 |
|---|---|
| R15 | **스택 선택은 보이는 선언이고 탐지는 제안이다.** 프로젝트의 스택(profile·root·provision_root) 집합은 팀 pin 파일에 선언되거나 `start`가 `auto`로 pin하되 어느 경우든 `bundle.pinned.profile.stacks[]`에 **왜 선택됐는지(순서·신호·불일치·override)**가 fact로 남고, 팀 선언이 있으면 env는 진단이며, 탐지기는 읽기 전용 제안이고 오탐지 수정은 한 턴(대화)·한 파일(`team.yaml`)·staging 한 줄로 된다. 모노레포는 스택 여러 개이고 gate·테스트는 스택 root, provisioning은 `provision_root` 기준이며, 어느 스택의 gate를 돌리는지는 pin된 선언과 제어기가 기록한 변경 경로 fact만의 결정적 함수(역방향 의존 폐쇄, 미분류·절단·빈 집합은 `all`, 기본 `all`)가 정한다. 1a는 단일 스택 실행이고 다중 선언은 rc 2다. 노드 단위 스킬 선택은 R14 `routed` 출처에 스택 축을 더한 것이고 전부 pin·ledger 입력이다(task 산문 제외, 명시 concern 유지). **형식 검증**(기계 검사 증명)은 코어 kind가 아니라 `exec` node type·subgraph로 들어오며, 제어기가 4등급 분류·exec profile 아래 재실행한 checker의 receipt(검증 신뢰 집합 pin + source sha → binary digest → statement fingerprint 결속 사슬 + 기대 집합 정확 일치)만 evidence이고(속성·semantics·wrapper는 에이전트 쓰기 밖), 제3자 증명 스킬은 team tier pin으로만 붙는다(kit 기본 아님). 1단계는 일반 gate 관측으로만 기록하고 보증으로 표시하지 않으며, 1a는 확장 지점만 연다 |

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
- 원칙 1·2·6·7, INV-1~6(+R13 INV-7~9), §7.1 `start`가 profile을 v1 규칙으로 1회 선택해 `bundle.pinned.profile{digest, selected_by: env|explicit|auto, env_value, fallback_reason, config_root, groups[]}`로 pin(G8, #236 변경), 이후 env 재해석 없음(#238). profile 계열 YAML strict 거부(G15, #300), gate 키 7개 밖 거부(#325), `architecture-lint` gate 제외(P15), `execution: ci` 필수 gate 1단계 로컬 실행(#255), 4등급(G4: #286·#377 변경), `unavailable`(G5), verify 환경은 대상 sha(uv.lock@sha), `test_paths[]`·`test_config_paths[]`·`provision`/`packages[]` 신설 키.
- §10.1 kind 닫힌 집합·`exec`(5단계)·§10.4 T0–T3·exec profile(네트워크 항상 차단·HOME 없음·env 3종)·node type 선언·"in-process 플러그인 없음"·"모델을 띄우는 kind는 `agent_step`·`review`뿐"(V18), D-G5(profile `gates[]` 선언분만 gate), V20(필수 exec는 `done` 지배자), §10.6 treatment digest 구성, §10.9 `when` 5단계 재제안.
- §9 `evidence.verify` 조건 4종·receipt/adoption 분리·캐시 키, `evidence.exec` 필드, `evidence.integrity` flag 집합(`composition_changed`·`write_scope_violation`·R12 `team_pin_changed`·R14 `skill_changed`), §13 "스킬 동반 스크립트는 분류된 실행 파일이 아니다"(R14 K-S13).
- R12 r1 U2(공유는 `team.yaml` 하나, 등록은 기계 로컬), `team.yaml{kit, profile, composition, policy_envelope}` 스키마 allowlist; R14 r0 tier 5+1·attach overlay·`render.emitted`·네 경로·설치 등급 staging(D-S6·D-S15, 리뷰 #7·#8·#15로 r1에서 수정 예정 — R15는 R14 r1이 확정하는 staging·principal 계약을 **그대로 상속**하고 독자 계약을 만들지 않는다).
- R11 r1: 발화 분류는 에이전트 선언, 제어기는 닫힌 동사의 구조적 전제만; `authorized_by.kind`는 CLI principal 유도; 인간 의사의 machine proof 없음(#162).

### 1.3 v1 사실 — "설치할 때 스택을 보고 스킬이 깔린다"의 실체
1. **탐지 = 루트 1개의 분류기**(`lib/profile-detection.mjs` ↔ Python `detect_profile`, 공유 fixture `tests/fixtures/profile-detection.json`으로 동일성 고정 — 기준 스냅샷에 fixture 파일은 없고 test만 있음). 신호와 우선순위(test에서 확인): `package.json`→node, +`tsconfig.json`→typescript, `dependencies.react-native`→react-native(**gradle보다 우선**), `pubspec.yaml`의 `sdk: flutter`→flutter(순수 dart 제외, 루트 gradle보다 우선), `build.gradle(.kts)`의 `com.android.application|library`→android(#10: "모든 Gradle을 Android로 잡지 않는다"), `io.ktor.plugin`→ktor, `pom.xml` `org.springframework.boot`→spring, `pyproject.toml`→python, `Package.swift`→ios, 신호 0→generic, non-UTF8·BOM 동일 처리. **모호**(`settings.gradle.kts`만, `kotlin("jvm")`만) → 명시 `--profile` 필요(`test_skills_explicit_profile_bypasses_ambiguous_detection`·`test_explicit_profile_overrides_ambiguous_detection_and_survives_reinstall`); `pyproject.toml`+`package.json(next)` 공존 → 탐지 오류(traceback 없이, `test_profile_commands_report_detection_errors_without_tracebacks`). 즉 두 매니페스트가 한 루트에 있으면 v1은 고르지 못한다.
2. **설치 시 1회 고정·재설치는 옛 선택 보존**: `kit.json.profile{selected, selected_by}`·index `selection{mode: filtered, profiles[]}`가 정본이고, 재설치는 탐지 결과보다 **이전 선택을 우선**한다(`test_plain_reinstall_preserves_filtered_selection_over_detected_profile`·`test_reinstall_preserves_previously_selected_profile_skills`; 예외: 선언 없이 Clean 기본을 받던 프로젝트는 stack 계약으로 "switched" 안내 — `test_undeclared_legacy_stack_install_switches_on_reinstall`). 다중 profile은 `--profile a --profile b`의 **union + dependency closure**(`test_multi_profile_install_uses_union_and_dependency_closure`; #135·#150·#174·#182·#47 — group을 profile별로 소유, 어휘 순서 무관), 그러나 **root 개념이 없다**: 모든 gate는 저장소 루트에서, `gate_variants`의 build tool 판정도 루트 파일만.
3. **런타임 선택 규칙**(#236·#238): `AGENT_FLOW_PROFILE` 최우선 → 명시 → `auto` 설치 탐지 → unknown env generic fallback; unknown kit 오류·malformed 진단 구분; config_root/worktree root 분리. runner·status·완료 판정이 한 규칙을 공유. v2 G8은 이것을 `start` 1회 pin으로 옮겼다.
4. **스킬 설치·활성은 세 층**(R14 §1.3 그대로): profile `skills.install` → 카탈로그; 활성은 `required_review` group selector(#135)·frontmatter·배치(#109); 전달은 경로 적기(`UPSTREAM.md`). external vocabulary routing은 "같은 변경을 다른 언어로 적으면 required 집합이 달라졌다(영어 6 / 한국어 4)"는 실측 때문에 task 문구로 required를 올리지 않는다(`_schema.yaml` `external` 주석·#182).
5. **숨은 기본값**: `generic` 상시 설치(#147); 지원 스택은 `architecture.mode: stack`(없으면 Clean) 기본(`test_stack_profiles_install_their_architecture_by_default`·#255·#233); `local-skills` 배치 활성(#109).

### 1.4 AGENTS.md "하지 않을 것"과의 대조
| 항목 | 이 제안 |
|---|---|
| 사전 차단 2규칙 밖 확장 금지 | 확장 없음. 영향 스택·statement 보호는 제어기 관측(diff 경로)·integrity flag·sandbox이지 셸 차단이 아니다 |
| lifecycle 면제에 새 명령 금지 | `af stack *`·exec node type 명령은 비면제(§4.3). 복구 동사 불변 |
| 손상·미지원 스키마를 빈 상태로 읽기 금지 | `stacks[]`·탐지 fixture·node type·receipt 손상은 오류(빈 스택·빈 verdict로 읽지 않음, V29·V33) |
| 4등급 밖 실행 파일 금지 | checker는 (ii)/(iii)로 분류된 argv만; Docker 경유는 gate 불가(K-F3). 스킬 동반 스크립트는 R14 K-S13 |
| 자기 신고를 완료 증거로 쓰지 않음 | 증명 "완료"는 제어기가 재실행한 checker receipt만(K-F3); 에이전트의 "증명했다" 보고·`.finished`·spool exit 0은 라우팅 전용 |
| 메모리 엔진·자동 승격 금지 | `default` 승격은 원칙 6 경로뿐; theorem 스킬은 team tier `custom` 배너(K-F7) |
| 비용 ledger | 증명 작성 호출도 `cost.call` 선기록·확정; host 세션 결측은 `null`(K-F6) |

---

## 2. A. 스킬 프로비저닝

### 2.1 v1 방식의 실패 모드 — 원장·이슈·guard로 분류
| 실패 모드 | v1에서 어떻게 일어나는가 | 근거(원장·guard) | R15 처분 |
|---|---|---|---|
| **오탐지·모호** | 루트 1개 분류기. 한 루트에 매니페스트 2개(`pyproject`+`package.json`)면 오류, gradle만 있으면 모호 → `--profile` 강제. 신호 우선순위(RN>gradle, flutter>gradle)는 fixture로 고정됐지만 **왜 그렇게 골랐는지**는 kit.json `selected_by: auto` 한 단어뿐 | #10·#147, `test_cli.py` detect 11건, `test_profiles.py` 탐지 fixture·non-UTF8 | 탐지 결과에 `signals[]`(경로·규칙 id)와 `confidence`를 붙여 **제안**으로 내고 pin에 기록(K-P1·K-P2); 모호는 후보 목록 + 확정 명령 |
| **모노레포·다중 스택** | union은 가능하나 root가 없어 모든 gate가 루트에서 돌고(`cwd` = 저장소 루트), `path_globs`가 어느 스택 것인지 구분 없음, build tool 충돌은 local gates 강제 | #135·#150·#174·#182·#47·#49, `test_server_build_tool_and_local_gate_precedence`, `test_multi_profile_install_uses_union_and_dependency_closure` | `stacks[{profile, root}]`(K-P3), gate cwd=root, 영향 규칙(K-P4), routed에 스택 축(K-P5) |
| **스택 변화 후 stale** | 설치 시 1회 탐지·재설치는 옛 선택 우선. 스택이 바뀌어도(모듈 추가·프레임워크 교체) 사용자가 알 길이 없고 v2 G8은 run마다 재탐지하므로 반대로 **확정된 선택과 탐지가 어긋날 때의 처분이 없다**(GP1) | `test_plain_reinstall_preserves_filtered_selection_over_detected_profile`·`test_undeclared_legacy_stack_install_switches_on_reinstall`, G8 | pin은 선언(팀)이 이기고 불일치는 `bundle.pinned.profile.stacks[].disagreement` + W-P2 + `doctor`(K-P2) — 차단 아님 |
| **숨은 기본값** | `generic` 상시·Clean/stack 아키텍처 기본·`local-skills` 배치 활성·외부 어휘 라우팅(설치된 것이 후보) | #147·#233·#255·#109·#148·#166 | K-P6: fallback 사유 기록·필수 gate 0 배너·R14 처분(#233 이관·#109 변경·외부 어휘 5단계 재제안) |
| **중복** | 다중 profile union의 dependency closure(`clean-architecture-core` 공통)·외부 domain id 충돌(#174)·host 사본(개인 `~/.claude/skills`가 project를 가림) | #174·#49·R14 §1.3 (3) | R14 V23·V25(shadowing·중복 오류)가 담당; R15는 스택별 `skills.install`을 미리보기 한 표로(§2.6) |
| **로드 불확실** | 경로를 적고 읽었는지 hook으로 관측(#181) | R14 §0.1 정정 | R14 K-S2·K-S3(제어기 주입 + fact)로 닫힘. R15는 "어느 집합이 선택됐는가"의 불확실만 다룬다 |
| **env 좌우** | `AGENT_FLOW_PROFILE`이 runner·status에서 매번 읽힘 | #236·#238 | G8(`start` 1회 pin)로 해결됨 — R15는 순서에 `team` 단계를 끼운다(§2.3) |
| **탐지 입력 손상** | malformed JSON·BOM → 오류(traceback 없음) | `test_profile_commands_report_detection_errors_without_tracebacks` | 유지: 손상 신호 파일은 그 후보를 `error`로 보고, `start`는 rc 2(빈 후보로 읽지 않음, V29) |

### 2.2 대안 비교
기준: ① 결정성(INV-1·2 — Decision 입력이 ledger·pin뿐인가), ② 측정(원칙 6 — strata/treatment 구분이 서는가), ③ 팀 일관성(동료가 같은 선택을 받는가), ④ host 중립(R12 K1), ⑤ 1a 비용, ⑥ 사용자 체감(오탐지 가시성·stale·마찰).

| 대안 | ① | ② | ③ | ④ | ⑤ | ⑥ | 판정 |
|---|---|---|---|---|---|---|---|
| (a) 설치 시 탐지 고정(v1) | ○(kit.json 읽기) | △(설치 시점 strata) | ✕(기계 로컬 kit.json) | ○ | 낮음 | stale·재설치 의존·활성 run 중 수정 불가(설치 차단) | 기각(단독) |
| (b) run 시작 탐지 + pin(v2 G8 현행) | ○ | △(run마다 흔들릴 수 있음) | △(`team.yaml.profile` 있을 때만) | ○ | 0(이미 결정) | 오탐지가 **매 run 조용히** 반영; 브랜치·동료 간 다른 선택 | 단독 부족 |
| (c) 탐지는 제안, 사용자 확정 | ○(선언 pin) | ○(선언 = strata) | ○(tracked) | ○ | 낮음(읽기 명령 + 스키마) | 첫 설치 1회 확인(대화 미리보기); 미확정 상태 처리 필요 | **채택(정본)** |
| (d) 노드 입력 기반 결정적 선택 + 기록 | ○(입력이 fact·pin일 때만) | ○(데이터, treatment 밖) | ○ | ○ | 높음(5단계 routed) | 노드마다 "왜 이 스킬인가"가 보임; **gate 집합은 대신 못 정함**(V09: run 수준 계약) | 채택(5단계, 스킬에 한정) |
| (e) 혼합 = (c) 정본 + (b) pin + (a)의 설치 시 제안 표시 + (d) 노드 선택 | ○ | ○ | ○ | ○ | 낮음(1a는 (c)+(b)) | 확정 1회·불일치 배너·수정 한 턴 | **추천** |

추천 근거 한 줄씩: 결정성 — Decision은 어느 안에서도 ledger만 읽지만 (b)만으로는 "같은 저장소·다른 체크아웃 상태"가 다른 pin을 만들어 동료 간 재현이 깨진다(③). 측정 — 스택은 strata이므로 선언이 있어야 층화가 안정된다(K-P8). host 중립 — 선언·pin·탐지 모두 host 입력이 없다. 1a 비용 — (c)의 1a는 읽기 명령 3개·스키마·pin 필드·배너뿐이고 쓰기 동사는 R14 설치 등급 경로를 1b에서 공유한다(K-P9).

### 2.3 모델: stack = (profile, root) — 선언·탐지·pin
**`team.yaml`(R12 r1 §5.2·R14 r1 §2.2의 v2.7 형태에 `stacks[]`·`policy_envelope.stacks/verify/require_gates` 추가; `profile: <id>`는 sugar)**
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7", pin: compatible}
stacks:                                             # 생략 + profile: python == stacks: [{id: default, profile: python, root: .}]
  - {id: api,    profile: python,     root: services/api, provision_root: services/api, gates_always: false}
  - {id: web,    profile: nextjs,     root: apps/web,       provision_root: ., depends_on: [shared]}   # 중앙 lockfile(A#8)
  - {id: shared, profile: typescript, root: packages/shared, provision_root: .}
  - {id: repo,   profile: generic,    root: ., gates_always: true}     # 선택: 루트 공통 gate(lint 등)를 항상
composition: {id: core-stage1, version: 1}
skills: []                                          # R14
policy_envelope:
  verify: {stacks: affected}                        # 팀이 depends_on을 선언했을 때만 affected; 기본(미선언) = all
  require_gates: warn                               # refuse면 CLI로 낮출 수 없다
  stacks: {allow_override: []}                      # [explicit|local|staging] — 팀 선언이 있을 때 개인 override 허용 종류
```
- 규칙: strict 키(#300·V29), `id` 유일·`[a-z0-9-]`, `root`·`provision_root`는 checkout 상대 정규화 경로(`..`·절대 경로·symlink 구성요소 거부; `provision_root` 기본 = `root`, 상위 자동 탐색 없음), 중첩 허용(`.`과 `apps/web` 공존), 같은 `(profile, root)` 중복 거부, `depends_on` 비순환·기존 id만, `profile`은 내장 카탈로그 또는 `.agent-flow/profiles/<id>.yaml`(custom)이어야 하고 `<id>.local.yaml` override는 **스택별**로도 둘 수 있다(`profiles/<id>@<stack-id>.local.yaml`; 병합 순서 = profile 원문 → `<id>.local.yaml` → `<id>@<stack>.local.yaml`, 키 단위 deep-merge·리스트는 치환, 최종 canonical 바이트의 digest가 `stacks[].local_override_digest` — D-P3 r1). `gates_always: true`는 diff와 무관하게 영향 스택에 포함. 개인 스택 override 파일은 `.agent-flow/stacks.local.yaml`(untracked, R14 `skills.local.yaml` 동형; 병합 단위 = stack `id`(같은 id는 치환·새 id는 추가·`remove: [id]`), 파일 삭제 = 팀 선언 복원; 팀 선언이 있을 때는 `allow_override: local`이 있어야 적용 — D-P4 r1).
- **탐지기 `af stack detect [--json] [--max-depth N]`**(일반, 쓰기·네트워크 0): leader(또는 int ws) 작업 트리를 `policy.detect.max_depth`(기본 3 `[추정]`)까지 걷되 `.git`·ignored 경로·`node_modules`·build 산출물은 건너뛰고, 디렉터리마다 v1 분류기 규칙(§1.3 (1), fixture 이관)을 적용해 후보 `{root, profile, signals[{path, rule}], confidence: exact|ambiguous|error}`를 낸다. 루트 1개 모델의 자연 확장이며 **아무것도 기록하지 않는다**(journal도 아님). 손상 신호 파일은 `error` 후보(빈 결과로 읽지 않음).
- **`start`의 선택 순서(G8 개정, A#7)**: **팀 선언(`team.yaml.stacks[]` 또는 sugar `profile:`)이 있으면** (1) 팀 선언이 정본 → (2) `policy_envelope.stacks.allow_override`에 열거된 종류만 덮어쓴다(`explicit` = `--profile <id>[:<root>]`, `local` = `stacks.local.yaml`, `staging` = `af stack confirm|set`; 허용되지 않은 override 입력은 rc 2가 아니라 **무시 + 배너 W-P5**이고 pin에 `ignored_overrides[]`로 남는다), env `AGENT_FLOW_PROFILE`은 **항상 진단만**(팀 파일이 같은 gate 집합을 보장한다는 요구가 env 한 줄로 깨지지 않게; #236 처분 변경 사유 추가). **팀 선언이 없으면** env(단일 스택 `{default, <id>, .}`, v1 호환) → `--profile` → staging → `stacks.local.yaml` → `auto`(탐지 후보 중 `exact`만 + W-P1 "확정되지 않은 스택 — `af stack confirm --from-detect`") → 후보 0이면 `generic{root: .}` + `fallback_reason: no_signals`. `auto` 단계에서 `ambiguous`가 하나라도 있으면 **rc 2** + 후보 목록 + 확정 명령(1a에 존재: staging 층), run·claim·ws 잔류 0(#81). 팀 선언이 있으면 탐지는 **비교 전용**(불일치 → `disagreement{unpinned[], missing_signals[]}` + W-P2; 차단 아님). **1a 추가 규칙(K-P9)**: 최종 `stacks[]`가 2개 이상이면 rc 2 "multi-stack verify는 1b"(선언·탐지 무관).
- **pin**: `bundle.pinned.profile{stacks[{id, profile, digest(원문 바이트), root, provision_root, depends_on[], gates_always, selected_by: env|explicit|team|local|staging|auto|fallback, overrides_team, ignored_overrides[], signals[], disagreement|null, local_override_digest|null}], policy{verify.stacks, require_gates, require_gates_reason|null}, detect_rules_digest, stacks_declaration_digest}` — `detect_rules_digest`는 kit 내장 분류 규칙의 digest(재현용), `stacks_declaration_digest`는 선언 입력(team ∪ local ∪ staging) canonical 바이트의 digest(staging CAS 입력). 영향 규칙이 읽는 것은 이 pin과 `evidence.tree.changed_paths[]`뿐이다(A#6). 이후 `status`·`continue`·`verify-done`은 재탐지·재해석하지 않는다(INV-1). `status` 카드는 pin과 `unconfirmed`/`disagreement` 플래그만 보여주고 "지금 탐지" 값은 `doctor`·`af stack detect`만 낸다(D-P9).
- **1인 사용 마찰**: `team.yaml`이 없고 exact 후보가 정확히 1개면 `auto`로 그냥 돈다(v1과 체감 동일) — 다른 점은 pin에 `selected_by: auto`·signals가 남고 배너가 한 줄 붙는 것뿐이다. 후보가 2개 이상이면 1a는 rc 2 + `af stack confirm --from-detect --select <profile>[:<root>]`(한 줄, staging)이고 1b부터 다중 pin이 된다. 배너는 R14 리뷰 #16을 받아 **처음 보는 pin·변경·불일치**에만 크게, 반복 run에는 `status` 카드의 badge로 줄인다.

### 2.4 모노레포·다중 스택·스택 변화
- **gate 실행 위치(1b)**: run-scope `verify`는 영향 스택마다 verify checkout의 `<root>`를 cwd로 `gates[]`를 돈다. `test_paths[]`·`test_config_paths[]`·`activation_roots`·`path_globs`는 root 상대; `provision`/`packages[]`·lockfile은 **`provision_root`** 기준이고(A#8) 거기에 lockfile이 없으면 상위를 **찾지 않는다**(선언 조건부 PATH 규칙 그대로; 공유 lockfile은 `provision_root: .`로 선언). 같은 `provision_root`를 가진 스택들은 provisioning을 1회만 하고 캐시를 공유한다(캐시 키 ⊕ `provision_root` lock digest); gate 캐시 키 ⊕ `stack_id`.
- **영향 규칙(K-P4, A#5·#6)**: `evidence.tree`에 `changed_paths[]`·`changed_paths_digest`·`changed_paths_truncated`·`diff{base_oid, target_oid}`를 제어기가 collect 때 기록한다(이미 `write_scope_violation` 판정에 같은 diff를 계산한다). **생성 규칙(고정)**: `git -c diff.renames=false -c core.quotePath=false diff-tree -r --name-only -z --no-renames <base_oid> <target_oid>`(제어기 git env §7.2 아래; rename은 삭제 경로 + 추가 경로 **둘 다**, 삭제 경로 보존 — v1 `test_profile_routing.py:778` 계보), 경로는 raw 바이트(NUL 구분, 인용 없음), 바이트순 정렬·중복 제거, digest = sha256(정렬 목록 NUL join); 상한 `policy.changed_paths_max`(기본 4,096 `[추정]`) 초과 시 접두 압축 + `truncated: true`. `affected`는 **pin과 그 fact만**의 순수 함수(`next()` 안, INV-1): `touched`(root ≠ `.`인 스택 중 경로가 걸린 것 ∪ `gates_always`) → 역방향 의존 폐쇄(`depends_on(s) ∩ A ≠ ∅`인 소비자를 고정점까지 추가) → `unclassified`(어느 non-`.` root에도 속하지 않는 변경 경로)가 있거나 `touched = ∅`이거나 `truncated`면 **`all`**. 정직한 한계: 경로에 드러나지 않는 영향(공유 빌드 스크립트·CI 설정)은 non-`.` root 밖이면 `unclassified → all`로 잡히고, 어떤 스택 root **안**에 있는 공유 파일은 `depends_on`·`gates_always` 선언으로만 잡힌다 — 선언이 없으면 놓친다. 그래서 기본은 `all`이고(D-P5 r1), `affected`는 팀이 의존 관계를 선언·검증한 뒤 켠다(CI principal도 `all` 권장, §16 예제 주석). fixture: rename·삭제·`core.quotePath`·`diff.renames` 설정 차이·non-UTF8 경로·절단.
- **review angle·skills.install도 스택 단위(1b)**: run-scope `review`의 angle 집합 = kit generalist ∪ 영향 스택 profile의 `review_angles[]`(R14 리뷰 M-6의 정의를 스택 합집합으로 확장; `path_globs` selector는 스택 root 상대), `skills.install` 카탈로그는 선언된 모든 스택의 합집합(dependency closure 1회, 중복은 R14 V25). reviewer 2+ 독립 조건(#25·#28·#30)은 angle 수와 무관하게 불변.
- **task scope(3단계)**: task `verify`는 그 task의 `base_oid..HEAD` diff로 같은 규칙; `integrate` 뒤 run-scope `verify`는 int diff. plan validator는 task `write_scope`가 스택 root와 교집합이 없으면 배너(거부 아님 — 문서 task 등).
- **스택 변화**: (i) 에이전트가 run 안에서 새 매니페스트를 추가(`apps/mobile/pubspec.yaml`)하면 그 run의 pin은 불변이고 다음 `start`의 탐지가 W-P2로 보고한다(정상 작업이므로 integrity flag 아님); (ii) `team.yaml` 자체 변경은 R12 `team_pin_changed`(기본 block) 그대로; (iii) 팀이 pin을 바꾸면 동료는 `git pull` 뒤 다음 run부터 — 활성 run은 bundle 사본으로 끝까지(§15); (iv) 사용자가 leader에서 매니페스트를 바꾸는 것은 status 축 drift(§7.2)이지 R15의 일이 아니다.
- **1단계(`max_tasks: 1`, int ws)**: 위 전부 성립(diff = `integration_base_oid..int HEAD`). 1a는 `stacks[]` 1개이므로 `affected ∈ {∅ → all, {s}}` = 그 스택 하나이고 함수·fact·fixture는 1a에서 완성된다; 다중 스택 **실행**만 1b(K-P9).

### 2.5 노드 단위 결정적 선택 — R14 `routed`에 스택 축
- R14 K-S12의 `routed` 출처(5단계)는 "pin된 profile 라우팅 표 × pin된 plan rev 경로 × task 텍스트"다. R15는 **task 산문(prose)을 뺀다**(v1 실측: 같은 변경을 다른 언어로 적으면 required 집합이 달라짐 — `_schema.yaml` external 주석·#182 "언어 무관"; task_terms는 **offered**(라우팅 힌트)로만) — 단 **구조화된 명시 concern은 유지**한다(A#10, D-P7 r1): `plan submit`의 `tasks[].concerns[]`는 pin된 plan rev의 필드(ledger fact)이고 v1 명시 concern 승격 계약(`test_skill_matching.py:617`·concern-only group `test_profile_routing.py:761`)을 보존한다. 입력 = pin된 `stacks[]` × profile `required_review[].path_globs`(스택 root 상대) × pin된 plan rev `write_scope`/planned paths/`concerns[]` × `evidence.tree.changed_paths[]`(3단계 task ws는 그 task의 것). 결과는 invocation 진입 시 `node.skills[]`에 append(`reason: routed:<stack>:<profile>:<group>`), `render.emitted`에 기록, `af skill list --node --run`에 표시. 다른 스택의 그룹은 매칭 대상이 아니다(스택 경계 = 라우팅 경계; #71 "플랫폼 경계" 계보). concern은 스킬 집합만 바꾸고 gate 집합·완료 자격은 바꾸지 않는다(원칙 1).
- R14 리뷰 #1·#3·#11 접점: routed 집합은 T(treatment)에 넣지 않고(데이터) `render.emitted`로 재구성 가능하게 한다; detach된 이름이 routed로 다시 붙는 경우 미리보기가 **원인별**로 보여준다(R14 r1이 정할 최종 집합 표시 규칙을 상속); per-render 예산 초과는 invocation 시점 실패 상태(R14 r1 결정)를 따른다.

### 2.6 가시성·오탐지 수정 UX
| 명령 | 효과 | 분류 | 단계 |
|---|---|---|---|
| `af stack detect [--json] [--max-depth N]` | 후보·신호·confidence 목록(제안) | 일반(읽기, 쓰기·네트워크 0) | 1a |
| `af stack list [--run <id>] [--json]` | pin 표: id·profile@digest·root·selected_by·signals·disagreement·필수/선택 gate 수·`skills.install` 수·(run 지정 시) affected | 일반 | 1a |
| `af stack check` | `team.yaml.stacks[]` ∪ `stacks.local.yaml` ∪ staging + 탐지 + 카탈로그를 V29–V31로 검사(쓰기 0) | 일반 | 1a |
| `af stack confirm --from-detect [--select <profile>[:<root>]…] [--dry-run]` / `set <id> --profile <p> --root <path> [--provision-root <path>] [--depends-on …] [--gates-always] [--local]` / `remove <id>` | **staging 층**(R14 K-S10 상속): runtime root `<common>/agent-flow/stacks-staging.json`에 pending 선언 append(`expected_declaration_digest` CAS; 활성 run 유무 무관, leader·설치본 쓰기 0); 다음 `start`가 자기 bundle에만 반영(`selected_by: staging`) + 배너 "pending — `af stack apply`". `--dry-run`은 `StackChange` JSON(스택 표 전후·영향 gate·`skills.install`·architecture contract·treatment 무변화)·쓰기 0. `--local`은 staging 항목에 `scope: local` 표시(apply 시 `stacks.local.yaml`로) | 일반(비면제; bound 자기 run·int ws cwd 허용) | **1a** |
| `af stack apply [--drop <seq>]` | staging을 `team.yaml.stacks[]` 관리 블록(바이트·주석 보존 편집) 또는 `stacks.local.yaml`에 반영 + journal(`skills.journal.jsonl`과 같은 파일, `op: stack.*`) + 자기 검증(`check` rc 0) | **적용**(설치 등급·leader cwd·활성 run 0·§15 lease; CI principal 거부; lifecycle 면제 없음) | 1b |
| `af doctor`(1b) | pin ↔ 탐지 diff, 미확정·불일치·필수 gate 0, 제안 명령 | 일반 | 1b |
| `af status` 카드 | `stacks: api(python) web(nextjs) · affected: api · unconfirmed 1 · gates 3/1` 1줄 | — | 1a |

- **대화 경로(R11 §2.1 분류표에 **C11** "스택 확정·수정" 추가 — R14 C10은 스킬; entry skill 문안 1a)**: "이 저장소 파이썬이야 Next 아니야" → (1) `af stack detect --json`·`af stack list`로 현재를 읽고, (2) `af stack set … --dry-run` 미리보기(스택 표 전후·영향 gate·`skills.install`·architecture contract·treatment 무변화·"진행 중 run 무영향, 다음 run부터"·staged)를 **한 줄**로 보여주고(R14 K-S9 동형; 경고가 있을 때만 경고 줄), (3) 대상·범위가 명시된 가역 요청이면 그 요청을 승인으로 인정하고 같은 명령 실행(staging), 팀 공유 영향(`apply` 필요)·새 custom profile·불분명하면 묻는다, (4) `af stack list` 보고. 금지: 확인 없는 `apply`·`team.yaml` 직접 편집(`team_pin_changed`가 잡는다). 존재 guard `test_entry_skill_has_stack_confirm_preview_and_confirm_rules`; 행동은 C-mid strata(S-stack 1건, 5단계 C-skill과 공유).
- **네 경로 수렴**: R14 §3.6·K-S9와 동일(의미 동등 — 파싱 결과·pin 동일; raw digest vs resolved digest 분리는 R14 r1 결정 상속). 수렴 guard는 1b(`apply`·선택기 포함).

### 2.7 숨은 기본값 제거
- `generic`: `selected_by: fallback` + `fallback_reason: no_signals|ambiguous_override`로만 pin; `generic`에는 P15 뒤 필수 gate가 0이므로 `done`의 ∀필수 gate 전제가 공허하다 — **`start` 배너 W-P3 "필수 gate 0: verify가 아무것도 증명하지 않음"** + `status` 카드 + `policy.require_gates: warn|refuse`(기본 `warn`). 사유를 구분해 기록한다(A#7): `require_gates_reason: unsupported_stack`(fallback·지원 밖 스택) / `declared_no_gates`(profile이 명시로 `gates: []` — 의도적 무검증). 팀 envelope가 `refuse`면 `start` rc 2 "gate를 선언하거나 팀 envelope를 바꾸라" — **CLI 옵션으로 낮출 수 없다**(r0 `--allow-no-gates` 삭제; §16 "초과 override는 pin이 이김"). `done` 전제 자체는 바꾸지 않는다(V10). 측정 지표 `runs_with_zero_required_gates{reason}`.
- 아키텍처 contract·배치 활성·외부 어휘: R14 처분(#233 이관·#109 변경·external 5단계 재제안) 그대로. R15가 더하는 것은 확정 미리보기에 "이 profile이 가져오는 `skills.install`·`architecture.contract`·review angles"를 한 표로 보여 "없으면 클린 아키텍처"가 **보이게** 하는 것.

### 2.8 측정
- 탐지기 정확도: `tests/fixtures/stack-detect/`(v1 `profile-detection.json` 의미 이관 — 파일은 기준 스냅샷에 없으므로 test 본문의 사례로 재작성 — + 모노레포 사례 ≥10: 중첩 root·매니페스트 2개 공존·build tool 충돌·Dart-only·RN+gradle·손상 JSON·BOM·non-UTF8)로 kit CI 결정적 검사(모델 없음). 분류 규칙 변경 = `detect_rules_digest` 변경 = fixture 개정.
- run 지표(§12 추가): `selected_by` 분포, `unconfirmed_stack_runs`, `disagreement_rate`, `affected_empty_rate`(→ `all` 폴백 빈도), `runs_with_zero_required_gates`, 스택별 verify wall time.
- #409: 스택은 strata 키. treatment 불변(K-P8).

---

## 3. B. 형식 검증 통합

### 3.1 사실 확인이 설계에 주는 것
| 사실(§0.1) | 설계 함의 |
|---|---|
| 신뢰 대상 = semantics·statement·checker; 증명 작성자(LLM)는 신뢰 불필요 | "제어기가 관측한 것만 gate"(원칙 1)와 같은 모양 — checker 재실행 = `evidence.verify`의 동형. 단 statement·semantics는 **에이전트가 바꿀 수 없어야** 그 성질이 유지된다(K-F4) |
| 증명 생성 파이프라인 비공개, 공개된 것은 statement·증명·checker | agentFlow가 "증명 생성"을 kit 기능으로 약속할 수 없다. 생성은 `agent_step` + 스킬(custom)이고 성공률은 측정 전 미지수 |
| checker는 Docker(`--network none`, 이미지 sha256 pin), 최대 20 GiB·16코어, 독립 재검사는 시간 단위 | gate 경로에서 Docker는 미분류(데몬·pull) → 프로젝트가 Docker 없는 checker argv(`rocq`/`rocqchk` 직접)를 (ii)/(iii)로 선언해야 gate(K-F3); 자원 선언·timeout 시간 단위(K-F5) |
| 증명 규칙: axiom·`Admitted`·plugin 금지(`oft lint`) | receipt에 `assumptions[]`·`admitted`를 넣고 비어 있지 않으면 `fail`(K-F3). `rocq-structured-output-print-assumptions`(MIT)가 같은 목적의 도구 |
| 공개 스킬 2개 = 서비스 등록·기여 위생; 본문이 clone·Docker 빌드(네트워크)·`apt`·외부 PR 지시 | R14 team tier로만, kit 기본 금지, worker 명령으로 취급(K-F7); 1단계 무강제 모드에서 leader 옆 clone은 보호 집합 밖이라 **탐지되지 않는다**(§7 공격면) |
| 서비스 결과는 비공개 이메일 | 제어기 관측 불가 → evidence 불가. 6단계 `ci_watch`형 관측은 공개 check가 있을 때만(`[미확인]`) |
| 적용 스택 C/C++/Rust 정적 fuzz target; 배포 profile에 해당 스택 0 | 1~3단계 수요 0. 확장 지점만(K-F8) |
| **세 갈래(r1, A#1)**: (a) 연구 성과(Anthropic·Theorem, 생성기 비공개) / (b) Theorem 서비스·checker(`oss-verify` 등록 스킬 2개 + `oft` Docker checker, 결과는 이메일) / (c) 독립 검증 스킬 `[리뷰 확인]` — `r-irbe/proof-skills`(Lean 4·Mathlib; 지식 저장·MCP 구성 포함, Apache-2.0)·`michael-denyer/agent-formal-verify`(TLA+/TLC·Lean·Kani; Claude Code·Codex·Pi; GPL-3.0-only) | (a)는 **구조**만 가져온다(checker가 kernel). (b)는 등록 절차(사용자 수동 또는 team tier 스킬로 **준비**)이지 로컬 증명기가 아니다. (c)는 R14 team tier source pin으로 붙일 수 있는 **실제 후보**이되 전부 `custom`(미측정)·제3자·라이선스 제약(GPL은 kit 동봉 불가)·(c)의 proof-skills는 메모리/MCP 구성을 **제외하고 스킬만** 선별(AGENTS.md 메모리 엔진 금지). 어느 것도 kit 기본이 아니다(K-F7). 사용자 지칭 대상과의 동일성은 `[미확인]` |

### 3.2 자리 — exec node type `proof-check`·subgraph `task-proof@1`(5단계)
- **node type(T2, 프로젝트 선언)** `.agent-flow/compositions/node-types/proof-check.yaml`:
```yaml
name: proof-check
version: 1
tier: project
argv: ["uv", "run", "--frozen", "tools/proof_check.py", "--statements", "verification/statements", "--proofs", "proofs"]   # (iii) lock@sha; rocq는 (ii) 경로 pin을 PATH(pin)로 받음
# required: 없음 — 필수성은 profile gates[]에 같은 argv가 있을 때만(D-G5, A#12). 없으면 라우팅 전용.
receipt: {schema: proof-check/1, verdict_enum: {forward: [proved, not_applicable], rework: [open, refuted, lint_fail], error: [error]}}
produces: [evidence.exec]
timeout_s: 7200                      # [추정] 증명 1건 수 시간; run wall time 상한이 우선. 초과 = error(@blocked, 비소비)
resources:
  required: {mem_gb: 20, cpus: 16, disk_gb: 20}   # [추정] 시작 전 여유 검사 + 동시 admission(제어기 spawn 경로)
  limit:    {mem_gb: 24}                           # 강제 상한(backend 미지원이면 enforced: false 기록)
scope: profile.verification.targets  # 적용 집합은 영향 규칙과 같은 함수(§2.4); ∅이면 not_applicable을 실행 없이 기록(D-F2)
```
- **receipt(닫힌 JSON, 제어기 지정 경로, `proof-check/1`)**: `{source_sha, build_recipe_digest, toolchain_digest, binary_digest, statements[{id, fingerprint, result: proved|open|refuted|error, proof_digest, assumptions[], admitted, wall_s, peak_mem_mb}], checker{name, version, digest}, semantics{lps_commit, digest}, trust_set_digest}`. verdict 유도는 제어기가 한다(K-F9): `source_sha ≠ 대상 sha`·`binary_digest ≠ 제어기가 같은 recipe로 재현한 값`·`trust_set_digest ≠ pin` → `fail`; 기대 statement 집합과 receipt 집합 불일치(누락·중복·초과·fingerprint 상이·빈 배열) → `fail`; 전부 `proved` → `proved`; 하나라도 `assumptions ⊄ allowlist`·`admitted > 0` → `lint_fail`; `refuted` 하나 → `refuted`; 그 외 `open`; 적용 대상 0 → `not_applicable`(실행 없이 제어기 기록 — D-F2); receipt 부재·parse 실패·timeout → `error`; verdict ∉ enum → `fail`(§10.1 규칙). 결속 사슬이 없는 receipt(외부 바이너리 증명 검사)는 `external_binary_check: true`로 표시되고 "현재 코드 검증"으로 읽히지 않는다(A#3).
- **subgraph `task-proof@1`**(scope task, exits `[evidenced]`): `work(agent_step, workspace: task, collector, rounds_max) → proof_check(exec) → verify(task) → review(task, 2+) → exit`; `proof_check.open|refuted|lint_fail → work`(rework, round 소비), **`proof_check.error → @blocked`**(timeout·receipt 부재 — 환경 사유, 비소비, `continue` 재실행; A#12), `proof_check.unavailable`은 선택 노드면 forward·`gates[]`에 선언된 argv면 `exec_unavailable`, `verify.fail → work`, `verify.error → @blocked`(product-gaps G-P10과 동형), `review.request-changes → work`. V07·V08·V20 통과는 5단계 validator가 검사(`gates[]` 선언 argv면 `done` 지배자). `candidate`로 등록, `--composition` 명시 + 배너.
- **어떤 task에 붙는가**: (i) profile `verification.targets[{id, stack, paths[], properties_dir, statements_dir, semantics_lock, trusted_paths[], allowed_assumptions}]`가 정본(팀 pin, tracked; `required` 키 없음 — 필수성은 `gates[]`). (ii) plan task는 `verify: [proof-check]`를 **요청**할 수 있으나 라우팅 전용 — gate 지위는 profile `gates[]`만(원칙 1·D-G5). (iii) `fan_out.each`는 subgraph 하나이므로 모든 task가 `proof_check`를 지나되 `scope`로 적용 여부가 갈린다(`not_applicable` forward) — task별 다른 subgraph 선택은 §10.4 "구조 변형은 다른 subgraph"와 충돌하므로 두지 않는다. 증명 전용 task(write_scope = `proofs/<target>/**`)를 plan이 `depends_on`으로 뒤에 두는 분해를 entry skill이 권장한다(신뢰 집합 보호가 write_scope로 성립).

### 3.3 evidence 조건 — 원칙 1·4등급·실패 분류
- 제어기가 대상 sha clean checkout + exec profile(읽기 = checkout + (ii) pin 경로 toolchain + scratch, 쓰기 = scratch + receipt, HOME·자격증명 없음, **네트워크 차단** — checker는 오프라인이라 양립)에서 argv를 띄운다. 실행 전 **신뢰 집합 대조**(K-F9: `trusted_paths[]`·statements/properties 디렉터리·allowlist의 checkout 바이트 digest == pin) → `evidence.exec(result=incomplete)` 선기록 → 전후 tree hash·보안 digest bracket → receipt 파싱·결속 사슬·기대 집합 대조 → `evidence.exec{node_type, node_type_digest, sha, exit, verdict, receipt_ref, applicable, trust_set_digest, external_binary_check, resources{required, limit, enforced, observed}}`. 캐시 키 §9 ⊕ `node_type_digest` ⊕ 기대 statement fingerprint 집합 ⊕ `trust_set_digest`. run-scope `verify`에 같은 argv가 `gates[]`로 선언돼 있으면 같은 캐시 키의 receipt를 **채택**(재실행 없음).
- **4등급**: `rocq`/`rocqchk`/`dune` = (ii) host toolchain(`af install --toolchain rocq=<abs>`; 경로 pin + `toolchain.observed` digest, 차단 없음 — 예외 없음); wrapper·LPS·stdpp = (iii) 대상 sha lockfile(uv/opam lock `[추정: opam lock의 provisioning은 5단계 D19 범주]`). **Docker·`oft`(Docker 의존) 경로는 현 4등급 어느 것에도 분류되지 않는다** — 데몬 소켓·이미지 pull·컨테이너 안 실행은 "경로 pin + digest"로 기술되지 않으므로 기존 `test_no_unpinned_executable_in_gate_path`의 미분류 거부가 그대로 적용된다(A#11 정정: 등급 신설도, 낱말 blacklist도 아니다 — r0의 `docker`·`podman`·`nerdctl` 낱말 집합은 철회; 분류가 가능해지는 날(예: 컨테이너 런타임을 (ii) 경로 pin + 이미지 digest pin + 네트워크 차단으로 기술) 재판정). kit은 Rocq 특정 코드를 갖지 않는다(T1 없음). **native 절차 probe(5단계)**: `oft check`가 컨테이너 안에서 하는 것(ELF hash 확인·statement 생성·wrapper 타입 결속 검사·가정 감사·`ulimit -s` 1 GiB 이상·Rocq 9.2/LPS/stdpp provisioning)을 (ii)/(iii) + exec profile(오프라인·scratch)에서 재현할 수 있는지를 실측하고, 통과 전에는 "통합 가능 확장점"으로만 표시한다.
- **전이표(§9·G5, A#12 — 완전)**: | 관측 | key/상태 | 소비 | 복구 | — `trust_set_changed`·결속 불일치·기대 집합 불일치·verdict ∉ enum → `fail`(rework, round 소비) / exec 이전 실패·126/127·provisioning 실패·`resources.required` 미충족 → `unavailable`(선택 노드: 기록만·판정 무영향 #382; `gates[]` 선언 argv: `exec_unavailable` 비소비, 복구는 toolchain install·자원 확보 → `continue`) / timeout·receipt 부재·parse 실패 → **`error`**(§10.1 exec 행에 추가; `@blocked(graph_declared)` 비소비, `continue` 재실행) / `open`·`refuted`·`lint_fail` → rework(round 소비 → `rework_cap`) / 적용 집합 ∅ → `not_applicable`(실행 없이 기록, forward) / bracket 위반 → `verify_invalid`/`repo_metadata_tampered`(기존). receipt 누락과 `not_applicable`은 절대 같은 상태가 아니다.
- **1단계 int ws에서의 의미(D-F7 r1)**: `proof_check`는 5단계 kind이므로 1~3단계에는 없다. 1a에서 같은 목적으로 할 수 있는 것은 **profile `gates[]`에 checker argv를 `required: false` gate로 선언**하는 것뿐이며(verify profile 안, exec profile 아님 — 네트워크 `inherit`·HOME 격리), 그 결과는 `evidence.verify`의 gate 하나로 기록된다 — 이 경로는 G4의 (ii)/(iii) 규칙이 이미 허용하는 것이다. **단 1단계는 신뢰 집합의 OS 보호·결속 사슬 검사가 없으므로 이 결과를 "형식 검증"으로 표시·광고하지 않는다**(status·export에 일반 gate로만; A 판정표 D-F7 조건).

### 3.4 LLM 증명의 신뢰 근거와 statement 보호
- 확인된 사실: 검사는 Rocq kernel(+ `--rocqchk`)이 하고, 공개 규칙이 axiom·`Admitted`를 금한다. 따라서 **증명 본문은 untrusted 입력**으로 두어도 verdict의 건전성은 checker·receipt 조건에서 온다 — `evidence.review`와 달리 모델 신뢰가 개입하지 않는다.
- 남는 신뢰 대상과 agentFlow 대응(A#2·#3): (1) **속성·semantics·신뢰 집합** — `verification.targets[].properties_dir`·`semantics_lock`·`trusted_paths[]`(wrapper·parser·build 지시)·`allowed_assumptions` + 파일 digest를 profile/팀 pin에 기록(`bundle.pinned.profile.verification`), diff(`base_oid..HEAD`·int)가 그 경로·fingerprint 파일을 건드리면 `evidence.integrity.verification_target_changed{paths[]}` 기본 `block`(해제 = task write_scope 명시 포함 + `approval.spec_item(authorized_by=human)` — `composition_changed`·`team_pin_changed`와 같은 규칙); 3단계 Landlock은 write_scope 밖 쓰기를 막고 1단계는 `write_scope_violation` warn + 이 flag. (2) **파생 statement** — checker가 대상 sha에서 빌드한 바이너리로 재생성하는 것이므로 pin·보호 대상이 아니다; 대신 receipt의 결속 사슬(`source_sha → build_recipe_digest → binary_digest → fingerprint`)을 제어기가 대조한다(사슬 부재 = `external_binary_check`, "현재 코드 검증" 아님). (3) **semantics**(LPS) — lock의 commit pin, provisioning digest가 `toolchain.observed`. (4) **patch**(증명을 위해 코드를 바꾼 것) — 보상 해킹 경로는 **기존 review 2+·verify gate·spec criteria**가 본다; `proof_check`가 `proved`인데 `changed_paths`가 target 코드 경로를 포함하면 review 각도 "증명 가능성을 위한 동작 변경" 프롬프트를 붙인다(advisory). "증명이 통과했으니 코드가 맞다"는 결론은 `done` 전제에 넣지 않는다(V10 불변; `gates[]` 선언 argv는 V20 지배자로 충분).
- `policy.verification.rocqchk: never|on_done`(기본 `never` — upstream과 일치; D-F4 r1 조건: **기본 경로가 신선한 소스 컴파일(캐시된 `.vo` 재사용 금지)·wrapper 타입 결속 검사·가정 감사를 수행**할 때만 `never`가 유효하고, 그 셋 중 하나라도 receipt에 없으면 verdict는 `fail`; `on_done`이면 `done` 직전 독립 재검사 exec 1회 — 시간 단위).

### 3.5 비용·시간
- 증명 작성은 `agent_step` → `cost.call{kind: worker, node_invocation}`(3단계 spawn; 1단계 host 세션은 결측 `null`). checker 실행은 모델 호출이 아니라 `cost.call` 없음(G20), wall time·peak mem는 `evidence.exec.resources_observed`.
- 상한: run `--budget`·wall time·collector `rounds_max`(`proof_check → work` rework)·`max_attempts`·`timeout_s`. 자원(A#13)은 `resources.required`(시작 전 여유 검사 + 제어기 spawn 경로의 동시 admission: 실행 중 exec들의 `required` 합 + 새 요구 ≤ 호스트 여유가 아니면 대기(`wait(resources)`; `max_parallel`과 별개))·`resources.limit`(강제: Linux cgroup v2 memory.max / `RLIMIT_AS`·`RLIMIT_CPU` `[추정]`, 미지원 backend는 `enforced: false` 기록)·`resources_observed`로 구분하고 요구량을 상한으로 광고하지 않는다. 발표문 규모(증명당 수십만 줄·"hundreds of millions of tokens")는 1 run 예산과 맞지 않으므로 entry skill 안내는 "증명 task는 별도 run(이전 run의 int 브랜치 OID 입력, §10.8 PR run과 같은 chain 모양)"이다 — **chain 전체 비용 상한은 없다**(run마다 `--budget`; 정직 서술). host 세션 작성 비용은 강제가 아니라 관측(G-P11)이다. `af cost --by node`가 `proof_check` 앞 `work` invocation 비용을 보여준다.
- 측정: 형식 검증 arm은 C/C++/Rust strata와 fixture 프로젝트(oss-verify-proofs 공개 증명 1건을 checker fixture로 — MIT, 읽기만) 없이는 사전등록할 수 없다. `inconclusive` 정식. 가설 초안: "`task-proof` arm이 같은 strata에서 false complete를 줄이고 비용 ≤ k×" — k·n·margin은 사전등록 시.

### 3.6 스킬 배포·공급망
- 후보 비교(D-F5 r1): | 후보 | 용도 | 라이선스 | 반입 형태 | — Theorem `add-project` | OSS Verify **서비스 등록** 준비(유지관리자 PR은 사람) | Apache-2.0 | team tier, `task-proof/work` 또는 별도 run — / Theorem `adding-a-proof` | 증명 **기여 위생**(`oft generate/lint/check`, Docker 지시 포함) | MIT | team tier(본문의 Docker·`apt`·push는 worker 명령) — / `r-irbe/proof-skills` `[리뷰 확인]` | Lean 4·Mathlib 증명 스킬 + 지식 저장·MCP 구성 | Apache-2.0 | **스킬 디렉터리만 선별 pin**(지식 저장·MCP 구성은 반입 금지 — AGENTS.md 메모리 엔진) — / `michael-denyer/agent-formal-verify` `[리뷰 확인]` | TLA+/TLC·Lean·Kani 워크플로(Claude Code·Codex·Pi) | GPL-3.0-only | team tier pin 가능, **kit 동봉 불가**(라이선스) —. 전부 R14 `team` tier: `team.yaml.skill_sources[{id, kind: git, url, ref, commit}]` + `skills[{name, source, path, commit, digest}]`, attach는 노드 단위, 자료화는 `ls-tree`/`cat-file`(hook·smudge 없음), host export는 `disable-model-invocation: true` 파생 사본(K-S8), 이름 규칙 통과, `eval_status: custom` 배너. 어느 것도 측정 전이며 `default` 승격은 원칙 6 경로뿐.
- **kit 기본 포함 금지(K-F7)**: 측정 전(원칙 6)·제3자 유지(upstream rename 35%/6개월 실측 계보, `_schema.yaml` external 주석)·이름 미확인·본문이 외부 서비스 등록 절차. 발표가 바뀌어 "증명 생성 스킬"이 공개되더라도 같은 경로(team tier → 측정 → 승격 판정)다.
- **본문이 지시하는 위험 동작**(원문 확인): 저장소를 프로젝트 **옆에** clone, Docker 빌드가 **네트워크 접근**으로 Dockerfile 실행("read the Dockerfile first"), `apt install clang llvm unzip qemu-user`, 외부 저장소로 브랜치 push·PR, 유지관리자 연락처·AI 기여 정책 기록. agentFlow 안에서 이것들은 전부 **worker 명령**(write_scope·sandbox 아래; 1단계는 무강제 — leader 옆 clone은 보호 집합·tripwire 밖이라 **탐지되지 않음**, 3단계 Landlock이 닫음)이고 어느 것도 gate·hook 경로가 아니다(R14 K-S13). entry skill은 "외부 PR·push는 사용자 확인 뒤"(R11 C6 새 작업 규칙)를 적용한다.
- 서명: R14 D-S13(5단계 옵션) 그대로.

### 3.7 외부 서비스(OSS Verify) 연동
- 결과가 비공개 이메일이라 제어기 관측 입력이 없다 → evidence 불가, 비범위. 공개 CI check·API가 생기면 6단계 PR run의 `ci_watch` → `evidence.ci{check_id}`와 같은 **관측** 모양으로만(자기 신고 아님). 등록 자체(`add-project`)는 사용자가 수동으로 하거나 team tier 스킬로 에이전트가 **준비**(PR은 유지관리자가 연다 — 스킬 원문 규칙)한다.

### 3.8 단계 배치와 1a 확장 지점 점검표
| 단계 | 내용 |
|---|---|
| 1a | **코드 0, 정본 개정 2건**: (a) §10.1 `exec` 행에 rework key `error`(timeout·receipt 부재) 추가, (b) r0의 `docker` 낱말 guard 추가 철회(미분류 거부로 충분). 점검표: (1) `exec` kind는 §10.1 닫힌 집합에 이미 있고 1단계 bundle은 `core-stage1`만 로드(V19) — 예약 충분; (2) 4등급 (ii)/(iii)에 Rocq·wrapper가 들어갈 자리 있음; (3) exec profile 네트워크 차단과 checker 오프라인 양립; (4) `evidence.exec` 필드 `applicable`·`trust_set_digest`·`external_binary_check`·`resources{…}`는 5단계 스키마 개정; (5) `blocked` enum 신설 없음(`exec_unavailable` 5단계 기존, `wait(resources)`는 5단계 대기 상태); (6) profile strict 스키마에 `verification:` 키는 5단계 kit 릴리스에서 추가(G15 규칙); (7) `evidence.tree.changed_paths[]`는 K-P4가 1a에 넣으므로 `scope` 적용 규칙의 입력이 선재; (8) R14 team source(1b)로 스킬 pin 경로 선재. **1a가 막는 것 없음** |
| 1b | R14 team source로 §3.6 후보 스킬을 `work`에 붙여 "증명 작성 보조"만 가능(검사 노드 없음, 결과는 라우팅 전용 spool). 선택 gate로 checker argv 선언(§3.3 마지막 — 일반 gate 관측, 형식 검증 표시 없음) |
| 3 | task ws + write_scope Landlock → statement 보호가 OS 강제로 성립; 증명 전용 task 분해 |
| 5 | node type registry·exec profile·`proof-check`·`task-proof@1`(candidate)·`verification.targets[]`(신뢰 집합·allowlist)·`verification_target_changed`·`scope`/`not_applicable`·결속 사슬 검사·V33·V34·자원 3층·`rocqchk` 옵션·native checker 절차 probe |
| 6 | 외부 check 관측(있을 때), PR run 연동 |
| 측정 | C/C++/Rust strata 뒤 #409 사전등록 |

---

## 4. 공통: 레코드·validator·CLI 분류·guard

### 4.1 레코드·필드
`bundle.pinned.profile{stacks[{id, profile, digest, root, provision_root, depends_on[], gates_always, selected_by, overrides_team, ignored_overrides[], signals[], disagreement|null, local_override_digest|null}], policy{verify.stacks, require_gates, require_gates_reason|null}, detect_rules_digest, stacks_declaration_digest, verification?(5)}`(G8 확장) · `evidence.tree{…, diff{base_oid, target_oid}, changed_paths[], changed_paths_digest, changed_paths_truncated: bool}` · `run.created.fallback_reason`은 `stacks[].selected_by: fallback`로 흡수 · `evidence.exec{applicable, trust_set_digest, external_binary_check, resources{required, limit, enforced, observed}}`(5) · `evidence.integrity.flags += verification_target_changed`(5) · `toolchain.observed{rocq…}`(5) · staging 파일 `<common>/agent-flow/stacks-staging.json`(INV-8 공유 입력에 열거, R14 `skills-staging.json` 동형) · journal(R14 `skills.journal.jsonl`과 같은 파일, `op: stack.*`, 1b). 새 `blocked` 사유 없음. `status_json` 키 불변(스택 줄은 `detail`/`report`).

### 4.2 Validator
| 코드 | 검사 | 결과 | 단계 |
|---|---|---|---|
| V29 | `stacks[]`·`stacks.local.yaml`·staging strict 스키마(#300, R14 V28 확장): id 유일·이름 규칙·`root`/`provision_root` 정규화(절대·`..`·symlink 구성요소 거부, checkout 안)·`(profile, root)` 중복 거부·`depends_on` 비순환·기존 id·profile 카탈로그/custom 존재·`.local.yaml`/`@<stack>.local.yaml` override 스키마·병합 순서; 손상 신호 파일은 `error` 후보(빈 결과 아님); staging CAS(`expected_declaration_digest`) | 오류 | 1a |
| V30 | `start`: 선택 순서 적용 뒤 `ambiguous` 후보 잔존 → rc 2 + 후보 목록 + 확정 명령(staging 층), 잔류 0(#81); 팀 선언 시 env·비허용 override는 무시 + W-P5·`ignored_overrides[]`; 팀 선언 시 탐지 불일치는 W-P2; **1a: 최종 `stacks[]` ≥ 2 → rc 2**(1b에서 해제) | 오류/경고 | 1a |
| V31 | `policy.verify.stacks ∈ {all, affected}`(기본 `all`; `affected`는 팀 envelope 선언 시만), `require_gates ∈ {warn, refuse}`(팀 `refuse`는 CLI 불가 — override 입력 거부); 필수 gate 0 → W-P3 + `require_gates_reason`(`refuse`면 오류); 영향 함수 입력 완전성(pin에 `depends_on`·`gates_always`·`provision_root` 존재, `changed_paths` fact에 `diff{base_oid, target_oid}`·`truncated` 존재) 및 `all` 폴백 규칙(unclassified·∅·truncated) 고정 | 오류/경고 | 1a(규칙·함수)·1b(다중 스택 실행) |
| V32 | routed 입력이 pin·ledger fact(stacks·profile 표·plan rev `write_scope`/paths/`concerns[]`·`changed_paths`)뿐; task 산문·spool·관측 타입 참조 거부(INV-1·V13 동형) | 오류 | 5 |
| V33 | `verification.targets[]`: `stack` 존재·`paths` ⊆ 그 root·`properties_dir`/`statements_dir`/`semantics_lock`/`trusted_paths[]`/`allowed_assumptions` 존재·digest 기록·`required` 키 없음(있으면 오류 — 필수성은 `gates[]`); `proof-check` node type argv 4등급 분류(미분류·PATH·`npx @latest`·절대 경로 거부 — 기존 규칙)·receipt 스키마(결속 사슬 필드 필수)·verdict enum(`error` 포함)·`resources{required, limit}` 선언; `gates[]`에 같은 argv가 있으면 `done` 지배자(V20) | 오류 | 5 |
| V34 | `task-proof` 아래 task의 `write_scope`가 신뢰 집합 경로(properties·semantics·trusted_paths·allowlist·fingerprint)를 포함하면 오류(해제는 사람 승인 경로) | 오류 | 5 |
| W-P1 | `selected_by: auto` 스택 존재(미확정) | 배너(첫 run 크게, 이후 badge) | 1a |
| W-P2 | 팀 pin ↔ 탐지 불일치(미pin 후보·사라진 신호) | 배너·`doctor` | 1a(배너)·1b(doctor) |
| W-P3 | 필수 gate 0(`require_gates_reason` 표시) | 배너·카드 | 1a |
| W-P4 | `proof_check` 노드가 있는데 `verification.targets` 없음(죽은 노드) | 경고 | 5 |
| W-P5 | 팀 선언이 있어 env `AGENT_FLOW_PROFILE`·비허용 override를 무시함(`ignored_overrides[]`) | 배너(첫 run)·`status` 한 줄 | 1a |

### 4.3 CLI 분류
`af stack detect|list|check`는 일반(쓰기 0; `detect`는 작업 트리 읽기만, `--max-depth`·`--json`은 checkout을 지명하지 않음). `af stack confirm|set|remove`는 **staging 층**(일반·비면제·bound 자기 run·int ws cwd 허용·runtime root만 — R14 K-S10 상속), `af stack apply`(1b)는 **설치 등급**(R14 `skill apply`와 같은 분류·lease; lifecycle 면제 없음; linked worktree 안은 #15 규칙 rc 2). `--root <path>`·`--provision-root <path>`·`--profile <id>:<root>`는 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류(checkout 상대 경로만). exec node type 선언 파일 경로는 R§10 `composition validate <path>` 규칙.

### 4.4 guard(신규; 각 PR에서 RED 먼저)
1a: `test_stack_detect_writes_nothing_and_reports_signals_and_confidence`, `test_stack_detect_fixture_corpus_matches_rules_digest`(v1 11건 + 모노레포 ≥10 + 깊이 경계·`check-ignore` 차이·`skipped[]` 보고), `test_start_pins_stacks_once_with_selected_by_and_signals_and_never_redetects`(#236·#238), `test_start_selection_order_without_team_is_env_explicit_staging_local_auto_fallback`, `test_team_declaration_makes_env_diagnostic_only_and_ignores_unlisted_overrides`(A#7, W-P5), `test_ambiguous_detection_without_confirmation_exits_2_with_candidates_and_no_residue`(#81), `test_stack_confirm_stages_without_writing_leader_and_next_start_pins_it`(A#9; CAS·`selected_by: staging`), `test_stage1_refuses_more_than_one_pinned_stack_with_exit_2`(K-P9), `test_team_pin_wins_over_detection_and_disagreement_is_a_banner_not_a_block`(#295), `test_generic_fallback_records_reason_and_zero_required_gates_is_a_banner`(#147; `require_gates_reason` 구분), `test_team_require_gates_refuse_cannot_be_lowered_by_cli`(A#7), `test_profile_sugar_line_equals_single_default_stack`, `test_stacks_schema_follows_strict_yaml_rules_and_rejects_escaping_roots`(#300; `provision_root` 포함), `test_stack_local_override_merges_by_id_and_restores_team_on_delete`(D-P4), `test_evidence_tree_records_controller_computed_changed_paths_with_fixed_git_options`(rename 양쪽·삭제·`quotePath`·`diff.renames`·non-UTF8·절단 fixture, A#6), `test_affected_stacks_is_a_pure_function_of_pinned_stacks_and_changed_paths`(INV-1; 역방향 폐쇄·unclassified·∅·truncated → all), `test_default_verify_stacks_is_all_and_affected_requires_team_declaration`(D-P5), `test_status_card_shows_pinned_stacks_without_rescanning_the_tree`, `test_entry_skill_has_stack_confirm_preview_and_confirm_rules`(존재 검사), `test_stack_detection_is_independent_of_host_adapter`(R12 K1 접점), 네 흐름 통합 guard `test_stack_flows_first_install_ambiguous_colleague_clone_and_added_stack`(K-P10).
1b: `test_verify_runs_each_affected_stack_in_its_root_and_provisions_from_its_provision_root`(#286 계보; 공유 `provision_root` 1회 provisioning), `test_build_tool_conflict_in_a_root_requires_local_gates`(v1 `test_server_build_tool_and_local_gate_precedence` 이관), `test_stack_apply_is_install_grade_and_refused_while_any_run_is_active`(R14 guard 공유), `test_doctor_reports_pin_vs_detection_drift`, `test_four_entry_paths_resolve_to_the_same_stack_declaration_and_pin`(R14 guard 확장, 의미 동등), `test_require_gates_refuse_blocks_start_without_declared_gates`, `test_multi_stack_pin_lifts_the_stage1_single_stack_refusal`.
3단계: `test_task_verify_uses_the_task_diff_for_affected_stacks`.
5단계: `test_routed_skills_match_path_globs_relative_to_their_stack_root_and_never_cross_stacks`(#71·#135), `test_routed_inputs_exclude_task_prose_but_keep_plan_concerns`(D-P7 r1, #182·v1 `test_skill_matching.py:617`), `test_proof_check_receipt_assumptions_outside_pinned_allowlist_or_admitted_is_lint_fail`(A#4), `test_proof_check_requires_exact_expected_statement_set_and_binding_chain`(A#2·#3), `test_trust_set_mismatch_before_exec_is_fail_not_unavailable`(K-F9), `test_unclassified_container_runtime_in_gate_or_exec_argv_is_rejected_by_the_existing_rule`(D-F3 r1), `test_verification_target_change_in_diff_raises_block_flag_but_derived_statements_do_not`(A#3), `test_proof_task_write_scope_cannot_include_trust_set_paths`(V34), `test_proof_check_not_applicable_is_recorded_without_execution_and_differs_from_missing_receipt`(A#12), `test_exec_timeout_is_error_at_blocked_and_unavailable_is_non_consuming`(#382 계보, A#12), `test_verify_adopts_proof_check_receipt_for_the_same_declared_gate_argv`(A#12), `test_resources_required_is_admission_and_limit_is_recorded_as_enforced_or_not`(A#13), `test_task_proof_subgraph_passes_validator_and_declared_gate_exec_dominates_done`(V20), `test_third_party_proof_skills_are_team_tier_custom_and_never_kit_default`(원칙 6).

---

## 5. 롤아웃·PR 접점

| 항목 | 1a | 1b | 3 | 5 | 6 |
|---|---|---|---|---|---|
| `stacks[]` 스키마·sugar·`provision_root`·`stacks.local.yaml`·V29·선택 순서(팀 선언 시 env 진단)·V30·pin 필드·`detect_rules_digest`·`stacks_declaration_digest` | ✔ | | | | |
| `af stack detect\|list\|check`(읽기)·`af stack confirm\|set\|remove`(staging 층)·fixture corpus·W-P1–W-P5·`status` 카드·entry skill C11 문안·1a 단일 스택 rc 2 | ✔ | | | | |
| `evidence.tree.changed_paths[]`(고정 git 옵션·`diff{base_oid, target_oid}`)·affected 순수 함수(역방향 폐쇄·unclassified·∅·truncated → all)·기본 `all`·exec 행 `error` key 정본 개정 | ✔ | | | | |
| 다중 스택 verify(cwd=root·`provision_root` provisioning·캐시 키)·build tool 충돌 규칙·단일 스택 rc 2 해제 | | ✔ | | | |
| `af stack apply`(설치 등급·journal·`team.yaml` 바이트 보존 편집)·`doctor` 불일치·선택기 공유·수렴 guard | | ✔ | | | |
| task diff 기반 affected | | | ✔ | | |
| routed 스택 축·V32·D-P7(산문 제외·concern 유지) | | | | ✔ | |
| `proof-check` node type·`task-proof@1`·`verification.targets[]`(신뢰 집합·allowlist·결속 사슬)·V33·V34·`verification_target_changed`·`scope`/`not_applicable`·자원 3층·`rocqchk`·native checker probe | | | | ✔ | |
| 외부 check 관측 | | | | | ✔ |

**수직 경로 접점(packaging r1 §7.2·R14 §9 seed; 정본 §20 1a 14 PR 표에 seed + 새 PR 1개)**: `feat/1-ledger-core`(`evidence.tree.changed_paths[]`·`diff{…}`·`bundle.pinned.profile.stacks[]` 스키마) → `feat/1-profile-yaml`(`stacks[]`·`stacks.local.yaml`·staging strict 로더·V29, R12 `team.yaml`·R14 선언 파일과 같은 PR) → `feat/1-start-ws`(선택 순서·V30·pin·W-P1–W-P5·1a 단일 스택 rc 2) → `feat/1-verify-evidence`(`changed_paths` 계산·affected 함수·`all` 폴백·exec `error` key) → 수직 경로 뒤 **`feat/1-stack-detect`**(15번째; 탐지기·fixture corpus·`af stack detect|list|check`·`confirm|set|remove` staging·`status` 카드·entry C11 문안·네 흐름 guard — `feat/1-skill-attach`와 병렬 가능, staging 파일 모양 공유). 1b `feat/1b-stack-verify`(다중 스택 verify·rc 2 해제)·`feat/1b-stack-apply`(R14 `feat/1b-skill-apply`와 같은 설치 등급 경로 공유). **1a 종료 조건 추가**: "`stacks[]` 1개(auto)로 pin된 run이 `status`에 `selected_by: auto` 배너를 내고 verify가 그 root에서 돌며, 모호 탐지가 rc 2 → `af stack confirm --from-detect --select` → 다음 `start`가 `selected_by: staging`으로 pin하고, 같은 저장소에 `team.yaml.stacks[]` 1개를 두면 두 clone의 `bundle.pinned.profile.stacks[]`가 바이트 동일하고 env를 둔 clone은 W-P5만 낸다" 【v2.10 정정(리뷰 medium 8): 동일성 조건은 선언 투영 `bundle.pinned.profile.effective_digest`(`stacks[].{id, profile, digest, root, provision_root, depends_on, gates_always}` + `policy`)이며 `signals`·`disagreement`·`ignored_overrides`·`selected_by`·`local_override_digest`·`detect_rules_digest`는 진단 provenance라 clone마다 달라도 되고 Decision 입력이 아니다; PR 배치는 정본 §20.2(탐지 순수 함수·`af stack detect` = PR 7 `feat/1-stack-detect`, staging CLI = PR 17 `feat/1-stack-staging`); 정본 §5·§20.2·§32】.

---

## 6. 대안 비교·기각

| 대안 | 기각 사유 |
|---|---|
| 설치 시 탐지 고정(v1 (a)) 유지 | stale·기계 로컬·활성 run 중 수정 불가(설치 차단); 팀 일관성 없음 |
| run마다 탐지 적용(순수 (b)) | 동료·브랜치 간 pin이 조용히 갈림; 측정 strata 불안정; 오탐지가 매 run 반영 |
| 탐지 결과를 ledger fact로 기록해 `continue`마다 재탐지 | `status`/`continue`의 트리 스캔 비용·INV-1 입력 증가 없이도 pin 1회면 충분; 변화는 다음 run의 일 |
| `team.yaml` 없는 프로젝트에서 `auto` 금지(항상 확정 요구) | 1인 사용 마찰; R14 리뷰 #12 "명시된 요청은 승인" 정신에 역행. 배너로 충분 |
| 모노레포를 "profile union + 루트 gate"로(v1) | root 없는 gate는 전부 실행·전부 실패하거나 아무것도 못 돌림; `path_globs` 스택 귀속 불가 |
| 영향 스택을 에이전트(plan)가 선언 | gate 집합을 에이전트 선언이 정함 — 원칙 1 위반. plan은 write_scope 배너까지만 |
| 영향 규칙을 `when` 술어로 그래프에 | §10.9가 5단계 재제안이고 gate 집합은 그래프 param이 아니라 policy(§10.8 `ci_deferral`과 같은 이유) |
| task 텍스트로 스킬 required 승격 | v1 실측(언어별 집합 차이) + 자기 선언 경로; offered·`--concern`만 |
| 탐지에 LLM 사용("이 저장소 스택 뭐야") | INV-1·재현성·비용; 결정적 분류기 + 사람 확정이 더 싸고 감사 가능 |
| 형식 검증을 코어 kind `formal_verify`로 | kind 집합 개정·guard·릴리스 비용 대비 `exec`+node type으로 표현 가능; 수요 0 |
| checker를 kit 내장(T1)으로 | Rocq 포팅·배포 바이너리 크기·수요 0; (ii)/(iii)로 충분 |
| Docker 경유 checker를 gate로 허용 | 컨테이너 런타임 경로는 현 4등급으로 기술되지 않음(데몬·pull·네트워크) — 기존 미분류 거부 적용; 등급 신설·낱말 blacklist 둘 다 두지 않음(A#11) |
| 팀 선언이 있어도 env 최우선 유지(v1 #236 그대로) | 동료 한 명의 env가 팀의 gate 집합을 바꿈(A#7) — 단일 resolver·start pin은 유지, env는 팀 선언 부재 시에만 |
| `verification.targets[].required`로 exec 필수화 | gate 자격(원칙 1·D-G5)과 이중 정본(A#12) — 필수성은 `gates[]`만, verify가 receipt 채택 |
| `affected` 기본 + `∅ → all`만 | 역방향 의존·미분류 경로·`root: .` gates_always가 `∅`를 없애 폴백이 공허(A#5) — 기본 `all`, 폴백 조건 확장 |
| 1a에 다중 선언 수용 + 단일 실행 | "선언은 받고 실행은 못 하는" 1a(A#9) — 1a는 단일 스택 rc 2 + staging 확정 명령 |
| `render.emitted`·`evidence.exec(proved)`를 `done` 전제로 | V10 편집 + statement 신뢰 문제로 공허; 필수 exec는 V20 지배자로 충분 |
| theorem-labs 스킬 kit 기본 포함 | 원칙 6(미측정)·제3자·이름 미확인·외부 서비스 절차 |
| 외부 서비스 결과를 evidence로 | 관측 입력 없음(이메일) — 자기 신고와 다를 바 없음 |
| "proof-skills"·"agent-formal-verify" 참조를 문서에 남김 | 존재 미확인 — `[미확인]`으로만 적고 설계 입력으로 쓰지 않음 |

---

## 7. 공격면·잔여(정직 서술)

| 면 | 노출 | 통제 | 잔여 |
|---|---|---|---|
| 악의적 매니페스트(저장소가 심은 `package.json`·`build.gradle`)로 profile 오선택 → 그 profile의 gate argv 실행 | verify checkout에서 profile 선언 명령 실행 | gate argv는 **kit profile 카탈로그**(내장) 또는 사용자 소유 custom profile에서만, 저장소 매니페스트는 **선택 신호**일 뿐 argv 원천이 아님; (iii) 도구는 lock@sha + verify profile; `repo_config_executables: refuse` | custom profile을 저장소가 tracked로 들여오는 경로(`.agent-flow/profiles/*.yaml`은 사용자 소유·보호 집합) — 저장소 clone 직후 첫 install 전에 사용자가 읽어야 함(기존 한계) |
| `root`·`provision_root` 탈출(`../`·symlink) | leader 밖 cwd에서 gate·provisioning | V29 정규화·symlink 구성요소 거부·checkout 안 검사 | 없음(거부) |
| 영향 규칙 회피(공유 설정 변경이 경로에 안 드러남) | 영향 스택 gate 미실행 | non-`.` root 밖 변경은 `unclassified → all`; root 안 공유 파일은 `gates_always`·`depends_on`(역방향 폐쇄)·기본 `all` | `affected`를 켠 팀의 선언 누락은 놓친다 — 측정 `affected_empty_rate`·`unclassified_rate`·review 각도 |
| `changed_paths` 상한 절단 | affected 오계산 | 절단 시 `truncated: true` → affected = `all` | 없음(안전측) |
| 탐지 규칙 변경(kit 업그레이드) | 같은 저장소의 pin이 바뀜 | `detect_rules_digest`·`selected_by: auto`만 영향·team pin은 불변 | auto 사용자는 배너로 알게 됨 |
| 증명 statement 약화·semantics 교체 | "proved" 공허 | `verification_target_changed` block·write_scope 밖·Landlock(3)·pin digest | 1단계 무강제(warn) |
| 증명 가능성을 위한 코드 trivialization | 동작 변경 | verify gate·review 2+·spec criteria·advisory 각도 | 리뷰가 놓치면 통과 — 발표문도 감사로 대응 |
| receipt 위조·wrapper 교체 | verdict 조작 | 제어기 지정 경로·선기록·bracket·닫힌 스키마·checker digest·**신뢰 집합 pin 대조(실행 전)·결속 사슬·기대 집합 정확 일치**(K-F9) | 1단계 무강제(OS 보호 없음) — 그래서 1단계는 보증으로 표시하지 않음(D-F7); 3단계 Landlock 뒤 잔여 = checker 자체(hardware·OS·OCaml) |
| theorem 스킬 본문의 지시(옆 디렉터리 clone·Docker 네트워크 빌드·`apt`·외부 push) | 작업 공간 밖 쓰기·네트워크·외부 공개 | worker 명령 — write_scope·sandbox(3)·R11 C6 확인 규칙·host export 명시 호출 전용 | **1단계 무강제: leader 옆 clone·네트워크는 탐지되지 않음**; 사용자 확인 의존 |
| 자원 고갈(20 GiB·시간 단위 checker) | 호스트 불안정 | `resources` 선언·`min_free_disk_gb`·`timeout_s`·`max_parallel` | 자원 미선언 프로젝트 도구는 기존과 같음 |

---

## 8. 결정 필요 항목

| # | 항목 | 추천(잠정 기본값) | 대안 |
|---|---|---|---|
| D-P1 | 선택 순서 | **확정(수정)**: 팀 선언 있음 → 팀 정본, env 진단만(W-P5), override는 `policy_envelope.stacks.allow_override`에 열거된 종류만; 없음 → env → explicit → staging → local → auto → fallback. ★ `allow_override` 기본 `[]`는 **사용자 확인 필요**(잠정) | team > explicit 무조건 / auto 금지 |
| D-P2 | 모호 탐지의 `start` | **확정**: rc 2 + 후보 + 확정 명령(1a staging 층 `af stack confirm --from-detect --select`, 잔류 0) | 첫 후보 선택 + 배너 |
| D-P3 | 스택별 `.local.yaml` override | **확정(수정)**: `profiles/<id>@<stack-id>.local.yaml` 허용; 병합 순서 원문 → `<id>.local` → `<id>@<stack>.local`, 키 단위 deep-merge·리스트 치환, 최종 canonical digest = `local_override_digest` | 스택별 override 없음 |
| D-P4 | 개인 스택 override | **확정(수정)**: `.agent-flow/stacks.local.yaml`(untracked), 병합 단위 stack id(치환·추가·`remove: [id]`), 삭제 = 팀 복원, 팀 선언 시 `allow_override: local` 필요 + 배너. ★ 잠정 기본값(파일 위치·이름) 사용자 확인 | 팀 pin만 |
| D-P5 | 영향 집합 폴백·기본 | **확정(수정)**: `unclassified ≠ ∅ ∨ touched = ∅ ∨ truncated → all`; 역방향 의존 폐쇄; **기본 `policy.verify.stacks: all`**, `affected`는 팀 envelope 선언 시만. ★ 기본 `all`은 사용자 확인(잠정) | `affected` 기본 |
| D-P6 | 필수 gate 0 | **확정(수정)**: `require_gates: warn` 기본, 팀 `refuse`는 CLI로 낮출 수 없음(`--allow-no-gates` 삭제), 사유 `unsupported_stack`/`declared_no_gates` 구분. ★ 기본 `warn` 사용자 확인(잠정) | `refuse` 기본 |
| D-P7 | routed 입력에서 task 텍스트 | **확정(수정)**: 자연어 산문 제외, 구조화 `plan.validated.tasks[].concerns[]`는 유지(#182·v1 명시 concern 승격 계약 보존); concern은 gate 자격 불변 | R14 r0대로 전부 포함 / concern까지 제외 |
| D-P8 | 탐지 깊이·제외 | **확정(수정)**: max_depth 3 `[추정]`; 제외 = `git check-ignore`(로컬 exclude 포함) ∪ 고정 목록(`node_modules`·build 산출물); `detect` 출력에 `skipped[{path, reason: depth\|ignored\|fixed}]`로 생략 범위 표시; 깊이 경계·ignore 차이 fixture. ★ 깊이 3 사용자 확인(잠정) | 깊이 무제한 |
| D-P9 | `status` 카드의 "지금 탐지" | **확정**: 표시 안 함(`doctor`·`detect`만) | `observed_now` |
| D-P10 | 1a 범위 | **확정(재정의, r0 기각)**: 단일 스택 실행 + staging 층 확정 명령 + 함수·fact·fixture 완성; 최종 `stacks[]` ≥ 2는 rc 2; 다중 실행·apply·doctor·선택기는 1b; 수용 기준 = 네 흐름 | 다중 스택 verify도 1a |
| **D-P11** | `provision_root` | **확정**: `stacks[].provision_root`(기본 root, checkout 안, 상위 탐색 없음), 같은 provision_root는 provisioning 1회·캐시 공유 | root = provisioning root 동일시 |
| **D-P12** | 스택 쓰기 동사 층 | **확정**: R14 K-S10 두 층 상속 — staging(1a, 일반) / apply(1b, 설치 등급) | 전부 설치 등급(1b) |
| **D-P13** | `changed_paths` 생성 규칙 | **확정**: `diff-tree -r --name-only -z --no-renames` + `diff.renames=false`·`core.quotePath=false`, raw 바이트·정렬·dedup·digest·`diff{base_oid, target_oid}` 결속·절단 → all | `--name-status -M` 해석 |
| D-F1 | 형식 검증의 자리 | **확정(수정)**: `exec` node type + `task-proof` subgraph(5단계, candidate); 선행 조건 = 신뢰 집합·결속 사슬·완전 전이표(K-F9·K-F5) | 코어 kind 신설 / 비범위 |
| D-F2 | exec 적용 규칙(`scope`) | **확정(수정)**: 영향 규칙과 같은 함수; `not_applicable`은 적용 집합 ∅일 때만 실행 없이 기록; receipt 누락은 `error`; `gates[]` 선언 argv의 receipt는 verify가 채택 | 항상 실행(wrapper 판단) |
| D-F3 | Docker checker | **확정(수정)**: 현 4등급 미분류 → gate 불가(기존 규칙 적용; 등급 신설·낱말 blacklist 없음); native 절차는 5단계 probe, 그 전엔 "확장점" | 별도 등급 신설 |
| D-F4 | `rocqchk` 독립 재검사 | **확정(수정)**: `never` 기본, `on_done` 옵션; `never`의 유효 조건 = 기본 경로의 신선 컴파일·타입 결속·가정 감사(receipt에 없으면 `fail`). ★ 기본 `never` 사용자 확인(잠정) | 항상 |
| D-F5 | 제3자 증명 스킬 | **확정(수정)**: team tier pin만, kit 기본 아님; 후보 비교표에 Theorem 2 + 제3자 2 포함, 용도(등록/기여/독립 검증) 분리, proof-skills는 스킬만 선별, GPL은 kit 동봉 불가 | kit `optional` 등록 |
| D-F6 | 사용자 요약의 수치·스킬 이름 | **확정(수정)**: 수치 정정 유지(123/239 진입점); 스킬 이름은 "동명 제3자 저장소 존재 `[리뷰 확인]`, 사용자 지칭 대상·Theorem 연관성 `[미확인]`"으로 정정 | — |
| D-F7 | 1단계 선택 gate로 checker 선언 | **확정(수정)**: 허용(G4 범위 안)하되 일반 gate 관측으로만 기록·표시; 보호·결속 없는 결과를 "형식 검증 보증"으로 표시하지 않음 | 1단계 금지 |
| **D-F8** | 검증 신뢰 집합 | **확정**: wrapper·parser·allowlist·build 지시·속성·semantics를 `verification.targets[]`에 digest pin, 실행 전 대조(불일치 `fail`), write_scope 밖, `verification_target_changed` block | wrapper를 일반 프로젝트 파일로 |
| **D-F9** | 결속 사슬 | **확정**: receipt에 `source_sha → build_recipe_digest → toolchain_digest → binary_digest → fingerprint → proof_digest`; 제어기 대조; 부재는 `external_binary_check` 표시 | statement 디렉터리 digest만 |
| **D-F10** | 자원 선언 3층 | **확정**: `required`(검사+admission)·`limit`(강제, 미지원은 `enforced: false`)·`observed`; chain 상한 없음 명시 | 단일 `resources` |

---

## 9. 정본 반영 절(채택 시)
§0.1(R15) · §3(Stack 행 추가: `(profile, root, provision_root)`·`bundle.pinned.profile.stacks[]`·선언 파일) · §5(`evidence.tree.changed_paths[]`·`diff{…}`·`bundle.pinned.profile` 필드·staging 파일·`evidence.exec` 5단계 필드·`verification_target_changed`) · §6(`stack` 동사 두 층·분류·`start` 선택 순서·W-P 배너·`_LIFECYCLE_COMMANDS` 비면제) · §7.1(`start`가 1회 하는 것 (1) 개정: 팀 선언 우선·env 진단·모호 rc 2·불일치 기록·1a 단일 스택) · §9(verify의 영향 스택 규칙·cwd=root·provision_root·`changed_paths` 생성 규칙·캐시 키 ⊕ stack·exec receipt 조건·신뢰 집합·결속 사슬·컨테이너 런타임 미분류) · §10.1(`exec` 행 `error` key·scope·`not_applicable`) · §10.4(T2 예시에 `proof-check`·routed 스택 축 문장) · §10.5(V29–V34·W-P1–W-P5) · §11(team tier 제3자 스킬 후보·kit 기본 금지 문장) · §12(지표) · §13(미분류 거부 적용 문장; 신뢰 집합 보호) · §16(모노레포 문장을 `stacks[]`로 개정; `team.yaml` 확장; CI `verify.stacks: all` 권장) · §17(형식 검증 arm 조건) · §18(guard·처분표) · §18.2(G37 스택 선언·영향 규칙, G38 형식 검증 신뢰 집합·결속) · §19(테스트 층: fixture corpus) · §20(1a 14 PR 표 seed + `feat/1-stack-detect`·1b·3·5 산출물·종료 조건) · §21(`[추정]`·`[미확인]` 목록) · §30(반영 기록) · §31(잠정 기본값 목록) + packaging-install §4.3(kit.json `profile` → `stacks`)·§5.1 (6)(profile 감지 → 제안 표시만) + multi-host §5.2(`team.yaml.stacks[]`) + skill-sources §2.6(routed 스택 축·산문 제외·concern 유지) + midrun §2.1(C11 행) — 제안서 4건의 개정은 각자 다음 r에서(정본이 단일 정본). **AGENTS.md**: "하지 않을 것"에 1줄 — "탐지 결과·env·task 산문으로 run 중 profile·gate 집합을 바꾸지 않는다(stack pin은 `start` 1회, 영향 스택은 pin + `changed_paths` fact의 순수 함수, 팀 선언이 있으면 env는 진단)".

---

## 10. 회귀 원장 처분표(이 제안이 건드리는 항목)

| 원장 | 처분 | 비고 |
|---|---|---|
| #236 | **변경(사유 추가, r1)** | r2 G8의 `start` 1회 pin·단일 resolver 유지 + (a) 선택 순서에 `team`·`staging`·`local` 단계 삽입·다중 스택, (b) **팀 선언이 있으면 env `AGENT_FLOW_PROFILE`은 진단만**(A#7 — v1 "env 최우선"의 근거는 1인 사용이었고 팀 파일 보장과 충돌); guard `test_start_pins_stacks_once_with_selected_by_and_signals_and_never_redetects`·`test_team_declaration_makes_env_diagnostic_only_and_ignores_unlisted_overrides` |
| #238 | 유지 | status·완료 판정은 pin된 스택만; fallback이 explicit/auto 선택을 바꾸지 않음(`selected_by` 보존); missing/malformed 구분 유지 |
| #147 | 유지 | 내장 카탈로그 비축소·`generic` 항상 사용 가능; prune 규칙 불변. `generic` 선택은 사유 기록(K-P6) |
| #10 | 유지 | Android plugin ⇒ android, 모든 Gradle ≠ android — fixture corpus 이관 |
| #81 | 유지 | 모호·malformed 시 run·claim·ws 잔류 0 |
| #135·#150·#174·#182·#47·#49 | 유지(5단계) | 다중 profile = 다중 스택; group을 스택(profile)별 소유·순서 무관·selector 없는 group 비활성·union required 보존 — routed에 스택 축; **#182 "언어 무관"은 산문 제외로, 명시 concern 승격(`test_skill_matching.py:617`)은 `concerns[]` 유지로 보존**(A#10) |
| #71·#220·#227 | 유지(5단계) | 플랫폼 경계 = 스택 경계; 현지화 호출어는 task_terms **offered**로만(D-P7 r1은 산문만 제외) |
| #273 | 유지(5단계) | planned paths 라우팅 입력 유지(pin된 plan rev) |
| #130·#138 | 유지(완전성 조건 부기) | verify는 영향 스택마다 `gates[]` 전부(`--phase all`); 부분 phase 비승인. **적용 집합의 완전성**: 영향 함수는 역방향 폐쇄 + unclassified·∅·truncated → `all`, 기본 `all`(A#5) — 어느 경우에도 "일부 스택의 일부 gate"는 green이 아니다 |
| #255 | 유지 | stack 자격은 profile(스택)마다; `execution: ci` 로컬 실행 |
| #286·#377 | 변경(r2 그대로, 부기) | provisioning은 스택 `provision_root`의 lock@sha(상위 자동 탐색 없음; 공유 lockfile은 `provision_root: .`로 선언 — A#8) |
| #382·#378 | 유지 / 변경(r2 그대로, 부기) | exec `unavailable` 비소비·timeout `error`는 **exec kind에도 key로 추가**(`@blocked` 비소비, A#12) |
| #325·#300 | 유지 | `stacks[]`·`verification`·node type 전부 strict(미지원 키 거부) |
| #109·#166·#181·#233 | R14 처분 그대로 | R15 독자 변경 없음 |
| #95·#98·#101·#108 | 유지 | 스택별 `skills.install` 카탈로그 추출(1b) |
| #158·#333 | 변경(P15 그대로) | architecture-lint 제외; T1 재도입 판정 5단계 |
| #223 | 유지(5단계) | architecture mode는 graph·route 불변 — 스택 선택도 graph·route를 바꾸지 않는다(스킬·gate 집합만) |
| #295 | 유지 | 탐지 불일치·미확정은 표시만, run 허용 불변 |
| #286 계보 `test_server_build_tool_and_local_gate_precedence`(원장 번호 없음) | 유지(1b) | 한 루트 build tool 충돌 → local gates 강제 |
| #162·#370 | 유지 | 스택 확정의 사람 확인은 machine proof 없음(R14 K-S11 동형) |

---

## 11. 미검증·`[추정]`·`[미확인]`
- `[리뷰 확인]`/`[미확인]`: "proof-skills"·"agent-formal-verify"는 동명의 제3자 저장소(`r-irbe/proof-skills`·`michael-denyer/agent-formal-verify`)로 존재한다고 리뷰 A가 보고했고 이 세션은 재열람하지 않았다; 사용자가 지칭한 대상과의 동일성·Theorem 연관성·유지 주체·라이선스 표기의 현재성은 `[미확인]`. Theorem이 Codex용 스킬을 따로 배포하는지. OSS Verify의 공개 CI check·API 유무. 증명 생성 파이프라인의 공개 계획.
- `[추정]` 탐지 깊이 3·`changed_paths_max` 4,096·`proof-check` `timeout_s` 7200·자원 20 GiB/16코어(공개 README 값의 전용)·`resources.limit` backend(cgroup v2·RLIMIT)·opam lock provisioning의 (iii) 적합성·Rocq를 (ii)로 경로 pin했을 때 stdlib·LPS 경로가 exec profile 읽기 집합에 들어가는 형태·`uv run --frozen` wrapper가 Rocq를 PATH(pin)로 받는 구성·native checker 절차(ELF hash·statement 생성·타입 결속·가정 감사·1 GiB stack)의 (ii)/(iii) 재현 가능성·fixture corpus의 모노레포 사례 수·`git check-ignore`와 host 로컬 ignore의 차이.
- 측정 전: 탐지기 정확도(corpus 외 실제 저장소), `affected_empty_rate`, 미확정 배너의 체감, 형식 검증 arm 비용·성공률(strata 부재).
- v1 `tests/fixtures/profile-detection.json`은 기준 스냅샷에 없어 test 본문 사례로 재작성해야 한다(사례 수 차이 가능).
- R14 r1 확정분(staging 두 층·principal 관측값·placements T·예산 실패 상태)을 r1이 상속했다; R15 쓰기 동사는 R14 `skill` 동사와 staging 파일 모양·CAS·journal을 공유한다(구현은 `feat/1-skill-attach`·`feat/1-stack-detect`가 같은 모듈).

---

## 12. 리뷰 처분표(r0 → r1; 리뷰 A = `docs/reviews/skill-provisioning-verification-r0-gpt6-astra.md`)

각 지적을 원문(정본 줄·v1 guard·외부 문서)으로 다시 읽고 처분했다. 외부 저장소는 이 세션이 재열람하지 않았으므로 리뷰어가 직접 읽었다고 보고한 사실은 `[리뷰 확인]`으로만 적는다.

| # | severity | 지적 | 처분 | 반영 |
|---|---|---|---|---|
| A#1 | high | "스킬 이름 미확인"이 불완전 — `r-irbe/proof-skills`·`michael-denyer/agent-formal-verify` 동명 저장소 존재; 세 갈래 비교 필요 | **부분 수용**: 존재는 `[리뷰 확인]`으로 기록하고 K-F1·§0.1·§3.1을 "동명 제3자 저장소 존재, 사용자 지칭 대상·Theorem 연관성 미확인"으로 정정; 세 갈래 비교표 추가; team tier 후보 비교에 둘을 포함(proof-skills는 스킬만 선별 — 지식 저장·MCP 구성은 AGENTS.md 메모리 엔진 금지; agent-formal-verify는 GPL이라 kit 동봉 불가). **기각분**: "사용자 요구 전체에 대한 결론 불성립" — 결론(kit 기본 금지·team tier·1a 확장점만)은 후보가 늘어도 같다(원칙 6: 전부 미측정) | K-F1·K-F7·§0.1·§3.1·§3.6·D-F5·D-F6 |
| A#2 | critical | 대상 sha wrapper가 receipt를 쓰면 에이전트가 자기 증명 결과를 만든다 | **수용**: 검증 신뢰 집합(K-F9) 신설 — wrapper·parser·allowlist·build 지시·속성·semantics를 `verification.targets[]`에 digest pin, 실행 전 대조(불일치 `fail(trust_set_changed)`), write_scope 밖·`verification_target_changed` block; 제어기가 기대 statement 집합과 receipt의 정확 일치 검사(빈 배열·누락·중복·초과·fingerprint 상이는 `proved` 불인정). 1단계(무강제)는 "형식 검증 보증"으로 표시하지 않는다(D-F7) | K-F3·K-F9·§3.2·§3.3·§7·V33 |
| A#3 | critical | statement pin과 현재 코드 사이 결속 없음; 바이너리 statement를 갱신하면 매 코드 변경이 승인 대상 | **수용**: 사람 승인 속성·semantics(보호·pin)와 기계 파생 statement(sha마다 재생성, 보호 대상 아님)를 분리; receipt에 결속 사슬 `source_sha → build_recipe_digest → toolchain_digest → binary_digest → fingerprint → proof_digest`, 제어기 대조; 사슬 부재는 `external_binary_check`로 표시하고 "현재 코드 검증"으로 읽지 않음 | K-F4·K-F9·§3.2·§3.4·D-F9 |
| A#4 | high | `assumptions ≠ [] → fail`은 upstream allowlist 계약과 다름 | **수용**: `assumptions ⊄ pin된 allowlist → lint_fail`; parse 실패·unsafe kernel 설정·logic 변경 → `fail`; `rocqchk: never` 유효 조건(신선 컴파일·타입 결속·가정 감사) 명시 | K-F3·§3.2·§3.4·D-F4·V33 |
| A#5 | high | 영향 계산이 의존 방향·미분류 경로 때문에 필수 검증을 빠뜨림; `root: .` gates_always가 ∅ 폴백을 공허하게 함 | **수용**: 역방향 의존 폐쇄 정의, `unclassified`(non-`.` root 밖 경로) → `all`, `touched = ∅`·`truncated` → `all`, 기본 `policy.verify.stacks: all`(팀 선언 시만 `affected`); #130·#138에 완전성 조건 부기 | K-P4·§2.4·D-P5·V31·§10 |
| A#6 | medium | pin에 `depends_on`·`gates_always` 없음; `changed_paths` 생성 규칙(rename 양쪽·삭제·인코딩·설정 독립) 없음 | **수용**: pin 필드 확장(`depends_on`·`gates_always`·`provision_root`·`stacks_declaration_digest`), 고정 git 옵션·raw 바이트·정렬·digest·`diff{base_oid, target_oid}` 결속·절단 → all, fixture(rename·삭제·quotePath·renames·non-UTF8) | K-P2·K-P4·§2.4·D-P13·V31 |
| A#7 | high | 팀 선언보다 env 우선; 팀 `refuse`를 `--allow-no-gates`로 우회 | **수용**: 팀 선언이 있으면 env는 진단(W-P5), override는 `policy_envelope.stacks.allow_override` 열거분만(비허용은 무시 + `ignored_overrides[]`); `--allow-no-gates` 삭제(팀 `refuse`는 CLI 불가); `require_gates_reason` 구분(`unsupported_stack`/`declared_no_gates`); #236 처분 변경 사유 추가 | K-P2·K-P6·§2.3·§2.7·D-P1·D-P4·D-P6·§10 |
| A#8 | high | 실행 root와 의존성 root 동일시 — 중앙 lockfile 모노레포 지원 제한 | **수용**: `provision_root` 분리(기본 root, checkout 안, 상위 자동 탐색 없음), 같은 provision_root는 provisioning 1회·캐시 공유, gate는 스택 root. **기각분**: 자동 상위 탐색 — 선언 조건부 규칙 유지(#286 격리 계약) | K-P3·§2.3·§2.4·D-P11 |
| A#9 | high | 1a가 다중 선언·자동 선택을 받되 실행은 1b이고 안내 명령이 1b | **수용(D-P10 재정의)**: 1a = 단일 스택 실행(최종 `stacks[]` ≥ 2 rc 2) + staging 층 확정 명령(1a) + 함수·fact·fixture 완성; 네 흐름(처음 설치·모호·동료 clone·스택 추가)을 수용 기준·guard로 | K-P1·K-P7·K-P9·K-P10·§2.6·§4.3·§5·D-P2·D-P10·D-P12 |
| A#10 | medium | task 문구 제거에 명시 `--concern` 승격 계약까지 섞임 | **수용**: 자연어 산문만 제외, `plan.validated.tasks[].concerns[]`(구조화·pin된 plan rev 필드)는 routed 입력으로 유지; #182 처분은 "유지"로 정확히(산문 제외로 언어 무관 보존, concern 경로 보존); concern은 gate 자격 불변 | K-P5·§2.5·D-P7·V32·§10 |
| A#11 | high | Docker 낱말 금지는 새 분류 체계처럼 작동; 대체 경로가 실제 checker 계약이 아님 | **수용**: 낱말 거부 집합 철회 — 컨테이너 런타임 경로는 현 4등급 미분류이므로 기존 거부 규칙 적용(등급 신설 없음); native 절차(ELF hash·statement 생성·타입 결속·가정 감사·1 GiB stack·Rocq/LPS provisioning)는 5단계 probe, 통과 전 "통합 가능 확장점" 표시 | K-F3·§3.3·§3.8·D-F3 |
| A#12 | high | 필수 exec·profile gate·`not_applicable` 관계 미폐쇄; timeout `error`가 exec 행에 없음 | **수용**: 필수성 정본 = `gates[]`만(`verification.targets[].required` 삭제), verify가 같은 argv receipt를 채택(재실행 없음), `not_applicable` = 적용 집합 ∅만(receipt 누락은 `error`), exec 행에 `error` rework key 추가(`@blocked` 비소비), 완전 전이표 | K-F5·§3.2·§3.3·D-F2·정본 §10.1 |
| A#13 | medium | 자원 요구 선언을 상한 보장으로 서술; chain 상한 없음; host 비용 강제 불가 | **수용**: `required`(검사 + 동시 admission)·`limit`(강제, 미지원은 `enforced: false`)·`observed` 3층, chain 전체 상한 없음 명시, host 세션 비용은 관측(G-P11) | K-F6·§3.2·§3.5·D-F10 |
| 부기 | — | proof-skills의 지식 저장·MCP 구성 반입은 별도 결정 | **수용**: 전체 패키지 반입 금지, 스킬 디렉터리만 선별 pin(AGENTS.md 메모리 엔진 금지와 정합) | K-F7·§3.6 |

판정표 대조: D-P1·D-P3·D-P4·D-P6·D-P7·D-P8 "수정 후 채택" → 수정 반영; D-P2 "실행 가능한 해결 명령" → staging 층 1a; D-P5 "채택(단 미분류·역방향 보완)" → 보완; D-P9 채택; D-P10 "기각" → 재정의 채택; D-F1–D-F7 "수정 후 채택" → 전부 수정 반영. r1에서 새로 연 결정 D-P11–D-P13·D-F8–D-F10은 리뷰 지적의 직접 귀결이다.

출처(§0.1): https://www.anthropic.com/research/formal-verification · https://github.com/theorem-labs/oss-verify-proofs · https://github.com/theorem-labs/oss-verify · https://github.com/theorem-labs/rocq-linux-process-semantics · https://github.com/theorem-labs (org 저장소 33개 목록) · 각 저장소의 `README.md`·`AGENTS.md`·`docs/proving.md`·`.claude/skills/add-project/SKILL.md`·`.claude/skills/adding-a-proof/SKILL.md`(raw.githubusercontent.com, 읽기만).
