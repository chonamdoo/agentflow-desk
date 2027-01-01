# R14 제안 — 팀·자체 스킬의 노드 단위 추가·제거(skill sources): 출처 계층 · 결정적 주입과 전달 채널 · 프롬프트 캐시 두 층 render · 로드 증명 · 네 가지 사용자 경로 · host 중립 배포 (§0.1·§2·§3·§5·§6·§7.2·§8.2·§8.3·§9·§10.1·§10.4·§10.5·§10.6·§11·§12·§13·§14.2·§15·§16·§16.2·§18·§18.2·§20·§21 보강)

상태: **r1 (r0 + 리뷰 반영, 채택).** 사용자 승인("추천대로 진행")에 따라 정본(`docs/design/agent-flow-v2-design.md`)을 **v2.8**로 개정하고(§12) 대응표(`docs/regression-ledger/v2-mapping.*`)의 처분·비고(`R14 r1`)를 맞췄다. 리뷰 원문: **A** = `docs/reviews/skill-sources-r0-gpt6-astra.md`(GPT-6-astra 17건 + 회귀 처분 4 + D-S 판정표), **B** = `docs/reviews/skill-sources-r0-fable51.md`(Fable 5.1 critical 2·high 8·medium 11·low 5 + 빠진 결정 7); **H** = 전체 공백 리뷰(Fable, 코디네이터 전달)의 §2(compact 권고)·F-01·F-02·F-03·F-22만 이 문서가 다룬다(나머지는 별도 통합). 처분표는 §15. r0와 달리 이 r1은 **정본 v2.7**(R12·R13 r1 반영본: U1 take-over·U2 host 중립 등록·`team.yaml`·INV-7~9·`HostEvent` schema 2·1a 13 PR 표)과 `multi-host.md`·`multi-work.md` **r1** 스키마에 맞춘다(r0는 R12 r0를 입력으로 써서 H-6의 충돌 7건이 생겼다). 번호 체계: 결정 `K-S<n>`(핵심)·`D-S<n>`(결정 필요; r0 D-S1–D-S19 + r1 D-S20–D-S27), validator `V22`부터, 경고 `W-S<n>`, 공백 `GS<n>`(정본 §18.2 G34–G36으로 등록). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음, `[관측]` = 리뷰 세션이 직접 본 것. `references/`는 읽기 전용이며 실행·import하지 않았다.
입력: r0 전문, 리뷰 A·B·H, 정본 v2.7(§1 원칙 6·§3·§5·§6·§7.1·§7.2·§8.2·§8.3·§9·§10.1·§10.4·§10.5·§10.6·§11·§13·§15·§16·§16.2·§18·§20), `multi-host.md` r1(U1·U2·K2·K4·K9·§2.3 `degraded_delta`·§3.2 `register.skill_links[]`·§5.2 `team.yaml`·D-H12·D-H14 기각), `multi-work.md` r1(K-M7·§3.3 INV-8 공유 입력 열거·§3.2 install 차단), `midrun-conversation.md` r1(K1·K9·§2.1 C1–C9·§3.2 주입 지점·D-R15), `composition-graph.md` r1(K1·K4·K8·§6 treatment digest·D-G16), `packaging-install.md` r1(§4.1·§4.4·§4.5·§5.1 (7)·§5.4·§7.2·`RECORDED_KIT_ASSET_TREES`), `docs/references/thinkrail-7c9150c.md`(§3 "live state 매 프롬프트 주입 철회"·§5 스킬 제자리 읽기+trust·§10 캐시 친화 구성·차용 ⑦⑧⑪⑫), `AGENTS.md`, 대응표, 원장·guard 원문 `references/v1@b421c977/`(`ledger.md` #4·#12·#51·#95·#109·#166·#181·#223·#233·#258·#354·#385; `tests/test_architecture_skill_contract.py:218,329,520`·`test_custom_skill_install.py:185-228`·`test_skill_use_evidence.py:297`·`test_skill_catalog.py:1-5,255`·`profiles/android.yaml:69-125`·`profiles/_schema.yaml:140-182`·`workflows/default.yaml:19`·`skills/*/SKILL.md` 크기 실측).

**사용자 요구(원문 취지, 세 번에 걸쳐 + 캐시 요구)**: (1) "팀 스킬·자체 스킬을 넣고 빼기를 간편하게." (2) "v1은 폴더에 넣고 install 때 쓰거나 없으면 로컬 기본(클린 아키텍처)이 동작했는데, 제대로 로드되는지 의문이었고 중복이 한눈에 안 보였다. LangGraph처럼 phase(노드)에서 자유롭게 넣고 빼고, 로드할 것은 무조건 LLM에 전달되게." — **R14의 중심.** (3) "명령어를 다 외워야 하면 어렵다." (4) 프롬프트 캐시: render는 **안정 prefix(규칙·스킬·SPEC) → 가변 suffix(현재 상태)**. 회사 동료들과 쓰는 프로덕트, 여러 host.

판단 기준의 우선순위는 **사용자 체감**이다: (1) 붙였다고 믿은 스킬이 그 노드에서 전달되지 않는 것, (2) 무엇이 붙어 있고 무엇이 겹치는지 보이지 않는 것, (3) 넣고 빼는 마찰, (4) 같은 바이트를 매 attempt마다 다시 사는 것. r1의 가장 큰 변화는 (1)을 **정직하게 둘로 가르는 것**(B C-1)이다 — "제어기 산출(`render`)에 반드시 포함"은 모든 단계에서 성립하고 guard로 고정되지만, "모델 입력에 반드시 도달"은 **제어기가 채널을 소유하는 경로**(3단계 spawn worker·reviewer launcher)에서만 보장이며 1단계 host 세션은 채널·크기 상한이 host 것이라 "전달 등급"을 측정·표시한다(§2.5). 이것을 숨기지 않는 것이 요구 (2)의 "제대로 로드되는지 의문"에 대한 답이다.

---

## 0. 핵심 결정 (요약; r0 대비 바뀐 것은 **r1**)

| # | 결정 | 근거 § |
|---|---|---|
| K-S1 | **스킬은 노드에 붙는 pin된 프롬프트 조각이다.** 붙는 곳은 `agent_step`·`review` 노드뿐이며, 어느 노드에 무엇이 붙었는지는 선언 파일(팀 `team.yaml`·개인 `skills.local.yaml`)에 명시되고 `start`가 `bundle.pinned.skills`로 pin한다. "폴더에 두면 어디선가 활성"(v1 #109)은 폐지 — 배치는 **등록**이지 활성이 아니다. **r1**: 직전 run 뒤 `project`/`team` tier에 새로 나타난 등록(선언 파일에 없는 것)은 attach되지 않고 `start` 배너 `pending: <name>(등록만)`로 보인다(ThinkRail `pending-ack` 동형, 차용 ⑪) | §2.1–2.3 |
| K-S2 | **결정적 주입 = 제어기 산출에 반드시 포함 + 채널별 전달 등급.** **r1(B C-1·A#2)**: `render(ledger, invocation, role)`는 attach된 스킬의 주입 파일 바이트를 반드시 포함하며 이것은 INV-2의 순수 함수 성질이라 host·hook·단계와 무관하게 guard로 고정된다. 그러나 **모델 입력 도달**은 채널의 성질이다 — (A) 제어기가 argv를 소유하는 경로(3단계 spawned worker `--append-system-prompt-file`, 1단계부터 reviewer launcher) = `guaranteed`; (B) host hook이 나르는 경로(1a `continue` PostToolUse `additionalContext`, 1b `session-render`) = `hook`(host 상한·요약화 아래); (C) `continue` stdout 2KiB 요약 + render 전문 파일 경로·digest = `offered`(에이전트가 읽어야 함); degraded/generic은 (C)뿐. 등급은 `render.emitted.delivery`·`af skill list --node`·`status`에 **표시**되고 C-skill이 전달률을 잰다. LangGraph 대응("노드 코드가 조립한 프롬프트가 곧 모델 입력")은 (A)에서만 성립하며 1단계는 "제어기가 산출하고 host 채널이 나른다"고 적는다 | §2.4·§2.5 |
| K-S3 | **로드 증명은 제어기 fact다.** `render.emitted{…}`는 `continue`(Decision `render`/`spawn`)와 reviewer 기동이 기록한다. **r1**: 필드에 `prefix_digest`·`suffix_digest`·`est_tokens`·`placement`·`delivery`·`render_ref{path, sha256}`를 추가하고(H F-01·F-03·F-22), attempt 회전(retry·takeover)마다 새 1건(B L-4). 기록 전에 render 전문 파일을 먼저 durable하게 쓰므로 "기록은 있고 전달은 없다"(A#2)는 상태여도 `af render --task`로 **언제나 같은 바이트를 재구성**할 수 있다. 원칙 1 판정 불변: gate 입력 자격은 있으나 `done` 전제가 아니다(V10) | §2.6 |
| K-S4 | **한눈에 보기.** `af skill list [--node] [--run]`·`show`·`check`·(5단계) `composition show --resolved`가 노드별 **팀 기준 집합**과 **이 기계의 최종 집합**을 나란히, 원인(`attached|dependency_of|routed|graph`)·tier·digest·bytes·eval·shadow·export·**delivery 등급**을 한 표로 낸다(A#4·#3). 같은 index를 validator(V22–V28)가 검사해 미해결·중복·예산 초과는 오류, shadowing·미부착·host implicit 중복은 경고. **r1(B M-5·A#16)**: `custom{cause: attach_overlay}`는 배너가 아니라 `status` 한 줄, `host` 관측은 `--all`에서만, W-S1은 등록 시점 1회 + `doctor` | §2.2·§3.5·§8 |
| K-S5 | **출처 계층 5 + 관측 1**: `kit`/`team`/`project`/`local`/`user` + `host`(관측만). **r1(B H-4·A#4, D-S1 수정)**: 팀이 `team.yaml.skills[]`에 선언한 이름은 그 선언이 정본이며 local/user가 가리면 **기본 `refuse`**(`start`·`check` rc 2 + 어느 파일이 가리는지); 이름별 `shadowable: true`를 팀이 적을 때만 `local > user` 순으로 가린다(W-S2 경고 + pin 기록). 팀 미선언 이름은 `local > user > kit`. `lock: true` = shadowing 불가 **+** 개인 detach 불가 **+** 그 `requires_skills` 폐쇄까지(B M-11·A#4). `user` tier는 1b(A#15 — 1a는 kit·project·local) | §2.1 |
| K-S6 | **attach overlay = treatment 변경.** **r1(A#1)**: T의 `skills` 입력은 `{name: sha}` 집합이 아니라 **canonical `placements = {node_path: [(name, sha256, inject_digest, angle|null)…]}`**(순서 포함) + `requires_skills` 규칙 digest다 — 같은 집합의 다른 배치·순서는 다른 T. 새 T는 `custom{cause: attach_overlay, overlay{team, local}}`; 팀 pin(`team.yaml.composition{id, version}`)은 명시 선택으로 인정(`bundle.pinned.graph.selected_by: team_pin`) | §2.3·§6 |
| K-S7 | **상한은 오류, 강등·절단 없음 — 단 두 종류.** **r1(B H-8·A#11·H F-02)**: (a) **저장·주입 바이트** `policy_envelope.skills.max_bytes{per_skill: 32 KiB, per_node: 128 KiB}`(`[추정]`, v1 android Clean 노드 72,734 B + 팀 1개 실측으로 재계산) — per_skill 초과는 오류, per_node 초과는 **경고 + `render.emitted.budget{over}` 기록**(attach는 사용자의 명시 결정); (b) **render 토큰 예산** `policy.render.max_tokens`(기본 8k `[추정]`, never-truncate 집합 = entry 규칙·criteria·verify 명령·write_scope) — invocation 진입 시 제어기가 결정적으로 계산해 초과면 `blocked(render_overflow)`(재평가형: attach를 빼거나 spec/plan을 줄이거나 policy를 올려 `continue`). 바이트 상한은 모델 입력 수용 보장이 아니다(A#11 — 정직 서술) | §2.4·§8 |
| K-S8 | **host native 메커니즘과 병존하되 중복 주입을 막는다.** attach 스킬의 host 사본은 명시 호출 전용으로 내보낸다. **r1(B H-2·A#5·#6·L-2)**: 파생 사본 생성기는 **프롬프트 전용 allowlist**(`name`·`description`·invocation 플래그)만 남기고 `hooks`·`allowed-tools`·`context`·`agent`·`!`cmd`` 치환을 제거(`links[].stripped[]` 기록, `af skill show` 표시); 제거하면 의미가 깨지는 스킬은 export 생략 + W-S6. 팀 정책 파일이 `allow_implicit_invocation: true`면(#354 보존) **AF 소유 export를 생략하고 W-S4로 표시** — 보존과 explicit-only를 동시에 주장하지 않는다. export는 adapter `register.skill_links[]`의 구현(R12 r1; 11번째 동사 없음) | §4 |
| K-S9 | **네 사용자 경로는 한 API로 수렴한다.** 대화(기본)·선택기(1b)·파일 편집·발견성이 같은 `SkillChange` 계획 → 같은 validator → 같은 **해석 결과**(노드별 최종 집합·`bundle.pinned.skills`)를 만든다. **r1(B M-4·A#13)**: 동등성은 **의미 동등**(파싱 결과·pin)이지 선언 바이트 동등이 아니며, CLI 편집은 관리 블록(`skills[]`·`attach{}`·`detach{}`)만 줄 단위로 바꾸고 나머지 바이트·주석을 보존한다. **r1(A#12·B L-5)**: 대상·범위가 명시된 가역 요청("work에서 X 빼줘")은 **그 요청이 승인**이고 미리보기는 한 줄; 질문은 노드 불명·팀 공유 영향(team.yaml 변경)·새 source 신뢰에만 | §3 |
| K-S10 | **쓰기 동사는 두 층이다.** **r1(B C-2·H-1·A#7, D-S6·D-S15 수정)**: **staging 층** = `af skill attach|detach|add(경로)` 가 runtime root `<common>/agent-flow/skills-staging.json`에 **pending 선언**을 append(일반 명령·bound 자기 run·int ws cwd 허용·비면제, leader 쓰기 0, `expected_declaration_digest`로 CAS) → `start`는 `team.yaml ∪ skills.local.yaml ∪ staging`을 읽어 **자기 bundle에만** pin(leader 무쓰기, INV-3′ 무관, 다중 run 양립) + 배너 "pending 2 — `af skill apply`로 확정". **적용 층** = `af skill apply|remove|source *|sync|update`가 선언 파일·자료화 사본·host export에 쓰는 **설치 등급**(§15 lease, leader cwd, 활성 run 0, lifecycle 면제 없음). staging·journal은 INV-8 공유 입력 목록에 등록(B H-6 7) | §5 |
| K-S11 | **에이전트 독자 변경 금지는 prompt 계약 + 기록**이지 기계 증명이 아니다. **r1(B M-8·A#12)**: journal `by`는 관측값만(`{principal: ci|harness|session, channel: tty|host_env|none, run|null, session_id|null}`); `human` 라벨은 bound run 안에서 D-R15가 유도할 때만. CI principal은 쓰기 거부(rc 2). unbound TTY 사용자는 `session(tty)`로 기록 | §3.2 |
| K-S12 | profile 라우팅은 흡수가 아니라 "보이는 둘째 출처"(`routed`, 5단계)로 병존. 배치 활성(#109)과 `project.yaml` 모드 암묵 기본(#233)은 attach 선언으로 흡수. **r1(A#10)**: v1 `requires_docs`(필수 reference 본문)는 `inject[]` 폐쇄로 변환해 **주입·예산 산입**하고 미선택 reference도 pin·tracking 검증에 남긴다(#223·#233 유지분) | §2.7 |
| K-S13 | **공급망**: commit + 트리 digest pin, 자료화는 `ls-tree`/`cat-file`. **r1(A#9·B M-3)**: `skills[]` 항목마다 `commit`(source `ref`는 `update` 기본 대상일 뿐 — 부분 update 가능); 자료화 허용 집합(일반 파일·`SKILL.md`·`manifest.yaml`·`references/**`·`scripts/**`, symlink·submodule·hardlink·`../`·절대 경로 거부, 총량 ≤ 8 MiB·파일 ≤ 1 MiB `[추정]`, 검증한 동일 바이트만 publish); **활성 run 중에는 네트워크를 연기**(staging은 캐시에 있는 commit만, 없으면 "refresh 필요"로 계획) — credential helper 허용 근거("run 수명 밖")가 성립하게 | §7 |
| K-S14 | **주입 보장 ≠ 준수.** 팀/로컬 스킬은 `custom`(status 한 줄 + pin), `default`는 원칙 6 경로뿐. C-skill(5단계)은 (a) 전달률(1단계 host 세션 채널별) → (b) 준수(행동 oracle) → (c) 중복 읽기율·캐시 적중률을 잰다 | §6 |
| K-S15 | **1a 최소 범위(r1 축소, B L-3·A#15)**: tier `kit·project·local` + 선언 스키마·V28 + overlay 로더·`bundle.pinned.skills`·`render.emitted`·V22·V24–V27 + **두 층 render·placement·토큰 예산** + `list/show/check`(읽기) + staging 층(`attach/detach --dry-run`) + 파일 편집 경로 + entry skill 문안 + `pending` 배너. **1b**: `user` tier·`apply/add/remove`·journal·Claude export·W-S1·`session-render`·수렴 guard·선택기·자동완성·팀 source·`doctor`·`search`. 3단계: spawn placement·task ws 사본. 5단계: `routed`·`composition show --resolved`·C-skill·서명·팀 eval registry | §9 |
| **K-S16(r1)** | **두 층 render(프롬프트 캐시).** `render` 출력은 **안정 prefix**(entry 규칙 → `prompt_ref` 본문 → attach 스킬 본문(pin 순서) → SPEC baseline 참조(rev·digest·criteria id 목록)) → **가변 suffix**(run id·node path·phase·결속 rev·현재 criteria·write_scope·verify 명령·evidence 요약·pending delta·제어기 파생 handoff·`files_available[]`·허용 동사)로 고정된다. run id·seq·ts·observation_seq는 prefix에 넣지 않는다. 같은 `(composition T, spec rev, node)` 안에서 prefix 바이트 동일이 guard. 근거: ThinkRail §10("stable material first", 섹션 패치, 가변 섹션 = cache miss 1회 명시), oh-my-pi block 0 → `<project-context>` footer·`StablePrefix` 동결(H F-22 `[소스]`), platform 캐시 규칙 tools→system→messages prefix 완전 일치(H F-01 `[문서]`) | §2.4 |
| **K-S17(r1)** | **placement는 adapter 선언이다.** render가 모델 입력의 어느 층에 들어가는지(`system_append`(Claude `-p`) · `user_message`(SessionStart/PostToolUse `additionalContext`) · `footer_append`(OMP `--append-system-prompt`는 footer 끝) · `stdout_path`)를 adapter `inject_render`가 선언하고 `run.created.host_compat.placement`·`render.emitted.placement`에 기록한다 — 순서 고정의 효과는 host별로 다르므로 측정값 해석에 필수(H F-22 (3)). 같은 host에서 두 채널이 동시에 켜지면 본문은 한 곳, 다른 곳은 참조 한 줄 | §2.5 |
| **K-S18(r1)** | **압축 뒤 재주입 채널 정정(H §2 C-1).** Claude PreCompact hook에는 `additionalContext`가 없다(`[문서]`) → 재주입은 SessionStart matcher `compact`(+`resume`·`startup`)의 `additionalContext`에 `af render --task` **원본 전체**; PreCompact·PostCompact는 spool 기록 전용(`session.compacting`·`session.compacted{summary_bytes}`); `-p` worker(hook 없음)는 system 층 배치가 곧 압축 내성. D-S17은 **1a 기각**(B H-3·A#2): Decision `render`마다 본문을 내고, 참조 줄은 `session-render` 또는 system 층 placement가 있는 host에서만 | §2.4·§2.5 |

---

## 0.1 외부 사실 — r0 표에 더한 r1 확인분(`[문서]` = 이 라운드에 읽음, `[관측]` = 리뷰 세션 직접 관측)

| 대상 | r1 확인 | 출처 |
|---|---|---|
| Claude hooks | PreCompact hook 출력은 `decision`·exit 2(압축 차단)뿐이고 `additionalContext` 허용 목록에 **없다**; SessionStart는 matcher `startup\|resume\|clear\|compact\|fork`에 `additionalContext` 지원, `compact`는 압축 직후 발화; hook이 넣은 context는 압축 시 **요약된다**("Context that hooks added earlier — Summarized with the rest of the conversation") → 재주입은 원본 재삽입이어야 한다 | H §2.1 `[문서]` hooks·context-window |
| Claude 압축 생존 규칙 | 호출된 skill 본문은 skill당 5,000·총 25,000 토큰까지 재부착(오래된 것부터 탈락), 파일 앞부분 유지, 재읽기 파일 5개·5,000 토큰 초과는 경로만 | H F-02 `[문서]` context-window |
| Claude 도구 출력 | Bash 도구 출력 37.5 KB가 "Output too large … Preview (first 2KB)"로 절단됨 → `continue` stdout은 바이트 보존 채널이 아니다(임계값은 host·버전별 `[추정]`) | B C-1 `[관측]` |
| provider 캐시 | prefix는 tools → system → messages 순으로 만들어지고 100% 동일 구간만 적중; system prompt 한 바이트 변화가 전체를 무효화; Claude Code 캐시 범위는 "one machine and directory"; `--append-system-prompt-file`은 system 층 | H F-01 `[문서]` prompt-caching·cli-reference |
| oh-my-pi(`can1357/oh-my-pi@fbc3ac6`) | block 0(템플릿·skills·rules) → 마지막 `<project-context>` 가변 block, 캐시 breakpoint는 그 직전; `StablePrefix`가 system prompt+tools를 fingerprint로 동결; 날짜는 system prompt 밖(첫 user turn); `--append-system-prompt`는 **footer 끝** → OMP에서는 render 내부 순서로 캐시 이득이 없고 block 0만 공유; compaction은 `skill` 결과·plan 파일 read를 prune하지 않음 | H F-22 `[소스]` |
| ThinkRail | 자식 프롬프트 "stable material first"(KV-cache prefix), 항상 켜진 규칙은 "짧고 바이트 안정 + 포인터", 가변 섹션은 "채팅당 cache miss 1회"로 비용 명시, live 목록 매 프롬프트 주입은 **시도 후 철회**, 스킬은 제자리 읽기 + trust/acknowledged/disabled 게이트(승인은 그 시점 집합에 결속, 이후 출현은 `pending-ack`) | `docs/references/thinkrail-7c9150c.md` §3·§5·§10 |
| v1 실측(B H-8 검증) | android Clean 모드 implement 라우팅 8개 `SKILL.md` 합 **72,734 B**(clean-architecture-core 13,012·android-clean-presentation-architecture 20,382·code-generation-discipline 16,704·codebase-design 6,925·comment-authoring-discipline 4,979·android-clean-architecture 4,623·tdd 3,593·android-guides 2,516); 최대 단일 `security-audit` 22,026 B; 배포 79개 중앙값 ≈ 5.3 KB → r0 per_node 96 KiB는 팀 스킬 1개 추가로 초과(94,760 B) | `references/v1@b421c977/skills/*/SKILL.md` wc |
| v1 guard(A#5·#10 검증) | `test_custom_skill_install.py:204-228`: 팀 정책 `allow_implicit_invocation: true`를 **보존**하는 fixture가 실재; `test_architecture_skill_contract.py:218-220`: author와 **각 reviewer** prompt에 reference 본문 포함 assertion; `:329` 미선택 reference pin·drift 차단; `:520` `skills/`·`local-skills/` 배치 = 선언 | 원문 |
| 코디네이터 정정(r0 §0.1 유지) | "#181 롤백 원인 = 로드 비보장"은 반만 맞다 — 로드 검증을 host 관측에 의존한 겹이 결함이었다. v2는 주입(K-S2)·fact(K-S3)로 두 겹을 없애되, 1단계에서 "모델 도달"은 채널 등급으로 정직하게 적는다(K-S2 r1) | — |

---
## 1. 요구·제약

### 1.1 정본 §0.1에 추가할 R14 문안(r1, 채택)
| # | 요구 |
|---|---|
| R14 | 팀 스킬·자체 스킬을 composition graph의 **노드 단위**로 넣고 빼는 것이 명령 하나(또는 대화 한 턴)로 되고 되돌릴 수 있다. 붙은 스킬은 그 노드 invocation의 `render` 산출에 **제어기가 반드시 포함**하며(모델 선택·host hook 비의존, INV-2), 어떤 스킬(digest)이 어떤 invocation에 산출됐는지와 **어느 채널·등급으로 전달됐는지**가 ledger fact로 남는다 — 모델 입력 도달은 제어기가 argv를 소유하는 경로(3단계 spawned worker·reviewer)에서 보장되고, 1단계 host 세션은 채널 등급(`hook`/`offered`)을 표시·측정한다. render는 안정 prefix(규칙·스킬·SPEC 참조) → 가변 suffix(현재 상태) 두 층이며 prefix digest가 기록된다. 어느 노드에 무엇이 어느 출처에서 붙었고 무엇이 겹치는지 팀 기준 집합과 이 기계의 최종 집합이 한 표로 보이고, 숨은 기본값(배치 활성·profile 암묵 기본)은 없다. 동료는 팀 pin 파일로 같은 스킬 집합을 받으며(팀 선언 이름의 shadowing은 기본 거부), host(Claude·Codex·OMP·Pi·generic)마다 같은 바이트가 산출된다. 측정되지 않은 팀/자체 스킬은 쓸 수 있되 `custom` 기록이 남고 `default` 승격은 원칙 6 경로뿐이다 |

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
r0 §1.2 그대로(원칙 1·2·6·7, INV-1~6, §10.4 in-process 플러그인 없음, 모델 kind 둘, `skills[]`·`prompt_ref` render 입력, treatment digest, skill `candidate` 거부, V17, `custom` 배너·pin·`source`, §11 manifest·`eval_status.json`, §13 4등급, §15 install 차단·lease, §7.2 보호 집합, §8.3 render token 규칙, §9 `composition_changed`). **r1 추가 전제(v2.7)**: U1 take-over = attempt 회전, U2 host 중립 등록(skill 배포 위치 = adapter `register.skill_links[]`), INV-7~9(INV-8 공유 입력 열거), K-M7 같은 저장소 M≥2 run, `team.yaml{schema, kit, profile, composition{id, version}, policy_envelope}`, `team_pin_changed` flag, exclude 5패턴 + guard, `HostEvent` schema 2, `degraded_delta` 표(render 재주입 행 "R2 비보장"), `continue` stdout render 요약 ≤2 KiB, D-H12 3단계 CI·API 키 spawn `claude --bare -p --append-system-prompt-file <render>`(구독 spawn은 `-p`, 2026-11-08 정정), D-H14 기각(`hosts.allowed` 없음), R11 D-R15 principal 유도·C1–C9 분류표.

### 1.3 v1 사실 — r0 §1.3 그대로("폴더에 넣고 install" = 등록 + 세 활성 축 + 경로 적기 + read 관측; "없으면 로컬 기본" = profile `architecture.contract` + `project.yaml{architecture.mode}`; 중복이 안 보인 이유 = `conflicts[]`가 phase 단위가 아니고 host 쪽 중복이 index 밖). r1 추가: v1 author/reviewer prompt는 선택 계약의 **reference 본문**을 포함한다(`test_architecture_skill_contract.py:218` — A#10의 근거이며 K-S12 `requires_docs` 폐쇄의 유지 사유).

### 1.4 AGENTS.md 대조
| 항목 | 이 제안 |
|---|---|
| 사전 차단 2규칙 밖 확장 금지 | 확장 없음 |
| lifecycle 면제에 새 명령 금지 | `af skill *`은 staging 층(일반·비면제)과 적용 층(설치·비면제) 둘 다 면제 밖 |
| 손상·미지원 스키마를 빈 상태로 읽기 금지 | 선언 파일·index·staging·receipt 손상은 오류(V28) |
| 4등급 밖 실행 파일 금지 | 스킬 동반 스크립트는 비분류·gate 진입 불가; 파생 사본은 실행 의미 키 제거(K-S8) |
| 자기 신고를 완료 증거로 쓰지 않음 | `render.emitted`는 제어기 fact이고 `done` 전제 아님; 에이전트 handoff는 context 전용 |
| 메모리 엔진·자동 승격 금지 | `default` 승격은 원칙 6 경로뿐; 팀 eval registry는 5단계 재제안 |

---

## 2. 모델: 스킬 = 노드에 붙는 pin된 프롬프트 조각

### 2.1 출처 계층(tier)·우선순위·shadowing(r1)
| tier | 정본 바이트 위치 | 등록 | 공유 | pin | eval | 단계 |
|---|---|---|---|---|---|---|
| `kit` | 바이너리 `assets/skills/<name>/` → 추출 `.agent-flow/skills/<name>/`(receipt) | 내장 | kit 버전 | (i) `kit.artifact_digest` | registry | 1a |
| `team` | 팀 source(git·tarball·경로) → 캐시 `<state root>/skill-cache/<source_id>/<commit>/` → 자료화 `.agent-flow/team-skills/<name>/`(receipt, untracked) | `team.yaml.skills[]{name, source, path, commit, digest}` | `team.yaml` | commit + 트리 digest(§7.1) | `custom` | 1b |
| `project` | 저장소 tracked `.agent-flow/project-skills/<name>/`(D-S2; exclude `!/.agent-flow/project-skills/` 추가 → **6패턴**, guard 개정) | `team.yaml.skills[]{name, source: repo, path}` | git | `start`가 `blob_oid`·`last_commit`·`author` pin + `team_pin_changed{paths}` | `custom` | 1a |
| `local` | `.agent-flow/local-skills/<name>/`(untracked, receipt 밖, 이 clone) | **배치 = 등록**(v1 그대로) | 없음 | 내용 digest | `custom` | 1a |
| `user` | `<AGENT_FLOW_STATE_ROOT>/skills/<name>/`(P5) | 배치 = 등록 | 없음(이 사용자의 모든 clone) | 내용 digest | `custom` | 1b |
| `host`(관측) | host 디렉터리의 외부 스킬(kit이 만들지 않은 것) | 관측만(이름·경로·digest; best-effort·읽기 전용·일반 파일만, HOME 불가면 `host_observed: unavailable(reason)`로 명령 계속 — B M-10) | — | 없음 | attach 불가(복사 승격만, §3.1) | 1b(`--all`) |

- **우선순위·shadowing(D-S1 r1)**: (1) **팀 선언 이름**(`team.yaml.skills[]`의 `name`; source가 kit·team·repo 어느 것이든)은 그 선언이 정본이다. 같은 이름이 `local`/`user`에 있으면 기본 **`refuse`**(V23 오류: 어느 파일·경로가 가리는지 + "`shadowable: true`를 팀 선언에 적거나 로컬 사본을 치우라") — 동료가 같은 `team.yaml`을 pull하면 같은 바이트를 받는다는 R14 문안의 **기본값** 보장. 팀이 이름별 `shadowable: true`를 적은 경우만 `local > user > 팀 선언` 순으로 가리고 W-S2 경고 + `bundle.pinned.skills[name].shadows[]` 기록. (2) **팀 미선언 이름**(attach에 이름만 적힌 kit 스킬, 개인 실험)은 `local > user > kit`, W-S2 경고. (3) `lock: true` = shadowing 불가 + 개인 `detach` 불가 + 그 `requires_skills` 폐쇄의 이름도 같은 잠금(B M-11·A#4). (4) `host` 같은 이름은 attach 이름과 겹칠 때만 W-S3(B M-5). 해석은 index가 1회 하고 결과(tier·digest)를 pin에 기록한다.
- **팀 identity**: 팀 선언은 `(name, source, commit, digest)`로 해석되므로 "같은 이름 다른 본문"이 동료 간에 섞이지 않는다(A#4). `af skill list --node`는 `team`(팀 기준 집합)·`effective`(이 기계 최종 집합) 두 열을 내고 둘이 다르면 그 행을 표시한다.
- **이름 규칙**: `[a-z0-9-]{1,64}`(Pi 하한), 위반은 V28 오류. tier는 선언·배치로 정해지고 경로로 추론하지 않는다(`.agents/skills/`에 둔 것은 `host` 관측).

### 2.2 선언 파일(정본)과 index(파생) — v2.7 `team.yaml` 형태(B H-6 1·2, A#14)
**`.agent-flow/team.yaml`**(R12 r1 §5.2 확장; tracked; `start`가 1회 읽어 `bundle.pinned.team`):
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7", pin: compatible}
profile: python
composition: {id: core-stage1, version: 1}            # R12 r1 그대로(digest 없음; custom은 {path, blob_digest})
policy_envelope:
  max_attempts: 3
  skills: {max_bytes: {per_skill: 32768, per_node: 131072}, local_detach: allow}   # 상한(초과 override는 policy.override + pin이 이김)
  render: {max_tokens: 8000}                                                        # H F-02; never-truncate 집합은 kit 상수
skill_sources:                                       # 1b
  - {id: sec, kind: git, url: "git@github.com:org/sec-skills.git", ref: main}
  - {id: shared, kind: tarball, url: "https://…/skills-2026.10.tar.gz", sha256: "<64hex>"}
skills:
  - {name: security-review, source: sec, path: skills/security-review, commit: "<40hex>", digest: "<64hex>", lock: true}
  - {name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules, shadowable: true}
  - {name: tdd, source: kit}
attach:
  core-stage1@1:
    work:   [house-rules, tdd]
    review: [security-review]
```
- r0와 달라진 것: `composition.digest` 삭제(kit registry 대조), 최상위 `policy` → `policy_envelope.skills`·`policy_envelope.render`(상한 의미; "pin이 이긴다"의 대상이 하나), `skills[].commit` per-skill(B M-3), `shadowable`(D-S1), `lock` 의미 확장. `shadowing: warn|refuse` 전역 키는 **삭제**(이름별 `shadowable`로 대체).
- **`.agent-flow/skills.local.yaml`**(untracked, 사용자 소유): `skills[]{name, source: path, path}`(임의 경로 등록)·`attach{}`·`detach{}`. `detach`로 팀 attach를 빼는 것은 `policy_envelope.skills.local_detach: allow|refuse`(기본 `allow` + status 한 줄 + treatment 변화; `lock` 이름은 정책과 무관하게 불가).
- **staging** `<common>/agent-flow/skills-staging.json`(runtime root, §5): `{schema, entries[{seq, op, name, node, scope: team|local, expected_declaration_digest, content_digest|null, by, ts}]}` — `start`가 선언 파일과 함께 읽는 pending 선언(K-S10). INV-8 공유 입력 목록에 journal과 함께 등록.
- 규칙: strict 키(#300 — 중복·비문자열·merge·모르는 키는 파일·줄·키 오류, V28), 절대 경로·비밀·host 등록 문자열 금지(R12 validator 동일), `attach` 키는 선언 path(subgraph 안은 `fan_out.each/task-core/work`), 값은 이름 목록(순서 = 주입 순서).
- **index**(`.agent-flow/skills/index.json`, 파생 캐시): `skills[{name, tier, path, sha256, bytes, inject[], manifest{…}, eval_status, shadows[], attached_to[{composition, node, cause}], hosts_exported[{host, path, mode, digest, status, stripped[]}]}]`, `conflicts[]`, `host_observed[]|unavailable`, `generated_at`, `declaration_digests{team, local, staging}`. **stale 규칙(A#13)**: `list/show/check`는 선언·배치 digest를 다시 계산해 index와 다르면 **읽기 전용 재계산**(메모리에서, 쓰기 0)하고 `index: stale` 표시; 쓰기는 `apply`·`start`(자기 bundle용)·`install`만. 손상·schema 불일치는 재생성 대상이지 빈 attach가 아니다.
- 캐시(`<state root>/skill-cache/`)는 v1 `test_skill_source_refresh.py` 7건을 계약 테스트로 이관(1b).

### 2.3 노드 단위 attach — overlay 순서, detach 의미, treatment
- **overlay 로더 순서(r1, A#3)**: 그래프 원문 → subgraph 전개 → (1) 그래프 YAML `skills[]`(cause `graph`) → (2) `team.yaml.attach`(cause `attached:team`) → (3) `skills.local.yaml.attach`(cause `attached:local`) → (4) `skills.local.yaml.detach` 적용 → (5) `requires_skills` 전이적 폐쇄 append(cause `dependency_of:<name>`; diamond는 1회, 첫 요구자 순서; 순환은 V25 오류) → (6) 5단계 `routed` append(cause `routed:<profile>:<group>`) → `digest_expanded`·T 계산. **detach 규칙**: (a) `graph` 원인 스킬은 detach 불가(그래프가 선언; 빼려면 다른 composition), (b) 남아 있는 스킬이 `requires_skills`로 요구하는 이름의 detach는 **명시 거부**(V25: "B는 A의 의존 — A도 detach하거나 `requires_skills`를 바꿔라"; 조용한 재부착 없음), (c) `lock` 이름 detach 거부, (d) `routed`는 detach 대상이 아니라 manifest `routing:` 선언으로만 끈다. 미리보기는 **최종 해석 집합**(원인 열 포함)을 보인다.
- **허용 kind**: `agent_step`·`review`만(V26). **angle 집합(B M-6)**: `review:<angle>`의 angle은 그래프 노드가 아니라 pinned profile `review_angles[]` ∪ kit generalist이며 `start`가 `requires_profile` 경로로 대조(profile에 없는 angle은 오류); `attach: review`(angle 없음) = 모든 reviewer 프롬프트; 예산은 reviewer 프롬프트 단위(angle 수 × reviewer 수가 비용에 곱해짐을 미리보기에 표시). #385(author 필수 `tdd`·`codebase-design`을 reviewer에도)는 manifest `also_review: true`(5단계)로 유지.
- **treatment(K-S6 r1)**: `T = sha256(canonical{graph, subgraphs, node_types, prompts, skills: placements{node_path: [(name, sha256, inject_digest, angle|null)…]}, skill_rules_digest(requires_skills·routing 규칙), loader_format, policy_envelope})` — 정본 §10.6의 `skills{name: sha}`를 **대체**한다(A#1; 반례 테스트: 같은 집합의 다른 노드·다른 순서는 다른 T). `custom{cause: attach_overlay, overlay{team: {path, blob_oid}|null, local: {sha256}|null, staging: {seq_max}|null}}`; 기존 `custom`은 `cause: local_graph`. 표시는 `status` 한 줄 `eval: custom — overlay work+2 review+1`(배너 아님, B M-5).
- **직전 run과 overlay가 다를 때(D-S4 r1, B H-7·A#8)**: 확인 플래그 대신 **배너 + `status.detail` diff**(추가·제거 스킬·누가(journal 또는 `git log -1 -- team.yaml`)) + journal. `--skills-digest <sha>` 확인은 **overlay가 HEAD의 `team.yaml`과 다를 때만**(개인 `skills.local.yaml`·staging이 팀 선언을 바꾼 경우 — 사용자가 이미 편집한 파일이라 custom 그래프와 같은 논거). 동료의 `git pull`로 바뀐 팀 선언은 PR 리뷰를 거친 팀 결정이라 거부하지 않는다.
- **팀 pin = 명시 선택(D-S19)**: `--composition` 없이도 `team.yaml.composition`이 있으면 명시 선택(`bundle.pinned.graph.selected_by: team_pin`); `test_start_without_composition_lists_and_exits_2_while_default_is_null`은 "팀 pin도 없을 때"로 좁힌다.
- V15 재해석: kit 스킬 `candidate`는 attach 거부(불변); 팀/로컬 스킬은 registry 밖이라 `custom`이며 거부 대상이 아니다(§10.6 표 행 추가).

### 2.4 결정적 주입 — 두 층 render 계약(r1, K-S16; H F-01·F-02·F-22·§2 C-2·C-4·C-5, B M-1·M-2, A#17)
```
render(ledger, invocation, role) =
  ── 안정 prefix (같은 (T, spec rev, node path) 안에서 바이트 동일; run id·seq·ts·observation_seq 금지) ──
  P1 entry 규칙: 허용 동사·금지 사항·"읽기는 비례적으로"(ThinkRail 차용)     — kit 상수, never-truncate
  P2 prompt_ref 본문(bundle 사본)
  P3 for s in node.skills (pin 순서):
       "<<<skill name=<s.name> sha256=<sha> bytes=<n>>>>"              — tier·eval·cause는 suffix S6으로
       + inject[] 파일 본문(frontmatter 제거, 바이트 그대로; `!`cmd``·URL은 평문)
       + "<<<end skill <s.name> sha256=<sha>>>>"                      — 닫는 구분자에도 digest(B M-2); P1에 "짝 검사" 문장
  P4 SPEC baseline 참조: {spec rev k, artifact_digest, criteria id 목록}     — 원문은 S4 포인터
  ── 가변 suffix ──
  S1 run id · node path · phase · 결속 spec/plan rev · attempt/round
  S2 이 invocation의 criteria(부분집합)·write_scope·verify 명령             — never-truncate
  S3 결속 상태 fact·receipt 요약 · pending delta · blocked 사유
  S4 files_available[]{path, sha256, bytes}: spec.md 전문·plan·이전 evidence·스킬 동반 파일(references/*·scripts/*)
  S5 제어기 파생 handoff(criteria 상태·마지막 evidence·열린 blocked) + 에이전트 handoff 발췌(context 전용)
  S6 skills 메타: [{name, tier, eval, cause, delivery}] · 예산 사용량
  S7 허용 동작·다음 명령(1단계 host 세션: "다시 보려면 af render --task <id>")
```
- **무엇이 "무조건 산출"인가**: manifest `inject[]`(기본 `[SKILL.md]` + v1 `requires_docs` 변환분, K-S12)의 바이트. 동반 파일은 S4 포인터(경로·digest·바이트)로만 — 읽기는 에이전트가 하고 spool의 read 대상 (path, blob)로 사후 대조·`duplicate_read_bytes` 측정(H C-5).
- **prefix 안정성 guard**: `test_render_prefix_is_byte_stable_within_a_node_invocation_family`(같은 run의 같은 node path 모든 attempt에서 `prefix_digest` 동일) · `test_render_prefix_is_identical_across_runs_with_the_same_treatment_and_spec_rev`(다른 run, 같은 (T, spec rev, kit)) · `test_render_prefix_contains_no_run_scoped_values`(run id·seq·ts·observation_seq 부재). prefix는 attempt 회전·rework 재진입에서도 같고, spec rev가 오르면(R11 revision) P4만 바뀐다 — 그 miss는 "rev당 1회"로 비용을 명시한다(ThinkRail `pending-naming` 동형).
- **예산(K-S7)**: (a) 바이트 — `policy_envelope.skills.max_bytes{per_skill: 32 KiB(오류), per_node: 128 KiB(경고 + `budget{over}` 기록)}` `[추정]`; (b) 토큰 — `policy.render.max_tokens`(기본 8,000 `[추정]`; 근거는 Claude 압축 재부착 예산 25k 안에 skill·render·재읽기 파일이 함께 들어가야 함, H F-02) — `est_tokens = bytes/4 `[추정 → host usage로 교정]``. 초과는 **절단이 아니라 `blocked(render_overflow{sections[], est_tokens, max})`**(재평가형, 비소비; 출구 = attach 제거·plan 분할·policy 상향 뒤 `continue`). never-truncate 집합(P1·S2)만으로 초과면 그것도 `render_overflow`(spec/plan을 줄여야 함). 5단계 `routed`가 invocation 진입 시 붙는 것도 같은 검사(A#11 — "start가 전부 잡는다"는 r0 주장 철회: `start`는 정적 분(V24), 진입 시는 `render_overflow`).
- **중복 주입 방지(r1)**: (1) 같은 노드 같은 이름 두 번 → V25; (2) 여러 노드에 같은 스킬은 허용(invocation마다); (3) host 사본은 명시 호출 전용 export(K-S8); (4) **본문 반복(D-S17 r1)**: Decision `render`/`spawn`마다 전문을 낸다(1a 기본). 같은 attempt의 후속 `continue` stdout은 `placement`가 `system_append`이거나 host에 `session-render`(1b)가 등록된 경우에만 참조 한 줄(S7, suffix)로 줄이고, 그 밖(1a Claude 세션·degraded)은 매번 2 KiB 요약 + render 파일 포인터(§2.5 C)다; (5) 압축 뒤 재주입은 SessionStart(`compact`) `additionalContext`에 **원본 전체**(K-S18) — PreCompact 채널은 삭제.
- **reviewer**: `review` 노드의 angle 프롬프트에 attach 스킬 본문을 제어기가 넣는다(같은 두 층; prefix = angle 템플릿 + skills, suffix = 대상 sha·diff 기준). reviewer는 `--safe-mode`·`skills.include_instructions=false`로 돌므로 host native 중복이 없다(#232·#344). 기록은 `render.emitted{role: reviewer, delivery: guaranteed}`; `review_evidence` 스키마 불변.

### 2.5 전달 채널과 보장 등급(r1 신설 — B C-1에 대한 답, K-S2·K-S17·K-S18)
| 경로 | 단계 | 채널(placement) | 상한·손실 | 등급 `render.emitted.delivery` | 표시 |
|---|---|---|---|---|---|
| (A1) 제어기 spawn worker | 3 | `claude -p --append-system-prompt-file <prefix>` + 첫 user 프롬프트 = suffix(`system_append` + `user_message`). **2026-11-08 정정(#111 결론 6)**: 구독(OAuth) worker는 `--bare`를 쓸 수 없다 — 정본 §21 headless 행 "`--bare`(…OAuth 미사용)". `--bare`는 API 키로 부트스트랩하는 CI spawn(D-H12)에만 쓴다. `--bare`가 주던 저장소 확장(hook·skill·CLAUDE.md·MCP) 비로딩은 구독 경로에서 다른 수단이 필요하다(미정, #12 추적 행렬) | provider 창만(초과는 `render_overflow`); system 층은 auto-compaction에서 유지(`[문서]`) | **`guaranteed`** | `af skill list --node --run`: `delivery: guaranteed` |
| (A2) reviewer launcher | 1a | argv(prefix+suffix 파일) | 동일 | **`guaranteed`** | 동일 |
| (B1) `session-render` SessionStart(`startup\|resume\|compact`) `additionalContext` | 1b | `user_message`(원본 전체) | host가 hook context를 **압축 시 요약**(`[문서]`) → 다음 `compact` 발화에서 원본 재삽입 | `hook` | `delivery: hook(session-render)` |
| (B2) `continue` PostToolUse `additionalContext`(명시 `continue` 뒤만, #327·#328) | 1a | `user_message` | host 상한 **미확인** `[추정 → 1a probe: additionalContext 바이트 상한·절단 여부]`; 상한 아래면 본문, 위면 포인터 | `hook` 또는 `offered` | `delivery: hook(continue)` |
| (C) `continue` stdout 머리 2 KiB 요약 + render 전문 파일 `<runtime root>/runs/<run>/render/<invocation>-<attempt>.md`(제어기 소유, INV-3′ 밖) 경로·digest | 1a·모든 host | `stdout_path` | Bash 도구 출력 절단(`[관측]` 2 KB 미리보기) → 전문은 에이전트가 **읽어야** 도달 | **`offered`** | `delivery: offered` + 배너 "스킬 전달: 에이전트 읽기 의존" |
| degraded/generic(hook 0) | 1a | (C)뿐 | 동일 + R2 비보장(R12 §2.3) | `offered` | `degraded_delta.skill_delivery: offered` |

- **정직 서술**: 1단계 bound host 세션 worker에게 "무조건 LLM에 전달"은 (B)에서 host hook 상한, (C)에서 에이전트 읽기에 의존한다. 제품이 보장하는 것은 (i) 산출 바이트가 결정적이고(INV-2), (ii) 어느 채널로 어떤 digest가 나갔는지 fact로 남으며, (iii) 전문이 **언제나** `af render --task <id>`(token)로 재구성되고, (iv) 등급이 사용자에게 보인다는 것이다. "LangGraph처럼"은 (A)에서 성립한다 — 1단계 사용자에게는 `status` 카드 `skills: work 2 injected@seq 41 (delivery: hook)`과 `af skill list --node work --run <id>`의 `delivery` 열로 등급을 보인다. 전달률(render 전문이 transcript/spool에 도달한 비율)은 C-skill (a′) 지표.
- **placement 선언(K-S17)**: adapter `inject_render`가 `{placement, max_bytes|null, reinject_on: [compact|resume|startup]}`를 선언: Claude 세션 = `user_message`(hook), Claude `-p` = `system_append`, OMP = `footer_append`(breakpoint 뒤 — render 내부 순서로는 캐시 이득 없음, block 0만 공유 `[소스]`), Codex = `[1a probe]`, generic = `stdout_path`. `run.created.host_compat.placement`에 기록.
- **channel 우선순위(H C-3)**: `system_append` > SessionStart `additionalContext` > `continue` `additionalContext` > stdout. 두 채널이 켜지면 본문은 상위 한 곳, 나머지는 참조 한 줄.

### 2.6 로드 증명 — fact·재구성·원칙 1 판정(r1)
- `bundle.pinned.skills{<name>: {sha256, tier, bytes, inject[], available[], source{kind, id?, url?, commit?, path?, blob_oid?, last_commit?}, eval_status, shadows[], host_delivery, attached_to[{path, cause}], locked, shadowable}}` + `bundle.pinned.skills_placements`(T 입력 그대로) — `start`가 1회 기록. 이후 `status`/`continue`는 index·선언 파일을 재해석하지 않는다(INV-1).
- `render.emitted{invocation, attempt|null, role: worker|reviewer, render_digest, prefix_digest, suffix_digest, prefix_bytes, suffix_bytes, est_tokens, placement, delivery: guaranteed|hook|offered, channel: argv|session_render|continue_context|stdout_path, render_ref{path, sha256}, prompt_ref{ref, sha256}, skills[{name, sha256, bytes, cause}], budget{per_node_max, used, over}, truncated: []}` — 순서: render 파일 durable 쓰기(fsync) → 레코드 append → stdout/argv. 레코드가 있는데 출력이 실패해도 파일이 있으므로 `af render`로 같은 바이트를 재구성한다(A#2 "언제나 재구성 가능"). (invocation, attempt, role)당 1건이며 **attempt 회전(retry·takeover)마다 새 1건**(B L-4); hook 재주입·`af render` 호출은 기록하지 않는다(쓰기 주체 아님·INV-2로 같은 바이트). `truncated`는 항상 `[]`(절단 없음; 필드는 미래 스키마 호환용이 아니라 "절단 0"의 guard 대상).
- **transport 확인(A#2)**: `delivery: guaranteed`만 "모델 입력에 들어갔다"를 뜻한다. `hook`·`offered`는 "채널에 실었다"이며 도달은 C-skill 전달률·spool(`af render` 호출·render 파일 read 관측)로 사후 측정한다. `status`는 "로드됨"이라 쓰지 않고 등급을 쓴다.
- **원칙 1 판정**(불변): gate 입력 자격은 있으나 `done` 전제 아님(V10); 전달 **불가**는 `start`(V22·V24)와 진입 시 `render_overflow`가 잡는다; 쓰임은 감사·표시·treatment·측정.
- `evidence.integrity.team_pin_changed{paths[]}`(R12와 통합, B H-6 6): diff가 `team.yaml`·`skills.local.yaml`(tracked일 때)·`.agent-flow/project-skills/**`·attach된 project 스킬 경로를 건드리면 기본 `block`; 해제는 write_scope 명시 + `approval.spec_item(authorized_by=human)`. `skill_changed`라는 별도 flag는 두지 않는다.

### 2.7 profile 라우팅과의 관계 — 암묵 fallback 금지(r0 §2.6 그대로 + r1)
| v1 경로 | 처분 |
|---|---|
| 배치만으로 활성(#109) | **변경(1a)** → 배치 = 등록; `start`·`check`는 미부착 수만("unattached 1"), 상세는 journal 1회 + `doctor`(B M-5) |
| profile 필터가 bundled만 거르고 local/project 등록·export 유지(#95) | 유지 |
| task ws local 사본(#362) | 유지(3단계) |
| `required_review` selector·#227·#273·#47·#49 | **병존 — `routed`(5단계)**: pin된 라우팅 표 × pin된 plan rev × task 텍스트를 진입 시 결정적으로 전개, cause `routed:<profile>:<group>`, `render.emitted`·`list --run`에 표시, T의 `skill_rules_digest`에 규칙 포함(A#11 일관성). 대상은 kit·profile 선언 스킬뿐 |
| external vocabulary routing(#148·#166 예산) | 1~4단계 없음, 5단계 재제안. **#166은 유지**(B L-1·A 회귀 2): 예산 계약은 external required tier의 것이고 attach 예산은 별개 규칙; 재제안 시 "profile 선언 스킬 예산 제외"도 그때 재판정 |
| `project.yaml{architecture.mode}`(#233) | **변경(5단계, 수정 후 채택 — A#10·회귀 4)**: `clean` = kit `clean-architecture-core` + 플랫폼 스킬 attach, `local` = project 스킬 attach, `pending` = 아무것도 안 붙음 + status 한 줄. 1b install은 이관 **안내**만(자동 변환 없음, 원본 보존). **유지분**: `requires_docs` → `inject[]` 폐쇄(author·각 reviewer에 reference 본문 주입, `:218`), 미선택 reference pin·tracking 검증(`:329`), pending의 조용한 clean 대체 금지 |

### 2.8 manifest.yaml 스키마(§11 확장, r1)
```yaml
name: security-review
version: 3                               # 표시값; pin은 digest
attach: review:security                  # agent_step | review | review:<angle>(angle은 pinned profile review_angles)
inject: [SKILL.md, references/threat-model.md]   # 반드시 주입(바이트 예산 산입); v1 requires_docs는 여기로 변환
requires_skills: [codebase-design]       # 전이적 폐쇄(cause dependency_of)
also_review: false                       # 5단계: agent_step attach를 reviewer에도 복제(#385)
requires: [] / produces: []              # 노드 계약 합산(V08·V17)
cost_hint: {bytes: 18000}
host_delivery: explicit                  # explicit(기본) | implicit(W-S4) | none
hosts: [claude, codex, omp, pi]
routing: {task_terms: [], path_globs: [], phases: []}   # 5단계
skip_when: []
```
- manifest 없는 스킬(frontmatter만)은 허용: `inject` 기본 `[SKILL.md]`, `requires_skills`는 frontmatter `requires:`에서. frontmatter 파서는 Rust 하나(#166 fixture 유지). `agents/openai.yaml`이 있으면 Codex export가 그것을 쓴다(#354; `allow_implicit_invocation: true`면 AF export 생략 + W-S4).

---
## 3. 사용자 경로 — 네 가지가 한 API로 수렴(r1)

### 3.1 바닥 API: `SkillChange` 계획 → 미리보기 → 적용(두 층)
| 명령 | 효과 | 층·분류 | 단계 |
|---|---|---|---|
| `af skill attach <name> --node <path> [--composition <id@ver>] [--local] [--dry-run]` / `detach` | staging에 pending 선언 append(`scope: team\|local`; 활성 run 유무와 무관하게 **항상 staging**, leader 쓰기 0) | **staging(일반, 비면제, bound 자기 run·int ws cwd 허용)** | 1a |
| `af skill add <path> [--node …] [--dry-run]` | 등록 pending(경로·내용 digest; 저장소 안 = `project`, 밖 = `local` 복사 예약, host root 아래 = 복사 승격 B H-5) | staging | 1a(경로)·1b(`<name>@<source>`) |
| `af skill apply [--dry-run]` | staging을 선언 파일(`team.yaml` 관리 블록·`skills.local.yaml`)에 바이트 보존 편집으로 반영 + 자료화·export + index + 자기 검증(`check` rc 0) | **적용(설치 등급, leader cwd, 활성 run 0, §15 lease)** | 1b |
| `af skill remove <name> [--detach]` | attach 참조가 남아 있으면 거부(`--detach`로 함께); 선언 삭제 + receipt 소유 사본·export 삭제(byte-exact 백업) | 적용 | 1b |
| `af skill list [--node <path>] [--composition <id>] [--run <id>] [--all] [--json]` | index 투영: 노드별 `team`/`effective` 집합·cause·tier·digest·bytes·eval·shadows·exported·**delivery**; `--run`은 `render.emitted` 기준 실제 산출; `--all`이면 `host` 관측 포함 | 일반(읽기, 재계산 허용) | 1a |
| `af skill show <name>` | 한 스킬의 전부(파일·digest·inject·attach 지점·export·`stripped[]`·source·eval) | 일반 | 1a |
| `af skill check [--composition <id>]` | 선언 + staging + index + composition을 V22–V28로 검사(쓰기 0, 네트워크 0) | 일반 | 1a |
| `af skill source add\|remove\|list` · `sync [--refresh]` · `update [<name>\|--all] [--to <ref>]` · `search <term>` · `af skill`(TTY 선택기) | r0 §3.1 그대로 | 적용/일반 | 1b |

- 모든 쓰기 동사는 같은 내부 경로: `plan(선언 + staging + index + composition) → SkillChange{ops[], warnings[], errors[], resolved{node: [(name, cause)…]}, budget{before, after}, treatment{before, after}, expected_declaration_digest, applies: staged|now}` → `--dry-run`이면 JSON·쓰기 0 → staging append(CAS: `expected_declaration_digest`가 현재 `team.yaml`/`skills.local.yaml`/staging tail digest와 다르면 rc 2 "declaration changed since preview", A#8) 또는 apply 트랜잭션(journal → 임시 트리에서 validator → 원자 publish → receipt → index; 실패 시 선언·receipt·index 전부 이전 세대, `kit.json generation` 불변). staging 소비는 멱등(`apply`가 `seq`까지 소비 표시; crash 재실행은 같은 seq 재적용 no-op). staged 취소는 `af skill detach`(반대 op) 또는 `af skill apply --drop <seq>`.
- journal `<common>/agent-flow/skills.journal.jsonl`(append-only, runtime root, ledger 아님): `{ts, op, by{principal, channel, run|null, session_id|null}, before_digest, after_digest, path}`.

### 3.2 대화 경로(기본)
- **entry skill 문안(1a)** — R11 §2.1 분류표에 **C10 "스킬 넣기·빼기·갱신"**(B M-7; C9는 "번복")을 추가: "구현 단계에 팀 보안 리뷰 스킬 붙여줘" → (1) `af skill list --node <노드>`, (2) `af skill attach <name> --node <path> --dry-run`, (3) **미리보기 한 줄**(`work`에 `security-review@a1b2`(team, 18 KB) 추가 — 다음 run부터; staged) + 경고가 있을 때만 그 경고 줄(shadow·lock·예산·host-implicit·reviewer 배수), (4) 대상·범위가 명시된 가역 요청이면 **그 요청을 승인으로 인정하고 바로 실행**(A#12); 노드 불명·팀 공유 영향(`team.yaml` 변경 = `apply` 필요)·새 source 신뢰·`lock`/의존성 거부가 있을 때만 **묻는다**(R11 K8). (5) 결과를 `af skill list --node`로 보고. 금지: 선언 파일을 에이전트가 직접 편집(`team_pin_changed`가 잡는다), `apply`를 사용자 모르게 부르기(설치 등급·0 run 조건이라 run 중에는 어차피 rc 2).
- **활성 run 중**: 항상 staging(K-S10). 미리보기에 "활성 run R 진행 중 — 지금 run은 bundle pin으로 불변, 다음 `start`부터". "지금 run에 바로"는 새 run(스킬은 treatment).
- **authorized_by(K-S11)**: journal `by`는 관측값만; CI principal 거부. 기계 증명 없음(#162) — 통제는 prompt 계약 + journal + `start` 배너("이번 run의 overlay에 staging 2건(세션 S)") + C-skill.
- 존재 guard `test_entry_skill_has_skill_change_preview_and_confirm_rules`.

### 3.3 선택기(TTY, 1b) · 3.4 파일 편집 · 3.5 발견성 · 3.7 되돌리기 — r0 그대로, r1 정정
- 파일 편집: `team.yaml`·`skills.local.yaml` 손 편집 → `check`/`start`가 V28 오류. CLI 편집은 **관리 블록만 줄 단위 치환, 나머지 바이트·주석 보존**(guard `test_skill_cli_edits_preserve_unrelated_team_yaml_bytes_and_comments`, B M-4). 수렴 guard는 `test_four_entry_paths_resolve_to_the_same_node_skill_sets_and_pin`(의미 동등; 1b, 선택기 포함).
- 발견성: `af status` 카드 `skills: work 2(house-rules@a1b2, tdd@c3d4) · review 1 · pending 1 · unattached 1 · delivery: hook` + "변경: `af skill attach|detach …`, 되돌리기: `af skill detach …` / `git revert`"(A#12 진입 안내). `doctor`(1b)·`search`(1b)·자동완성(1b) r0 그대로.
- 되돌리기: staging은 반대 op; 적용분은 `skills.local.yaml` 편집/`detach` + `apply`, 팀은 `git revert`/PR. `af skill undo`는 5단계 후보.

---

## 4. host 중립 배포 — adapter `register.skill_links[]`(r1)

R12 r1 §3.2대로 adapter `register`가 `skill_links[]{host, root, form: derived|symlink|none}`를 선언하고 install/`apply`가 그것을 실행한다 — **별도 `export_skills` 동사는 두지 않는다**(B H-6 4·A#14; adapter 10 동사 불변). 모든 export는 기계 로컬·untracked(P6; `info/exclude`는 installer 소유 entry만, 팀이 둔 `.agents/skills/*`는 건드리지 않음 #270·:1007), receipt(`index.links[]`)로 소유 증명, `uninstall`·`skill remove`가 소유분만 삭제.

### 4.1 host별 위치·형식·implicit 차단(r0 표 유지) + r1 파생 규칙
- **파생 사본 = 프롬프트 전용 정규화**(K-S8; B H-2·L-2·A#6): 정본 바이트의 결정적 함수. frontmatter는 allowlist `{name, description, disable-model-invocation(Claude·Pi) / disableModelInvocation(OMP), user-invocable}`만 남기고 `hooks`·`allowed-tools`·`context`·`agent`·`paths`·모르는 키는 **제거**(`links[].stripped[]`), 본문 `!`cmd``(Claude shell 치환)는 평문화(백틱 앞 `!` 제거)하되 치환이 지시의 일부면 export 거부(`host_delivery: none` 강제 + W-S6 "실행 의미 — 사본 없음, 주입은 동일"). `name`·`description`이 없으면 manifest에서 보강(OMP native 필수·Pi 미로드 방지). guard `test_host_export_strips_executable_frontmatter_and_shell_substitution`·`test_host_export_is_a_deterministic_derivation_of_the_canonical_bytes`.
- **Codex 팀 정책 파일(#354, A#5)**: `agents/openai.yaml`이 있으면 그대로 보존한다 — `allow_implicit_invocation: true`면 explicit-only를 보장할 수 없으므로 **AF 소유 export를 생략**하고 W-S4(host implicit 중복 위험)로 표시; 주입은 불변. 외부에 이미 있는 host 사본(receipt 없음)은 관측·W-S3뿐이며 "중복 방지 보장" 범위 밖(정직 서술).
- **host root 아래 경로의 `add`(B H-5)**: `.agents/skills/x`·`.claude/skills/x`·`.omp/skills/x`·`.pi/skills/x`·`~/.codex/skills/x` 아래면 제자리 등록 불가 — `.agent-flow/project-skills/x/`(또는 `local-skills/`)로 **복사 승격**만, 원본은 `host` 관측 + W-S4′("원본이 host implicit 경로에 남음 — 삭제하거나 정책 파일 추가"). V23·W-S4 검사 대상에 "canonical 경로 ∩ host root" 추가.
- 충돌·보존 규칙(#4·#156·#354·:947·:1323)·degraded 표시(`degraded_delta.skill_export: {host, reason}` + `skill_delivery: offered`)·3단계 spawn(`skills=none`, 전부 제어기 프롬프트)은 r0 그대로 — `--bare`는 API 키 CI spawn(D-H12)에만이고 구독 spawn은 `-p`다(2026-11-08 정정, #111 결론 6; 위 (A1) 행). export parity probe(ThinkRail 차용 ⑫): 격리 HOME fixture에 export 후 host 자체 열거에 나타나고 자동 호출 플래그가 꺼져 있음을 L-H n≥3으로(5단계 C-skill).

---

## 5. 진행 중 run — staging = pending 선언(r1, K-S10; B C-2·H-1·M-9, A#7·#8·#9)

- **무영향**: run은 `start` 시 bundle에 복사한 스킬 바이트와 `bundle.pinned.skills`로 끝까지 돈다(INV-2). 선언·사본·export·kit 승격이 바뀌어도 활성 invocation의 render는 같다.
- **staging 층**(활성 run 유무와 무관, 항상): `attach/detach/add`는 `<common>/agent-flow/skills-staging.json`에만 append(제어기 소유 runtime root; leader 보호 집합 (a)·설치본 쓰기 0 → INV-3′ 무관, 다중 run M≥2와 양립). `add <저장소 밖 경로>`는 내용 digest를 기록하고 `start`/`apply`가 적용 시 digest가 다르면 거부(`--accept`로 재pin; B M-9); 1b source는 캐시에 있는 commit만(네트워크 연기, A#9).
- **`start`가 읽는 것**: `team.yaml ∪ skills.local.yaml ∪ staging(미소비 entries)` → V22–V28 → **자기 bundle에만** pin(`bundle.pinned.skills`·`custom.overlay.staging{seq_max}`) + 배너 "pending 2 (team.yaml 미반영 — `af skill apply`로 확정)". 실패면 rc 2(run·claim·ws 잔류 없음 #81, staging 보존). `start`는 staging을 소비 표시하지 않는다(다음 run도 같은 pending을 읽는다 — `apply` 전까지 "이 기계의 실험").
- **적용 층**(`apply`, 1b): 설치 등급 — §15 lease 아래 durable active-run 판정(활성 run 하나라도 있으면 쓰기 0 거부, R13 §3.2와 동일), 임시 트리 validator → 원자 publish → receipt `kit-assets.json`에 `team-skills/`·export 트리 추가(`RECORDED_KIT_ASSET_TREES += ("team-skills",)`; `kit.json generation` 불변) → index → staging 소비 표시 → journal. 팀 공유는 사용자가 `apply` 뒤 commit·PR.
- 1단계 worker(bound int ws 세션)의 에이전트가 `af skill attach`를 부르면 staging 층이라 **허용**(int ws cwd, 비면제; `_foreign_checkout_target` 분류는 `--composition`·`<path>` 인자에만) — r0 §5/§8.3의 모순(B H-1) 해소. guard `test_skill_staging_is_allowed_from_bound_int_ws_and_writes_only_runtime_root`.
- INV-8 공유 입력 목록에 `skills-staging.json`·`skills.journal.jsonl`(runtime root, 캐시·untrusted 아님 — **선언 입력**이므로 `start`가 읽는 시점의 바이트를 `custom.overlay.staging`에 digest로 pin)을 추가한다(B H-6 7·A#14). run A의 staging append가 run B의 Decision을 바꾸지 않는 것은 B가 `start`에서 pin한 사본만 읽기 때문(INV-1).

---
## 6. 측정·신뢰(원칙 6, r1)

- **상태·표시(B M-5·A#16)**: 팀/project/local/user 스킬은 항상 `custom`(`bundle.pinned.skills[].eval_status`·`render.emitted`에 기록), kit 스킬은 registry 상태. 표시는 **빈도로 조절**한다 — `custom{cause: attach_overlay}`는 `status` 한 줄(`eval: custom — overlay work+2`)과 pin; 눈에 띄는 배너는 **드문 사건**(처음 보는 T·overlay diff·shadowing refuse·`lock` 충돌·예산 경고·`render_overflow`·degraded `offered`)에만. 원칙 6은 "default 아님 + 기록"으로 충족되고 배너 크기로 충족되지 않는다. 팀이 "측정했다"고 적는 자리는 두지 않는다(D-S14: 5단계 팀 eval registry 재제안).
- **평가 경로**(§11 유지) + attach overlay는 treatment이므로 arm 단위 측정 대상(T′ 사전등록); 노드별 비용은 `cost.call.node_invocation`·`render.emitted.est_tokens`로 귀속.
- **C-skill(5단계, `evals/skills/`, 비배포; C-mid 골격)** — 세 가지를 잰다: (a′) **전달률**(1단계 host 세션, 채널별 — render 전문이 transcript/spool에 도달한 attempt 비율; `offered`에서 `af render` 호출률), (b) **준수**(fixture 스킬 3종의 관측 가능한 지시 → 행동 oracle; 제어기 주입만 / host implicit만 / 둘 다 × host × strata), (c) **중복·캐시**(`duplicate_read_rate`·`duplicate_read_bytes`(H C-5), `cache_hit_ratio_first_turn`, `uncached_input_per_task_success`). 가설 H-S1: (a) 주입 ≥ (b) implicit compliance, 둘 다 ≈ 주입만(중복 비용만 증가); H-S2(캐시, H F-22 (4)·C-6 H3): 두 층 순서의 `cache_hit_ratio_first_turn` ≥ r0 순서 + 0.2 `[추정]`, N=10 attempt × host 2종 — 미달이면 순서 고정은 비용 0의 규율로만 유지. 기계 판정만(LLM judge 없음), 수동 트리거 + `AF_JOB_BUDGET_USD`, `inconclusive` 정식, 결과는 `eval_status`를 바꾸지 않는다. 비용 `[추정]` run당 $2–5.
- **§12 지표 추가**: `render_tokens_per_attempt`·`render_prefix_stable_ratio`(같은 node family에서 prefix_digest 불변 attempt 비율 — 1.0이 아니면 결함)·`cache_hit_ratio_first_turn`·`uncached_input_per_run`·`compactions_per_attempt`·`duplicate_read_bytes`·`skill_delivery_grade` 분포·`render_overflow` 발생 수. `cost.call`에 `cache_creation_input_tokens`·`cache_read_input_tokens` 추가(현 `cached_input` 하나를 둘로; H F-01).

---

## 7. 공급망·보안(r1)

### 7.1 팀 source pin
- git: `source add`가 `ref`를 풀어 commit을 기록하되 **pin은 `skills[].commit`**(스킬별; 같은 source의 스킬이 서로 다른 commit에 있을 수 있어 부분 `update` 가능, B M-3). `skills[].digest` = 트리 내용 digest(sha256(canonical `[(path, mode, sha256(blob))…]`)). 자료화는 `git ls-tree -r <commit>:<path>` + `cat-file --batch`(archive·checkout 미사용 — attribute·smudge·hook 없음). 같은 commit에서 digest가 다르면 거부. tarball: 아카이브 sha256 + 트리 digest. `kind: path`: add 시 digest, `sync`가 재계산해 drift면 거부(`--accept`).
- **자료화 안전 집합(A#9)**: 일반 파일만(symlink·submodule(gitlink)·hardlink·장치 파일 거부), 경로 정규화 뒤 `..`·절대 경로·NUL 거부, 허용 트리 `SKILL.md`·`manifest.yaml`·`agents/openai.yaml`·`references/**`·`scripts/**`·`assets/**`, 파일 ≤ 1 MiB·스킬 총량 ≤ 8 MiB·tar 엔트리 ≤ 2,000 `[추정]`(초과는 거부, 절단 없음), `inject[]`는 허용 트리 안 상대 경로만(V28), staging 디렉터리에서 검증한 바이트만 rename publish(동시 refresh가 staging을 노출하지 않음 — v1 `:185` 계약 이관).
- **설치 git env**: §7.2 제어기 env + **credential helper만 사용자 설정 허용** — 이 예외는 **적용 층(활성 run 0)**에서만 성립한다(A#9). staging 층은 네트워크 0(캐시에 없으면 "refresh 필요"로 계획). 캐시는 상태 루트(0700, symlink·shared-write 거부 #161).
- 동료 간 불일치: `start`가 `team.yaml`의 `(commit, digest)`와 자료화 사본 digest를 대조해 다르면 rc 2 "skills out of sync — `af skill sync`"(fail-closed). `sync`는 캐시에 commit이 있으면 오프라인.
- 서명(5단계, D-S13): `policy_envelope.skills.require_signed: tag|commit|none`(기본 none).

### 7.2 프롬프트 주입 · 7.3 실행 파일 · 7.4 제거 — r0 그대로 + r1
- 막지 못하는 것(악의적 팀 스킬의 나쁜 지시 자체)은 r0대로 정직 서술. 구조적 한계선 (1)–(6) 유지; (3)은 `team_pin_changed`(통합 이름). 구분자 위조는 닫는 구분자 digest + P1 짝 검사 문장으로 **결정적·비용 0**의 완화만(B M-2; 모델이 digest를 검증하지는 않는다 — 정직).
- 실행 파일: `scripts/*`는 비분류, gate·hook·exec 경로 진입 불가(`test_no_unpinned_executable_in_gate_path`가 `.agent-flow/{skills,team-skills,local-skills,project-skills}/**`·export 경로를 거부 집합에 열거). **파생 사본은 실행 의미 키를 제거**하므로(K-S8) host가 사본을 통해 팀 소스 코드를 실행하는 경로가 닫힌다; 남는 것은 사용자가 원본 host 디렉터리에 직접 둔 스킬(관측 tier, kit 책임 밖).
- 제거: receipt 소유분만, byte-exact 백업 뒤(#106·#157), 공용 경로의 receipt 없는 항목은 어떤 플래그로도 미삭제(#4).

### 7.5 공격면(r0 표 + r1 행)
| 면 | 노출 | 통제 | 잔여 |
|---|---|---|---|
| 파생 사본 frontmatter `hooks`·`!cmd` | 사용자 명시 호출 시 실행 | allowlist 정규화·제거·W-S6 | 사용자가 host 디렉터리에 직접 둔 원본 |
| 팀 정책 `allow_implicit_invocation: true` | host 자동 로드 중복 | AF export 생략 + W-S4 | 팀이 정책을 바꿔야 함 |
| staging 남용(에이전트가 다음 run 지시를 예약) | 다음 run | journal `by` 관측값·`start` 배너·CI 거부·`apply`는 사람 cwd·0 run | 기계 증명 없음(#162) |
| 1단계 전달 `offered` | 스킬 미도달 | 등급 표시·전달률 측정·`af render` 재구성 | 에이전트 읽기 의존(정직) |
| 캐시 prefix에 비밀·run 값 | 캐시 교차 | prefix 금지 값 guard·env allowlist | — |

---

## 8. Validator · 레코드 · CLI 분류 · guard(r1)

### 8.1 Validator(`af skill check`·`composition validate`(5)·`start`; 진입 시 검사는 §2.4)
| 코드 | 검사 | 결과 | 단계 |
|---|---|---|---|
| V22 | attach 이름이 index에서 정확히 하나로 해석; 미등록·모호·`host` tier는 오류 | 오류 | 1a |
| V23 | shadowing: 팀 선언 이름이 local/user에 있고 `shadowable`이 아니면 **오류**(파일·경로 명시); `shadowable`이면 W-S2; `lock` 이름·그 의존 폐쇄가 가려지면 오류; host 같은 이름(attach된 것만) → W-S3; canonical 경로 ∩ host root → W-S4′ | 오류/경고 | 1a(W-S3·W-S4′ 1b) |
| V24 | 바이트 예산: inject 합 ≤ per_skill(오류); 노드 합(dependency·reviewer 배수 포함) ≤ per_node(**경고** + 기록); `policy_envelope` 초과 override는 `policy.override` | 오류/경고 | 1a |
| V25 | overlay 병합 뒤 같은 노드 같은 이름 중복 → 오류; `requires_skills` 순환 → 오류; 선언 path가 전개 그래프에 없음 → 오류; **detach가 남은 스킬의 의존·`graph` 원인·`lock`을 건드림 → 오류(사유·대안 명시)** | 오류 | 1a |
| V26 | attach kind ∈ {agent_step, review}; manifest `attach`와 kind·angle 호환(V17 확장); `review:<angle>`은 pinned profile `review_angles` ∪ generalist에 존재(`requires_profile` 경로) | 오류 | 1a |
| V27 | render 두 층 정적 검사: prefix 구성에 run 값·시계·env 참조 없음(템플릿 lint), never-truncate 집합의 정적 추정이 `max_tokens`를 넘으면 오류(진입 시 `render_overflow`의 정적 분) | 오류 | 1a |
| V28 | 선언 파일·manifest·index·staging strict schema(#300: 파일·줄·키), 이름 규칙, 절대 경로·비밀·host 등록 문자열 금지, `inject[]` 허용 트리 안 상대 경로만, staging 손상은 오류(빈 상태 아님) | 오류 | 1a |
| W-S1 | 등록됐지만 어느 composition에도 attach 안 됨 — 등록 시점 journal 1회 + `doctor`; `start`·`check`는 수치만 | 안내 | 1b |
| W-S4 | attach 스킬이 host에 implicit으로 노출(팀 정책 `allow_implicit_invocation: true`·`host_delivery: implicit`·host root 원본 잔존) | 경고 | 1b |
| W-S5 | 팀 source에 새 commit(`doctor --refresh`만) | 안내 | 1b |
| W-S6 | 파생 사본에서 실행 의미를 제거할 수 없어 export 생략 | 경고 | 1b |
| W-S8 | 이 명령이 붙이는 subject(`add … --node N`·`attach … --node N`)의 SKILL.md frontmatter `requires`(v1 목록 — flow `[a, b]`·블록 `- a`) 중 바뀐 뒤 N의 해석 집합(직접 + 폐쇄)에 없는 이름 — (subject, N)마다 한 번, 빠진 이름만 적는다; 아무것도 붙이지 않는다(v2는 `manifest.yaml` `requires_skills`만 따른다, 원장 #223). `check`·`list`·`start` 배너는 내지 않는다(§16) | 경고 | 1b(§16) |

### 8.2 레코드·필드
`bundle.pinned.skills{}`·`bundle.pinned.skills_placements`·`bundle.pinned.graph.eval_status: custom{cause: attach_overlay|local_graph, overlay{team, local, staging}}`·`bundle.pinned.graph.selected_by: team_pin|explicit`·`render.emitted`(§2.6)·`evidence.integrity.flags.team_pin_changed{paths[]}`(통합)·`run.created.host_compat{placement, degraded_delta.skill_export, degraded_delta.skill_delivery}`·`cost.call{cache_creation_input_tokens, cache_read_input_tokens}`·spool `session.compacting`/`session.compacted{summary_bytes}` → `worker.exited.compactions`·journal·staging(ledger 아님). **새 `blocked` 사유 1개: `render_overflow`**(재평가형, 비소비, approval_command 없음, resume-closed — INV-9 분류·`test_abort_only_set_equals_the_fixed_enumeration` 불변). `status_json` 키 불변(스킬 줄은 `detail`/`report`).

### 8.3 CLI 분류
staging 층 `attach/detach/add`: **일반**(비면제; bound 자기 run·int ws cwd 허용; `--composition <id@ver>`·`<path>`는 checkout 지정 옵션으로 분류 — 저장소 안 상대 경로만). 적용 층 `apply/remove/source */sync/update`: **설치**(§6 표 `install/uninstall/doctor` 열; 면제 없음; linked worktree 안 rc 2 #15). `list/show/check/search`: 일반(쓰기 0). `_LIFECYCLE_COMMANDS` 4개 불변.

### 8.4 guard(신규; 각 PR에서 RED 먼저)
**1a**: `test_attached_skill_bodies_are_in_render_output_byte_exact`, `test_render_records_injected_skill_digests_and_delivery_grade_as_controller_fact`, `test_render_emitted_is_not_a_done_precondition`, `test_render_output_is_host_independent_and_delivery_grade_is_host_dependent`(R12 K1 접점 — r0 `test_render_in_degraded_host_contains_the_same_skill_bytes` 개명), `test_render_prefix_is_byte_stable_within_a_node_invocation_family`, `test_render_prefix_is_identical_across_runs_with_the_same_treatment_and_spec_rev`, `test_render_prefix_contains_no_run_scoped_values`, `test_render_overflow_blocks_instead_of_truncating_and_is_resume_closed`, `test_render_file_is_durable_before_the_emitted_record_and_reconstructible_by_token`, `test_skill_attach_overlay_changes_treatment_digest_and_placement_order_matters`(A#1 반례 포함), `test_team_pin_composition_counts_as_explicit_selection`, `test_unresolved_or_duplicate_attach_is_a_check_error_not_a_silent_skip`, `test_per_skill_budget_overflow_is_an_error_and_per_node_is_a_recorded_warning`, `test_placement_registers_but_never_attaches`(#109 변경), `test_newly_appeared_registration_is_pending_not_attached`, `test_team_declared_name_shadowed_by_local_is_refused_unless_shadowable`, `test_locked_team_skill_cannot_be_shadowed_or_detached_including_its_dependency_closure`, `test_detach_of_a_required_dependency_is_refused_with_the_requiring_skill_named`, `test_skill_staging_is_allowed_from_bound_int_ws_and_writes_only_runtime_root`, `test_start_reads_staging_into_its_own_bundle_without_touching_the_leader`(INV-3′·M≥2), `test_staging_append_is_cas_on_the_previewed_declaration_digest`, `test_skill_cli_dry_run_writes_nothing_and_touches_no_network`, `test_skill_commands_are_never_lifecycle_exempt`, `test_requires_docs_are_injected_for_author_and_each_reviewer`(#223·#233 유지분), `test_agent_step_and_review_are_the_only_attach_kinds`, `test_review_angle_attach_is_checked_against_the_pinned_profile`, `test_skill_declaration_files_follow_the_strict_yaml_rules`(#300), `test_skill_scripts_are_not_classified_executables_and_never_in_gate_path`, `test_session_start_compact_reinjects_the_full_render_and_precompact_adds_no_context`, `test_entry_skill_has_skill_change_preview_and_confirm_rules`, `test_entry_skill_rules_fit_in_the_first_5000_tokens`(H F-02).
**1b**: `test_four_entry_paths_resolve_to_the_same_node_skill_sets_and_pin`, `test_skill_cli_edits_preserve_unrelated_team_yaml_bytes_and_comments`, `test_apply_is_install_grade_and_refused_while_any_run_is_active`, `test_apply_publishes_atomically_and_leaves_previous_generation_on_failure`, `test_skill_write_verbs_record_observed_principal_and_refuse_ci`, `test_host_export_strips_executable_frontmatter_and_shell_substitution`, `test_host_export_is_a_deterministic_derivation_of_the_canonical_bytes`, `test_host_export_never_overwrites_user_or_team_payload`(#4·#354), `test_codex_team_implicit_policy_skips_af_export_and_warns`, `test_add_from_a_host_skill_root_copies_and_warns_about_the_implicit_original`, `test_skill_remove_deletes_only_receipt_owned_copies_with_byte_exact_backup`(#106·#157), `test_subsequent_continue_uses_a_reference_line_only_where_session_render_or_system_placement_exists`, `test_team_skill_source_is_pinned_per_skill_by_commit_and_tree_digest`, `test_materialization_rejects_links_submodules_escapes_and_size_overflow`, `test_skill_source_fetch_never_runs_repository_code_or_checks_out`, `test_skill_cache_refresh_contract`(v1 7건 이관), `test_picker_is_never_entered_without_a_tty`, `test_doctor_reports_skill_drift_between_team_pin_and_materialized_copies`, `test_omp_export_bytes_equal_claude_export_bytes_modulo_frontmatter_key`, `test_host_observation_is_best_effort_and_home_failure_does_not_stop_the_command`.
**3단계**: `test_spawned_worker_receives_prefix_in_system_layer_and_suffix_in_the_first_user_message`(D-H12), `test_task_worktree_receives_local_skill_copies_without_secrets`(#362), `test_routed_skills_are_bound_to_pinned_plan_paths`. **5단계**: `test_routed_source_is_recorded_with_its_rule_and_never_silently_required`, `test_record_skill_read_hook_is_measurement_only`, `test_project_yaml_architecture_mode_is_migrated_not_silently_applied`(#233), `test_also_review_skills_reach_every_reviewer`(#385).

---
## 9. 롤아웃·PR 접점(r1 재배치 — B L-3·A#15)

| 항목 | 1a | 1b | 3 | 5 | 이후 |
|---|---|---|---|---|---|
| tier `kit·project·local` 등록 + index + `list/show/check` | ✔ | `user`·`host` 관측(`--all`) | | | |
| 선언 스키마(`team.yaml` v2.7 확장·`skills.local.yaml`·staging)·V28·exclude 6패턴 | ✔(R12 `team.yaml` 1a와 같은 PR) | | | | |
| overlay 로더·순서·detach 규칙·`bundle.pinned.skills`·placements T·V22·V24–V27·예산 | ✔ | | | | |
| **두 층 render**·placement 선언·`render.emitted` 확장·`render_overflow`·render 파일·SessionStart(`compact`) 재주입 정정·cost.call 캐시 토큰 | ✔ | `session-render` 본문 + 참조 줄 | spawn `system_append` | | |
| staging 층 `attach/detach/add --dry-run`·`pending` 배너·`start`가 staging 읽기 | ✔ | `apply/remove`·journal·CAS·byte 보존 편집·W-S1 | | | |
| 대화 경로 entry skill 문안(C10) + 존재 guard | ✔ | | | | |
| Claude export(파생 정규화)·W-S4/W-S6·degraded 표시 | | ✔(Codex·OMP 포함) | | | Pi |
| 팀 source(git·tarball·path)·캐시·`source add/sync/update`·자료화 안전 집합·`doctor`·`search`·W-S5 | | ✔ | | | |
| 선택기·자동완성·수렴 guard | | ✔ | | | |
| task ws local 사본(#362)·task-scope review attach | | | ✔ | | |
| `routed`·`composition show --resolved`·`record-skill-read`(측정)·C-skill(전달률·준수·캐시)·`project.yaml` 이관·`also_review`·서명·팀 eval registry 재제안 | | | | ✔ | |
| 기계 간 run 이어받기와 스킬 bundle(`af import`) | | | | | 6 |

**v2.7 §20 1a 13 PR 표에 끼워 넣는 행(seed; 새 PR은 굵게)** — 수직 경로 순서는 불변:

| # | PR | R14 seed(1a) | 먼저 쓸 guard(R14분) |
|---|---|---|---|
| 2 | `feat/1-ledger-core` | `render.emitted`(두 층 digest·placement·delivery)·`bundle.pinned.skills`/`skills_placements`·`custom{cause}`·`team_pin_changed{paths}` 확장·`cost.call` 캐시 토큰 2필드·`render_overflow` 사유·fixture INV 재생 | `test_render_emitted_is_not_a_done_precondition`·`test_render_overflow_blocks_instead_of_truncating_and_is_resume_closed`(enum 분류) |
| 3 | `feat/1-host-adapter` | `inject_render{placement, max_bytes, reinject_on}` 선언(Claude `user_message`·`-p` `system_append`·generic `stdout_path`)·`host_compat.placement`·`degraded_delta.skill_delivery` | `test_render_output_is_host_independent_and_delivery_grade_is_host_dependent` |
| 4 | `feat/1-install-min` | index·`kit/project/local` 등록·exclude **6패턴**(guard 개정)·entry skill C10 문안·`test_entry_skill_rules_fit_in_the_first_5000_tokens`·receipt 트리 `project-skills` 인식 | `test_exclude_keeps_team_pin_spec_compositions_and_project_skills_trackable`(기존 guard 개정)·`test_placement_registers_but_never_attaches` |
| 5 | `feat/1-boundary-hooks` | PostToolUse `additionalContext`에 render 본문/포인터 + 상한 probe 기록; SessionStart(`compact`) 재주입 정정(PreCompact context 0); PreCompact/PostCompact spool 기록 | `test_session_start_compact_reinjects_the_full_render_and_precompact_adds_no_context` |
| 6 | `feat/1-profile-yaml` | `team.yaml` skills 확장·`skills.local.yaml`·staging strict 로더(V28)·`policy_envelope.skills/render` | `test_skill_declaration_files_follow_the_strict_yaml_rules` |
| 7 | `feat/1-start-ws` | overlay pin·staging 읽기(자기 bundle만)·팀 pin = 명시 선택·`pending`/diff 배너·sync 대조·shadow refuse | `test_start_reads_staging_into_its_own_bundle_without_touching_the_leader`·`test_team_declared_name_shadowed_by_local_is_refused_unless_shadowable`·`test_newly_appeared_registration_is_pending_not_attached` |
| 9 | `feat/1-review-landlock` | reviewer 프롬프트 두 층 + attach 본문 + `render.emitted{role: reviewer, delivery: guaranteed}`·angle 대조(V26) | `test_requires_docs_are_injected_for_author_and_each_reviewer`·`test_review_angle_attach_is_checked_against_the_pinned_profile` |
| 10 | `feat/1-cost-graph` | overlay 로더·순서·detach 규칙·V22·V24–V27·두 층 render 조립·구분자·`files_available[]`·파생 handoff·`est_tokens`·render 파일·`render_overflow` 진입 검사·placements T | `test_attached_skill_bodies_are_in_render_output_byte_exact`·prefix 안정성 guard 3종·`test_skill_attach_overlay_changes_treatment_digest_and_placement_order_matters`·`test_detach_of_a_required_dependency_is_refused_with_the_requiring_skill_named`·`test_render_file_is_durable_before_the_emitted_record_and_reconstructible_by_token` |
| 13 | `feat/1-multi-work-recovery` | INV-8 공유 입력에 staging·journal 추가(allow-list guard)·`render_overflow` recovery matrix 행 | `test_runtime_root_changes_between_runs_are_within_the_allow_list`(개정) |
| **14** | **`feat/1-skill-attach`**(수직 경로 뒤, 11·12·13과 병렬 가능) | CLI `attach/detach/add --dry-run`(staging 층)·`list/show/check`·`SkillChange`·CAS·staging 파일·`af render --task` 재구성 경로·status 카드 skills 줄·1a 종료 조건 추가 | `test_skill_staging_is_allowed_from_bound_int_ws_and_writes_only_runtime_root`·`test_staging_append_is_cas_on_the_previewed_declaration_digest`·`test_skill_cli_dry_run_writes_nothing_and_touches_no_network`·`test_skill_commands_are_never_lifecycle_exempt`·`test_unresolved_or_duplicate_attach_is_a_check_error_not_a_silent_skip`·`test_per_skill_budget_overflow_is_an_error_and_per_node_is_a_recorded_warning`·`test_locked_team_skill_cannot_be_shadowed_or_detached_including_its_dependency_closure`·`test_entry_skill_has_skill_change_preview_and_confirm_rules` |

**1a 종료 조건에 추가**: "`core-stage1` `work`에 local 스킬 1개를 staging 층으로 attach한 run이 Landlock 아래 fixture reviewer로 `done`에 닿고, `render.emitted`가 그 digest와 `delivery` 등급을 담으며, 같은 node family의 모든 attempt에서 `prefix_digest`가 동일하다." **1b**: `feat/1b-skill-apply`(apply·journal·byte 보존 편집·Claude/Codex/OMP export 정규화·W-S1/W-S4/W-S6·`user` tier·`host` 관측·session-render 본문·참조 줄)·`feat/1b-skill-sources`(source·캐시·자료화 안전 집합·sync/update·doctor·search·선택기·자동완성·수렴 guard).

---

## 10. 대안 비교·기각(r0 표 유지 + r1 추가)

| 대안 | 기각 사유 |
|---|---|
| r0 "무조건 전달" 단일 주장 | 1단계 채널(2 KiB stdout·hook context 요약·Bash 출력 절단)과 양립 불가(B C-1) — 산출 보장 + 전달 등급으로 분리 |
| 가변 header 선두 render(r0 §2.4) | prefix 캐시 0(B M-1·A#17·H F-22) — 두 층 |
| render 초과 시 뒤에서 절단(H F-02 대안 일부) | 조용한 누락 = 전달 보장의 반대 — `blocked(render_overflow)` |
| PreCompact `additionalContext` 재주입 | Claude 문서에 없음(H §2.1) — SessionStart(`compact`) |
| staging을 `start`가 leader 선언 파일에 적용(r0 D-S6) | M≥2에서 INV-3′ 위반(B C-2) — pending 선언 |
| `af skill *` 전부 설치 등급(r0 D-S15) | run 중 대화 경로 불능(B H-1·A#7) — 두 층 |
| `local > user > project > team` 기본 + warn(r0 D-S1) | 동료 동일 집합을 기본값에서 깸(B H-4·A#4) — 팀 선언 이름 refuse |
| `--skills-digest` 확인(r0 D-S4) | 에이전트 자기 충족 machine-proof 모양·팀 변경마다 전원 거부(B H-7) — diff 배너, 확인은 overlay ≠ HEAD team.yaml일 때만 |
| 파생 사본 = frontmatter 키 1개 추가(r0 D-S9) | 팀 소스 `hooks`·`!cmd`가 4등급 밖 실행 경로(B H-2·A#6) — allowlist 정규화 |
| `export_skills` 11번째 adapter 동사 | R12 r1 `register.skill_links[]`와 책임 중복(B H-6 4) |
| 같은 attempt 후속 `continue` 참조 줄(r0 D-S17, 1a) | 압축 뒤 재전달 주체가 에이전트(B H-3·A#2) — 1a는 매번 본문 |
| `skill_changed` 별도 flag | `team_pin_changed`와 같은 파일 이중 처리(B H-6 6) — 통합 |
| 항상 `custom` 배너(r0 D-S14) | 기저율 100% 배너는 정보량 0(B M-5·A#16) — status 한 줄 |
| 1a에 CLI 쓰기·journal·export·수렴 guard(r0 K-S15) | 1a 종료 조건에 기여 없음·선택기 없이 수렴 guard 불가(B L-3·A#15) |
| 캐시 전용 nonce 구분자 | INV-2와 충돌 — digest 구분자 |
| host native만 / kit 그래프 복사 / 배치 활성 유지 / in-process 플러그인 / 중앙 공유 루트 / Claude marketplace / `npx skills add` installer / ratatui / 자유 이름 | r0 §10 그대로 |

---

## 11. 결정 항목(확정; 사용자 확인 필요는 ★ + 잠정 기본값)

| # | 항목 | r1 확정 | 사유 |
|---|---|---|---|
| D-S1 | 같은 이름 우선순위 | 팀 선언 이름 **refuse** 기본, 이름별 `shadowable: true`로 `local > user`; 미선언 `local > user > kit`; `lock` = shadow·detach·의존 폐쇄 | B H-4·M-11, A#4 |
| D-S2 | project tier 위치 | `.agent-flow/project-skills/`, exclude 6패턴 + guard 개정; host root 아래는 복사 승격만 | B H-5·H-6 5, A#14 |
| D-S3 | 선언 파일 | v2.7 `team.yaml` 형태(`composition{id, version}`·`policy_envelope.skills/render`·`skills[].commit`) + `skills.local.yaml` + staging | B H-6 1·2·M-3, A#14 |
| D-S4 | overlay ≠ 직전 run | 배너 + `status.detail` diff + journal; `--skills-digest`는 overlay ≠ HEAD `team.yaml`일 때만 | B H-7, A#8 |
| ★D-S5 | 예산 기본값 | per_skill 32 KiB(오류)·per_node **128 KiB**(경고·기록)·`render.max_tokens` **8,000**(`render_overflow`) `[추정]` — 1a 실측·C-skill 뒤 고정 | B H-8, A#11, H F-02 |
| D-S6 | 활성 run 중 쓰기 | staging = `start`가 읽는 pending 선언(자기 bundle만), 선언 파일은 `apply`(0 run) | B C-2·M-9, A#7·#8 |
| D-S7 | 에이전트 독자 변경 | prompt 계약 + journal 관측값 + 배너 + CI 거부; 기계 증명 없음 | B M-8, A#12 |
| D-S8 | 개인 detach | `local_detach: allow` 기본 + status 한 줄; `lock` 이름·의존·`graph` 원인은 불가(명시 거부) | B M-11, A#3 |
| D-S9 | host export 형태 | 프롬프트 전용 allowlist 파생; 불가면 생략 + W-S6; 팀 implicit 정책이면 AF export 생략 + W-S4 | B H-2·L-2, A#5·#6 |
| ★D-S10 | Pi export 위치 | `.agents/skills/`(Codex 공유) 잠정 — 1b Codex export PR에서 Pi 읽기 계약 실측 뒤 확정 | A D-S10 |
| D-S11 | profile 라우팅 | 병존(`routed`, 5단계); 최종 집합·예산·detach·T에 일관 포함; angle 집합 = pinned profile | B M-6, A#11 |
| D-S12 | 선택기 crate | `inquire`/`dialoguer`, 1b | — |
| D-S13 | 서명 | 5단계 옵션 | — |
| D-S14 | 팀 eval registry·배너 | 5단계 재제안; 그때까지 status 한 줄(배너 아님) | B M-5, A#16 |
| D-S15 | `af skill *` 분류 | 두 층: staging(일반·비면제) / 적용(설치) | B H-1·C-2, A#7 |
| D-S16 | 1a 최소 범위 | K-S15 r1(쓰기 CLI·journal·export·수렴 guard는 1b) | B L-3, A#15 |
| D-S17 | 후속 `continue` 출력 | **1a 기각** — Decision `render`마다 본문; 참조 줄은 `session-render`/system placement host에서만(1b) | B H-3, A#2, H F-22 (5) |
| D-S18 | `requires_skills` 자동 포함 | 포함(cause 기록·예산 산입·diamond 1회·순환 오류); 의존 detach는 명시 거부 | A#3 |
| D-S19 | 팀 pin = 명시 선택 | 인정, `selected_by: team_pin` 기록, guard 비고 개정 | B D-S19 |
| **D-S20** | 전달 채널·등급 | `guaranteed`(argv) / `hook`(SessionStart·PostToolUse context) / `offered`(stdout 2 KiB + render 파일 포인터); 등급 표시·전달률 측정 | B C-1, A#2 |
| **D-S21** | render 두 층·prefix 규칙 | K-S16 순서, run 값 금지, prefix/suffix digest 기록, spec rev당 miss 1회 명시 | B M-1, A#17, H F-01·F-22 |
| **D-S22** | placement 선언 | adapter `inject_render{placement, max_bytes, reinject_on}`, `host_compat.placement` 기록, 채널 우선순위 | H F-22 (3)·C-3 |
| **D-S23** | 압축 재주입 채널 | SessionStart(`compact`) 원본 전체; PreCompact·PostCompact 기록 전용; `-p` worker는 system 층 | H §2 C-1 |
| **D-S24** | 토큰 예산 초과 동작 | `blocked(render_overflow)` 재평가형(절단 없음), never-truncate 집합 = kit 상수 | H F-02·C-2 |
| **D-S25** | `team.yaml` CLI 편집 | 관리 블록만 줄 단위, 나머지 바이트·주석 보존; 수렴은 의미 동등 | B M-4, A#13 |
| **D-S26** | T의 skills 입력 | canonical placements(노드·순서·inject digest·angle) + 규칙 digest | A#1 |
| **D-S27** | 전문 전달 방식 | render는 포인터(`files_available[]`) + 제어기 파생 handoff; 에이전트 handoff는 context 전용 | H §2.2·C-4·C-5 |
| ★(C-skill 예산) | C-skill·캐시 arm 비용 | run당 $2–5 `[추정]`, Stage A ≈ 60 run; `AF_JOB_BUDGET_USD` | — |

---
## 12. 정본 반영 절(v2.8)
§0.1(R14) · §2(Ext→Control에 "skill overlay·선언 파일·staging"; Host adapters `register.skill_links[]`·`inject_render.placement`) · §3(Skill 행: tier·source·placements) · §5(타입 집합에 `render.emitted`; `bundle.pinned.skills`·`skills_placements`·`custom{cause}`·`selected_by`·`team_pin_changed{paths}`·`cost.call` 캐시 토큰·`worker.exited.compactions`) · §6(`skill` 동사 두 층·`start`의 staging 읽기·팀 pin 인정·`render_overflow` 사유·해소 표) · §7.1(`start`가 하는 것에 overlay·staging·sync 대조) · §7.2(보호 집합 (a)에 `team-skills/`·`project-skills/`·host export 명시; staging·journal·render 파일은 runtime root) · §8.2(`inject_render` placement 열·`degraded_delta.skill_delivery`) · §8.3(두 층 render 계약·전달 등급·SessionStart(`compact`) 재주입·PreCompact 기록 전용·압축 내성 한계 정직 서술) · §9(`team_pin_changed` paths 확장) · §10.1(`skills[]` 출처 = graph + overlay + routed) · §10.4(선언 파일·tier·라우팅 문장 개정) · §10.5(V22–V28) · §10.6(T placements·`custom{cause: attach_overlay}` 행) · §11(tier·manifest·`custom`·C-skill) · §12(지표) · §13(스킬 스크립트 비분류·파생 사본 정규화·source fetch env) · §14.1(행: 자료화 사본 drift·staging 손상) · §14.2(`render.max_tokens`·`render_overflow`) · §15(skill 적용 = 설치 등급·staging은 runtime root·receipt 트리) · §16(`team.yaml` 확장·sync·exclude 6패턴) · §16.2(캐시 토큰) · §18(guard·집계) · §18.2(G34 전달 등급·G35 캐시 두 층·G36 staging 2층) · §20(1a 표 행·1b·3·5) · §21(`[추정]`) · §29(반영 기록). **AGENTS.md**: "하지 않을 것"에 1줄 — "스킬을 배치·profile 기본값으로 암묵 활성하지 않는다; 노드에 붙은 스킬은 제어기가 render 산출에 반드시 넣고 fact로 기록하되, 주입 fact는 완료 증거가 아니고 1단계 host 세션의 모델 도달은 채널 등급으로 표시한다."

---

## 13. 회귀 원장 처분표(이 제안이 건드리는 항목, r1)

| 원장 | 처분 | 비고 |
|---|---|---|
| #109 | **변경(1a)** | `local-skills/`·`skills/` 배치 = 등록이지 활성 아님(`pending`·unattached 수치, `doctor`); v1 guard의 반증 사유("폴더 사이로 옮길 때 조용히 빠진다")는 등록 유지 + W-S1로 대체. guard `test_placement_registers_but_never_attaches` |
| #181 | **변경(skill read 게이트 부분)** + 유지(prune) | 읽기 관측 게이트 폐지(주입은 제어기 fact, `record-skill-read`는 5단계 측정 전용); 1단계 host 세션의 모델 도달은 "로드 증명"이 아니라 전달 등급(`emitted`를 로드 증명으로 과장하지 않음 — A 회귀 3) |
| #233 | **변경(5단계, 수정 후 채택)** | `project.yaml` 모드 → attach 선언(1b는 이관 안내만, 원본 보존); 유지분: `requires_docs` → `inject[]` 폐쇄(author·각 reviewer), 미선택 reference pin·tracking, pending의 조용한 clean 대체 금지 |
| #166 | **유지** | r0 "변경(예산)" 철회(B L-1·A 회귀 2) — 예산 계약은 external required tier의 것(5단계 재제안 시 재판정, profile 선언 제외 포함); attach 예산은 별개 규칙; 파서 Rust 하나·행동 fixture 유지 |
| #223 | 유지(5단계) | 선택 계약·필수 dependency·reference 본문을 author·각 reviewer에 전달 → `inject[]` 폐쇄 + reviewer 두 층 render; mode가 그래프를 바꾸지 않음은 overlay가 `skills[]` param만 바꾸는 것과 정합 |
| #385 | 유지(5단계) | `also_review: true`로 author attach를 reviewer에 복제; r0 처분표 누락 정정(B M-6) |
| #354 | 유지(1b) | Codex export `allow_implicit_invocation: false` 기본·팀 정책 파일 보존; 팀 정책이 implicit이면 AF export 생략 + W-S4(보존·explicit-only 동시 주장 철회, A#5) |
| #95 | 유지 | profile 필터는 kit tier만; local/project **등록·export**는 reinstall 뒤 유지(활성은 선언) |
| #51·#135·#227·#273·#47·#49·#69·#71·#23·#148·#150·#174·#220·#258 | 유지(5단계) | `routed` 출처로 가시화·pin; "catalog만으로 required 금지" = attach 선언이 live 선언; #150 reachability = W-S1·`doctor` |
| #362 | 유지(3단계) | task ws local 사본(.env·symlink 제외); 주입은 bundle |
| #232·#344·#209 | 유지 | reviewer는 host 스킬 미로딩·제어기 프롬프트(두 층)로만; `review_evidence` 스키마 불변 |
| #101·#108 | 유지 | kit tier 단일 원천; team/project 원천은 source pin |
| #156·#157·#176·#106·#43·#266·#1 | 유지 | receipt·백업·세탁 금지를 `team-skills/`·export 트리에 그대로 |
| #4·#12·#17 | 유지 | 공용 경로 receipt 없는 항목 보존·root symlink 건너뜀·중복 사본 금지(host 관측; host root 아래 `add`는 복사 승격) |
| #100·#103·#42·#270 | 유지 | export는 integrity 대상 밖(doctor 재생성); exclude는 installer 소유 entry만(6패턴, guard 개정) |
| #224·#265 | 유지 | bundle pin; 진행 중 run의 prompt/skill 교체 없음(staging도 다음 run부터) |
| #228 | 유지 | export는 스킬 파일만, hook·MCP 자동 등록 없음(파생 사본의 `hooks` 키 제거가 이를 강화) |
| #98·#147 | 유지(1b) | profile `skills.install`은 kit tier 추출 범위; custom profile prune 금지는 `project-skills/`·`local-skills/`에도 |
| #64·#97 | 유지 | 손상 metadata fail-closed; `record-skill-read`는 5단계 측정 전용 |
| #18 | 유지 | `status` 스킬 줄은 관측 사실(등급 포함)만, install 재실행 유도 없음 |
| #355 | v1잔류 | 변경 없음 |
| `test_start_without_composition_lists_and_exits_2_while_default_is_null`·`test_exclude_keeps_team_pin_spec_and_compositions_trackable`(원장 번호 없음) | 비고 수정 | 전자는 "팀 pin도 없을 때"로, 후자는 `project-skills/` 포함으로 개정 |

---

## 14. 미검증·`[추정]`
- Claude PostToolUse `additionalContext`의 바이트 상한·절단 여부(1a probe — (B2) 등급을 `hook`/`offered` 중 어느 것으로 둘지 결정), Claude가 `--append-system-prompt-file`을 자기 system prompt와 같은 text block에 잇는지(H F-22 (d) — suffix 한 바이트가 system 층 전체 miss를 만드는지; 측정으로 결정), Codex placement·context 채널, OMP `--append-system-prompt`가 footer 끝이라는 소스 관측의 provider 캐시 효과, Pi 경로·우선순위.
- 예산 기본값(32 KiB / 128 KiB / 8,000 토큰), `est_tokens = bytes/4`, 자료화 상한(1 MiB·8 MiB·2,000 엔트리), C-skill·캐시 arm 비용·검정력.
- LangGraph·Codex 스킬 문서 미열람(r0 그대로). OMP trust·`--no-extensions`와 skill의 관계.
- `render.emitted` 1건/attempt가 1단계 bound host 세션에서 `continue`의 어느 호출에 걸리는지 — `feat/1-cost-graph` fixture로 확정(Decision `render`를 낸 호출).
- 동료 간 `team.yaml` 충돌은 git 충돌로만(의도). `pending` 등록의 사용자 체감(ThinkRail `pending-ack` 동형).

---

## 15. 리뷰 처분표

### 15.1 A — GPT-6-astra
| # | severity | 요지 | 처분 | r1 위치 |
|---|---|---|---|---|
| 1 | critical | 배치·순서가 같은 T | **수용** | K-S6·§2.3 placements·D-S26 |
| 2 | high | `render.emitted`는 로드 증명 아님·본문 1회 재진입 결함 | **수용** | K-S2·§2.5 등급·§2.6 durable 파일 선기록·D-S17 기각·D-S20 |
| 3 | high | 빼기가 의존·라우팅에 취소됨 | **수용** | §2.3 순서·detach 명시 거부·최종 집합 미리보기·D-S18 |
| 4 | high | 동료 집합 불일치 기본 | **수용** | K-S5·§2.1 팀 선언 identity·refuse·team/effective 두 열·lock 폐쇄 |
| 5 | high | 이중 로드 방지와 팀 정책 보존 동시 불가 | **수용** | K-S8·§4.1 AF export 생략 + W-S4 |
| 6 | high | 실행 가능 host 메타데이터 통과 | **수용** | K-S8 allowlist 정규화·W-S6 |
| 7 | high | 활성 run 대화 경로 허용/거부 동시 정의 | **수용** | K-S10 두 층·§5 |
| 8 | high | 미리보기와 적용 비결속·crash·generation | **수용** | §3.1 CAS·원자 publish·멱등 소비·generation 불변 |
| 9 | high | 자료화 안전·활성 run fetch·helper 근거 | **수용** | K-S13·§7.1 안전 집합·네트워크 연기 |
| 10 | high | 필수 reference 본문이 선택 읽기로 후퇴 | **수용** | K-S12·§2.7 `requires_docs` → `inject[]`·#223·#233 처분 |
| 11 | high | 바이트 상한 ≠ 수용 보장, start가 전부 못 잡음 | **수용** | K-S7 (a)(b)·`render_overflow`·§2.4 |
| 12 | medium | 한 턴 UX 미성립·principal·undo 진입 | **수용** | K-S9·K-S11·§3.2·§3.5 |
| 13 | medium | 파일 편집 vs 동일 바이트 guard·index stale | **수용** | K-S9 의미 동등·§2.2 stale 규칙·D-S25 |
| 14 | high | R12/R13 r1 스키마·소유권 미합의 | **수용** | §2.2·§4·§5 INV-8·`team_pin_changed` 통합 |
| 15 | high | 1a 범위 과다·핵심 경로 검증 지연 | **수용(축소)** / "두 clone 동일 해석·출력 유실 복구·자연어 왕복을 1a 수용 기준으로"는 **부분 수용**(출력 유실 복구·동일 해석은 1a guard; 자연어 왕복은 C-skill 5단계 — 1a에 host 시나리오 하네스가 없음) | K-S15·§9 |
| 16 | medium | 항상 배너 ≠ 원칙 6 | **수용** | K-S4·§6·D-S14 |
| 17 | low | 안정 prefix 없음 | **수용** | K-S16·§2.4 |
| 회귀 1–4 | — | #109 변경 정당·#166 범위·#181 과장 금지·#233 수정 후 채택 | **수용**(#166은 B L-1과 함께 **유지**로) | §13 |

### 15.2 B — Fable 5.1
| # | severity | 요지 | 처분 | r1 위치 |
|---|---|---|---|---|
| C-1 | critical | 1단계 "무조건 전달"은 render 함수 성질일 뿐 | **수용** — 산출 보장/전달 등급 분리, 채널 표, render 파일, 등급 표시, 전달률 측정, "LangGraph 대응은 (A)부터" 정직 서술 | K-S2·§2.5·D-S20 |
| C-2 | critical | staging 적용 조건이 M≥2와 충돌 | **수용** | K-S10·§5 |
| H-1 | high | §5 vs §8.3 모순 | **수용** | §5·§8.3 두 층 |
| H-2 | high | 파생 사본의 실행 의미 키 | **수용** | K-S8·§4.1 |
| H-3 | high | 1a 참조 줄이 R2를 깸 | **수용** | D-S17 기각·K-S18 |
| H-4 | high | 기본 우선순위가 동료 동일 집합을 깸 | **수용(refuse 기본 + `shadowable`)** / "`user`를 `team` 아래로"는 refuse 기본으로 공허해져 **불채택** | K-S5·D-S1 |
| H-5 | high | host root 경로 제자리 등록 = 이중 주입 | **수용** | §4.1 복사 승격 |
| H-6 | high | v2.7 스키마 충돌 7건 | **수용(7건 전부)** | §2.2·§4·§2.6·§5·§13 |
| H-7 | high | `--skills-digest` machine-proof 모양 | **수용** | D-S4 |
| H-8 | high | 예산 기본값·출구 | **수용** | K-S7·D-S5 |
| M-1 | medium | 프롬프트 캐시 | **수용** | K-S16 |
| M-2 | medium | 구분자 위조 | **수용(digest 닫는 구분자)** — 모델 검증 불가는 정직 서술 | §2.4·§7.2 |
| M-3 | medium | source commit vs skill digest | **수용** | §7.1 per-skill commit |
| M-4 | medium | 동일 바이트 guard vs 바이트 보존 | **수용** | D-S25 |
| M-5 | medium | 배너 기저율 | **수용** | §6 |
| M-6 | medium | angle 집합·#385 | **수용** | §2.3·#385 처분 |
| M-7 | medium | C9 번호 충돌 | **수용(C10)** | §3.2 |
| M-8 | medium | run 밖 principal 라벨 | **수용** | K-S11 |
| M-9 | medium | staging 경로 바이트 drift | **수용** | §5 |
| M-10 | medium | host 관측과 HOME 판정 | **수용** | §2.1 |
| M-11 | medium | lock이 detach를 안 막음 | **수용** | K-S5 |
| L-1 | low | #166 처분 | **수용(유지)** | §13 |
| L-2 | low | 파생 "키 1개 추가" 부정확 | **수용(정규화 정의)** | §4.1 |
| L-3 | low | 1a 범위 | **수용** | K-S15 |
| L-4 | low | attempt 회전 1건 명시 | **수용** | §2.6 |
| L-5 | low | 미리보기 과다 | **수용(한 줄)** | §3.2 |
| 빠진 결정 1–7 | — | 채널·바이트 보존·angle·per-skill commit·INV-8·HOME·C10 | **전부 번호 부여**(D-S20·D-S25·§2.3·§7.1·§5·§2.1·§3.2) | — |

### 15.3 H — 전체 공백 리뷰(Fable) 중 이 문서 범위
| # | 요지 | 처분 | r1 위치 |
|---|---|---|---|
| F-01 | 안정 prefix/가변 suffix 계약 부재·`render.emitted` 필드·cache 토큰 | **수용** | K-S16·§2.6·§6 |
| F-02 | 토큰 예산·초과 동작·entry skill 앞 5k | **수용** — 단 "뒤에서부터 절단" 대안은 **기각**(조용한 누락), `blocked(render_overflow)` | K-S7·D-S24·guard |
| F-03 | render 크기 레코드·§12 지표 | **수용** | §2.6·§6 |
| F-22 | render 순서·placement·측정 가설·D-S17 참조 줄은 suffix | **수용** | K-S16·K-S17·§2.5·D-S21·D-S22 |
| §2 C-1 | PreCompact 채널 정정 → SessionStart(`compact`) | **수용** | K-S18·D-S23 |
| §2 C-2 | 두 층 render·예산·`render_overflow` | **수용** | K-S16·K-S7 |
| §2 C-3 | placement 선언·채널 우선순위 | **수용** | K-S17·§2.5 |
| §2 C-4 | 제어기 파생 handoff | **수용** | §2.4 S5·D-S27 |
| §2 C-5 | 포인터 규율·`duplicate_read_bytes` | **수용** | §2.4 S4·§6 |
| §2 C-6 | 측정 계획 | **수용(C-skill (c)·H-S2로 흡수; arm 전체 설계는 별도 통합)** | §6 |
| 그 밖(provider 장애·F-04 이후) | — | **이 문서 범위 밖**(별도 통합) | — |

---

## 16. 부록 — `af skill add` 경고 셋과 여러 subject 추가: 계약표 (2026-11-13, 제안·미구현)

상태: 유지보수자가 정한 변경(2026-11-13)을 구현 전에 고정한 계약이다. 코드는 아직 바뀌지 않았다. 표의 행마다 guard가 하나씩 `tests/test_skill_bundle_add.py`에 있고, 새 동작 행은 지금 바이너리에서 RED, 회귀 pin 행은 GREEN이다. 기준: 코드 `9bb0ed0`(스킬 코드는 `c243ce8`과 같다), 관측은 `c243ce8` release 바이너리, 모델 호출 0. 원장: #223 유지(필수 dependency는 `manifest.yaml` `requires_skills` 폐쇄로만 따라간다 — W-S8은 표시일 뿐), #64·#157·#224 유지, 그 밖 해당 없음.

구현(2026-11-13, 브랜치 `skill-multi-add`): 코드는 썼고 빌드·guard 실행은 아직이다 — 기록은 정본 `agent-flow-v2-design.md` §32.x `skill-multi-add`.

### 16.1 관측 — 조용히 받아들이는 세 경우
- **(1) kit 이름을 가리는 팀 source.** `af skill add agent-flow@<source> --node work`가 rc 0, `warnings: []`다. `check`·`start`도 말하지 않는다. 같은 이름을 `.agent-flow/project-skills/`로 넣으면 W-S2 `skill "agent-flow": … hides kit`가 나온다. 원인: 해석기(`skillset::resolve`)의 팀 선언 분기는 kit에 같은 이름이 있는지 보지 않는다.
- **(2) v1 frontmatter `requires`.** SKILL.md frontmatter의 `requires: [x]`(또는 블록 목록)는 `add`·`attach`가 경고 없이 받고, `x`는 붙지 않는다. v2는 `manifest.yaml` `requires_skills`만 따른다. frontmatter 파서(`af_install::frontmatter`)는 scalar만 내보낸다 — flow 목록은 문자열 `"[x]"`, 블록 목록은 "scalar 아님"이다.
- **(3) per_node.** `add <name>@<source> --node N`이 N의 합을 `per_node` 위로 올려도 `warnings: []`다. `Job::finish`가 해석의 경고를 출력에 옮기지 않는다. staging 층(`attach`·`add <path>`)은 바뀐 노드가 넘으면 이미 V24를 낸다(관측: 4번째 → 5번째 스킬; 기존 guard `test_per_skill_budget_overflow_is_an_error_and_per_node_is_a_recorded_warning`). 바꾸지 않은 노드가 이미 넘어 있으면 staging 층도 다시 말하지 않고 `check`만 말한다. 그래서 "`attach`도 `warnings: []`"라는 보고는 넘는 노드를 바꾸는 `attach`에서는 재현되지 않았다.

### 16.2 코드에서 읽은 구조(계약이 기대는 것)
- `add <path>`는 staging 층이다(`skill_cmd::staging_verb`). `SkillChange` 하나를 만들고 `staging::append_all` CAS 한 번으로 쓴다. 출력 `warnings`는 바뀐 뒤 해석의 경고 중 바뀌기 전에 없던 것(code + message)이다. `append_all`은 이미 entry 여럿을 한 CAS로 붙이고, 모든 entry에 같은 `expected_declaration_digest`를 적는다.
- `add <name>@<source>`는 설치 등급이다(`skill_source::add_from` → `Job::finish` → `af_install::txn::commit` 한 번). `Job`은 이미 여러 스킬을 담는다(`ops[]`·`fetched[]`·`trees{}`).
- 한 트랜잭션의 순서: journal `intent`(steps = 계획 순서) → `team.yaml` → 사본 파일(스킬 이름 순) → 기록 `team-skills.json` → `committed`. 죽은 프로세스는 끝 줄 없는 intent를 남기고, 다음 쓰기 동사가 그것을 `journal.resumed`로 이어 받는다. `add`의 계획은 멱등이 아니다(이미 선언 = V28). 그래서 이어 받는 동사는 `af skill sync`다. 관측(단일 `add`를 `team.yaml` 직후에 끊음): `check` rc 2 "skills out of sync", 같은 `add` 재실행 rc 2 V28·쓰기 0, `sync` rc 0 `resumed` = 끊긴 txn, 끝 상태 = 끊기지 않은 실행.
- 블랙박스 fault-injection hook은 없다. `txn::NO_ROLLBACK`은 `cfg(test)` 단위 시험 전용이다. guard는 journal 자신의 intent `steps`로 "첫 step 뒤에 죽은 프로세스"의 상태를 만든다.

### 16.3 결정
- **경고 규칙 하나**: 쓰기 동사의 `warnings[]` = 바뀐 뒤 해석의 경고 − 바뀌기 전 해석의 경고(code + message). staging 층이 이미 쓰는 규칙을 `add <name>@<source>`에도 쓴다. `update`·`sync`·`apply`·`remove`의 출력은 바꾸지 않는다.
- **W-S2(팀 source)**: 팀 선언의 source가 `kit`이 아니고 kit에 같은 이름이 있으면, 해석기가 project 경로와 같은 꼴의 W-S2 `skill "<name>": <canonical path> hides kit`를 더한다. 붙은 이름만 해석하므로(두 경로 모두) `--node` 없는 `add`에는 나오지 않는다. pin(`shadows` 포함 — project 경로는 `["kit"]`를 pin하지만 여기서는 `[]` 그대로)·주입 바이트·T는 바뀌지 않는다.
- **W-S8(새 코드 — W-S1–W-S7은 사용 중)**: 이 명령이 subject를 노드 N에 붙일 때(`add … --node N`, `attach … --node N`), subject SKILL.md frontmatter `requires`(flow `[a, b]`·블록 `- a`)의 이름 중 바뀐 뒤 N의 해석 집합(직접 + 폐쇄)에 없는 것이 있으면 (subject, N)마다 하나. 문안 예: `skill "<name>": SKILL.md frontmatter requires [a, b] — not on node "<N>"; v2 follows manifest.yaml requires_skills only`. guard는 스킬·노드·빠진 이름·`manifest.yaml`·`requires_skills`가 들어 있는지만 본다. 붙이는 것은 바뀌지 않는다.
- **V24 per_node**: 메시지에 노드의 바이트 수가 들어 있으므로, 위 규칙으로 바뀐 노드가 끝 집합에서 넘으면(새로 넘거나 넘은 채 남거나) 늘 나오고, 바꾸지 않은 노드는 다시 나오지 않는다.
- **여러 subject 문법**: `af skill add <subject> [<subject> …] [options]` — subject가 먼저, 옵션이 뒤(지금 parse와 같다). 형태는 첫 subject로 정하고 나머지가 다르면 usage다. "같은 subject" = 같은 스킬 이름(`name@source`의 이름, path의 마지막 구성요소). `--node`·`--dry-run`·(`name@source` 형태의) `--composition`은 모든 subject에 걸린다. 모든 subject를 검사하고 오류는 subject마다 하나씩 모은다(첫 오류에서 멈추지 않는다).

### 16.4 계약표

| # | 상황 | 명령 | rc | 쓰는 것 | 출력 | guard |
|---|---|---|---|---|---|---|
| A1 | 팀 source 스킬 이름 = kit 스킬 이름, 노드에 붙음 | `af skill add agent-flow@<s> --node work` | 0 | 지금과 같음(선언·attach·사본·기록·txn 하나); pin(`shadows: []`)·주입 바이트·T 불변 | `warnings[]`에 W-S2 `skill "agent-flow": .agent-flow/team-skills/agent-flow hides kit`(project 경로와 같은 꼴); `check` `warnings`·다음 `start` 배너에도 같은 줄 | `test_team_source_skill_named_like_a_kit_skill_warns_w_s2_like_the_project_path` |
| A2 | 붙는 subject의 frontmatter `requires`에 바뀐 뒤 그 노드에 없는 이름 | `add <n>@<s> --node N` · `add <path> --node N` · `attach <n> --node N` | 0 | 지금과 같음 — frontmatter 이름은 붙이지 않음 | (subject, N)마다 W-S8 하나(스킬·노드·빠진 이름·"manifest.yaml requires_skills only"); 모두 N에 있으면 W-S8 없음 | `test_frontmatter_requires_missing_from_the_node_warns_w_s8_and_attaches_nothing` |
| A3 | `add <n>@<s> --node N`이 N을 per_node 위로 올리거나 넘은 N에 더함 | `add <n>@<s> --node N` | 0 | 지금과 같음(절단·거부 없음) | `warnings[]`에 V24 `node "N" injects <b> bytes, over per_node <max> …`; 바꾸지 않은 노드는 다시 말하지 않음; `check`는 계속 말함; staging 층(`attach`·`add <path>`)은 같은 규칙 그대로 | `test_add_from_a_source_reports_the_per_node_warning_of_the_node_it_touches` |
| B1 | subject 하나라도 오류(source에 없는 디렉터리, 받을 수 없는 source, 이름 규칙 V28, 없는 경로 V22, …) | `add <n>@<s> <n>@<s> … --node N` / `add <p> <p> … --node N` | 2 | 0 — `team.yaml`·`team-skills/`·기록·journal 줄·staging entry 없음(받은 객체가 skill cache에 남는 것은 단일과 같이 허용) | 한 줄 `SkillChange`; `errors[]`가 실패한 subject를 말함; `ops: []`(path) | `test_bundle_add_from_sources_is_all_or_nothing` · `test_bundle_add_of_paths_is_all_or_nothing` |
| B2 | 같은 source의 subject 둘 + 다른 source 하나 | `add b@s g@o a@s --node work` | 0 | source마다 fetch ≤ 1; journal intent·committed 한 쌍, steps에 `team.yaml` 한 번 | `fetched[]` 받은 source마다 한 줄; `files[]` = `team.yaml` 하나; `journal.txn` 하나 | `test_bundle_add_from_sources_fetches_each_source_once_and_writes_once` |
| B2′ | path 여럿 | `add p2 p1 --node work` | 0 | staging에 entry 둘을 CAS 한 번으로 — 같은 `expected_declaration_digest`, 인자 순서의 seq | `staged: [seq…]`; `expected_declaration_digest` 하나 | `test_bundle_add_of_paths_appends_its_entries_in_one_cas` |
| B3 | 성공하는 여러 subject | `add z@s m@o a@s --node work` 대 단일 셋을 그 순서로 | 0 | 같음: `team.yaml` 바이트(선언·attach 순서 = 인자 순서, 이름 순 아님)·사본 트리·기록; path는 staging entry(`seq`·`ts`·`expected_declaration_digest` 제외) | `af skill list` 노드 집합과 다음 `start`의 pin(`skills`·`skills_placements`·`treatment_digest`·`eval_status`)이 같음 | `test_bundle_add_from_sources_equals_the_single_adds_in_argument_order` · `test_bundle_add_of_paths_equals_the_single_adds_in_argument_order` |
| B4 | 단일 subject(세 경고가 걸리지 않음) — 회귀 pin | `add sec-review@sec --node work [--dry-run]` · `add <path> --node work [--dry-run]` | 0 | 지금과 같은 파일(`team.yaml`·사본·기록·journal 두 줄 / staging) | stdout 바이트가 지금과 같음(가림: tmp 경로·upstream commit·`team.yaml`·기록 digest·`ts`; 같은 값에 같은 표지: `treatment`·`hook_estimate_bytes`) | `test_single_subject_add_from_a_source_is_unchanged` · `test_single_subject_add_of_a_path_is_unchanged` |
| B5a | 두 형태를 섞음(순서 무관) | `add a@s <p>` · `add <p> a@s` | 2 | 0 | usage: stdout 없음, stderr `skill: …` + usage; 한 형태의 여러 subject는 받음 | `test_bundle_add_refuses_mixed_forms_as_usage` |
| B5b | `--path` + `name@source` 둘 이상 | `add a@s b@s --path <d>` | 2 | 0 | usage; `--path`는 `name@source` 하나와는 그대로 | `test_bundle_add_refuses_path_option_with_several_sources_as_usage` |
| B5c | 같은 subject 두 번(같은 이름 — 다른 source·다른 tier여도) | `add a@s a@s` · `add a@s a@o` · `add <p> <p>` · `add <tier1>/x <tier2>/x` | 2 | 0 | usage; 다른 이름 둘은 받음 | `test_bundle_add_refuses_the_same_subject_twice_as_usage` |
| B6a | 어느 subject가 이미 선언됨(V28) / path가 그 노드에 이미 붙음(V25) | `add a@s dup@s b@s --node work` · `add new old --node plan` | 2 | 0 | `errors[]` = 그 subject 하나의 V28/V25, 메시지가 그 이름을 말함, 다른 subject는 말하지 않음 | `test_bundle_add_refuses_the_whole_command_when_a_subject_is_already_there` |
| B6b | 어느 subject가 팀 선언 이름을 local 사본으로 가림(V23) | `add a@s house-rules@s --node work`(local 사본 있음) · `add ok tr --node work`(팀이 `tr` 선언) | 2 | 0 | `errors[]` = 그 subject의 V23 | `test_bundle_add_refuses_the_whole_command_when_a_subject_shadows_a_team_declaration` |
| B6c | 어느 subject가 per_skill 초과(V24 오류) | `add a@s big@s --node work` · `add small large --node work` | 2 | 0 | `errors[]` = 그 subject의 V24 `… per_skill …` | `test_bundle_add_refuses_the_whole_command_when_a_subject_overflows_per_skill` |
| B7 | 경고 여럿 | `add needs-z@s agent-flow@s needs-x@s plain@s --node work`(각 220 B, per_node 600) · path 넷 `--node plan` | 0 | — | W-S2·W-S8은 subject마다; V24 per_node는 노드마다 한 번, 끝 집합에서(셋째에서 넘고 넷째가 더해도 880 B 하나 — subject마다 판정하면 둘); 같은 명령의 다른 subject가 채운 frontmatter 이름은 경고 아님 | `test_bundle_add_warns_per_subject_and_judges_per_node_once_on_the_final_set` |
| B8 | 출력 모양 | 여러 subject 명령 | 0 | — | 한 줄 `SkillChange`, 키 = 단일 subject와 같음. `name@source`: `ops[]` subject마다 인자 순서(단일 op 키 그대로), `fetched[]` 받은 source마다(path source는 없음), `materialized[]` subject마다(이름 순), `files[]` `team.yaml` 하나, `journal{txn, resumed}` 하나, `preview`의 "사본 N" = 만든·바꾼 사본 수. path: `ops[]`·`staged[]` subject마다 인자 순서, `preview`는 모든 subject를 말함(단일 문구는 그대로) | `test_bundle_add_reports_one_skill_change_line_in_the_single_subject_shape` |
| B9 | `team.yaml` step 뒤·사본과 기록 전에 프로세스가 죽음 | 여러 subject `add`; 이어서 `check` · 같은 `add` · `sync` | check 2 · 재실행 2 · sync 0 | 죽은 상태: `team.yaml`에 모든 subject 선언, 사본·기록 없음, 끝 줄 없는 intent; 재실행 쓰기 0; `sync`가 사본·기록을 쓰고 intent를 닫음 | `check` `errors[]`가 subject마다 "skills out of sync"; 재실행 V28 subject마다 + `journal.resumed = <txn>`; `sync` `journal.resumed = <txn>`, `materialized` created = 죽은 subject들; 끝 상태 = 끊기지 않은 실행 = 단일 연속(둘째에서 죽고 `sync`)의 끝 상태 | `test_a_bundle_add_killed_after_team_yaml_recovers_like_a_single_add` |
| B10 | `--dry-run` | 여러 subject `--dry-run` | 0 | 0(skill cache 포함), fetch 0 | `applies: preview`·`fetched: []`·`journal.txn: null`; `composition`·`ops`·`materialized`·`resolved`·`treatment`·`files`·`warnings`·`errors`가 이어서 한 실제 실행과 같음; path: staging 0, `ops`는 `ts`만 다름 | `test_bundle_add_dry_run_writes_nothing_and_previews_the_real_change` |

### 16.5 충돌과 선택(규칙과 코드 구조가 어긋난 곳)
1. 규칙 9는 "materialization과 `team.yaml` 쓰기 사이"를 말한다. 코드는 `team.yaml`을 먼저 쓰고 사본·기록을 뒤에 쓴다. 그래서 끊기는 자리는 "`team.yaml` 뒤, 사본 전"이다. 복구 동사는 `add` 재실행이 아니라 `af skill sync`다(`add`의 계획은 멱등이 아니다 — 단일과 같다).
2. 규칙 3의 "seq/time 필드 제외"에 `expected_declaration_digest`를 더한다. 한 CAS는 모든 entry에 미리 본 digest 하나를 적고, 단일 명령 연속은 entry마다 그때의 digest를 적는다. 이 차이가 규칙 2(B2′)의 증거다.
3. 규칙 3의 비교에서 `warnings`·`fetched[]`·journal txn 수는 뺀다. 규칙 7(끝 집합에서 한 번)과 규칙 2(fetch·쓰기 한 번)가 단일 연속과 다르게 만든다. `materialized[]`의 순서는 이름 순(`BTreeMap`)이라 인자 순서가 아니다. 비교는 이름별로 한다.
4. 규칙 4와 A가 겹친다. 단일 명령도 세 경고 중 하나가 걸리면 출력이 바뀐다. 회귀 pin(B4)은 세 경고가 걸리지 않는 단일 명령이다.
5. 규칙 4의 "run마다 바뀌는 필드"에 더해, kit 빌드를 따르는 `treatment` digest·`hook_estimate_bytes`도 가린다. 스킬 변경 코드가 아니라 kit 자산·render 바닥에서 나온다. 같은 값에는 같은 표지를 붙여(before/after·dry/real 관계는 남긴다) 지금 바이너리(`c243ce8`)와 head 빌드 사이의 무관한 차이로 pin이 깨지지 않게 한다.
6. 규칙 6의 "이미 선언된 이름(V28)"은 `name@source` 형태의 것이다. path 형태에서 같은 상황은 V25(그 노드에 이미 붙음)·V23(팀 선언을 가림)이다 — 코드가 그렇게 나눈다. 표는 둘 다 고정한다.
7. A(3)의 "leaves (or makes)"는 이 명령이 바꾼 노드에만 적용한다. 바꾸지 않은 넘은 노드까지 매번 말하게 하면 staging 층 단일 `attach`의 출력도 바뀐다. 그 선택을 원하면 A3 행과 그 guard의 마지막 단언만 바꾼다.
8. A(1)의 "같은 W-S2"는 경고에 한한다. project 경로는 `shadows: ["kit"]`를 pin한다. 팀 경로에 같은 것을 pin하면 "pin 불변"을 어긴다. 그래서 팀 경로는 경고만 내고 pin은 `shadows: []` 그대로 둔다.
9. A(2)의 W-S8은 `add`·`attach`만 낸다(지시 범위). frontmatter 목록 읽기는 파서 확장이 필요하다. 지금 파서는 블록 목록을 "scalar 아님"으로 버리고 flow 목록을 문자열로 준다.
10. `--path`는 `name@source` 하나와는 그대로 쓴다. 여러 subject 각자의 `--path`는 만들지 않는다.
11. 여러 subject `name@source`의 `--composition`은 지금 parse가 받는 그대로 모든 subject에 걸린다. path 형태는 지금처럼 `--composition`을 받지 않는다. usage 문자열은 지금도 `name@source`의 `--composition`을 적지 않는다(이 변경 범위 밖).

12. 한 묶음은 끝 집합에서 판정한다(순차 `add`와 의도적으로 다른 점). `add x y`는 x의 `requires_skills`가 y일 때 성공할 수 있다 — `add x; add y`는 x 단계에서 y가 없어 실패한다. 같은 묶음에서 x의 폐쇄가 이미 붙이는 y를 직접도 붙여도 V25가 아니다. 단일 subject에는 차이가 없다.
13. 동작 변화 — 키와 같은 들여쓰기의 블록 목록(`requires:` 아래 들여쓰지 않은 `- a`)을 `af_install::frontmatter`가 읽는다(2026-11-14 검토 F5, W-S8의 frontmatter `requires` 읽기에 필요). 이 파서는 설치 index(`skills/index.json`의 `conflicts`·`description`)와 host export(`skill_export::derive`, W-S6)도 쓰므로 영향이 W-S8 밖에 미친다. 이전에는 그런 SKILL.md가 frontmatter 오류였다(index `conflicts`에 reason `frontmatter`, export는 W-S6으로 거부). 지금은 목록 값으로 읽혀 conflict가 없고 export도 된다(`requires` 키는 허용 목록 밖이라 export에서 벗겨진다). 그 밖의 scalar 규칙은 바꾸지 않았다: `strip_comment`는 따옴표를 인식하지 않는 이전 규칙 그대로다(`description: rock 'n roll # note` → `rock 'n roll`). guard는 `af-install`의 단위 시험 `frontmatter::an_unindented_block_list_is_the_value_of_the_key_above`·`skills::an_unindented_block_list_in_frontmatter_is_no_conflict`·`skill_export::an_unindented_block_list_in_frontmatter_derives`와 `frontmatter::a_comment_ends_a_scalar_even_after_an_unpaired_quote`다.

### 16.6 다루지 않는 것
- 여러 subject `attach`·`detach`, 형태가 섞인 명령의 허용(usage로 고정), subject마다의 `--path`·`--node`.
- tarball·https·path kind source의 여러 subject(guard는 git `file://` source만 쓴다; `fetched[]`의 tarball 행·path source 무행은 구현이 단일과 같게 둔다), 원격 https.
- W-S8을 `check`·`list`·`start` 배너에서 내는 것, 폐쇄로 붙은 스킬의 frontmatter `requires`, v1 `requires_by_architecture`, 읽히지 않는 frontmatter(파서 오류는 지금처럼 경고 없이 지나간다).
- `--node` 없이 등록만 하는 `add`의 W-S2·W-S8(해석되지 않아 두 경로 모두 말하지 않는다).
- 바꾸지 않은 노드의 per_node 재경고(`check`가 말한다), `update`·`sync`·`apply`·`remove`의 경고 변화.
- 동시 실행(두 여러 subject `add`가 lease로 직렬되는 것), CI principal·활성 run·linked worktree 거부(같은 `ready()` 관문이며 단일 guard가 고정한다), `team.yaml` 편집 거부(`declaration_edit`)의 여러 subject 판.
- `team.yaml` 뒤의 다른 자리(사본 일부를 쓴 뒤, 기록 전)에서 끊긴 경우. 계획이 파일 상태에서 다시 나오므로 같은 `sync`가 닫는다고 보지만, guard는 `team.yaml` 바로 뒤 한 자리만 만든다.
