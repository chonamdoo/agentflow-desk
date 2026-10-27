# R15 제안 — 스킬 프로비저닝(스택 탐지 → 제안 → 확정 → pin → 노드 단위 선택)과 형식 검증 통합(Anthropic·Theorem OSS Verify 사실 확인 포함) (§0.1·§3·§5·§6·§7.1·§9·§10.1·§10.4·§10.5·§11·§12·§13·§16·§17·§18·§18.2·§19·§20·§21 보강)

상태: **r0, 적대적 리뷰 전.** 정본(`docs/design/agent-flow-v2-design.md` v2.7 초안; 다른 agent가 R12·R13 r1 통합과 v2.7을 쓰는 중)·`AGENTS.md`·다른 제안서·대응표는 이 문서에서 수정하지 않는다. 채택 시 §9의 절 목록을 정본에 반영한다. `.claude/worktrees/` 아래는 건드리지 않는다. 번호 체계: 핵심 결정 `K-P<n>`(A 프로비저닝)·`K-F<n>`(B 형식 검증), 결정 필요 `D-P<n>`·`D-F<n>`, validator `V28`부터(R14 r0가 V27까지 씀; R12·R13·R14 r1과 합칠 때 재배정), 경고 `W-P<n>`, 공백 `GP<n>`.
입력: 정본 v2.7 초안(§1 원칙 1·6·§3·§4.3 INV-1~6·§5·§6·§7.1 `start` 1회 pin·§7.2·§9·§10.1 kind 표·§10.4 T0–T3·exec profile·§10.5·§10.6·§11·§13 4등급·§15·§16·§16.2·§17·§18.2 G4·G5·G8·G15·§20), 제안 `skill-sources.md` r0(R14: K-S1–K-S15, §2.1 tier·§2.6 `routed`·§3 네 경로·§5 staging·§7 공급망)과 그 리뷰(`docs/reviews/skill-sources-r0-gpt6-astra.md` #1 treatment 식별·#3 detach 취소·#11 예산·#15 1a 축소, `skill-sources-r0-fable51.md` M-6 review angle 집합의 profile 의존 — R15가 전제로 받음)·`packaging-install.md` r1(§4.3 kit.json `profile`·§4.5·§5.1 (6) profile 감지·P15)·`composition-graph.md` r1(§4.2 T1/T2·exec profile·D-G5·D-G15)·`stage1-gaps-recommendation.md` r2(G4·G5·G8·G15)·`multi-host.md` r1(§3.2 `register`·§5.2 `team.yaml`)·`multi-work.md` r1(§3.3 공유 입력)·`midrun-conversation.md` r1(§2.1 분류표·§3.2 주입 지점), `AGENTS.md`, 대응표 `docs/regression-ledger/v2-mapping.md`(profile·skills-prompt·gates 행), 원장·guard 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` #10·#47·#49·#51·#69·#71·#81·#95·#98·#109·#130·#135·#138·#147·#148·#150·#158·#166·#174·#182·#220·#223·#227·#233·#236·#238·#255·#273·#286·#325·#333·#377·#378·#382; `profiles/_schema.yaml`·`python.yaml`·`android.yaml`·`generic.yaml`; `tests/test_cli.py` `detect-profile` 11건·`test_profiles.py` 탐지 fixture·`gate_variants`·`test_custom_skill_install.py` 재설치 선택 보존·다중 profile union·`test_profile_routing.py`), 외부 문서(§0.1 표). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음. `[미확인]` = 이번 라운드에 찾지 못함. v1 코드는 실행·import하지 않았고 외부 저장소는 읽기만 했다(설치·실행 0).

**사용자 요구(원문 취지)**:
- **A.** "agentFlow는 프로젝트에 설치할 때 프로젝트의 형태(스택)를 보고 스킬이 설치되는 형태다(v1: profile 자동 탐지 → 스킬 설치·라우팅). 더 좋은 방법이 있을지 고민해 달라."
- **B.** "Anthropic·Theorem이 LLM(Claude)으로 형식 검증을 수행해 수조 번의 테스트로도 못 찾은 버그를 수학적으로 증명해 냈다(특정 입력에서 절대 크래시 나지 않음 증명, RISC-V 실행 환경 모델링, 123개 라이브러리·239개 버그, 저장소 theorem-labs/oss-verify-proofs, Claude Code면 proof-skills·Codex면 agent-formal-verify 스킬 사전 설치). 이것도 포함해 더 좋은 방법이 있을지." — 전해 들은 요약이므로 **사실 확인이 먼저**다(§0.1). 확인되지 않은 스킬을 kit 기본에 넣는 결정은 하지 않는다.

판단 기준의 우선순위(R14와 같다): (1) 붙었다고 믿은 것이 그 노드에서 전달되지 않는 것 — R14가 닫았다(K-S2·K-S3); (2) **무엇이 선택됐고 왜인지 보이지 않는 것** — R15 A의 중심(탐지는 제안, 선택은 선언, pin은 fact); (3) 마찰(설치마다 재탐지·오탐지 수정 경로 부재·동료 간 불일치). B는 "증거가 될 수 있는 조건"(원칙 1)과 "공급망·비용·단계"로만 답한다.

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 § |
|---|---|---|
| K-P1 | **탐지는 제안이고 선택은 선언이다.** 스택 탐지기(`af stack detect`)는 읽기 전용으로 후보 `{root, profile, signals[], confidence}` 목록을 **증거와 함께** 내고 아무것도 기록하지 않는다. 선택의 정본은 팀 pin 파일 `team.yaml.stacks[]`(tracked; R12 r1 `profile:` 한 줄은 `stacks: [{id: default, profile, root: .}]`의 sugar)이며, 1인 사용·미확정 상태에서만 `auto`가 제안을 그대로 적용하되 `selected_by: auto` + 배너 W-P1로 **보이게** 한다. 모호(후보 ≥2 같은 루트·신호 충돌)는 `start` rc 2 + 후보 목록 + 확정 명령(잔류 0, #81) | §2.2·§2.3 |
| K-P2 | **pin은 `start` 1회, Decision 입력은 ledger뿐(G8 확장).** `bundle.pinned.profile.stacks[{id, profile, digest, root, selected_by: env\|explicit\|team\|auto, signals[], disagreement\|null}]`. 선택 순서 env `AGENT_FLOW_PROFILE` → `--profile` → `team.yaml.stacks[]` → `auto` → 신호 0이면 `generic`(`fallback_reason` 기록). `status`·`continue`·`verify-done`은 재탐지하지 않는다(INV-1, #236·#238). 탐지와 pin이 다르면(팀 pin에 없는 후보, 사라진 신호) **배너·`doctor` finding(W-P2)이지 차단이 아니다**(#295 정신) | §2.3·§2.4 |
| K-P3 | **스택 = (profile, root).** 모노레포는 `stacks[]` 여러 항목(루트가 다른 같은 profile 허용, 중첩 허용). gate·`test_paths`·provisioning·`activation_roots`는 **스택 root 기준**(verify checkout의 `<root>`를 cwd로). 한 루트의 build tool 충돌(`pom.xml`+`build.gradle.kts`)은 v1 `gate_variants` 규칙 그대로 local gates 강제(`test_server_build_tool_and_local_gate_precedence`) | §2.4 |
| K-P4 | **영향 스택 규칙은 profile/팀이 고정한 결정적 함수다.** `affected = closure_depends_on({s : changed_paths ∩ root(s) ≠ ∅} ∪ {s : gates_always})`, `changed_paths`는 제어기가 collect 때 `integration_base_oid..int HEAD`(3단계 task `base_oid..HEAD`)에서 계산해 `evidence.tree.changed_paths[]`로 남긴 fact. run-scope `verify`는 `policy.verify.stacks: affected\|all`(기본 `affected`)에 따라 영향 스택의 `gates[]` 전부를 돈다 — 노드가 부분집합을 고르는 것이 아니라 **profile이 고정한 규칙이 집합을 정한다**(원칙 1·V09 유지). `affected = ∅`(문서만 바뀜 등)이면 `all`(안전측, D-P5) | §2.4 |
| K-P5 | **노드 단위 선택은 R14 `routed` 출처(5단계)에 스택 축을 더한 것이다.** 입력 = pin된 stacks × pin된 profile 라우팅 표 × pin된 plan rev(write_scope·planned paths) × `evidence.tree.changed_paths[]`뿐(INV-1). `path_globs`는 스택 root 상대로 매칭하고 다른 스택의 스킬은 라우팅되지 않는다. `render.emitted.reason: routed:<stack>:<profile>:<group>`. 1~4단계에는 노드 단위 선택이 없다(run 수준 stack pin + R14 attach만) | §2.5 |
| K-P6 | **숨은 기본값 셋을 보이는 상태로 바꾼다.** (i) `generic`은 fallback 사유가 기록된 명시 선택, (ii) 필수 gate 0인 run은 `start` 배너 + `status` 카드 "verify 공허"(`policy.require_gates: warn\|refuse`, 기본 `warn`, 팀 envelope로 `refuse` 가능, D-P6), (iii) 아키텍처 contract 기본(`architecture.mode: clean`)·`local-skills` 배치 활성은 R14 처분(#233 이관·#109 변경) 그대로이고 R15의 확정 미리보기가 "이 profile이 붙일 `skills.install`·contract"를 함께 보여준다 | §2.7 |
| K-P7 | **오탐지 수정은 R14 네 경로와 같은 API로 수렴한다.** 대화(entry skill C10 "스택 확정·수정": `detect` → 미리보기 → 채팅 확인 → `af stack confirm --from-detect`/`set`) · 선택기(1b, R14 공유) · 파일 편집(`team.yaml.stacks[]` → `af stack check`) · 발견성(`status` 카드·`doctor`). 쓰기 동사 `af stack set\|remove\|confirm`은 **설치 등급**(R14 K-S10·D-S15와 같은 분류·staging; lifecycle 면제 없음) | §2.6 |
| K-P8 | **측정 축에서 스택은 strata이지 treatment가 아니다.** `bundle.pinned.profile`은 run 비교의 층화 키(§16.2 `af cost --since`·#409 strata)이고 treatment digest에는 들어가지 않는다(§10.6 불변). routed 스킬은 invocation 데이터다(R14 K-S12). 탐지기 정확도는 모델 없는 결정적 corpus(`tests/fixtures/stack-detect/`, v1 fixture 이관 + 모노레포 사례)로 kit CI가 잰다 | §2.8 |
| K-P9 | **1a 최소 범위**: `stacks[]` 스키마(단일 항목 sugar 포함)·`af stack detect\|list\|check`(읽기)·`bundle.pinned.profile.stacks[]`·선택 순서·모호 rc 2·W-P1~W-P3·`evidence.tree.changed_paths[]`. 다중 스택 verify(cwd=root·affected)·`af stack set\|confirm`(설치 등급)·`doctor` 불일치·선택기 공유는 1b. routed 스택 축은 5단계 | §5 |
| K-F1 | **사실 확인(§0.1)**: 발표는 실재한다(Anthropic 2026-10-22, Theorem 공동). 수치는 **123개 라이브러리 · 239개 fuzz 진입점**(entry point)이며 "239개 버그"는 전해지는 과정의 혼동이다 — 원문은 "hundreds of bugs". 공개 저장소 `theorem-labs/oss-verify-proofs`(MIT)는 **부분집합**(26개 라이브러리 61개 진입점)과 checker(`oft check`, Docker)이고, **증명을 생성한 파이프라인(LLM 하네스)은 공개되지 않았다.** 스킬은 `oss-verify/.claude/skills/add-project`(서비스 **등록** 스킬)·`oss-verify-proofs/.claude/skills/adding-a-proof`(증명 **기여 위생** 스킬) 둘뿐이고 "proof-skills"·"agent-formal-verify"라는 이름은 `[미확인]`(theorem-labs 33개 저장소·발표문·검색 어디에도 없음). Codex 전용 스킬은 없다(README가 Claude Code·Codex를 등록 프롬프트를 돌릴 수 있는 에이전트 예로 들 뿐) | §0.1·§3.1 |
| K-F2 | **코어 kind를 늘리지 않는다.** 형식 검증은 §10.1 `exec` kind의 node type `proof-check`(T2, 프로젝트 선언)과 subgraph `task-proof@1`(5단계, `candidate`)로 들어온다. 증명 **작성**은 `agent_step`(R14 attach 스킬)이고 증명 **검사**는 제어기가 exec profile 안·대상 sha clean checkout에서 띄우는 checker다. `formal_verify` kind·in-process 플러그인은 두지 않는다(§10.4) | §3.2 |
| K-F3 | **gate 자격 조건(원칙 1)**: checker 실행 파일이 4등급 중 하나로 분류되고(Rocq/rocqchk = (ii) host toolchain 경로 pin + digest 관측, 프로젝트 wrapper·LPS·stdpp = (iii) 대상 sha lockfile provisioning), 제어기가 지정한 receipt(닫힌 JSON: statement fingerprint·proof digest·checker digest·assumptions·admitted·result)를 선기록 `incomplete`·전후 bracket 아래 관측하고, profile `gates[]`에 같은 argv가 선언돼 있을 때만 gate다. **Docker를 부르는 경로(`oft check`)는 미분류 실행(데몬 소켓·이미지 pull·네트워크)이라 gate 경로에 들어올 수 없다** — 프로젝트는 Docker 없는 checker argv를 선언해야 한다. `assumptions ≠ []`·`Admitted > 0`·verdict ∉ enum은 `fail` | §3.3 |
| K-F4 | **신뢰 근거는 checker이지 LLM이 아니다 — 단 statement·semantics·patch는 여전히 신뢰 대상이다**(발표문 trusted base 확인). agentFlow 대응: statement·semantics 경로는 profile `verification.targets[]`에 digest로 pin되고 proof task의 write_scope 밖이다(3단계 Landlock, 1단계 `write_scope_violation` warn); diff가 그 경로를 건드리면 `evidence.integrity.verification_target_changed` 기본 `block`(해제 = write_scope 명시 + 사람 승인, `composition_changed`와 동형). 코드 patch는 기존 verify·review 2+가 본다 | §3.4 |
| K-F5 | **실패·timeout·unavailable은 §9·G5 그대로**: timeout = `error`(rework key, round 소비; 노드 `timeout_s`는 시간 단위 선언), 실행 파일 부재·provisioning 실패 = `unavailable`(선택 노드 무영향·필수 노드 `exec_unavailable` 비소비), `open`(증명 못 함)은 **정식 verdict**(rework)이며 `refuted`(반례)는 rework + 반례 artifact. 필수 여부는 profile(`required: true`)이 정하고 기본은 선택 노드다 | §3.3 |
| K-F6 | **비용·시간 상한은 기존 장치로**: 증명 작성 토큰은 `cost.call`(3단계 spawn worker; 1단계 host 세션은 `kind=host, usd=null` 결측)로 노드 귀속, 반복은 collector `rounds_max`·`max_attempts`, run `--budget`·wall time. 발표문 규모("수억 토큰")는 agentFlow 1 run 예산 밖이므로 **증명 task는 별도 run(chain)으로 분리**를 기본 안내로 둔다. 측정은 C/C++/Rust strata가 생긴 뒤 #409 사전등록으로만; `inconclusive` 정식 | §3.5 |
| K-F7 | **스킬 배포·kit 기본 포함 금지.** theorem-labs 스킬은 R14 `team` tier source pin(`skill_sources[{kind: git, url, commit}]` + 트리 digest, 1b)으로만 들어오고 host export는 명시 호출 전용. kit `assets/skills/`에 넣지 않는다(원칙 6: 미측정; 제3자 유지; 이름 미확인; 스킬 본문이 외부 저장소 clone·Docker 빌드(네트워크)·`apt install`·외부 PR을 지시 — 이것은 worker 명령이지 gate 경로가 아니다, R14 K-S13). 발표가 말하는 "스킬"은 **Theorem 서비스 등록·기여**용이지 로컬 증명 생성기가 아니다 | §3.6 |
| K-F8 | **배치: 1a·1b·3단계 밖, 5단계 이후.** 1a가 막지 않는지 점검표(§3.8)로 확인: `exec` kind 예약·4등급·exec profile 네트워크 차단(checker는 오프라인)·`evidence.exec` 스키마·`blocked` enum(신설 없음)·profile strict 스키마의 `verification:` 키 추가 경로(kit 릴리스, G15 규칙)·`evidence.tree.changed_paths[]`(K-P4가 1a에 넣음). 배포 profile 11종(+ capability 선언 `_react-web`·`_webview-json-rpc`)에 C/C++/Rust fuzz target 스택이 없어 **당장 붙일 프로젝트가 없다** — 정직하게 "확장 지점만 열어 둔다" | §3.8 |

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
| R15 | **스택 선택은 보이는 선언이고 탐지는 제안이다.** 프로젝트의 스택(profile·root) 집합은 팀 pin 파일에 선언되거나 `start`가 `auto`로 pin하되 어느 경우든 `bundle.pinned.profile.stacks[]`에 **왜 선택됐는지(순서·신호·불일치)**가 fact로 남고, 탐지기는 읽기 전용 제안이며 오탐지 수정은 한 턴(대화)·한 파일(`team.yaml`)로 된다. 모노레포는 스택 여러 개이고 gate·테스트·provisioning은 스택 root 기준이며, 어느 스택의 gate를 돌리는지는 profile이 고정한 결정적 영향 규칙(제어기가 기록한 변경 경로 fact 입력)이 정한다. 노드 단위 스킬 선택은 R14 `routed` 출처에 스택 축을 더한 것이고 전부 pin·ledger 입력이다. **형식 검증**(기계 검사 증명)은 코어 kind가 아니라 `exec` node type·subgraph로 들어오며, 증명 checker를 제어기가 4등급 분류·exec profile 아래 재실행해 관측한 receipt만 evidence이고(statement·semantics는 에이전트 쓰기 밖), 제3자 증명 스킬은 team tier pin으로만 붙는다(kit 기본 아님). 1a는 확장 지점만 연다 |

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
| 손상·미지원 스키마를 빈 상태로 읽기 금지 | `stacks[]`·탐지 fixture·node type·receipt 손상은 오류(빈 스택·빈 verdict로 읽지 않음, V28·V32) |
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
| **탐지 입력 손상** | malformed JSON·BOM → 오류(traceback 없음) | `test_profile_commands_report_detection_errors_without_tracebacks` | 유지: 손상 신호 파일은 그 후보를 `error`로 보고, `start`는 rc 2(빈 후보로 읽지 않음, V28) |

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
**`team.yaml`(R12 r1 §5.2 확장; `profile: <id>`는 sugar)**
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7", pin: compatible}
stacks:                                             # 생략 + profile: python == stacks: [{id: default, profile: python, root: .}]
  - {id: api,    profile: python,     root: services/api, gates_always: false}
  - {id: web,    profile: nextjs,     root: apps/web, depends_on: [shared]}
  - {id: shared, profile: typescript, root: packages/shared}
  - {id: repo,   profile: generic,    root: ., gates_always: true}     # 선택: 루트 공통 gate(lint 등)를 항상
policy_envelope: {verify: {stacks: affected}, require_gates: warn}
```
- 규칙: strict 키(#300·V28), `id` 유일·`[a-z0-9-]`, `root`는 checkout 상대 정규화 경로(`..`·절대 경로·symlink 구성요소 거부), 중첩 허용(`.`과 `apps/web` 공존), 같은 `(profile, root)` 중복 거부, `depends_on` 비순환·기존 id만, `profile`은 내장 카탈로그 또는 `.agent-flow/profiles/<id>.yaml`(custom)이어야 하고 `<id>.local.yaml` override는 **스택별**로도 둘 수 있다(`profiles/<id>@<stack-id>.local.yaml`, D-P3). `gates_always: true`는 diff와 무관하게 영향 스택에 포함.
- **탐지기 `af stack detect [--json] [--max-depth N]`**(일반, 쓰기·네트워크 0): leader(또는 int ws) 작업 트리를 `policy.detect.max_depth`(기본 3 `[추정]`)까지 걷되 `.git`·ignored 경로·`node_modules`·build 산출물은 건너뛰고, 디렉터리마다 v1 분류기 규칙(§1.3 (1), fixture 이관)을 적용해 후보 `{root, profile, signals[{path, rule}], confidence: exact|ambiguous|error}`를 낸다. 루트 1개 모델의 자연 확장이며 **아무것도 기록하지 않는다**(journal도 아님). 손상 신호 파일은 `error` 후보(빈 결과로 읽지 않음).
- **`start`의 선택 순서(G8 개정)**: (1) env `AGENT_FLOW_PROFILE`(단일 스택 `{default, <id>, .}`, v1 호환) → (2) `--profile <id>[:<root>]…`(CLI 명시, 반복 가능) → (3) `team.yaml.stacks[]`(팀 확정) → (4) `auto`: 탐지 후보 중 `exact`만 그대로 적용 + 배너 W-P1 "확정되지 않은 스택 — `af stack confirm --from-detect`" → (5) 후보 0 → `generic{root: .}` + `fallback_reason: no_signals`. (4)에서 `ambiguous`가 하나라도 있으면 **rc 2** + 후보 목록 + 확정 명령 안내, run·claim·ws 잔류 0(#81). (3)이 있으면 탐지는 **비교 전용**(불일치 → `disagreement{unpinned[], missing_signals[]}` + W-P2; 차단 아님).
- **pin**: `bundle.pinned.profile{stacks[{id, profile, digest(원문 바이트), root, selected_by: env|explicit|team|auto|fallback, signals[], disagreement|null, local_override_digest|null}], policy{verify.stacks, require_gates}, detect_rules_digest}` — `detect_rules_digest`는 kit 내장 분류 규칙의 digest(어느 kit 규칙으로 탐지했는지 재현용). 이후 `status`·`continue`·`verify-done`은 재탐지·재해석하지 않는다(INV-1). `status` 카드는 pin과 `unconfirmed`/`disagreement` 플래그만 보여주고 "지금 탐지" 값은 `doctor`·`af stack detect`만 낸다(매 `status`의 트리 스캔 비용 회피).
- **1인 사용 마찰**: `team.yaml`이 없고 후보가 전부 `exact`면 `auto`로 그냥 돈다(v1과 체감 동일) — 다른 점은 pin에 `selected_by: auto`·signals가 남고 배너가 한 줄 붙는 것뿐이다. 배너는 R14 리뷰 #16을 받아 **처음 보는 pin·변경·불일치**에만 크게, 반복 run에는 `status` 카드의 badge로 줄인다.

### 2.4 모노레포·다중 스택·스택 변화
- **gate 실행 위치**: run-scope `verify`는 영향 스택마다 verify checkout의 `<root>`를 cwd로 `gates[]`를 돈다. `test_paths[]`·`test_config_paths[]`·`activation_roots`·`provision`/`packages[]`는 root 상대. provisioning은 root의 lockfile(`<root>/uv.lock@sha`)이고 없으면 상위 root의 lockfile을 **쓰지 않는다**(선언 조건부 PATH 규칙 그대로; 루트 lockfile을 쓰려면 스택 root를 `.`로 선언). 캐시 키 ⊕ `stack_id`.
- **영향 규칙(K-P4)**: `evidence.tree`에 `changed_paths[]`(정렬·상한 `policy.changed_paths_max`(기본 4,096 `[추정]`) 초과 시 접두 압축 + 전체 digest)를 제어기가 collect 때 기록한다(이미 `write_scope_violation` 판정에 같은 diff를 계산한다). `affected`는 **그 fact와 pin**만으로 계산되는 순수 함수(`next()` 안, INV-1). 정직한 한계: 경로에 드러나지 않는 영향(루트 lockfile·CI 설정·공유 빌드 스크립트)은 `gates_always`·`depends_on`·`root: .` 스택 선언으로만 잡힌다 — 선언이 없으면 놓친다. 이것이 `affected = ∅ → all`을 기본으로 두는 이유이고(D-P5), CI principal은 `policy.verify.stacks: all`을 권장한다(§16 예제 주석).
- **review angle·skills.install도 스택 단위**: run-scope `review`의 angle 집합 = kit generalist ∪ 영향 스택 profile의 `review_angles[]`(R14 리뷰 M-6의 "angle 집합 = pinned profile `review_angles`" 정의를 스택 합집합으로 확장; `path_globs` selector는 스택 root 상대), `skills.install` 카탈로그는 선언된 모든 스택의 합집합(dependency closure 1회, 중복은 R14 V25). reviewer 2+ 독립 조건(#25·#28·#30)은 angle 수와 무관하게 불변.
- **task scope(3단계)**: task `verify`는 그 task의 `base_oid..HEAD` diff로 같은 규칙; `integrate` 뒤 run-scope `verify`는 int diff. plan validator는 task `write_scope`가 스택 root와 교집합이 없으면 배너(거부 아님 — 문서 task 등).
- **스택 변화**: (i) 에이전트가 run 안에서 새 매니페스트를 추가(`apps/mobile/pubspec.yaml`)하면 그 run의 pin은 불변이고 다음 `start`의 탐지가 W-P2로 보고한다(정상 작업이므로 integrity flag 아님); (ii) `team.yaml` 자체 변경은 R12 `team_pin_changed`(기본 block) 그대로; (iii) 팀이 pin을 바꾸면 동료는 `git pull` 뒤 다음 run부터 — 활성 run은 bundle 사본으로 끝까지(§15); (iv) 사용자가 leader에서 매니페스트를 바꾸는 것은 status 축 drift(§7.2)이지 R15의 일이 아니다.
- **1단계(`max_tasks: 1`, int ws)**: 위 전부 성립(diff = `integration_base_oid..int HEAD`). 다중 스택 verify 자체는 1b(K-P9) — 1a는 `stacks[]`가 1개일 때와 동형.

### 2.5 노드 단위 결정적 선택 — R14 `routed`에 스택 축
- R14 K-S12의 `routed` 출처(5단계)는 "pin된 profile 라우팅 표 × pin된 plan rev 경로 × task 텍스트"다. R15는 **task 텍스트를 뺀다**(v1 실측: 같은 변경을 다른 언어로 적으면 required 집합이 달라짐 — `_schema.yaml` external 주석·#182 "언어 무관"; task_terms는 `--concern`과 함께 **offered**(라우팅 힌트)로만) — 결정 D-P7. 입력 = pin된 `stacks[]` × profile `required_review[].path_globs`(스택 root 상대) × pin된 plan rev `write_scope`/planned paths × `evidence.tree.changed_paths[]`(3단계 task ws는 그 task의 것). 결과는 invocation 진입 시 `node.skills[]`에 append(`reason: routed:<stack>:<profile>:<group>`), `render.emitted`에 기록, `af skill list --node --run`에 표시. 다른 스택의 그룹은 매칭 대상이 아니다(스택 경계 = 라우팅 경계; #71 "플랫폼 경계" 계보).
- R14 리뷰 #1·#3·#11 접점: routed 집합은 T(treatment)에 넣지 않고(데이터) `render.emitted`로 재구성 가능하게 한다; detach된 이름이 routed로 다시 붙는 경우 미리보기가 **원인별**로 보여준다(R14 r1이 정할 최종 집합 표시 규칙을 상속); per-render 예산 초과는 invocation 시점 실패 상태(R14 r1 결정)를 따른다.

### 2.6 가시성·오탐지 수정 UX
| 명령 | 효과 | 분류 | 단계 |
|---|---|---|---|
| `af stack detect [--json] [--max-depth N]` | 후보·신호·confidence 목록(제안) | 일반(읽기, 쓰기·네트워크 0) | 1a |
| `af stack list [--run <id>] [--json]` | pin 표: id·profile@digest·root·selected_by·signals·disagreement·필수/선택 gate 수·`skills.install` 수·(run 지정 시) affected | 일반 | 1a |
| `af stack check` | `team.yaml.stacks[]` + 탐지 + 카탈로그를 V28–V30으로 검사(쓰기 0) | 일반 | 1a |
| `af stack confirm --from-detect [--dry-run] [--local]` / `set <id> --profile <p> --root <path> [--depends-on …] [--gates-always]` / `remove <id>` | 선언 파일 편집(팀 기본, `--local`은 R14 `skills.local.yaml`와 같은 지위의 개인 override — D-P4) | **설치**(R14 K-S10·D-S15 상속: 활성 run이면 staging, CI principal 거부, journal `authorized_by`) | 1b |
| `af doctor`(1b) | pin ↔ 탐지 diff, 미확정·불일치·필수 gate 0, 제안 명령 | 일반 | 1b |
| `af status` 카드 | `stacks: api(python) web(nextjs) · affected: api · unconfirmed 1 · gates 3/1` 1줄 | — | 1a |

- **대화 경로(R11 §2.1 분류표에 C10 "스택 확정·수정" 추가, entry skill 문안 1a)**: "이 저장소 파이썬이야 Next 아니야" → (1) `af stack detect --json`·`af stack list`로 현재를 읽고, (2) `af stack set … --dry-run` 미리보기(스택 표 전후·영향 gate·`skills.install`·architecture contract·treatment 무변화·"진행 중 run 무영향, 다음 run부터"·활성 run이면 staged)를 보여주고, (3) 채팅 확인 뒤 같은 명령, (4) `af stack list` 보고. 불분명하면 묻는다. 금지: 확인 없는 쓰기·`team.yaml` 직접 편집(`team_pin_changed`가 잡는다). 존재 guard `test_entry_skill_has_stack_confirm_preview_and_confirm_rules`; 행동은 C-mid strata(S-stack 1건, 5단계 C-skill과 공유).
- **네 경로 수렴**: R14 §3.6 표와 동일(선언 바이트·pin 동일; raw digest vs resolved digest 분리는 R14 리뷰 #13의 r1 결정을 상속).

### 2.7 숨은 기본값 제거
- `generic`: `selected_by: fallback` + `fallback_reason: no_signals|ambiguous_override`로만 pin; `generic`에는 P15 뒤 필수 gate가 0이므로 `done`의 ∀필수 gate 전제가 공허하다 — **`start` 배너 W-P3 "필수 gate 0: verify가 아무것도 증명하지 않음"** + `status` 카드 + `policy.require_gates: warn|refuse`(기본 `warn`; 팀 envelope `refuse`면 `start` rc 2 "gate를 선언하거나 `--allow-no-gates`"). `done` 전제 자체는 바꾸지 않는다(V10). 측정 지표 `runs_with_zero_required_gates`.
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

### 3.2 자리 — exec node type `proof-check`·subgraph `task-proof@1`(5단계)
- **node type(T2, 프로젝트 선언)** `.agent-flow/compositions/node-types/proof-check.yaml`:
```yaml
name: proof-check
version: 1
tier: project
argv: ["uv", "run", "--frozen", "tools/proof_check.py", "--statements", "verification/statements", "--proofs", "proofs"]   # (iii) lock@sha; rocq는 (ii) 경로 pin을 PATH(pin)로 받음
required: false                      # profile.verification.required가 true면 start가 true로 요구(V32)
receipt: {schema: proof-check/1, verdict_enum: {forward: [proved, not_applicable], rework: [open, refuted, lint_fail]}}
produces: [evidence.exec]
timeout_s: 7200                      # [추정] 증명 1건 수 시간; run wall time 상한이 우선
resources: {mem_gb: 20, cpus: 16}    # [추정] oss-verify-proofs README 값; 미충족이면 필수 노드는 start 거부·선택 노드는 unavailable
scope: profile.verification.targets  # 영향 규칙(§2.4)과 같은 함수로 적용 여부 결정 — D-F2
```
- **receipt(닫힌 JSON, 제어기 지정 경로)**: `{statements[{id, fingerprint, result: proved|open|refuted|error, proof_digest, assumptions[], admitted, wall_s, peak_mem_mb}], checker{name, version, digest}, semantics{lps_commit, digest}}`. verdict 유도는 제어기가 한다: 전부 `proved` → `proved`; 하나라도 `assumptions ≠ []`·`admitted > 0` → `lint_fail`; `refuted` 하나 → `refuted`; 그 외 `open`; 적용 대상 0 → `not_applicable`(실행 없이 제어기 기록 — D-F2). verdict ∉ enum → `fail`(§10.1 규칙).
- **subgraph `task-proof@1`**(scope task, exits `[evidenced]`): `work(agent_step, workspace: task, collector, rounds_max) → proof_check(exec) → verify(task) → review(task, 2+) → exit`; `proof_check.open|refuted|lint_fail → work`(rework), `verify.fail|error → work`, `review.request-changes → work`. V07·V08·V20 통과는 5단계 validator가 검사(`required: true`면 `done` 지배자). `candidate`로 등록, `--composition` 명시 + 배너.
- **어떤 task에 붙는가**: (i) profile `verification.targets[{id, stack, paths[], statements_dir, semantics_lock, required}]`가 정본(팀 pin, tracked). (ii) plan task는 `verify: [proof-check]`를 **요청**할 수 있으나 라우팅 전용 — gate 지위는 (i)만(원칙 1·D-G5). (iii) `fan_out.each`는 subgraph 하나이므로 모든 task가 `proof_check`를 지나되 `scope`로 적용 여부가 갈린다(`not_applicable` forward) — task별 다른 subgraph 선택은 §10.4 "구조 변형은 다른 subgraph"와 충돌하므로 두지 않는다. 증명 전용 task(write_scope = `proofs/<target>/**`)를 plan이 `depends_on`으로 뒤에 두는 분해를 entry skill이 권장한다(statement 보호가 write_scope로 성립).

### 3.3 evidence 조건 — 원칙 1·4등급·실패 분류
- 제어기가 대상 sha clean checkout + exec profile(읽기 = checkout + (ii) pin 경로 toolchain + scratch, 쓰기 = scratch + receipt, HOME·자격증명 없음, **네트워크 차단** — checker는 오프라인이라 양립)에서 argv를 띄운다. `evidence.exec(result=incomplete)` 선기록 → 전후 tree hash·보안 digest bracket → receipt 파싱 → `evidence.exec{node_type, node_type_digest, sha, exit, verdict, receipt_ref, applicable, resources_observed}`. 캐시 키 §9 ⊕ `node_type_digest` ⊕ statements fingerprint 집합.
- **4등급**: `rocq`/`rocqchk`/`dune` = (ii) host toolchain(`af install --toolchain rocq=<abs>`; 경로 pin + `toolchain.observed` digest, 차단 없음 — 예외 없음); wrapper·LPS·stdpp = (iii) 대상 sha lockfile(uv/opam lock `[추정: opam lock의 provisioning은 5단계 D19 범주]`); Docker·`oft`(Docker 의존) = 미분류 → gate 금지(`test_no_unpinned_executable_in_gate_path`에 `docker`·`podman`·`nerdctl` 낱말을 거부 집합에 추가, V32). kit은 Rocq 특정 코드를 갖지 않는다(T1 없음 — Rust 포팅 판정은 수요 뒤).
- **실패 분류(§9·G5)**: exec 이전 실패·126/127·provisioning 실패·자원 미충족 = `unavailable`(선택 노드: 기록만·판정 무영향 #382; 필수: `exec_unavailable` 비소비, 복구는 toolchain install → `continue`); timeout = `error`(rework key → round 소비 → `rework_cap`); `open`·`refuted`·`lint_fail` = rework. bracket 위반 = `verify_invalid`/`repo_metadata_tampered`(기존).
- **1단계 int ws에서의 의미**: `proof_check`는 5단계 kind이므로 1~3단계에는 없다. 1a에서 같은 목적으로 할 수 있는 것은 **profile `gates[]`에 checker argv를 `required: false` gate로 선언**하는 것뿐이며(verify profile 안, exec profile 아님 — 네트워크 `inherit`·HOME 없음), 그 결과는 `evidence.verify`의 gate 하나로 기록된다. 이 경로는 R15가 새로 여는 것이 아니라 G4의 (ii)/(iii) 규칙이 이미 허용하는 것이다(정직 서술: statement 보호 flag는 5단계).

### 3.4 LLM 증명의 신뢰 근거와 statement 보호
- 확인된 사실: 검사는 Rocq kernel(+ `--rocqchk`)이 하고, 공개 규칙이 axiom·`Admitted`를 금한다. 따라서 **증명 본문은 untrusted 입력**으로 두어도 verdict의 건전성은 checker·receipt 조건에서 온다 — `evidence.review`와 달리 모델 신뢰가 개입하지 않는다.
- 남는 신뢰 대상 셋과 agentFlow 대응: (1) **statement** — `verification.targets[].statements_dir` + 파일 digest를 profile/팀 pin에 기록(`bundle.pinned.profile.verification`), diff(`base_oid..HEAD`·int)가 그 경로·`semantics_lock`·`proof.yaml` 류 fingerprint 파일을 건드리면 `evidence.integrity.verification_target_changed{paths[]}` 기본 `block`(해제 = task write_scope 명시 포함 + `approval.spec_item(authorized_by=human)` — `composition_changed`·`skill_changed`와 같은 규칙); 3단계 Landlock은 write_scope 밖 쓰기를 막고 1단계는 `write_scope_violation` warn + 이 flag. (2) **semantics**(LPS) — lock의 commit pin, provisioning digest가 `toolchain.observed`. (3) **patch**(증명을 위해 코드를 바꾼 것) — 보상 해킹 경로(발표문이 감사했다는 것)는 agentFlow에서 **기존 review 2+·verify gate·spec criteria**가 본다; 추가로 `proof_check`가 `proved`인데 `changed_paths`가 target 코드 경로를 포함하면 review 각도 "증명 가능성을 위한 동작 변경" 프롬프트를 붙인다(advisory). "증명이 통과했으니 코드가 맞다"는 결론은 statement가 사람 승인 범위를 넘지 않을 때만 성립하므로 `done` 전제에는 넣지 않는다(V10 불변; `required: true` exec는 V20 지배자로 충분).
- `policy.verification.rocqchk: never|on_done`(기본 `never`; `on_done`이면 `done` 직전 독립 재검사 exec 1회 — 시간 단위, D-F4).

### 3.5 비용·시간
- 증명 작성은 `agent_step` → `cost.call{kind: worker, node_invocation}`(3단계 spawn; 1단계 host 세션은 결측 `null`). checker 실행은 모델 호출이 아니라 `cost.call` 없음(G20), wall time·peak mem는 `evidence.exec.resources_observed`.
- 상한: run `--budget`·wall time·collector `rounds_max`(`proof_check → work` rework)·`max_attempts`·`timeout_s`. 발표문 규모(증명당 수십만 줄·"hundreds of millions of tokens")는 1 run 예산과 맞지 않으므로 entry skill 안내는 "증명 task는 별도 run(이전 run의 int 브랜치 OID 입력, §10.8 PR run과 같은 chain 모양)"이다. `af cost --by node`가 `proof_check` 앞 `work` invocation 비용을 보여준다.
- 측정: 형식 검증 arm은 C/C++/Rust strata와 fixture 프로젝트(oss-verify-proofs 공개 증명 1건을 checker fixture로 — MIT, 읽기만) 없이는 사전등록할 수 없다. `inconclusive` 정식. 가설 초안: "`task-proof` arm이 같은 strata에서 false complete를 줄이고 비용 ≤ k×" — k·n·margin은 사전등록 시.

### 3.6 스킬 배포·공급망
- theorem-labs 스킬(`add-project`·`adding-a-proof`)은 R14 `team` tier: `team.yaml.skill_sources[{id: theorem-oss-verify, kind: git, url: https://github.com/theorem-labs/oss-verify, ref: main, commit: <40hex>}]` + `skills[{name: add-project, source: theorem-oss-verify, path: .claude/skills/add-project, digest}]`, attach는 노드 단위(`task-proof/work`). 자료화는 `ls-tree`/`cat-file`(hook·smudge 없음), host export는 `disable-model-invocation: true` 파생 사본(K-S8). 이름 규칙(`[a-z0-9-]`) 통과. `eval_status: custom` 배너.
- **kit 기본 포함 금지(K-F7)**: 측정 전(원칙 6)·제3자 유지(upstream rename 35%/6개월 실측 계보, `_schema.yaml` external 주석)·이름 미확인·본문이 외부 서비스 등록 절차. 발표가 바뀌어 "증명 생성 스킬"이 공개되더라도 같은 경로(team tier → 측정 → 승격 판정)다.
- **본문이 지시하는 위험 동작**(원문 확인): 저장소를 프로젝트 **옆에** clone, Docker 빌드가 **네트워크 접근**으로 Dockerfile 실행("read the Dockerfile first"), `apt install clang llvm unzip qemu-user`, 외부 저장소로 브랜치 push·PR, 유지관리자 연락처·AI 기여 정책 기록. agentFlow 안에서 이것들은 전부 **worker 명령**(write_scope·sandbox 아래; 1단계는 무강제 — leader 옆 clone은 보호 집합·tripwire 밖이라 **탐지되지 않음**, 3단계 Landlock이 닫음)이고 어느 것도 gate·hook 경로가 아니다(R14 K-S13). entry skill은 "외부 PR·push는 사용자 확인 뒤"(R11 C6 새 작업 규칙)를 적용한다.
- 서명: R14 D-S13(5단계 옵션) 그대로.

### 3.7 외부 서비스(OSS Verify) 연동
- 결과가 비공개 이메일이라 제어기 관측 입력이 없다 → evidence 불가, 비범위. 공개 CI check·API가 생기면 6단계 PR run의 `ci_watch` → `evidence.ci{check_id}`와 같은 **관측** 모양으로만(자기 신고 아님). 등록 자체(`add-project`)는 사용자가 수동으로 하거나 team tier 스킬로 에이전트가 **준비**(PR은 유지관리자가 연다 — 스킬 원문 규칙)한다.

### 3.8 단계 배치와 1a 확장 지점 점검표
| 단계 | 내용 |
|---|---|
| 1a | **없음**(형식 검증 코드 0). 점검표만: (1) `exec` kind는 §10.1 닫힌 집합에 이미 있고 1단계 bundle은 `core-stage1`만 로드(V19) — 예약 충분; (2) 4등급 (ii)/(iii)에 Rocq·wrapper가 들어갈 자리 있음, Docker 낱말 거부는 guard 문자열 추가뿐; (3) exec profile 네트워크 차단과 checker 오프라인 양립; (4) `evidence.exec` 필드 `applicable`·`resources_observed`는 5단계 스키마 개정(1a 레코드 아님); (5) `blocked` enum 신설 없음(`exec_unavailable` 5단계 기존); (6) profile strict 스키마에 `verification:` 키는 5단계 kit 릴리스에서 추가(G15 규칙 — 그 전 profile에 적으면 #300 거부, 의도); (7) `evidence.tree.changed_paths[]`는 K-P4가 1a에 넣으므로 `scope` 적용 규칙의 입력이 선재; (8) R14 team source(1b)로 스킬 pin 경로 선재. **1a가 막는 것 없음** |
| 1b | R14 team source로 theorem 스킬을 `work`에 붙여 "증명 작성 보조"만 가능(검사 노드 없음, 결과는 라우팅 전용 spool). 선택 gate로 checker argv 선언(§3.3 마지막) |
| 3 | task ws + write_scope Landlock → statement 보호가 OS 강제로 성립; 증명 전용 task 분해 |
| 5 | node type registry·exec profile·`proof-check`·`task-proof@1`(candidate)·`verification.targets[]`·`verification_target_changed`·`scope`/`not_applicable`·V32·V33·자원 선언·`rocqchk` 옵션 |
| 6 | 외부 check 관측(있을 때), PR run 연동 |
| 측정 | C/C++/Rust strata 뒤 #409 사전등록 |

---

## 4. 공통: 레코드·validator·CLI 분류·guard

### 4.1 레코드·필드
`bundle.pinned.profile{stacks[], policy{verify.stacks, require_gates}, detect_rules_digest, verification?}`(G8 확장) · `evidence.tree{…, changed_paths[], changed_paths_digest, changed_paths_truncated: bool}` · `run.created.fallback_reason`은 `bundle.pinned.profile.stacks[].selected_by: fallback`로 흡수 · `evidence.exec{applicable, resources_observed}`(5) · `evidence.integrity.flags += verification_target_changed`(5) · `toolchain.observed{rocq…}`(5). journal(R14 `skills.journal.jsonl`과 같은 파일, `op: stack.*`). 새 `blocked` 사유 없음. `status_json` 키 불변(스택 줄은 `detail`/`report`).

### 4.2 Validator
| 코드 | 검사 | 결과 | 단계 |
|---|---|---|---|
| V28 | `stacks[]` strict 스키마(#300): id 유일·이름 규칙·root 정규화(절대·`..`·symlink 구성요소 거부, checkout 안)·`(profile, root)` 중복 거부·`depends_on` 비순환·기존 id·profile 카탈로그/custom 존재·`.local.yaml` override 스키마; 손상 신호 파일은 `error` 후보(빈 결과 아님) | 오류 | 1a |
| V29 | `start`: 선택 순서 적용 뒤 `ambiguous` 후보 잔존 → rc 2 + 후보 목록 + 확정 명령, 잔류 0(#81); `team` 선택 시 탐지 불일치는 경고 W-P2 | 오류/경고 | 1a |
| V30 | `policy.verify.stacks ∈ {affected, all}`, `require_gates ∈ {warn, refuse}`; 필수 gate 0 → W-P3(`refuse`면 오류); `affected = ∅ → all` 규칙 고정 | 오류/경고 | 1a(규칙)·1b(다중 스택 실행) |
| V31 | routed 입력이 pin·ledger fact(stacks·profile 표·plan rev·`changed_paths`)뿐; task 텍스트·spool·관측 타입 참조 거부(INV-1·V13 동형) | 오류 | 5 |
| V32 | `verification.targets[]`: `stack` 존재·`paths` ⊆ 그 root·`statements_dir`·`semantics_lock` 존재·digest 기록; `proof-check` node type argv 4등급 분류(Docker·`npx`·PATH 미분류 거부)·receipt 스키마·verdict enum·`resources` 선언; `required: true`면 `done` 지배자(V20) | 오류 | 5 |
| V33 | `task-proof` 아래 task의 `write_scope`가 statement·semantics·fingerprint 경로를 포함하면 오류(해제는 사람 승인 경로) | 오류 | 5 |
| W-P1 | `selected_by: auto` 스택 존재(미확정) | 배너(첫 run 크게, 이후 badge) | 1a |
| W-P2 | 팀 pin ↔ 탐지 불일치(미pin 후보·사라진 신호) | 배너·`doctor` | 1a(배너)·1b(doctor) |
| W-P3 | 필수 gate 0 | 배너·카드 | 1a |
| W-P4 | `proof_check` 노드가 있는데 `verification.targets` 없음(죽은 노드) | 경고 | 5 |

### 4.3 CLI 분류
`af stack detect|list|check`는 일반(쓰기 0; `detect`는 작업 트리 읽기만, `--max-depth`·`--json`은 checkout을 지명하지 않음). `af stack confirm|set|remove`는 **설치 등급**(R14 K-S10·D-S15 상속; lifecycle 면제 없음; linked worktree 안은 #15 규칙 rc 2). `--root <path>`·`--profile <id>:<root>`는 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류(checkout 상대 경로만). exec node type 선언 파일 경로는 R§10 `composition validate <path>` 규칙.

### 4.4 guard(신규; 각 PR에서 RED 먼저)
1a: `test_stack_detect_writes_nothing_and_reports_signals_and_confidence`, `test_stack_detect_fixture_corpus_matches_rules_digest`(v1 11건 + 모노레포 ≥10), `test_start_pins_stacks_once_with_selected_by_and_signals_and_never_redetects`(#236·#238), `test_start_selection_order_is_env_explicit_team_auto_fallback`, `test_ambiguous_detection_without_confirmation_exits_2_with_candidates_and_no_residue`(#81), `test_team_pin_wins_over_detection_and_disagreement_is_a_banner_not_a_block`(#295), `test_generic_fallback_records_reason_and_zero_required_gates_is_a_banner`(#147), `test_profile_sugar_line_equals_single_default_stack`, `test_stacks_schema_follows_strict_yaml_rules_and_rejects_escaping_roots`(#300), `test_evidence_tree_records_controller_computed_changed_paths`, `test_affected_stacks_is_a_pure_function_of_pinned_stacks_and_changed_paths`(INV-1), `test_empty_affected_set_falls_back_to_all_stacks`, `test_status_card_shows_pinned_stacks_without_rescanning_the_tree`, `test_entry_skill_has_stack_confirm_preview_and_confirm_rules`(존재 검사), `test_stack_detection_is_independent_of_host_adapter`(R12 K1 접점).
1b: `test_verify_runs_each_affected_stack_in_its_root_with_its_own_provisioning`(#286 계보), `test_build_tool_conflict_in_a_root_requires_local_gates`(v1 `test_server_build_tool_and_local_gate_precedence` 이관), `test_stack_write_verbs_are_install_grade_and_staged_during_active_run`(R14 guard 공유), `test_doctor_reports_pin_vs_detection_drift`, `test_four_entry_paths_produce_identical_stack_declaration_bytes_and_pin`(R14 guard 확장), `test_require_gates_refuse_blocks_start_without_declared_gates`.
3단계: `test_task_verify_uses_the_task_diff_for_affected_stacks`.
5단계: `test_routed_skills_match_path_globs_relative_to_their_stack_root_and_never_cross_stacks`(#71·#135), `test_routed_inputs_exclude_task_text`(D-P7), `test_proof_check_receipt_with_assumptions_or_admitted_is_a_fail`, `test_docker_in_gate_or_exec_argv_is_rejected_as_unclassified`, `test_verification_target_change_in_diff_raises_block_flag`, `test_proof_task_write_scope_cannot_include_statements`(V33), `test_proof_check_not_applicable_is_recorded_without_execution`, `test_exec_timeout_is_error_and_unavailable_is_non_consuming`(#382 계보), `test_task_proof_subgraph_passes_validator_and_required_exec_dominates_done`(V20), `test_theorem_skills_are_team_tier_custom_and_never_kit_default`(원칙 6).

---

## 5. 롤아웃·PR 접점

| 항목 | 1a | 1b | 3 | 5 | 6 |
|---|---|---|---|---|---|
| `stacks[]` 스키마·sugar·V28·선택 순서·V29·pin 필드·`detect_rules_digest` | ✔ | | | | |
| `af stack detect|list|check`·fixture corpus·W-P1~3·`status` 카드·entry skill C10 문안 | ✔ | | | | |
| `evidence.tree.changed_paths[]`·affected 순수 함수·∅→all | ✔ | | | | |
| 다중 스택 verify(cwd=root·provisioning·캐시 키)·build tool 충돌 규칙 | | ✔ | | | |
| `af stack confirm|set|remove`(설치 등급·staging·journal)·`doctor` 불일치·선택기 공유·`require_gates: refuse` | | ✔ | | | |
| task diff 기반 affected | | | ✔ | | |
| routed 스택 축·V31·D-P7 | | | | ✔ | |
| `proof-check` node type·`task-proof@1`·`verification.targets[]`·V32·V33·`verification_target_changed`·`scope`/`not_applicable`·자원·`rocqchk` | | | | ✔ | |
| 외부 check 관측 | | | | | ✔ |

**수직 경로 접점(packaging r1 §7.2·R14 §9 seed)**: `feat/1-ledger-core`(`evidence.tree.changed_paths[]`·`bundle.pinned.profile.stacks[]` 스키마) → `feat/1-profile-yaml`(`stacks[]` strict 로더·V28, R12 `team.yaml`·R14 선언 파일과 같은 PR) → `feat/1-start-ws`(선택 순서·V29·pin·W-P1~3) → `feat/1-verify-evidence`(`changed_paths` 계산·affected 함수·∅→all) → 수직 경로 뒤 **`feat/1-stack-detect`**(탐지기·fixture corpus·`af stack detect|list|check`·`status` 카드·entry 문안·guard 묶음). 1b `feat/1b-stack-verify`(다중 스택 verify)·`feat/1b-stack-write`(R14 `feat/1-skill-attach`와 같은 설치 등급 경로 공유). 1a 종료 조건 추가: "`stacks[]` 1개(auto)로 pin된 run이 `status`에 `selected_by: auto` 배너를 내고, 같은 저장소에 `team.yaml.stacks[]`를 두면 두 clone의 `bundle.pinned.profile.stacks[]`가 바이트 동일하다".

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
| Docker 경유 checker를 gate로 허용 | 미분류 실행(데몬·이미지 pull·네트워크) — 4등급 위반, exec profile 네트워크 차단과 모순 |
| `render.emitted`·`evidence.exec(proved)`를 `done` 전제로 | V10 편집 + statement 신뢰 문제로 공허; 필수 exec는 V20 지배자로 충분 |
| theorem-labs 스킬 kit 기본 포함 | 원칙 6(미측정)·제3자·이름 미확인·외부 서비스 절차 |
| 외부 서비스 결과를 evidence로 | 관측 입력 없음(이메일) — 자기 신고와 다를 바 없음 |
| "proof-skills"·"agent-formal-verify" 참조를 문서에 남김 | 존재 미확인 — `[미확인]`으로만 적고 설계 입력으로 쓰지 않음 |

---

## 7. 공격면·잔여(정직 서술)

| 면 | 노출 | 통제 | 잔여 |
|---|---|---|---|
| 악의적 매니페스트(저장소가 심은 `package.json`·`build.gradle`)로 profile 오선택 → 그 profile의 gate argv 실행 | verify checkout에서 profile 선언 명령 실행 | gate argv는 **kit profile 카탈로그**(내장) 또는 사용자 소유 custom profile에서만, 저장소 매니페스트는 **선택 신호**일 뿐 argv 원천이 아님; (iii) 도구는 lock@sha + verify profile; `repo_config_executables: refuse` | custom profile을 저장소가 tracked로 들여오는 경로(`.agent-flow/profiles/*.yaml`은 사용자 소유·보호 집합) — 저장소 clone 직후 첫 install 전에 사용자가 읽어야 함(기존 한계) |
| `root` 탈출(`../`·symlink) | leader 밖 cwd에서 gate | V28 정규화·symlink 구성요소 거부·checkout 안 검사 | 없음(거부) |
| 영향 규칙 회피(공유 설정 변경이 경로에 안 드러남) | 영향 스택 gate 미실행 | `gates_always`·`depends_on`·`root: .`·∅→all·CI `all` | 선언 누락은 놓친다 — 측정 `affected_empty_rate`·review 각도 |
| `changed_paths` 상한 절단 | affected 오계산 | 절단 시 `truncated: true` → affected = `all` | 없음(안전측) |
| 탐지 규칙 변경(kit 업그레이드) | 같은 저장소의 pin이 바뀜 | `detect_rules_digest`·`selected_by: auto`만 영향·team pin은 불변 | auto 사용자는 배너로 알게 됨 |
| 증명 statement 약화·semantics 교체 | "proved" 공허 | `verification_target_changed` block·write_scope 밖·Landlock(3)·pin digest | 1단계 무강제(warn) |
| 증명 가능성을 위한 코드 trivialization | 동작 변경 | verify gate·review 2+·spec criteria·advisory 각도 | 리뷰가 놓치면 통과 — 발표문도 감사로 대응 |
| receipt 위조 | verdict 조작 | 제어기 지정 경로·선기록·bracket·닫힌 스키마·checker digest 기록 | 검증자 = 피검증자(K6 한계) |
| theorem 스킬 본문의 지시(옆 디렉터리 clone·Docker 네트워크 빌드·`apt`·외부 push) | 작업 공간 밖 쓰기·네트워크·외부 공개 | worker 명령 — write_scope·sandbox(3)·R11 C6 확인 규칙·host export 명시 호출 전용 | **1단계 무강제: leader 옆 clone·네트워크는 탐지되지 않음**; 사용자 확인 의존 |
| 자원 고갈(20 GiB·시간 단위 checker) | 호스트 불안정 | `resources` 선언·`min_free_disk_gb`·`timeout_s`·`max_parallel` | 자원 미선언 프로젝트 도구는 기존과 같음 |

---

## 8. 결정 필요 항목

| # | 항목 | 추천(잠정 기본값) | 대안 |
|---|---|---|---|
| D-P1 | 선택 순서 | **env → explicit → team → auto → fallback** | team > explicit(팀 강제) / auto 금지 |
| D-P2 | 모호 탐지의 `start` | **rc 2 + 후보 + 확정 명령(잔류 0)** | 첫 후보 선택 + 배너 |
| D-P3 | 스택별 `.local.yaml` override | **`profiles/<id>@<stack-id>.local.yaml` 허용** | 스택별 override 없음(profile 단위만) |
| D-P4 | 개인 스택 override(`--local`) | **허용 + 배너**(R14 D-S8 동형) | 팀 pin만 |
| D-P5 | `affected = ∅` | **`all`** | 0 gate 실행 + 배너 |
| D-P6 | 필수 gate 0 | **`require_gates: warn`**(팀 envelope로 `refuse`) | `refuse` 기본 |
| D-P7 | routed 입력에서 task 텍스트 | **제외(offered·`--concern`만)** | R14 r0대로 포함 |
| D-P8 | 탐지 깊이·제외 | **max_depth 3 `[추정]`, ignored·`node_modules`·build 제외** | 깊이 무제한 |
| D-P9 | `status` 카드의 "지금 탐지" | **표시 안 함(`doctor`·`detect`만)** | `observed_now`로 표시(매 status 스캔) |
| D-P10 | 1a 범위 | **K-P9**(읽기 명령·스키마·pin·배너·changed_paths) | 다중 스택 verify도 1a |
| D-F1 | 형식 검증의 자리 | **`exec` node type + `task-proof` subgraph(5단계, candidate)** | 코어 kind 신설 / 비범위 |
| D-F2 | exec 적용 규칙(`scope`) | **영향 규칙과 같은 함수, `not_applicable` forward를 제어기가 실행 없이 기록** | 항상 실행(wrapper가 판단) |
| D-F3 | Docker checker | **gate 금지(미분류)** | 별도 등급 신설(비추천 — AGENTS.md 4등급 고정) |
| D-F4 | `rocqchk` 독립 재검사 | **`never` 기본, `on_done` 옵션** | 항상 |
| D-F5 | theorem 스킬 | **team tier pin, kit 기본 아님** | kit `optional` 등록(원칙 6 위반 — 비추천) |
| D-F6 | 사용자 요약의 수치·스킬 이름 | **정정 기록(§0.1)·`[미확인]` 유지, 설계 입력 아님** | — |
| D-F7 | 1단계 선택 gate로 checker 선언 | **허용(G4 범위 안, 새 규칙 없음)·statement 보호는 5단계** | 1단계 금지 |

---

## 9. 정본 반영 절(채택 시)
§0.1(R15) · §3(Profile 행을 "Stack" 행으로: `(profile, root)`·`bundle.pinned.profile.stacks[]`) · §5(`evidence.tree.changed_paths[]`·`bundle.pinned.profile` 필드·`evidence.exec` 5단계 필드·`verification_target_changed`) · §6(`stack` 동사 표·분류·`start` 선택 순서·W-P 배너) · §7.1(`start`가 1회 하는 것 (1) 개정: 순서·모호 rc 2·불일치 기록) · §9(verify의 영향 스택 규칙·cwd=root·캐시 키 ⊕ stack·exec receipt 조건·Docker 미분류) · §10.1(`exec` scope·`not_applicable`) · §10.4(T2 예시에 `proof-check`·routed 스택 축 문장) · §10.5(V28–V33·W-P) · §11(team tier 제3자 스킬 예시·kit 기본 금지 문장) · §12(지표) · §13(4등급 거부 집합에 Docker 낱말; statement 보호) · §16(모노레포 문장 "write_scope는 경로 기반이라 그대로. 패키지별 verify 명령은 profile"을 `stacks[]`로 개정; `team.yaml` 확장; CI `verify.stacks: all` 권장) · §17(형식 검증 arm 조건) · §18(guard·처분표) · §18.2(GP1 "확정 선택 vs 탐지 불일치 처분", GP2 "필수 gate 0 run의 완료 의미", GP3 "exec 적용 규칙") · §19(테스트 층: fixture corpus) · §20(1a/1b/3/5/6 산출물) · §21(`[추정]`·`[미확인]` 목록) + packaging-install §4.3(kit.json `profile` → `stacks`)·§5.1 (6)(profile 감지 → 제안 표시만) + multi-host §5.2(`team.yaml.stacks[]`) + skill-sources §2.6(routed 스택 축·task 텍스트 제외) + midrun §2.1(C10 행). **AGENTS.md**: 변경 없음(4등급·면제·사전 차단 불변; "스택 선택은 선언·탐지는 제안" 한 줄은 v2.8 편집자 판단).

---

## 10. 회귀 원장 처분표(이 제안이 건드리는 항목)

| 원장 | 처분 | 비고 |
|---|---|---|
| #236 | **변경(사유 추가)** | r2 G8의 `start` 1회 pin 유지 + 선택 순서에 `team`(팀 pin) 단계 삽입·다중 스택; guard `test_start_pins_stacks_once_with_selected_by_and_signals_and_never_redetects` |
| #238 | 유지 | status·완료 판정은 pin된 스택만; fallback이 explicit/auto 선택을 바꾸지 않음(`selected_by` 보존); missing/malformed 구분 유지 |
| #147 | 유지 | 내장 카탈로그 비축소·`generic` 항상 사용 가능; prune 규칙 불변. `generic` 선택은 사유 기록(K-P6) |
| #10 | 유지 | Android plugin ⇒ android, 모든 Gradle ≠ android — fixture corpus 이관 |
| #81 | 유지 | 모호·malformed 시 run·claim·ws 잔류 0 |
| #135·#150·#174·#182·#47·#49 | 유지(5단계) | 다중 profile = 다중 스택; group을 스택(profile)별 소유·순서 무관·selector 없는 group 비활성·union required 보존 — routed에 스택 축 |
| #71·#220·#227 | 유지(5단계) | 플랫폼 경계 = 스택 경계; 현지화 호출어는 task_terms **offered**로만(D-P7은 required 승격만 제외) |
| #273 | 유지(5단계) | planned paths 라우팅 입력 유지(pin된 plan rev) |
| #130·#138 | 유지 | verify는 영향 스택마다 `gates[]` 전부(`--phase all`); 부분 phase 비승인 |
| #255 | 유지 | stack 자격은 profile(스택)마다; `execution: ci` 로컬 실행 |
| #286·#377 | 변경(r2 그대로) | provisioning은 스택 root의 lock@sha(상위 lock 비사용) |
| #382·#378 | 유지 / 변경(r2 그대로) | exec `unavailable` 비소비·timeout `error` |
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
- `[미확인]` "proof-skills"·"agent-formal-verify"(이름·출처·배포 경로·유지 주체 전부). Theorem이 Codex용 스킬을 따로 배포하는지. OSS Verify의 공개 CI check·API 유무. 증명 생성 파이프라인의 공개 계획.
- `[추정]` 탐지 깊이 3·`changed_paths_max` 4,096·`proof-check` `timeout_s` 7200·자원 20 GiB/16코어(공개 README 값의 전용)·opam lock provisioning의 (iii) 적합성·Rocq를 (ii)로 경로 pin했을 때 stdlib·LPS 경로가 exec profile 읽기 집합에 들어가는 형태·`uv run --frozen` wrapper가 Rocq를 PATH(pin)로 받는 구성·fixture corpus의 모노레포 사례 수.
- 측정 전: 탐지기 정확도(corpus 외 실제 저장소), `affected_empty_rate`, 미확정 배너의 체감, 형식 검증 arm 비용·성공률(strata 부재).
- v1 `tests/fixtures/profile-detection.json`은 기준 스냅샷에 없어 test 본문 사례로 재작성해야 한다(사례 수 차이 가능).
- R14 r1이 바꿀 staging·principal·treatment 식별·예산 실패 상태 결정에 R15 쓰기 동사·routed 축이 종속된다 — r1 확정 뒤 §2.6·§2.5 문구 재정렬.

출처(§0.1): https://www.anthropic.com/research/formal-verification · https://github.com/theorem-labs/oss-verify-proofs · https://github.com/theorem-labs/oss-verify · https://github.com/theorem-labs/rocq-linux-process-semantics · https://github.com/theorem-labs (org 저장소 33개 목록) · 각 저장소의 `README.md`·`AGENTS.md`·`docs/proving.md`·`.claude/skills/add-project/SKILL.md`·`.claude/skills/adding-a-proof/SKILL.md`(raw.githubusercontent.com, 읽기만).
