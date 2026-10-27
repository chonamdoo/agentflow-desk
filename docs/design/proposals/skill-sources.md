# R14 제안 — 팀·자체 스킬의 노드 단위 추가·제거(skill sources): 출처 계층 · 결정적 주입 · 로드 증명 · 네 가지 사용자 경로 · host 중립 배포 (§0.1·§3·§5·§6·§7.1·§7.2·§8.3·§10.1·§10.4·§10.5·§10.6·§11·§12·§13·§15·§16·§17·§18·§18.2·§19·§20·§21 보강)

상태: **r0, 적대적 리뷰 전.** 정본(`docs/design/agent-flow-v2-design.md` v2.6; 다른 agent가 R12·R13 통합 r1과 v2.7을 쓰는 중)·`AGENTS.md`·다른 제안서·대응표는 이 문서에서 수정하지 않는다. 채택 시 §12의 절 목록을 정본에 반영한다. `.claude/worktrees/` 아래는 건드리지 않는다. 번호 체계: 이 제안의 결정은 `K-S<n>`(핵심)·`D-S<n>`(결정 필요), validator 코드는 `V22`부터(R11이 V21까지 씀; R12·R13 r1과 합칠 때 재배정), 경고는 `W-S<n>`, 공백은 `GS<n>`.
입력: 정본 v2.6(§1 원칙 6·§3·§5·§6·§7.1·§7.2·§8.3·§9·§10.1·§10.4·§10.5·§10.6·§11·§13·§15·§16·§16.2·§18·§20), 제안 `packaging-install.md` r1(§4.1 트리·§4.4 receipt·§4.5 skills·§5.1 install 순서·§5.4 uninstall·§7.2 1a/1b)·`composition-graph.md` r1(K1·K4·K8·§4.3 비구조 파라미터·§6 treatment digest·D-G16)·`multi-host.md` r0(K1–K5·§2.3 degraded·§3.2 adapter 10 동사·§3.5 표·§5.1·§5.2 `team.yaml`·D-H5·D-H14)·`multi-work.md` r0(§11 접점만)·`midrun-conversation.md` r1(K1·K8·K9·§2.1 분류표·§3.2 주입 지점·§4.1 recorder·D-R15 principal 유도), `AGENTS.md`, 대응표 `docs/regression-ledger/v2-mapping.md`(skills-prompt 43행·installer 행), 원장·guard·hook·skill 원문 `references/v1@b421c977/`(읽기 전용: `ledger.md` #4·#12·#17·#43·#44·#47·#49·#51·#69·#71·#95·#97·#98·#100·#101·#103·#106·#108·#109·#135·#147·#148·#150·#156·#157·#166·#176·#181·#209·#224·#227·#228·#232·#233·#242·#258·#265·#266·#270·#273·#344·#354·#362; `skills/agent-flow/SKILL.md`·`agents/openai.yaml`·`tdd/SKILL.md`·`UPSTREAM.md`; `profiles/_schema.yaml` `skills:`·`skill_sources:`; `hooks/record-skill-read.py`; `tests/test_custom_skill_install.py`(67·185·198·878·895·947·963·982·1007·1027·1121·1242·1323·1705)·`test_skill_catalog.py`(1·255·360·376)·`test_skill_source_refresh.py`(1·74–220)·`test_skill_matching.py`·`test_skill_scope.py`·`test_architecture_selection.py`·`test_architecture_skill_contract.py:520`), 외부 문서(§0.1 표). `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음. v1 코드는 실행·import하지 않았다.

**사용자 요구(원문 취지, 세 번에 걸쳐)**:
1. "팀 스킬이나 자체적으로 만든 스킬을 추가로 도입하고 싶을 때 넣고 빼고를 간편하게 하고 싶다. 이것도 고민돼야 한다." 맥락: 회사 동료들과 쓰는 프로덕트 수준, Claude만이 아니라 Codex·OMP·Pi 등 여러 host, 워크플로는 레고처럼 조립(§10).
2. "지금(v1)은 폴더에 스킬을 넣고 install할 때 쓰게 하거나, 없으면 로컬 기본(클린 아키텍처)이 동작하게 해놨는데, 팀 스킬을 자유롭게 추가했을 때 제대로 로드되는지 의문이었고, 다른 스킬과 중복되는지 한눈에 안 들어왔다. 원하는 것은 LangGraph처럼 워크플로의 해당 phase(노드)에서 작업할 때 내 스킬·로컬 스킬·팀 스킬을 자유롭게 넣고 뺄 수 있는 것, 그리고 LangGraph처럼 로드해야 할 것은 무조건 LLM에게 전달되는 형태." — **R14의 중심.**
3. "명령어로 스킬을 넣고 빼는 건 명령어를 다 외워야 해서 어렵다 — 어떻게 개선할 것인가." → CLI는 바닥의 결정적 API로 두고 사람이 쓰는 경로(대화·대화형 선택기·파일 편집·발견성)를 따로 설계한다.

판단 기준의 우선순위는 **사용자 체감**이다: (1) 붙였다고 믿은 스킬이 그 노드에서 전달되지 않는 것, (2) 무엇이 붙어 있고 무엇이 겹치는지 보이지 않는 것, (3) 넣고 빼는 데 드는 마찰(명령 암기·run 종료 대기·동료 간 불일치). 이 r0는 (1)을 구조로 닫고(제어기 주입 + ledger fact), (2)를 index·validator·한 화면 표시로, (3)을 네 경로가 한 API로 수렴하는 설계로 다룬다.

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 § |
|---|---|---|
| K-S1 | **스킬은 노드에 붙는 pin된 프롬프트 조각이다.** 붙는 곳은 composition graph의 `agent_step`·`review` 노드(§10.1 `skills[]`·§11 `attach`)뿐이며, 어느 노드에 무엇이 붙었는지는 선언 파일(팀 `team.yaml`·개인 `skills.local.yaml`)에 **명시**되고 `start`가 `bundle.pinned.skills`로 pin한다. "폴더에 두면 어디선가 활성"(v1 #109 배치 활성·profile `architecture.contract` 기본)은 폐지한다 — 배치는 **등록**이지 활성이 아니다 | §2.1–2.3·§2.6 |
| K-S2 | **결정적 주입.** 노드 invocation의 `render(ledger, invocation)`는 attach된 스킬의 주입 파일(기본 `SKILL.md` 본문) 바이트를 **반드시** 포함한다. 모델이 이름·설명을 보고 본문을 읽을지 고르는 host native 메커니즘(progressive disclosure)에 맡기지 않는다. 이것이 LangGraph 노드 코드가 프롬프트를 조립하는 방식의 v2 대응이며, hook·host 종류와 무관하게 degraded host(R12 K2)에서도 같은 바이트가 간다 | §0.1·§2.4 |
| K-S3 | **로드 증명은 제어기 fact다.** `continue`(Decision `render`/`spawn`)와 reviewer 기동이 `render.emitted{invocation, attempt, role, render_digest, bytes, skills[{name, sha256, bytes, reason}]}`를 기록한다. 자기 신고(skill-read marker·prose)가 아니다. 원칙 1 판정: controller 산출이므로 gate 입력 자격은 있으나 **`done` 전제가 아니다**(전달은 작업의 전제이지 증거가 아니다, V10 불변) — 쓰임은 감사·`af status`/`af skill list --node` 표시·treatment digest·측정(C-skill) | §2.5 |
| K-S4 | **한눈에 보기.** `af skill list [--node]`·`af skill show`·(5단계) `af composition show --resolved`가 노드별 스킬·출처 계층·digest·eval_status·바이트·shadowing·중복·host 노출을 한 표로 낸다. 같은 index를 validator(V22–V27)가 `af skill check`·`composition validate`·`start`에서 검사해 미해결·중복·예산 초과는 **오류**, shadowing·미부착 등록·host implicit 중복은 **경고(배너)**로 낸다. 조용히 빠지는 경로 없음 | §2.1·§3.5·§8 |
| K-S5 | **출처 계층 5 + 관측 1**: `kit`(바이너리 내장, (i) digest) / `team`(팀 저장소·tarball·경로, `team.yaml`에 commit+tree digest pin) / `project`(저장소 tracked 경로, `start` 시 `blob_oid` pin + `skill_changed` integrity flag) / `local`(`.agent-flow/local-skills/`, untracked, 이 clone) / `user`(상태 루트 `skills/`, 이 사용자의 모든 clone) + `host`(host 디렉터리의 외부 스킬 — 관측·표시만, attach 불가). 같은 이름 우선순위 `local > user > project > team > kit`, shadowing은 경고 + pin 기록, 팀이 `lock: true`한 스킬은 shadowing 불가(`start` rc 2) | §2.1 |
| K-S6 | **attach overlay = treatment 변경.** kit 그래프에 스킬을 붙이면 그래프 원문은 그대로이고 전개본·treatment digest가 바뀐다(`skills{name: sha}`는 이미 T의 입력, §10.6). 새 T는 `eval_status.json`에 없으므로 `custom{cause: attach_overlay}` — 배너 "미측정(스킬 attach)" + `source{overlay}` 기록. `--composition` 명시 대신 **팀 pin(`team.yaml.composition`)이 명시 선택으로 인정**된다(R12 §5.2) | §2.3·§6 |
| K-S7 | **크기 상한은 오류, 강등·절단 없음.** `policy.skills.max_bytes{per_skill: 32 KiB, per_node: 96 KiB, per_render: 192 KiB}`(잠정 `[추정]`) 초과는 `af skill check`/`start` 오류(V24). v1 external 예산의 "초과분은 offered로 강등"(#166)은 조용한 누락이라 폐기 | §2.4 |
| K-S8 | **host native 메커니즘과는 병존하되 중복 주입을 막는다.** attach된 스킬의 host 사본(adapter `export_skills`)은 **명시 호출 전용**(Claude `disable-model-invocation: true`, Codex `agents/openai.yaml allow_implicit_invocation: false`, OMP `disable-model-invocation`→`disableModelInvocation`, Pi `disable-model-invocation`)으로 내보낸다 — 사용자가 `/name`·`$name`으로 부를 수는 있지만 모델이 설명을 보고 자동 로드하지 않는다. 팀이 정책 파일을 둔 경우 덮지 않는다(#354). host가 그 플래그를 못 주면(Pi headless untrusted·generic) **export 생략 = degraded 표시**, 주입은 불변 | §2.4·§4 |
| K-S9 | **네 사용자 경로는 한 API로 수렴한다.** 대화(기본: entry skill이 자연어 → `af skill … --dry-run` 미리보기 → 채팅 확인 → 실행) · 대화형 선택기(TTY 전용 `af skill`, 1b) · 파일 직접 편집(`team.yaml`·`skills.local.yaml`·composition YAML → `af skill check`/`composition validate`/`start`가 파일·줄·키 오류 #300) · 발견성(`status`/`doctor` 제안, `af skill search`, 셸 자동완성). 넷 다 같은 `SkillChange` 계획 → 같은 validator → 같은 선언 바이트 → 같은 `bundle.pinned.skills`다(guard `test_four_entry_paths_produce_identical_declaration_bytes_and_pin`) | §3 |
| K-S10 | **`af skill *` 쓰기 동사는 설치 등급**(`install`과 같은 분류, lifecycle 면제 없음, §15 lease 아래). 활성 run이 있으면 선언 파일을 쓰지 않고 runtime root `skills-staging.json`에 **staging**(진행 중 run 무영향 고지)하고, 다음 `start`가 §15 lease 아래에서 같은 validator로 적용·보고한다(D-S6 권장; 대안은 단순 rc 2 차단). 진행 중 run은 bundle 사본으로 끝까지(§15) | §5 |
| K-S11 | **에이전트 독자 변경 금지는 prompt 계약 + 기록**이지 기계 증명이 아니다(R11 D-R15와 동형). 쓰기 동사는 CLI principal로 `authorized_by{kind ∈ {human(chat), harness}}`를 유도해 선언 journal·staging에 기록하고, CI principal은 거부(rc 2). 대화 경로는 미리보기(노드·스킬·출처·digest·중복/충돌·바이트·treatment 변화·적용 시점) 뒤 채팅 확인만 받는다 | §3.2 |
| K-S12 | **profile 라우팅은 흡수가 아니라 "보이는 둘째 출처"로 병존**(5단계). `routed` 스킬은 pin된 profile 라우팅 표 + pin된 plan rev 경로 + task 텍스트로 invocation마다 **결정적으로** 전개되어 `render.emitted.reason: routed:<profile>:<group>`으로 기록·표시된다(INV-1 안). 팀/로컬 스킬은 manifest `routing:` 선언으로만 라우팅에 참여한다. 배치만으로 활성되는 경로(#109)와 `project.yaml` 아키텍처 모드의 암묵 기본(#233)은 attach 선언으로 흡수 | §2.6 |
| K-S13 | **공급망**: 팀 source는 commit sha + 트리 내용 digest로 pin, 자료화는 `ls-tree`/`cat-file`(attribute·smudge·hook 없음)로, 설치 git env는 §7.2 규칙(hook·replace·graft 차단) + 사용자 자격증명만 허용. 스킬 동반 스크립트는 **분류된 실행 파일이 아니다** — kit은 실행하지 않고 gate 경로에 들어갈 수 없으며 worker가 돌리면 보통의 프로젝트 명령(sandbox 아래)이다. 제거는 receipt 소유분만, byte-exact 백업 뒤(#106·#157). 서명 검증은 5단계 옵션 | §7 |
| K-S14 | **주입 보장 ≠ 준수.** 팀/로컬 스킬은 1~5단계에서 항상 `custom` 배너. `default`는 §11 평가 경로·#409 사전등록 통과로만(원칙 6). 준수는 5단계 C-skill 하네스(고정 fixture 스킬의 관측 가능한 지시 → 행동 oracle, host × 주입 방식)로 잰다; `record-skill-read` hook은 **측정 전용**(중복 읽기율)이지 gate가 아니다 | §6 |
| K-S15 | **1a 최소 범위**: local/user/project 계층 + `skills.local.yaml`·`team.yaml` `skills[]/attach` 스키마 + `af skill add|remove|attach|detach|list|show|check` + `--dry-run` + overlay 로더 + `bundle.pinned.skills`·`render.emitted` + V22·V24–V27 + Claude export(파생 사본) + 대화 경로 entry skill 문안 + staging. 팀 source(git fetch·`source add`·`sync`·`update`·`doctor`)·Codex/OMP export·선택기·자동완성·`search`는 1b. routed 출처·`composition show --resolved`·C-skill·서명은 5단계 | §9 |

---

## 0.1 이 라운드에서 확인한 외부 사실 (LangGraph · Claude Code · Codex · OMP · Pi) — 코디네이터 사실관계 검증 포함

| 대상 | 확인한 것 | 출처 |
|---|---|---|
| **LangGraph** | 두 문서 host(`langchain-ai.github.io`·`docs.langchain.com`) 모두 이 컨테이너에서 DNS 해석 불가 → 인용 불가, **`[추정]`**. 알려진 모델: 노드는 State를 받아 부분 갱신을 돌려주는 개발자 함수이고, 모델 호출은 그 함수가 조립한 메시지로 이뤄지며 도구는 `bind_tools`로 모델에 붙는다. 따라서 (a) 노드가 돌면 그 코드가 넣은 프롬프트·도구는 **반드시** 들어간다(모델이 고르지 않는다), (b) State 전체가 자동으로 모델에 가는 것은 아니다(함수가 고른 것만), (c) 전달 ≠ 준수. **코디네이터 설명과 일치**하며 이 r0는 (a)(b)(c)를 그대로 전제로 쓴다. 정정 없음. 단 LangGraph에는 "skill"이라는 단위가 없다 — 노드 코드 = 프롬프트 조립이므로 v2의 대응물은 `render`이지 host skill이 아니다 | `[추정]`(이번 라운드 미열람) |
| **Claude Code skills** | 위치: enterprise(managed) `.claude/skills/`·personal `~/.claude/skills/`·project `.claude/skills/`(+조상 디렉터리, worktree root에서 멈춤; v2.1.277부터 worktree에 없으면 main checkout 것)·nested·`--add-dir`·plugin `<plugin>/skills/`(`/plugin:skill` namespace). 같은 이름 우선순위 **enterprise > personal > project**("`/deploy` runs the personal one"). **symlink 허용**("can be a symlink to a directory elsewhere … loads the skill once"). 로딩: "skill descriptions are loaded into context … full skill content only loads when invoked"; `disable-model-invocation: true` → 설명도 context에 없고 **사용자 명시 호출만**; `user-invocable: false` → 모델만; 한 번 로드되면 "stays there across later turns … does not re-read the skill file"; 압축 시 최근 호출분 재부착(각 5,000 토큰·합 25,000). **subagent preload는 예외**: "the full skill content is injected at startup". frontmatter: 모르는 키 무시, YAML 파싱 실패해도 로드, `allowed-tools`·`hooks`·`context: fork`·`paths`. 500줄 이하 권고. plugin: `.claude-plugin/plugin.json`+`skills/`, marketplace(git·GitHub·경로·URL, `#ref` pin), scope user/project/local(`enabledPlugins`), **project scope는 각자 설치 필요**("doesn't download it to their machines"), 버전 = manifest `version` → entry `version` → commit sha 12자, cache `~/.claude/plugins/cache/<mkt>/<plugin>/<ver>/`, `installed_plugins.json`·`known_marketplaces.json`, 플러그인은 "run code with your user privileges", `-p`에서 `/plugin` 불가(설치된 것은 로드), cloud 세션은 로컬 플러그인 미로드, 경로 탈출 거부 | https://code.claude.com/docs/en/skills , /plugins , /plugins/install , /plugins/loading |
| **Codex CLI skills** | `developers.openai.com` DNS 불가, GitHub API는 세션 바인딩 밖이라 거부 → 이번 라운드 **문서 미열람**. v1 원문으로 확인된 것: 프로젝트 `.agents/skills/<name>/`(#354 설치 위치), `agents/openai.yaml`의 `interface{display_name, short_description}`·`policy.allow_implicit_invocation: false`(`skills/agent-flow/agents/openai.yaml`), 명시 호출 `$agent-flow`·`/skills`, reviewer 격리 `-c skills.include_instructions=false`(#344), 사용자 경로 `~/.codex/skills/{skill}/SKILL.md`(android profile `skill_sources.roots`). `~/.agents/skills`·시스템 경로·우선순위·`[[skills.config]] enabled`·`$skill-installer`는 **`[추정]`**(1b Codex export PR에서 문서·소스로 확정) | `references/v1@b421c977/skills/agent-flow/agents/openai.yaml`, `tests/test_custom_skill_install.py:185-228,1705` |
| **OMP (oh-my-pi)** | `docs/skills.md`: 출처 우선순위 **native `.omp` user/project(100) > skillshare(95, `.omp/skills.lock.json`) > omp-plugins(90) > claude(80) > agent-plugins(75) > claude-plugins·`.agent[s]/skills`·codex(70) > opencode(55) > github `.github/skills`(30) > managed(5)**; 한 단계 `skills/<name>/SKILL.md`만 탐색. 같은 이름: 우선순위 → 등록 순서; **동일 사본(realpath·본문·frontmatter 같음)은 조용히 제거**, 다르면 상위가 bare 이름, 나머지 `<namespace>/<name>` + 경고. frontmatter `name`·`description`(native는 필수)·`hide`(비활성 아님)·`disableModelInvocation`(`disable-model-invocation`에서 정규화)·`enabled: false`(스캐너 건너뜀). 호출 `/skill:<name>`(`skills.enableSkillCommands`)·`skill://<name>[/<path>]`. 설정 `skills.enabled`·`customDirectories`·`ignoredSkills`·`includeSkills`·source 토글(`enableClaudeProject`…)·`disabledExtensions: [skill:<name>]`. trust·`--no-extensions`와 skill의 관계는 문서 밖 `[추정]` | https://github.com/can1357/oh-my-pi `docs/skills.md` |
| **Pi** | `docs/skills.md`: user/project skills 디렉터리(정확 경로는 settings·packages 문서, 이번 라운드 미열람 → `~/.pi/agent/skills`·`.pi/skills`는 R12 §0.1 trust 게이트 목록에서 `[추정]`)·`~/.agents/skills/`·`.agents/skills/`(cwd에서 조상으로, 저장소 루트에서 멈춤), "Directories containing `SKILL.md` are discovered recursively". **"Name collisions keep the first discovered skill and produce a warning"**(탐색 순서는 문서 밖). frontmatter: `name`(소문자·숫자·하이픈 ≤64)·`description`(≤1024, 없으면 미로드)·`license`·`compatibility`·`metadata`·`allowed-tools`(실험)·`disable-model-invocation`(명시 호출 전용). 호출 `/skill:name [args]`, `/reload`. 패키지(npm·git)로 배포 가능. trust: "Review unfamiliar skills … before granting project trust"; R12 §0.1 — print/json 모드에서 저장된 trust 결정이 없으면 보호 자원(`.pi/skills`·`.agents/skills` 포함)을 건너뜀 | https://github.com/badlogic/pi-mono `packages/coding-agent/docs/skills.md`, R12 §0.1 |
| **v1 원문** | `index.json{skills[{name, source: bundled\|project\|local, hosts, hash}], links[{host, path, status: linked\|copied\|skipped-user-modified\|skipped-existing\|skipped-host-root-symlink}], conflicts[{name, selected, ignored}]}`(`test_custom_skill_install.py:67,878,947,1242,1323`); 우선순위 **local > project > bundled**, 충돌은 기록(:878); project 스킬은 세 host 루트 전부에 링크·index에 본문 없음(:67); `hosts:` frontmatter로 host 제한(:895-945); `.agents/` 전체를 exclude하면 `npx skills add`가 둔 팀 스킬이 `git status`에서 사라진 실측 → installer 소유 entry만 exclude(:1007); `.agents/skills`는 공용 경로라 receipt 없는 같은 이름은 보존(:1323, #4); bundled host skill은 Codex implicit catalog 밖·팀 정책 파일 보존(:185-228, #354); `skill_sources[]{id, kind: host-managed\|fetch, roots[], url, ref}`(profile, :1705)와 fetch 캐시(`AGENT_FLOW_SKILL_CACHE`, `test_skill_source_refresh.py`: "main 같은 움직이는 ref를 SHA로 핀하는 것은 이 버그를 고치지 않는다 … 진짜 결함은 갱신 경로가 없다는 것"; 동시 refresh가 staging을 노출하지 않음, 실패는 마지막 publish 보존, 같은 id·ref라도 다른 url 재사용 금지); `local-skills/`는 "둔 것 자체가 선언"(`test_skill_catalog.py:255`, #109); symlink 중복은 1회 카탈로그(:360); 카탈로그 lock(`skills.lock`, schema 불일치는 strict, host·profile view별 drift); external vocabulary routing(`test_skill_matching.py`: "task wording alone offers but never requires", 바이트 예산 초과 강등); `record-skill-read.py`: "아무것도 차단하지 않는다 … Skill tool은 파일을 읽지 않는다 … 경로만 관측하면 정상 사용이 미사용으로 판정"; 아키텍처 선택 `project.yaml{architecture.mode: clean\|local\|pending}`("이 선택은 workflow 단계·순서·분기·완료 조건을 바꾸지 않는다 … 어떤 구조 규범을 필수로 적용하는가 하나뿐", pending을 조용히 clean으로 바꾸지 않음 #233) | `references/v1@b421c977/` |

**코디네이터 사실관계 중 정정·보강 1건**: "v1 #181 롤백의 원인 = 로드 비보장"은 반만 맞다. v1은 host가 본문을 읽었는지를 `record-skill-read` hook 관측으로 **게이트**했고, hook 없는 세션(Codex headless 등)은 관측이 생길 수 없어 영구 차단됐으며 그래서 `unavailable` 자기신고 탈출구로 낮췄다(원장 #181·#51 "read 관측 부재 영구 차단은 superseded"). 즉 결함은 "로드 비보장"에 "로드 **검증**을 host 관측에 의존"이 겹친 것이다. v2는 두 겹을 다 없앤다 — 제어기가 주입하므로 검증할 "읽기"가 없고(K-S2), 주입 사실은 제어기 fact다(K-S3). `record-skill-read`는 측정 전용으로만 남는다(K-S14).

---

## 1. 요구·제약

### 1.1 정본 §0.1에 추가할 R14 문안(제안)
| # | 요구 |
|---|---|
| R14 | 팀 스킬·자체 스킬을 composition graph의 **노드 단위**로 넣고 빼는 것이 명령 하나(또는 대화 한 턴)로 되고 되돌릴 수 있다. 붙은 스킬은 그 노드 invocation의 `render`에 **제어기가 반드시 주입**하며(모델 선택·host hook 비의존), 어떤 스킬(digest)이 어떤 invocation에 주입됐는지 ledger fact로 남는다. 어느 노드에 무엇이 어느 출처에서 붙었고 무엇이 겹치는지 한 표로 보이고, 숨은 기본값(배치 활성·profile 암묵 기본)은 없다. 동료는 팀 pin 파일로 같은 스킬 집합을 받으며, host(Claude·Codex·OMP·Pi·generic)마다 같은 바이트가 간다. 측정되지 않은 팀/자체 스킬은 쓸 수 있되 배너와 pin 기록이 남고 `default` 승격은 원칙 6 경로뿐이다 |

### 1.2 정본이 이미 정한 것(전제, 변경 불가)
- 원칙 1·2·6·7, INV-1~6, §10.4 "in-process 플러그인 노드 없음", 모델을 띄우는 kind는 `agent_step`·`review` 둘뿐(§13·§16.2), `skills[]`(name@sha)·`prompt_ref`는 render 입력(§10.1), treatment digest에 `skills{name: sha}` 포함(§10.6), skill `candidate`는 그래프 안에서 거부(§10.6·V15), subgraph 파라미터는 비구조만(`skills[]`는 enum, §10.4), V17(skill attach: registry·attach kind 호환·requires 합산), `custom` 그래프의 배너·pin·`source` 기록·digest 변경 확인(§10.4·§10.6).
- §11: `skills/<name>/SKILL.md + manifest.yaml`, 설치기가 내장 `assets/skills/`에서 추출해 receipt에 기록(단일 원천 #101·#108), `eval_status.json`은 배포 자산, 평가 경로 유형별, "실행 중 스킬 승격/퇴역은 진행 중 run에 영향 없음(bundle pin)".
- §13 4등급·`test_no_unpinned_executable_in_gate_path`; §15 install 트랜잭션·활성 run 중 install 차단·`uninstall`(receipt 소유분만); §7.2 보호 집합 (a)에 "편집 가능 설치 자산(`profiles/`·`skills/`·`templates/`·`bin/`)" 포함·런타임 기록 경로 제외; §8.3 `render`는 token 없으면 빈 출력(#232·#344), render 출력 크기를 ledger에 기록해 측정; §9 `composition_changed` flag(기본 block, 해제는 write_scope 명시 + 사람 승인).
- packaging r1: `.agent-flow/skills/<name>/`(receipt)·`local-skills/`·`project.yaml`(사용자 소유, receipt 밖), host skill root symlink 건너뜀(#4), `RECORDED_KIT_ASSET_TREES = (profiles, skills, templates)`, 1a skills 최소(entry + `core-stage1` 참조 skill + manifest), 1b `skills.install` 전체, "5단계: 외부 라우팅·`skills sync`".
- R12 r0(잠정): host adapter 닫힌 enum·10 동사, degraded mode 정식 상태, `team.yaml`(tracked, `.agent-flow/` exclude에 `!` 재포함, D-H5), 정확성 층은 host 무관(K1).
- R11 r1: 대화 입력의 분류는 에이전트 선언이고 제어기는 닫힌 동사의 구조적 전제만 검사; `authorized_by.kind`는 CLI principal 유도(D-R15); 인간 의사의 machine proof 없음(#162).

### 1.3 v1 사실 — "폴더에 넣으면 쓰이고, 없으면 로컬 기본"의 실체
사용자가 체감한 두 경로를 v1 원문으로 풀면:
1. **"폴더에 넣고 install"** = (a) 저장소 `skills/<name>/`(팀, tracked) 또는 `.agent-flow/local-skills/<name>/`(개인, untracked)에 두면 install이 index에 올리고 세 host 루트에 링크한다(:67·:878); (b) **활성화**는 별개의 세 축 — profile `required_review` group의 selector(task_terms·path_globs·concerns, #135), 스킬 frontmatter 선언(`workflowPhases`·`requires`), 그리고 **배치 자체**(`local-skills/`·`skills/`는 "둔 것 자체가 선언", #109·`test_architecture_skill_contract.py:520`). 즉 팀 스킬이 "제대로 로드되는가"는 세 축 중 어느 하나에 걸렸는가의 문제였고, 걸린 뒤에도 전달은 runner가 phase 프롬프트에 **경로를 적는** 것이었다(`UPSTREAM.md`: "Phase prompts instead resolve `.agent-flow/skills/<name>/SKILL.md`") — 본문을 읽는 것은 에이전트 몫이며 읽었는지는 `record-skill-read` 관측(#181)으로만 알았다.
2. **"없으면 로컬 기본(클린 아키텍처)"** = profile `architecture.contract: clean-architecture-core` + `project.yaml{architecture.mode}`의 조합(#233). `pending`이 조용히 `clean`이 되지는 않지만(#233 guard), 어느 phase에 어떤 규범 스킬이 붙는지는 profile·mode·dependency closure(#47·#49)의 합성 결과라 파일 하나로 보이지 않았다.
3. **중복이 안 보였던 이유**: index의 `conflicts[]`는 install 출력에만 있고 phase 단위가 아니다; host 쪽 중복(개인 `~/.claude/skills`가 project를 가리는 것, OMP가 `.claude`·`.agents`·`.omp` 셋을 다 읽는 것)은 index 밖이다.

### 1.4 AGENTS.md "하지 않을 것"과의 대조
| 항목 | 이 제안 |
|---|---|
| 사전 차단 2규칙 밖 확장 금지 | 확장 없음. `af skill *`은 설치 등급이라 사전 차단과 무관 |
| lifecycle 면제에 새 명령 금지 | `af skill *`·`af composition *`은 비면제(§8.3 분류) |
| 손상·미지원 스키마를 빈 상태로 읽기 금지 | 선언 파일·index·staging·receipt 손상은 오류(빈 attach로 읽지 않음, V27) |
| 4등급 밖 실행 파일 금지 | 스킬 동반 스크립트는 분류 대상이 아니며 gate 경로 진입 불가(§7.3) |
| 자기 신고를 완료 증거로 쓰지 않음 | 로드 증명은 제어기 fact이고 `done` 전제가 아님(K-S3) |
| 메모리 엔진·자동 승격 금지 | `default` 승격은 원칙 6 경로뿐(K-S14); 팀 eval registry는 5단계 재제안(D-S14) |

---

## 2. 모델: 스킬 = 노드에 붙는 pin된 프롬프트 조각

### 2.1 출처 계층(tier)·우선순위·shadowing
| tier | 정본 바이트 위치 | 등록 방법 | 공유 | 신뢰·pin | eval_status |
|---|---|---|---|---|---|
| `kit` | 바이너리 `assets/skills/<name>/` → 추출 `.agent-flow/skills/<name>/`(receipt, §4.4) | 내장 | kit 버전 | (i) `kit.artifact_digest` 하나로 pin | registry(`candidate|optional|default|…`) |
| `team` | 팀 source(git·tarball·경로) → 캐시 `<state root>/skill-cache/<source_id>/<commit>/` → 자료화 `.agent-flow/team-skills/<name>/`(receipt, untracked, 기계 로컬) | `team.yaml.skills[]{name, source, path, commit, digest}` | `team.yaml`(tracked) | source pin = commit sha + 트리 내용 digest(§7.1) | `custom` |
| `project` | 저장소 tracked 경로(권장 `.agent-flow/project-skills/<name>/`, D-S2) | `team.yaml.skills[]{name, source: repo, path}` | git | `start`가 `blob_oid`·`last_commit`·`author`를 pin(§10.4 custom 그래프 `source`와 동형) + `evidence.integrity.skill_changed` | `custom` |
| `local` | `.agent-flow/local-skills/<name>/`(untracked, receipt 밖, 이 clone) | **배치 = 등록**(v1 그대로) | 없음 | 사용자 소유; `start`가 내용 digest pin | `custom` |
| `user` | 상태 루트 `<AGENT_FLOW_STATE_ROOT>/skills/<name>/`(P5) | 배치 = 등록 | 없음(이 사용자의 모든 clone) | 동일 | `custom` |
| `host`(관측) | host 디렉터리의 외부 스킬(`.agents/skills/*`·`~/.claude/skills/*`·`~/.codex/skills/*`·`.omp/skills/*`·`.pi/skills/*` 중 kit이 만들지 않은 것) | index가 **관측만**(이름·경로·digest) | — | 없음 | attach 불가 — 붙이려면 `af skill add ./.agents/skills/x`로 `project`/`local` 등록 |

- **우선순위(같은 이름)**: `local > user > project > team > kit`. v1 `local > project > bundled`의 확장(#878 행 계약 유지). 해석은 index가 1회 하고 결과(tier·digest)를 `bundle.pinned.skills[name]{tier, shadows[{tier, sha256}]}`에 기록한다. shadowing은 **W-S2 경고**(`af skill check`·`start` 배너·`af skill list`의 `shadows` 열). 팀이 `team.yaml.skills[].lock: true`로 잠근 이름은 local/user가 가릴 수 없다 — `start` rc 2 + 어느 파일이 가리는지(V23). host tier와 같은 이름(예: 개인 `~/.claude/skills/tdd`가 project `tdd`를 Claude 안에서 가림 — Claude 규칙 "personal over project")은 W-S3 경고(kit이 host 우선순위를 바꿀 수 없으므로 표시만; 주입은 영향 없음).
- **이름 규칙**: Pi 제약(`[a-z0-9-]`, ≤64)을 공통 하한으로 채택(모든 host에 export 가능). 벗어나면 V27 오류(v1 `Demo.Skill_name` 류 copy fallback 폐기 — 파생 사본 이름을 바꾸면 digest 추적이 깨진다).
- **tier는 선언·배치로 정해지고 경로로 추론하지 않는다**: `.agents/skills/`에 팀이 둔 스킬은 `host` 관측이지 `project`가 아니다(사용자가 `af skill add` 하기 전까지). 이것이 v1 "`.agents/skills`는 공용 경로"(#4·:1323)의 v2 표현이다.

### 2.2 선언 파일(정본)과 index(파생)
**`.agent-flow/team.yaml`**(R12 §5.2의 파일을 확장; tracked; `start`가 1회 읽어 `bundle.pinned.team`으로 pin):
```yaml
schema: 1
kit: {min_version: "2.0.0-alpha.7"}
composition: {id: core-stage1, version: 1, digest: "<sha256 원문>"}
skill_sources:                                   # 1b
  - {id: sec, kind: git, url: "git@github.com:org/sec-skills.git", ref: main, commit: "<40hex>"}
  - {id: shared, kind: tarball, url: "https://…/skills-2026.10.tar.gz", sha256: "<64hex>"}
skills:
  - {name: security-review, source: sec, path: skills/security-review, digest: "<64hex>", lock: true}
  - {name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules}
  - {name: tdd, source: kit}                      # kit 스킬도 attach 하려면 여기 또는 attach에 이름만
attach:
  core-stage1@1:
    work:   [house-rules, tdd]
    review: [security-review]
policy:
  skills: {max_bytes: {per_skill: 32768, per_node: 98304, per_render: 196608}, shadowing: warn|refuse, local_detach: allow|refuse}
```
**`.agent-flow/skills.local.yaml`**(untracked, 사용자 소유, receipt 밖 — `profiles/<id>.local.yaml`과 같은 지위): `skills[]{name, source: path, path}`(local/user 배치 밖의 임의 경로 등록)와 `attach{}`·`detach{}`(개인 실험). `detach`로 팀 attach를 빼는 것은 `policy.skills.local_detach`(기본 `allow` + 배너 + treatment 변화 표시; D-S8).
- 규칙: strict 키(#300 — 중복·비문자열·merge 키·모르는 키는 파일·줄·키 오류, V27), 절대 경로·비밀·host 등록 문자열 금지(R12 validator와 동일), `attach` 키는 **선언 path**(전개 전 노드 이름; subgraph 안은 `fan_out.each/task-core/work`처럼 서브그래프 id로 적고 모든 인스턴스에 적용), 값은 이름 목록(순서 = 주입 순서).
- **index**(`.agent-flow/skills/index.json`, 기계 로컬 파생, v1 스키마 확장): `skills[{name, tier, path, sha256, bytes, inject[], manifest{attach, requires_skills, host_delivery, routing?}, eval_status, shadows[], attached_to[{composition, node}], hosts_exported[{host, path, mode, digest, status}]}]`, `conflicts[]`, `host_observed[]`, `generated_at`, `kit_generation`. `af skill list`는 index의 투영이고 `af skill check`는 index + 선언 + composition을 V22–V27로 검사한다. index 손상·schema 불일치는 재생성 대상이지 "빈 attach"가 아니다(v1 lock strict 규칙 :376 유지).
- 캐시(`<state root>/skill-cache/`)는 v1 `AGENT_FLOW_SKILL_CACHE` 계약(`test_skill_source_refresh.py`)을 **계약 테스트로 이관**: 첫 sync가 commit을 기록, refresh 없이는 캐시 고정, refresh가 움직인 ref를 받되 실패 시 마지막 publish 보존, 동시 refresh가 staging을 노출하지 않음, 같은 `(id, ref)`라도 다른 url은 재사용 금지, 미공개 legacy 디렉터리 무시.

### 2.3 노드 단위 attach — overlay, kit 그래프와의 관계, treatment digest
- **overlay 로더**: 로드 시 그래프 원문 → subgraph 전개(§10.4) → **attach overlay 적용**(`team.yaml.attach` ∪ `skills.local.yaml.attach` − `skills.local.yaml.detach`) → 노드 `skills[]`에 `name@sha`로 append(선언 순서; 그래프 YAML이 이미 적은 `skills[]`가 앞) → `requires_skills` 전이적 폐쇄를 뒤에 append(`reason: dependency_of:<name>`, 순환은 V25 오류) → `digest_expanded`·treatment digest 계산. 그래프 **원문 digest는 불변**(kit 그래프를 복사·포크하지 않는다 — §10.4 "구조 변형은 다른 subgraph"와 정합: `skills[]`는 노드 param이지 노드·엣지 존재가 아니다).
- **허용 kind**: `agent_step`·`review`만(V26; manifest `attach: agent_step | review:<angle>`가 그 kind와 호환해야 함 — V17 확장). `review` attach는 reviewer 프롬프트 템플릿(v1 `templates/_shared/review/*.md`)의 angle 본문으로 주입된다.
- **treatment**: `T' = sha256(canonical{…, skills{name: sha}, …})`는 attach로 바뀐다. `eval_status.json`에 `T'`가 없으면 상태는 **`custom{cause: attach_overlay, overlay{team: {path, blob_oid}|null, local: {sha256}|null}}`**(§10.6 `custom`에 cause 추가; 기존 `custom`은 `cause: local_graph`). 표시: 배너 "미측정(스킬 attach: work+2, review+1)" + `bundle.pinned.graph.eval_status: custom`. `start`는 `--composition` 없이도 **`team.yaml.composition`이 있으면 그것을 명시 선택으로 인정**(R12 §5.2 "team은 명시의 아래"의 구체화 — `enabled.default = null`에서도 rc 2가 아니다; `test_start_without_composition_lists_and_exits_2_while_default_is_null`은 "팀 pin도 없을 때"로 좁힌다 — 원장 번호 없음, §18 guard 비고 수정).
- **같은 id의 직전 run과 overlay가 다르면** `custom` 그래프의 `--composition-digest` 확인과 같은 경로 — 단 배너·`status.detail`로 diff(추가·제거 스킬)를 보여주고 확인 플래그는 `--skills-digest <sha>`(D-S4: 확인 생략 대안은 "overlay는 선언 파일이라 사용자가 이미 편집했다"는 논거; r0는 custom 그래프와 **같은 규칙**을 권장 — 동료의 `git pull`로 조용히 바뀌는 경우가 정확히 이 확인이 잡는 것).
- **V15 "skill `candidate` 거부"의 재해석**: kit 스킬의 registry 상태가 `candidate`면 그래프 안 attach 거부(불변). 팀/로컬 스킬은 registry에 없으므로 `candidate`가 아니라 `custom`이며 거부 대상이 아니다(배너 대상). 이 구분을 §10.6 표에 한 행 추가.

### 2.4 결정적 주입 — render 계약
```
render(ledger, invocation, role) =
  header(run, node path, phase, 결속 spec rev·plan rev, 허용 동사, 금지 사항)        — §8.3·R11 §3.2 그대로
  + prompt_ref 본문(bundle 사본)
  + for s in node.skills (pin 순서):
      "<<<skill name=<s.name> tier=<tier> sha256=<sha> bytes=<n> eval=<status> reason=<attached|dependency_of:x|routed:p:g>>>>"
      + inject 파일 본문(기본 SKILL.md; frontmatter 블록은 제거, 본문 바이트 그대로)
      + "files: " + available[]{bundle 상대 경로, sha256}   (SKILL.md가 참조하는 동반 파일 — 읽기는 에이전트가 함, 아래)
      + "<<<end skill <s.name>>>>"
  + 결속 상태 fact·그 scope receipt 요약 + handoff(§8.3)
```
- **무엇이 "무조건 전달"인가**: manifest `inject[]`(기본 `[SKILL.md]`)의 파일 바이트. 동반 파일(`references/*.md`·`scripts/*`)은 **목록과 digest**만 들어가고 본문은 에이전트가 필요할 때 읽는다 — Agent Skills 규약(SKILL.md가 언제 무엇을 읽을지 지시)과 같고, 저자가 반드시 들어가야 한다고 보는 파일은 `inject[]`에 추가한다(예산에 산입). 구분자는 host 비의존 평문이며 digest를 담아 측정·감사가 어느 바이트가 갔는지 재구성할 수 있게 한다.
- **크기 상한(K-S7)**: `policy.skills.max_bytes{per_skill, per_node, per_render}` 기본 32/96/192 KiB(`[추정]` — Claude "500줄 이하" 권고 ≈ 20–30 KiB, v1 external 예산 24,000 B; C-skill·R2 render 크기 지표로 재판정). 초과는 `af skill check`/`composition validate`/`start`의 **오류**(V24: 어느 노드·어느 스킬·얼마)이며 절단·강등·조용한 제외는 없다. policy는 pin 뒤 낮출 수만 있다(V14와 같은 모양).
- **중복 주입 방지**: (1) 같은 노드에 같은 이름 두 번 → V25 오류(overlay 병합 뒤 검사); (2) 같은 스킬을 여러 노드에 붙이는 것은 허용(invocation마다 주입); (3) host native 사본은 **명시 호출 전용**으로 내보내 모델이 자동 로드하지 않게 한다(K-S8, §4); (4) 한 attempt 안에서 본문은 **한 번**: `continue`가 Decision `render`(새 attempt)를 낼 때와 hook 재주입(`session-render`, 1b; `af render --task` + token)에서만 본문을 내고, 같은 attempt 안의 후속 `continue` 출력은 "skills delivered at seq N (digest …) — 다시 보려면 `af render --task <id>`" 참조 한 줄로 바꾼다(D-S17; 1단계 bound host 세션 worker가 `continue`를 여러 번 부를 때 토큰이 선형으로 새는 것을 막는다); (5) 압축 뒤 재주입은 §8.3 경로(1a: `continue` `additionalContext`는 참조 줄 + 허용 동작; 1b: `session-render`가 본문 포함)이고 degraded host에서는 entry skill "매 턴 `af status`" 규칙 + `af render --task`로 에이전트가 다시 받는다 — 어느 경로든 바이트는 INV-2로 같다(`render`는 ledger·bundle의 순수 함수).
- **host native와의 관계(K-S8)**: 둘 다 쓴다. 제어기 주입이 정본이고 host 사본은 (a) 사용자의 명시 호출(`/name`·`$name`·`/skill:name`) 편의, (b) 동반 파일을 host 안에서 `skill://`·경로로 읽는 편의, (c) entry skill `agent-flow`(원래부터 `disable-model-invocation: true`)의 자리다. host가 플래그를 지원하지 않거나(Pi headless untrusted → 보호 자원 건너뜀) adapter가 없으면(generic) export는 없고 **주입은 그대로** — 이것이 R12 K1·K2와 정합하는 지점이며 `run.created.host_compat.degraded_delta`에 `skill_export: none`을 추가한다.
- **reviewer**: `review` 노드의 angle 프롬프트에 attach 스킬 본문을 제어기가 넣는다. reviewer는 `--safe-mode`·`skills.include_instructions=false`·`project_doc_max_bytes=0`으로 돌므로 host native 중복이 없다(#232·#344 유지). 기록은 `render.emitted{role: reviewer}`로 하고 `review_evidence` 스키마(#180·#206 봉인)는 건드리지 않는다.

### 2.5 로드 증명 — fact와 원칙 1 판정
- `bundle.pinned.skills{<name>: {sha256, tier, bytes, inject[], available[], source{kind: kit|git|tarball|path|repo, id?, url?, commit?, path?, blob_oid?, last_commit?}, eval_status, shadows[], host_delivery, attached_to[{path}]}}` — `start`가 1회 기록. 이후 `status`/`continue`는 index·선언 파일을 **재해석하지 않는다**(INV-1; G8 profile pin과 같은 모양). bundle 사본에 스킬 디렉터리가 들어간다(§10 "run 시작 시 bundle로 복사").
- `render.emitted{invocation, attempt|null, role: worker|reviewer, render_digest, bytes, prompt_ref{ref, sha256}, skills[{name, sha256, bytes, reason: attached|dependency_of:<name>|routed:<profile>:<group>}], budget{per_node_max, used}}` — `continue`가 Decision `render`/`spawn`을 낼 때(§6 표: `continue`는 lifecycle이며 쓰기 주체), reviewer launcher가 기동 직전에 기록. (invocation, attempt, role)당 1건; hook 재주입·`af render` 호출은 기록하지 않는다(hook은 쓰지 못하고 `render`는 일반 명령·쓰기 없음 — 같은 바이트임은 INV-2가 보장). 1단계 host 세션 worker(제어기가 spawn하지 않음)도 `continue`가 render를 **출력하는 시점**이 있으므로 같은 규칙.
- **원칙 1 판정**: `render.emitted`는 harness/profile이 고정한 제어기 산출이므로 gate 입력 **자격**은 있다. 그러나 (a) `done` 전제에 넣지 않는다(V10 불변) — "스킬이 전달됐다"는 작업의 전제이지 완료 증거가 아니고, 제어기가 항상 전달하므로 전제로서 공허하다; (b) 전달 **불가**는 runtime이 아니라 `start`에서 잡는다(bundle에 모든 attach 스킬이 있고 예산 안이어야 run이 생긴다, V22·V24) — run 중 bundle 사본 손상은 기존 `blocked(bundle_invalid)`; (c) 쓰임은 감사(`af export`), 표시(`af status`의 "injected: house-rules@a1b2 tdd@c3d4"·`af skill list --node work --run <id>`), treatment·측정(C-skill)이다. **자기 신고가 아니라는 것**이 요점이지 "gate로 쓴다"가 아니다.
- `evidence.integrity.skill_changed{paths[]}`: diff(`base_oid..HEAD`, 1단계 `integration_base_oid..int HEAD`)가 **attach된 project 스킬의 tracked 경로**나 `team.yaml`·`skills.local.yaml`(tracked면)을 건드리면 기본 `block` — 에이전트가 PR로 다음 run의 자기 지시를 바꾸는 경로를 막는다(§9 `composition_changed`와 같은 해제 규칙: write_scope 명시 + `approval.spec_item(authorized_by=human)`). R12 `team_pin_changed`와 r1에서 합친다.

### 2.6 profile 라우팅과의 관계 — 암묵 fallback 금지
정본 §10.4는 "profile 기반 필수 skill 라우팅(#109·#95·#362·#135·#227·#273, local skill은 배치만으로 활성)은 validator 밖에서 **불변**"이라 적는다. R14는 이 문장을 다음과 같이 나눈다(채택 시 §10.4 개정):
| v1 경로 | 처분 | 이유 |
|---|---|---|
| 배치만으로 활성(#109 `local-skills/`, `test_architecture_skill_contract.py:520` `skills/`) | **폐지 → 배치 = 등록**(`af skill list`에 `attached: —`로 보임, `start`·`check`가 W-S1 "등록됐지만 어느 노드에도 안 붙음" 배너) | 사용자 요구 2의 "숨은 기본값" 그 자체. 등록은 남겨 `af skill add ./…` 없이 폴더만 둬도 한 명령으로 붙일 수 있게 함 |
| profile 필터가 bundled만 거르고 local/project 링크 유지(#95) | 유지 | 등록·export는 reinstall을 견딘다 |
| local skill 사본을 managed checkout에 전달(#362) | 유지(3단계) | host 사본·동반 파일 읽기용; 주입은 bundle에서 |
| profile `required_review` group selector·비활성 profile 비라우팅·병합 보존(#135), 명시 의도 라우팅(#227), 계획 경로 라우팅(#273), dependency closure(#47·#49) | **병존 — `routed` 출처(5단계)**: pin된 profile 라우팅 표 × pin된 plan rev의 write_scope/planned paths × task 텍스트를 invocation 진입 시 결정적으로 전개해 `node.skills[]`에 append(`reason: routed:<profile>:<group>`). 결과는 `render.emitted`·`af skill list --node --run`에 보인다. 대상은 **kit·profile 선언 스킬**뿐이며 팀/로컬 스킬은 manifest `routing:{task_terms, path_globs, phases}` 선언으로만 참여 | INV-1 안(입력이 전부 pin·ledger), 가시성 확보, 원장 유지. 흡수(전부 정적 attach)는 수십 개 플랫폼 스킬을 노드마다 손으로 붙이게 해 기각(§10) |
| external vocabulary routing(host에 깔린 외부 스킬을 어휘로 offered/required, #148·#166 예산) | **1~4단계 없음, 5단계 재제안**(host tier 관측 + 어휘 라우팅은 "모델 선택형"의 한 변종이라 K-S2와 긴장) | 재제안 시 required는 attach와 같은 주입·예산·오류 규칙 |
| `project.yaml{architecture.mode}`(#233) | **흡수(5단계)**: `clean` = kit `clean-architecture-core` + 플랫폼 스킬 attach, `local` = project 스킬 attach, `pending` = 아무것도 안 붙음 + 배너. 파일은 1b install이 읽어 attach 선언으로 **이관 안내**(자동 변환 없음, 원본 보존 #233) | "없으면 로컬 기본"의 소멸 |

### 2.7 manifest.yaml 스키마(§11 확장)
```yaml
name: security-review
version: 3                               # 팀 저자용 표시값; pin은 digest
attach: review:security                  # agent_step | review:<angle>
inject: [SKILL.md]                       # 반드시 주입할 파일(바이트 예산 산입)
requires_skills: [codebase-design]       # 전이적 폐쇄를 같은 노드에 주입(reason: dependency_of)
requires: []  / produces: []             # 노드 계약 합산(V08·V17, 불변)
cost_hint: {bytes: 18000}
host_delivery: explicit                  # explicit(기본) | implicit | none
hosts: [claude, codex, omp, pi]          # export 제한(v1 `hosts:` 유지)
routing: {task_terms: [], path_globs: [], phases: []}   # 5단계, 선언 없으면 라우팅 불참
skip_when: [] / requires_docs: []        # v2.3 그대로
```
- manifest 없는 스킬(upstream·`npx skills` 형식 = `SKILL.md` frontmatter만)은 **허용**: `attach`는 attach 선언이 정하고, `inject` 기본 `[SKILL.md]`, `requires_skills`는 frontmatter `requires:`(v1 로컬 필드)에서 읽는다. frontmatter 파서는 Rust 하나(#166 fixture 유지).
- 스킬 디렉터리에 `agents/openai.yaml`이 있으면 Codex export가 그것을 그대로 쓴다(#354).

---

## 3. 사용자 경로 — 네 가지가 한 API로 수렴

### 3.1 바닥 API: `SkillChange` 계획 → 미리보기 → 적용
| 명령 | 효과 | 분류 | 단계 |
|---|---|---|---|
| `af skill add <name>[@<source>][@<ref>] \| <path> [--node <path>…] [--local] [--dry-run] [--staged]` | 등록(team.yaml 또는 skills.local.yaml) + 자료화 + host export + (있으면) attach. `<path>`는 저장소 안이면 `project`, 밖이면 `local`(복사) | 설치 | 1a(경로)·1b(source) |
| `af skill remove <name> [--local] [--detach] [--dry-run]` | attach 참조가 남아 있으면 거부(`--detach`로 함께), 선언 삭제 + receipt 소유 사본·export 링크 삭제(byte-exact 백업) | 설치 | 1a |
| `af skill attach <name> --node <path> [--composition <id@ver>] [--local] [--dry-run] [--staged]` / `detach` | 선언 파일 `attach{}` 편집(팀 기본, `--local`이면 개인) | 설치 | 1a |
| `af skill list [--node <path>] [--composition <id>] [--run <id>] [--json]` | index 투영: 노드별 스킬·tier·digest·bytes·eval·shadows·exported hosts·(run 지정 시) `render.emitted` 기준 실제 주입 | 일반(읽기) | 1a |
| `af skill show <name>` | 한 스킬의 전부(파일·digest·attach 지점·export·source·eval) | 일반 | 1a |
| `af skill check [--composition <id>]` | 선언 + index + composition을 V22–V27로 검사(쓰기 없음). 5단계 `composition validate`에 합류 | 일반 | 1a |
| `af skill source add <url\|path> [--id] [--ref] [--sha256]` / `remove` / `list` | `team.yaml.skill_sources[]` | 설치 | 1b |
| `af skill sync [--refresh]` | `team.yaml`이 선언한 것을 자료화·prune(receipt 소유분만), `--refresh`만 네트워크 | 설치 | 1b |
| `af skill update [<name>\|--all] [--to <ref>] [--dry-run]` | source의 ref를 다시 풀어 commit·digest 갱신(team.yaml 편집) | 설치 | 1b |
| `af skill search <term> [--refresh]` | index + 등록 source 카탈로그(캐시) 검색 | 일반 | 1b |
| `af skill`(인자 없음, TTY) | 대화형 선택기(§3.3) | 설치(확정 시) | 1b |
| `af skill apply` | staging을 적용(활성 run 없을 때; `start`도 자동 적용) | 설치 | 1a |

- 모든 쓰기 동사는 **같은 내부 경로**: `plan(선언 + index + composition) → SkillChange{ops[], warnings[], errors[], budget{before, after}, treatment{before, after}, applies: now|staged}` → `--dry-run`이면 JSON 출력·쓰기 0 → 적용은 §15 트랜잭션(journal → staging 쓰기 → rename → receipt → index) → 자기 검증(`check` rc 0). `--dry-run`은 네트워크도 쓰지 않는다(1b source는 캐시만; 캐시에 없으면 "refresh 필요"로 계획).
- 적용 결과는 선언 journal `<common>/agent-flow/skills.journal.jsonl`(runtime root, append-only)에 `{ts, op, by: authorized_by, before_digest, after_digest, path}`로 남는다 — 되돌리기·감사·"누가 붙였나"의 근거(ledger가 아니다: run 밖 사건).

### 3.2 대화 경로(기본)
- **entry skill 문안(1a)** — R11 §2.1 분류표에 **C9 "스킬 넣기·빼기·갱신"**을 추가한다: "구현 단계에 팀 보안 리뷰 스킬 붙여줘/빼줘" → (1) `af skill list --node <추정 노드>`로 현재를 읽고, (2) `af skill attach <name> --node <path> --dry-run`으로 **미리보기**를 받아 사용자에게 보인다(노드·스킬·출처 tier·digest·바이트·예산 전후·중복/shadow/host-implicit 경고·treatment 변화·"진행 중 run에는 무영향, 다음 run부터"·활성 run이면 "staged"), (3) 사용자의 채팅 확인 뒤에만 같은 명령을 `--dry-run` 없이 부른다, (4) 결과 journal 줄과 `af skill list --node`를 보고한다. 노드가 불분명하면 **묻는다**(R11 K8 규칙). 질문("지금 뭐 붙어 있어?")은 읽기 명령만. 금지: 확인 없는 쓰기, `--staged`를 사용자 모르게 쓰기, 선언 파일을 에이전트가 직접 편집하기(`skill_changed` flag가 잡는다).
- **authorized_by(K-S11)**: 쓰기 동사는 R11 D-R15와 같은 CLI principal 유도 — bound 대화 세션 → `human(chat){session_id, turn_ref|null}`, harness → `harness`, CI(TTY·host env 없음) → **거부 rc 2**(스킬 집합은 사람의 결정). 기계 증명은 없다(#162) — 통제는 prompt 계약 + journal + `start` 배너("이번 run의 overlay는 세션 S가 턴 T에 바꿈") + C-skill 사후 검사. **에이전트 독자 변경 금지**는 따라서 "prompt 계약으로 금지, journal·배너로 사후 가시, 기계적으로는 막지 못함"으로 정직하게 적는다(D-S7).
- **활성 run 중**: entry skill은 미리보기에 "활성 run R 진행 중 — 지금 run은 bundle pin으로 불변, 변경은 staging되어 다음 `start`에서 적용"을 포함하고 `--staged`를 붙인다(§5). 사용자가 "지금 run에 바로"를 원하면 그것은 **R11의 revision이 아니라 새 run**이다(스킬은 treatment이고 run 중 교체 불가 — §2 Ext→Control 계약) — entry skill이 그렇게 답한다.
- 존재 검사 guard `test_entry_skill_has_skill_change_preview_and_confirm_rules`(행동은 C-skill·C-mid S-skill strata).

### 3.3 대화형 선택기(TTY, 1b)
- `af skill`(인자 없음) + stdin/stdout이 TTY + `--ci` 아님일 때만. 흐름: composition 선택(팀 pin 기본) → 노드 목록(attach 가능 kind만) → 노드별 "붙음/붙일 수 있음"을 tier별로 묶어 토글 → 미리보기(`SkillChange` 같은 JSON을 표로) → 확정 → **같은 적용 경로**. 비TTY·CI는 rc 2 + 비대화형 명령 안내.
- 구현: 입력 프롬프트 crate 하나(`inquire` 또는 `dialoguer` — multi-select·confirm이면 충분, `ratatui` 전체 TUI는 과함; `[추정]` 선택은 1b PR에서 `cargo deny`·의존 트리 크기로 확정, D-S12). 공급망: (i) 바이너리의 의존 트리가 늘어난다 — `Cargo.lock` pin·`cargo deny check`·네트워크 0·TTY 외 경로에서 링크만 되고 실행되지 않음을 guard로(`test_picker_is_never_entered_without_a_tty`).

### 3.4 파일 직접 편집
- `team.yaml`·`skills.local.yaml`·`.agent-flow/compositions/<id>.yaml`을 편집기로 고친다 → `af skill check`(1a) / `af composition validate`(5) / 다음 `start`가 같은 validator로 파일·줄·키 오류(#300 규칙, V27)를 낸다. 성공하면 같은 index·같은 pin. 대화 경로가 만드는 파일 바이트와 손 편집 바이트가 같은 의미면 같은 digest다(YAML canonical 기록이 아니라 **원문 바이트 digest**이므로 공백 차이는 다른 digest — 정본 §10.4 규칙 그대로; treatment는 `skills{name: sha}`라 overlay 파일 공백은 T에 영향 없음).
- 편집 중 활성 run이면: 사용자의 leader 편집은 status 축 drift(승인 가능, §7.2)이지 v2 프로세스 쓰기가 아니다 — 다음 run부터 적용. int ws 안에서 에이전트가 고치면 `skill_changed` flag.

### 3.5 발견성
- `af status` 카드(1a, 읽기 전용·네트워크 0): `skills: work 2(house-rules@a1b2, tdd@c3d4) · review 1 · unattached 1(demo) · shadowed 0 · staged 1`. run 중이면 `render.emitted` 기준 "injected" 줄.
- `af doctor`(1b, `--refresh`일 때만 네트워크): 팀 source의 새 commit, 동료와 digest 불일치(sync 필요), host export 상태(Pi untrusted·Codex trust 없음), 붙일 수 있는 미부착 스킬 제안, `project.yaml` 이관 안내.
- `af skill search <term>`(1b): index + source 카탈로그 캐시.
- 셸 자동완성(1b): `af completions bash|zsh|fish`(clap_complete 정적) + 동적 이름(스킬·노드·composition)은 `af skill list --names`·`af composition list --names`를 완성 스크립트가 부른다(쓰기 없음; clap_complete 동적 완성 `[추정]`).
- 오류 메시지는 다음 명령을 적는다(G7 양식): "unresolved attach `sec-review` at work — `af skill search sec` or `af skill add <path>`".

### 3.6 수렴 증명
| 경로 | 입력 | 미리보기 | 적용 | 검사 | 기록 |
|---|---|---|---|---|---|
| 대화 | 자연어 → entry skill → argv | `--dry-run` JSON | 같은 argv | V22–V27 | journal(authorized_by: human(chat)) + 선언 파일 + index |
| 선택기 | 토글 | 같은 JSON을 표로 | 같은 함수 | 동일 | journal(human(tty)) |
| 파일 편집 | 편집기 | 없음(사용자가 봄) | `check`/`start` | 동일 | journal 없음(사용자 편집; `start` 배너가 diff 표시) |
| 발견성 | 제안·완성 | — | 위 셋 중 하나로 | 동일 | — |
guard: `test_four_entry_paths_produce_identical_declaration_bytes_and_pin`(대화 dry-run+apply·선택기 스크립트 입력·손 편집 fixture가 같은 선언 바이트·같은 `bundle.pinned.skills`를 만든다), `test_skill_cli_dry_run_writes_nothing_and_touches_no_network`.

### 3.7 되돌리기
- 팀 변경: `team.yaml`은 tracked → `git revert`/PR. 개인: `skills.local.yaml` 편집 또는 `af skill detach`. 자료화 사본 삭제는 `.agent-flow/backups/`에 byte-exact 백업 뒤(#106·#157), `af skill add`가 백업을 재사용한다(`test_prune_reuses_an_identical_backup_instead_of_giving_up`의 의미). journal이 before/after digest를 들고 있어 `af skill undo <journal seq>`는 5단계 후보(지금은 명령 2개로 가능하므로 두지 않음).

---

## 4. host 중립 배포(adapter 동사 `export_skills`)

R12 adapter 10 동사에 **`export_skills(index) → links[]`** / `unexport_skills`를 추가한다(코어 변경 0; host별 차이는 adapter 안). 모든 export는 **기계 로컬·untracked**(P6; `info/exclude`에는 installer 소유 entry만, 팀이 둔 `.agents/skills/*`는 건드리지 않음 #1007·#270), receipt(`index.links[]`)로 소유를 증명하고 `uninstall`·`skill remove`가 소유분만 지운다.

### 4.1 host별 위치·형식·implicit 차단 수단
| host | 대상 경로 | 형식 | implicit 차단(attach 스킬 기본 `host_delivery: explicit`) | 같은 이름 host 규칙(표시용) | 단계 |
|---|---|---|---|---|---|
| Claude Code | `.claude/skills/<name>/` | **파생 사본**(frontmatter에 `disable-model-invocation: true` 보강; `implicit`이면 symlink — 문서가 symlink 허용) | `disable-model-invocation`(문서: 설명도 context 밖, 사용자 명시 호출만) | personal `~/.claude/skills`가 project를 가림(문서) → W-S3; plugin은 namespace라 충돌 없음 | 1a |
| Codex | `.agents/skills/<name>/` | 파생 사본 + `agents/openai.yaml{policy.allow_implicit_invocation: false}`(스킬에 자기 정책 파일이 있으면 그대로 #354) | `allow_implicit_invocation: false`(v1 실측) | 사용자·시스템 경로 우선순위 `[추정]` | 1b |
| OMP | `.omp/skills/<name>/` | 파생 사본(`disable-model-invocation: true` → `disableModelInvocation` 정규화, 문서) | 위 | native project(100)가 `.claude`(80)·`.agents`(70) 사본보다 우선; 동일 바이트 사본은 OMP가 조용히 dedupe(문서) — 세 export가 같은 바이트이도록 파생 사본 생성기를 하나로 | 1b |
| Pi | `.agents/skills/<name>/`(Codex와 공유; D-S10) | Codex 사본 그대로(`disable-model-invocation` frontmatter는 Pi도 읽음) | 위 | "first discovered wins + warning" — `.pi/skills`에도 두면 경고 소음 → 한 곳만 | 이후 |
| generic | 없음 | — | — | — | 1a(degraded) |

- 파생 사본은 **정본 바이트의 결정적 함수**(frontmatter 키 1개 추가 또는 정책 파일 1개 생성; 본문 바이트 불변)이며 `links[]{mode: derived, digest, generated_from: <skill sha256>}`로 기록한다 — OMP extension(생성 실행 자산)과 같은 "생성물 == 설치 바이트" 검증을 받되 실행 자산이 아니라 **hook integrity 대상은 아니다**(위반이 아니라 `doctor` 재생성 대상).
- 충돌: 대상 경로에 receipt 없는 디렉터리·symlink·파일이 있으면 **보존 + `skipped-existing|skipped-user-modified`**(v1 :947·:1323·#4), host skill root가 symlink면 건너뜀(`skipped-host-root-symlink`, #4). 사용자 편집본은 덮지 않는다(#156).
- `host_delivery: none`이면 export 0(주입만). `hosts:` 제한은 v1 그대로.

### 4.2 degraded 표시
`run.created.host_compat.degraded_delta`에 `skill_export: {host, reason: no_adapter|untrusted|flag_unsupported}` 추가. 배너 한 줄: "host 스킬 사본 없음 — 주입은 동일". `af skill list`의 `hosts_exported` 열에 `—`.

### 4.3 reviewer·worker spawn(3단계)
reviewer·spawned worker의 argv는 kit 상수(R12 §3.7)이고 저장소 확장·host 스킬 자동 주입을 끈다 — 스킬은 전부 제어기 프롬프트로 간다. task ws에는 local 사본(#362)과 host export를 전달하되 verify·reviewer 임시 checkout에는 아무것도 복사하지 않는다(§7.1).

---

## 5. 진행 중 run

- **무영향**: run은 `start` 시 bundle에 복사한 스킬 바이트와 `bundle.pinned.skills`로 끝까지 돈다(§15·§11). 선언 파일·자료화 사본·host export·kit 승격/퇴역이 바뀌어도 활성 invocation의 render는 같다(INV-2). 다음 run의 `start`가 새 overlay를 읽고 직전 run과 다르면 §2.3 확인.
- **활성 run 중 쓰기(K-S10, D-S6)**: `af skill *` 쓰기 동사는 §15 lease 아래 durable active-run 판정을 먼저 한다. 활성이면 선언 파일(보호 집합 (a))·`.agent-flow/skills/`·`team-skills/`(편집 가능 설치 자산, (a))·host export(leader working tree)를 **쓰지 않고** runtime root `<common>/agent-flow/skills-staging.json`(제어기 소유, 보호 집합 밖)에 `SkillChange`를 append한다(`--staged` 자동, rc 0, "staged — applies at next start"). 네트워크가 필요한 부분(1b source fetch)은 상태 루트 캐시에만 쓴다(leader 밖). `status`가 staged 수를 표시하고 `start`(활성 run 없음이 전제)가 §15 lease 아래에서 staging을 선언 파일에 적용 → index → validator → 실패면 rc 2(run·claim·ws 잔류 없음 #81, staging 보존) → 성공이면 pin + 배너("staged 2 applied: +security-review@review, −demo@work"). `af skill apply`는 같은 것을 run 없이 한다. 대안(단순 차단 rc 2)은 §10.
- **install과의 관계**: `af skill *`은 install의 부분 집합(같은 트랜잭션·journal·receipt·lease)이고 "skill 변경이 install인가"의 답은 **예(설치 등급 쓰기)**다. 다만 바이너리·hook 등록·kit.json은 건드리지 않으므로 `kit.json generation`은 올리지 않고 receipt `kit-assets.json`에 `team-skills/`·host export 트리를 추가한다(`RECORDED_KIT_ASSET_TREES += ("team-skills",)`; links는 index).
- 1단계 worker가 bound int ws 세션인 경우, 그 세션의 에이전트가 `af skill attach`를 부르면 위 규칙으로 staging된다 — run 중 자기 지시 변경은 불가(treatment 불변)이고 다음 run에서 배너로 보인다.

---

## 6. 측정·신뢰(원칙 6)

- **상태**: 팀/project/local/user 스킬은 항상 `custom`(배너 "미측정"), kit 스킬은 registry 상태. `custom`은 `bundle.pinned.skills[].eval_status`·`render.emitted`에 남는다. 팀이 "측정했다"고 적는 자리는 두지 않는다(D-S14: 5단계에 팀 eval registry — 같은 harness 코드(원칙 7)로 사전등록·실행한 결과 digest를 `team.yaml.skills[].eval{harness_run, result_digest}`에 적어 배너를 "측정됨(팀)"으로 바꾸는 안을 재제안; `default`는 여전히 kit registry 개념).
- **평가 경로**(§11 유지): 리뷰 각도 → `skill-noop`(n≥12, 정확 줄 anchor #232·#247·#251), 라우팅 어휘 → `evals/skill_routing.py`, 절차 modifier → #409 arm. attach overlay는 **treatment**이므로 arm 단위 측정 대상이 되며(T' 사전등록), 노드별 비용은 `cost.call.node_invocation`(§16.2)과 `render.emitted.bytes`로 귀속된다.
- **C-skill(5단계, `evals/skills/`, 비배포; C-mid 골격 재사용)**: "주입 보장 ≠ 준수"를 재는 적합성 측정. fixture 스킬 3종(관측 가능한 지시 — 예: 커밋 메시지 접두·특정 파일 생성·금지 명령 회피)을 (a) 제어기 주입만, (b) host native(implicit)만, (c) 둘 다로 붙여 host 5종 × 과제 strata에서 돌리고 기계 판정: `compliance_rate`(행동 oracle), `duplicate_read_rate`(`record-skill-read` 5단계 hook: 주입된 스킬을 host 안에서 다시 읽은 비율), `render_bytes`·비용 delta, `unreached`. LLM judge 없음, 수동 트리거 + `AF_JOB_BUDGET_USD`, 결과는 `eval_status`를 바꾸지 않는다. 가설 H-S1: (a) ≥ (b) compliance, (c) ≈ (a)(중복 비용만 증가) — `inconclusive` 조건·n·margin 사전등록. 비용 `[추정]` run당 $2–5(fixture reviewer).
- **R2 지표**: `render.emitted.bytes` 분포·압축 뒤 재주입 횟수를 §12 지표에 추가.

---

## 7. 공급망·보안

### 7.1 팀 source pin
- git: `af skill source add` 시 `ref`를 풀어 `commit`을 기록; `af skill add`가 `path`의 **트리 내용 digest** = sha256(canonical `[(path, mode, sha256(blob))…]`)를 기록. 자료화는 `git ls-tree -r <commit>:<path>` + `cat-file --batch`로 blob을 읽어 staging → rename(`git archive`·checkout 미사용 — `export-subst`·smudge·attribute 처리 없음). 같은 commit에서 digest가 다르면(`replace`·history rewrite) **거부**. tarball: 아카이브 sha256 + 트리 digest. `kind: path`(개발용): add 시 digest, `sync`가 재계산해 drift면 거부(`--accept`로 재pin).
- **설치 git env**: §7.2 제어기 env에서 **credential helper만 사용자 설정을 허용**(사설 저장소 clone에 필요; run 수명 밖의 설치 등급 호출이므로 INV-3′와 무관)하고 hook·replace·graft·commit-graph·smudge·gpg 프로그램 차단은 그대로. 캐시는 상태 루트(0700, symlink·shared-write 거부 #161). Claude plugin 문서의 "askpass 없음·credential helper만"과 같은 자세.
- 동료 간 불일치: `start`가 `team.yaml`의 `(commit, digest)`와 자료화 사본 digest를 대조해 다르면 rc 2 "skills out of sync — `af skill sync`"(fail-closed; `kit.min_version`과 같은 모양). `sync`는 캐시에 commit이 있으면 오프라인.
- 서명(5단계, D-S13): `policy.skills.require_signed: tag|commit|none`(기본 `none`), 검증은 host toolchain (ii) `gpg`/`ssh-keygen` 경로 pin + 관측 기록; 1~4단계는 checksum pin만.

### 7.2 프롬프트 주입(스킬 본문은 프롬프트다)
- 막지 못하는 것: 악의적·실수의 팀 스킬이 에이전트에게 나쁜 지시를 하는 것 자체. 본문 스캐닝으로 막는다고 주장하지 않는다.
- 구조적 한계선: (1) gate 입력은 profile 고정(원칙 1) — 스킬은 verify·review 2+·spec 증거를 바꿀 수 없다; (2) write_scope·Landlock·보호 집합 — 스킬이 leader·runtime root·kit 설치본 쓰기를 시킬 수 없다(1단계 D15 무강제는 그대로의 한계); (3) `skill_changed`·`composition_changed` — 에이전트가 자기 지시·그래프를 PR로 바꾸는 경로 차단; (4) pin + PR 리뷰 — 팀 스킬 변경은 `team.yaml` commit·digest 변경이라 코드 리뷰를 거친다; (5) `render.emitted`로 어떤 바이트가 갔는지 사후 재구성 가능; (6) reviewer는 저장소 확장·host 스킬 미로딩(#232·#344).
- 스킬이 참조하는 외부 URL·`!`command`` 블록(Claude `shell:` 실행 치환)은 제어기 render에서 **해석하지 않는다**(평문 그대로; host 사본에서 Claude가 실행할 수는 있다 — host 기능이며 kit 특권 없음). D-S: 파생 사본에서 `!`…`` 블록을 비활성화할지(Claude 전용 기능, `[추정]` 가능 여부) — 5단계.

### 7.3 실행 파일
- 스킬 디렉터리의 `scripts/*`는 **분류된 실행 파일이 아니다**: kit은 어떤 경로에서도 실행하지 않고, gate·hook·exec 경로에 들어갈 수 없다(`test_no_unpinned_executable_in_gate_path`가 `.agent-flow/{skills,team-skills,local-skills,project-skills}/**`·host export 경로를 거부 집합에 열거; `test_skill_scripts_are_not_classified_executables_and_never_in_gate_path`). 스킬이 "이 스크립트를 돌려라"라고 적으면 worker가 보통의 프로젝트 명령으로 돌린다(sandbox·write_scope 아래, exit code는 spool untrusted). 스킬을 gate로 쓰려면 §10.4 exec 노드 타입 선언(T1/T2 분류·receipt)이 **별도로** 필요하다.
- 자료화·export 중 kit은 파일을 복사·digest만 하고 실행·import하지 않는다(#200·G6 일반화).

### 7.4 제거·소유 증명
- `af skill remove`·`uninstall`은 receipt(`kit-assets.json`·`index.links[]`)가 기록한 경로·digest와 **일치하는 것만** 지운다; 다른 바이트는 보존 + 보고(세탁 금지 #157·#176). byte-exact 백업이 디스크에 닿은 뒤 삭제(#106). `.agents/skills/<name>`처럼 공용 경로의 receipt 없는 항목은 어떤 플래그로도 지우지 않는다(#4 `test_codex_native_collision_preserves_user_payload`).

### 7.5 공격면(정직 서술)
| 면 | 노출 | 통제 | 잔여 |
|---|---|---|---|
| 악의적 팀 스킬 본문 | 에이전트 행동 | §7.2 (1)–(6) | 지시 준수 자체는 막지 못함; C-skill로 측정 |
| source 저장소 탈취·ref 이동 | 다음 `update` 시 유입 | commit+digest pin, `update`는 명시·PR | 리뷰 없는 `update --all` 습관 |
| 캐시·자료화 사본 변조(같은 uid) | 다음 `start`의 bundle | `start` digest 대조(rc 2) | 검증자 = 피검증자(K6 한계와 동일) |
| host export 사본 변조 | host 명시 호출 시 | `doctor` 재생성; 주입은 bundle에서 | host 사본은 integrity 대상 아님(설계 선택) |
| 선택기 crate 공급망 | (i) 바이너리 | `Cargo.lock`·`cargo deny`·TTY 외 미실행 | 의존 트리 증가 |
| `--staged` 남용(에이전트가 다음 run 지시를 예약) | 다음 run | journal(authorized_by)·`start` 배너·CI 거부 | 기계 증명 없음(#162) |
| 개인 `skills.local.yaml`로 팀 attach를 빼기 | 팀 일관성 | 배너·treatment 변화·`lock`·`local_detach: refuse` | 기본 `allow` |
| 동반 스크립트를 "검증 도구"로 쓰라는 스킬 | 자기 검증 착시 | gate는 profile 고정, 스크립트 결과는 spool untrusted | 에이전트가 믿고 보고 — 완료 판정 무관 |

---

## 8. Validator 추가·레코드·CLI 분류·guard

### 8.1 Validator(`af skill check`·`composition validate`(5)·`start`)
| 코드 | 검사 | 결과 | 단계 |
|---|---|---|---|
| V22 | attach 이름이 index에서 정확히 하나로 해석(tier 우선순위 적용 뒤); 미등록·모호(같은 tier 안 중복 경로)는 오류. `host` tier는 attach 불가 | 오류 | 1a |
| V23 | shadowing: 같은 이름이 ≥2 tier → W-S2 경고 + pin 기록; `lock: true` 이름이 가려지면 오류; host tier 같은 이름 → W-S3 | 경고/오류 | 1a(W-S3는 1b) |
| V24 | 바이트 예산: inject 파일 합 ≤ per_skill, 노드 합(dependency 포함) ≤ per_node, render 추정 ≤ per_render; 초과는 노드·스킬·바이트를 적은 오류 | 오류 | 1a |
| V25 | overlay 병합 뒤 같은 노드에 같은 이름 중복 → 오류; `requires_skills` 순환 → 오류; 선언 path가 전개 그래프에 없음 → 오류 | 오류 | 1a |
| V26 | attach 대상 kind ∈ {agent_step, review}; manifest `attach`와 kind·angle 호환(V17 확장); `review:<angle>`이 그 노드의 angle 집합에 존재 | 오류 | 1a |
| V27 | 선언 파일·manifest·index strict schema(#300: 중복·비문자열·merge·모르는 키 → 파일·줄·키), 이름 규칙, 절대 경로·비밀·host 등록 문자열 금지, staging 파일 손상은 오류(빈 상태 아님) | 오류 | 1a |
| W-S1 | 등록됐지만 어느 composition에도 attach 안 됨 | 배너·`doctor` finding(#150 reachability의 v2) | 1a |
| W-S4 | attach 스킬이 host에 `implicit`으로 export됨(중복 주입 위험) | 경고 | 1b |
| W-S5 | 팀 source에 새 commit(`doctor --refresh`만) | 안내 | 1b |

### 8.2 레코드·필드
`bundle.pinned.skills{}`·`bundle.pinned.graph.eval_status: custom{cause: attach_overlay, overlay{}}`·`render.emitted`(§2.5)·`evidence.integrity.flags += skill_changed`·`run.created.host_compat.degraded_delta.skill_export`·journal `<common>/agent-flow/skills.journal.jsonl`(ledger 아님)·staging `skills-staging.json`. 새 `blocked` 사유 없음(스킬 문제는 전부 `start` rc 2 또는 기존 `bundle_invalid`). `status_json` 키 불변(스킬 줄은 `detail`/`report`).

### 8.3 CLI 분류
`af skill *` 쓰기 동사·`af skill apply`는 **설치**(§6 표 `install/uninstall/doctor` 행과 같은 열; lifecycle 면제 없음, linked worktree 안에서는 leader 설치본 규칙 #15: rc 2 안내), `list/show/check/search`는 일반(쓰기 없음). `--composition <id@ver>`·`<path>` 인자는 `test_cli_options_that_could_name_a_checkout_are_classified`에 분류(저장소 안 상대 경로만, linked worktree 안 거부).

### 8.4 guard(신규; 각 PR에서 RED 먼저)
1a: `test_attached_skill_bodies_are_in_render_output_byte_exact`, `test_render_records_injected_skill_digests_as_controller_fact`, `test_render_emitted_is_not_a_done_precondition`, `test_render_in_degraded_host_contains_the_same_skill_bytes`(R12 K1 접점), `test_skill_attach_overlay_changes_treatment_digest_and_marks_custom_with_overlay_source`, `test_team_pin_composition_counts_as_explicit_selection`, `test_unresolved_or_duplicate_attach_is_a_check_error_not_a_silent_skip`, `test_skill_budget_overflow_is_an_error_never_truncation_or_demotion`, `test_placement_registers_but_never_attaches`(#109 변경), `test_same_name_across_tiers_is_reported_and_pinned_with_tier`(:878 계보), `test_locked_team_skill_cannot_be_shadowed`, `test_skill_commands_are_install_grade_and_not_lifecycle_exempt`, `test_skill_change_during_active_run_is_staged_and_writes_nothing_in_the_leader`, `test_staged_skill_changes_apply_at_next_start_through_the_same_validator_or_refuse_without_residue`(#81), `test_skill_write_verbs_record_authorized_by_and_refuse_ci_principal`, `test_skill_cli_dry_run_writes_nothing_and_touches_no_network`, `test_four_entry_paths_produce_identical_declaration_bytes_and_pin`, `test_host_export_of_attached_skill_disables_implicit_invocation`, `test_host_export_is_a_deterministic_derivation_of_the_canonical_bytes`, `test_host_export_never_overwrites_user_or_team_payload`(#4·#354·:947·:1323), `test_skill_remove_deletes_only_receipt_owned_copies_with_byte_exact_backup`(#106·#157), `test_attached_project_skill_change_in_diff_raises_skill_changed_flag`, `test_skill_scripts_are_not_classified_executables_and_never_in_gate_path`, `test_agent_step_and_review_are_the_only_attach_kinds`, `test_skill_declaration_files_follow_the_strict_yaml_rules`(#300), `test_subsequent_continue_in_the_same_attempt_references_delivered_skills_instead_of_repeating_them`, `test_entry_skill_has_skill_change_preview_and_confirm_rules`(존재 검사).
1b: `test_team_skill_source_is_pinned_by_commit_and_tree_digest_and_mismatch_refuses_sync`, `test_skill_source_fetch_never_runs_repository_code_or_checks_out`, `test_skill_cache_refresh_contract`(v1 `test_skill_source_refresh.py` 7건 이관), `test_picker_is_never_entered_without_a_tty`, `test_doctor_reports_skill_drift_between_team_pin_and_materialized_copies`, `test_codex_export_keeps_team_policy_file_and_adds_explicit_only_policy_otherwise`(#354), `test_omp_export_bytes_equal_claude_export_bytes_modulo_frontmatter_key`.
3단계: `test_task_worktree_receives_local_skill_copies_without_secrets`(#362 이관), `test_routed_skills_are_bound_to_pinned_plan_paths`(선행 fixture). 5단계: `test_routed_source_is_recorded_with_its_rule_and_never_silently_required`, `test_record_skill_read_hook_is_measurement_only`, `test_project_yaml_architecture_mode_is_migrated_not_silently_applied`(#233).

---

## 9. 롤아웃·PR 접점

| 항목 | 1a | 1b | 3 | 5 | 이후 |
|---|---|---|---|---|---|
| tier: kit·project·local·user 등록 + index + `af skill list/show/check` | ✔ | | | | |
| 선언: `team.yaml.skills[]/attach/policy.skills`·`skills.local.yaml` 스키마·V27 | ✔(R12 `team.yaml` 1a와 같은 PR) | | | | |
| `af skill add <path>|<kit name> / remove / attach / detach / apply` + `--dry-run` + journal + staging | ✔ | | | | |
| overlay 로더·`bundle.pinned.skills`·`render.emitted`·V22·V24–V26·예산 | ✔ | | | | |
| render 계약(구분자·inject·available·참조 줄) | ✔ | `session-render` 본문 포함 | | | |
| Claude export(파생 사본)·degraded 표시·W-S1 | ✔ | Codex·OMP export·W-S4 | | | Pi |
| 대화 경로 entry skill 문안 + 존재 guard | ✔ | | | | |
| 팀 source(git·tarball·path)·캐시·`source add/sync/update`·`doctor`·`search`·W-S5 | | ✔ | | | |
| 대화형 선택기·셸 자동완성 | | ✔ | | | |
| `uninstall`이 export·team-skills 정리 | | ✔ | | | |
| task ws local 사본(#362)·task-scope review attach | | | ✔ | | |
| `routed` 출처(profile 라우팅 병존)·`composition show --resolved`·`record-skill-read`(측정)·C-skill·`project.yaml` 이관·서명·팀 eval registry 재제안 | | | | ✔ | |
| 기계 간 run 이어받기와 스킬 bundle(R12 D-H8 `af import`) | | | | | 6 |

**packaging r1 §7.2·midrun r1 §7.2·R12 §6 PR 순서와의 접점(seed)**: `feat/1-ledger-core`(레코드 스키마 `render.emitted`·`bundle.pinned.skills`·`skill_changed` + fixture INV 재생) → `feat/1-install-min`(index·local/user 등록·Claude export·entry skill 문안·receipt 트리 `team-skills`) → `feat/1-profile-yaml`(`team.yaml`·`skills.local.yaml` strict 로더, R12와 공동) → `feat/1-start-ws`(overlay pin·staging apply·팀 pin = 명시 선택·배너·직전 run 대비 확인) → `feat/1-cost-graph`(overlay 로더·V22–V26·예산·render 구분자·참조 줄) → 수직 경로 뒤 **`feat/1-skill-attach`**(CLI add/remove/attach/detach/apply/list/show/check·`--dry-run`·journal·staging·guard 묶음). R12 `feat/1-host-adapter`에 `export_skills` 동사 stub(Claude·generic). 1a 종료 조건에 추가: "`core-stage1` `work`에 local 스킬 1개를 attach한 run이 Landlock 아래 fixture reviewer로 `done`에 닿고 `render.emitted`가 그 digest를 담는다".

---

## 10. 대안 비교·기각

| 대안 | 기각 사유 |
|---|---|
| host native 스킬만(모델 선택형, v1 방식) | 로드 비보장(문서: 본문은 호출 시에만) → 사용자 요구 2 정면 위반; 검증은 host 관측 의존(#181 재현) |
| kit 그래프를 custom으로 복사해 `skills[]`를 편집 | kit 그래프 포크 — 업그레이드마다 diff, 측정 단위가 그래프 전체로 갈려 같은 구조의 T가 둘 |
| 배치만으로 활성(v1 #109) 유지 | 숨은 기본값; 어느 노드에 붙는지 선언이 없어 "한눈에" 불가 |
| 예산 초과 시 강등·절단(v1 external) | 조용한 누락 — 전달 보장의 반대 |
| 선언을 composition YAML 안에만(overlay 없음) | kit 그래프에 붙일 수 없음; 팀 pin 파일과 이중 관리 |
| in-process 스킬 플러그인(코드) | §10.4 금지 |
| 중앙 공유 스킬 루트(`~/.moru/core`식 실시간 공유) | §16 금지(원칙 6·I1); 공유는 repo별 pin으로만 |
| Claude plugin marketplace를 팀 배포 채널로 | Claude 전용; 플러그인은 코드(hook·MCP)를 사용자 권한으로 실행; project scope도 각자 설치 — host 중립·pin 요구 미충족. 관측 tier로만 공존 |
| `npx skills add`(vercel skills CLI)를 installer로 | host 디렉터리 배치·pin/receipt 없음 — `host` 관측 tier로 공존, `af skill add ./.agents/skills/x`로 승격 |
| `af skill attach`를 활성 run 중 단순 차단(rc 2) | 대화 경로의 마찰("run 끝나면 다시") — D-S6 대안으로 남김 |
| 활성 run 중 선언 파일 직접 쓰기 허용 | INV-3′ 위반(v2 프로세스의 leader 보호 집합 쓰기) |
| profile 라우팅 전부 정적 attach로 흡수 | 플랫폼 스킬 수십 개를 노드마다 손으로; 계획 경로 라우팅(#273)은 plan rev 데이터라 정적일 수 없음 |
| `render.emitted`를 `done` 전제로 | 공허한 전제(제어기가 항상 전달) + V10 편집 — 자기 신고 금지와 무관하게 의미 없음 |
| 전체 TUI(ratatui) | 의존 트리·구현 비용 대비 multi-select면 충분 |
| 자유 문자열 이름·copy fallback 이름 변환 | digest 추적·host 공통 하한 깨짐 |

---

## 11. 결정 필요 항목

| # | 항목 | 추천(잠정 기본값) | 대안 |
|---|---|---|---|
| D-S1 | 같은 이름 우선순위 | **local > user > project > team > kit**, shadowing 경고 + pin, 팀 `lock` | team > local(팀 우선) / 모호 = 오류 |
| D-S2 | project tier 위치 | **`.agent-flow/project-skills/<name>/`**(tracked; exclude `!/.agent-flow/project-skills/` — R12 D-H5 패턴) | `.agents/skills/`(host 공용 경로 → implicit 중복·소유 모호) / 임의 경로를 `team.yaml` path로만 |
| D-S3 | 선언 파일 | **`team.yaml` 확장 + `skills.local.yaml`** | 별도 `skills.yaml` / composition YAML에만 |
| D-S4 | overlay가 직전 run과 다를 때 | **custom 그래프와 같은 확인(`--skills-digest`) + diff 배너** | 배너만(확인 없음) |
| D-S5 | 예산 기본값 | **32/96/192 KiB** `[추정]` | 더 작게(16/48/96) |
| D-S6 | 활성 run 중 쓰기 | **staging(runtime root) + 다음 `start`/`apply` 적용** | 단순 rc 2 차단 |
| D-S7 | 에이전트 독자 변경 | **prompt 계약 + journal `authorized_by` + 배너 + CI 거부; 기계 증명 없음(정직)** | `--confirm-token`(R11이 기각한 machine proof 재도입 — 비추천) |
| D-S8 | 개인 `detach`로 팀 attach 제거 | **allow + 배너 + treatment 표시**, 팀 `local_detach: refuse`로 금지 가능 | refuse 기본 |
| D-S9 | host export 형태 | **파생 사본(frontmatter 보강)**, `implicit`만 symlink | 전부 symlink + 경고(모델 자동 로드 허용) |
| D-S10 | Pi export 위치 | **`.agents/skills/`(Codex와 공유)** | `.pi/skills/`(trust 게이트·collision 경고) |
| D-S11 | profile 라우팅 | **병존(`routed` 출처, 5단계, 가시·pin)**; 배치 활성·`project.yaml` 모드는 흡수 | 전부 흡수 / 전부 폐지 |
| D-S12 | 선택기 crate·단계 | **`inquire` 또는 `dialoguer`, 1b** `[추정]` | ratatui / 5단계 |
| D-S13 | source 서명 검증 | **5단계 옵션(`require_signed`), 기본 없음** | 1b부터 |
| D-S14 | 팀 eval registry(배너 억제) | **5단계 재제안; 그때까지 항상 배너** | 1b `team.yaml.skills[].eval` 자기 선언 인정(원칙 6 위반 — 비추천) |
| D-S15 | `af skill *` 분류 | **설치 등급(면제 없음)** | 일반 명령(활성 run 중 leader 쓰기 → INV-3′ 충돌) |
| D-S16 | 1a 최소 범위 | **K-S15**(대화 경로 + 파일 편집 + `check` + Claude export + local/project/user tier + staging) | team source도 1a |
| D-S17 | 같은 attempt의 후속 `continue` 출력 | **참조 줄(본문 1회)** | 매번 본문 |
| D-S18 | `requires_skills` 의존 | **자동 포함(reason 기록, 예산 산입)** | 미선언 의존은 오류 |
| D-S19 | 팀 pin composition = 명시 선택 | **인정**(배너 유지) | `--composition` 항상 필수 |

---

## 12. 정본 반영 절(채택 시)
§0.1(R14) · §1(원칙 6 부기 "attach overlay는 treatment") · §2(Ext→Control 계약에 "skill overlay·선언 파일"; Host adapters에 `export_skills`) · §3(Skill 행: `name@sha256` + tier·source; 신규 "Skill declaration" 행) · §5(`bundle.pinned.skills`·`render.emitted`·`skill_changed`·`custom{cause}`) · §6(`skill` 동사 표·분류·staging·`start`의 팀 pin 인정·배너) · §7.1(`start`가 하는 것에 overlay·staging 적용·sync 대조) · §7.2(보호 집합 (a)에 `team-skills/`·host export 명시; staging은 runtime root) · §8.3(render 계약·참조 줄·재주입) · §10.1(`skills[]` 출처 = 그래프 + overlay + routed) · §10.4(선언 파일·tier·라우팅 문장 개정·attach 절차) · §10.5(V22–V27·W-S) · §10.6(`custom{cause: attach_overlay}` 행·팀 pin 선택) · §11(tier·manifest 확장·`custom` 상태·C-skill) · §12(지표: render bytes·주입 수·중복 읽기율) · §13(스킬 스크립트 비분류·source fetch env·파생 사본) · §14.1(행: 자료화 사본 drift·staging 손상) · §15(skill 변경 = 설치 등급·staging·receipt 트리) · §16(팀 pin 파일 확장·sync) · §16.1(C-skill 수동 job) · §17(C-skill 사전등록 초안) · §18(guard 목록·처분표) · §18.2(GS1 "attach overlay와 eval_status", GS2 "활성 run 중 설치 등급 쓰기의 staging") · §19(테스트 층: 네 경로 수렴) · §20(1a/1b/3/5 산출물) · §21(`[추정]` 목록) + packaging-install §4.1(트리에 `team-skills/`·`project-skills/`·`skills.local.yaml`·캐시)·§4.4(receipt 트리)·§4.5(skills 절)·§5.4(uninstall 범위) + multi-host §3.2(동사 11개)·§5.2(`team.yaml` 확장)·§2.3(`degraded_delta.skill_export`) + midrun §2.1(C9 행)·§3.2(주입 지점에 스킬 본문·참조 줄). **AGENTS.md**: "하지 않을 것"에 1줄 부기(v2.7 편집자 판단) — "스킬을 배치·profile 기본값으로 암묵 활성하지 않는다; 노드에 붙은 스킬은 제어기가 render에 주입하고 fact로 기록하며, 주입 fact는 완료 증거가 아니다."

---

## 13. 회귀 원장 처분표(이 제안이 건드리는 항목)

| 원장 | 처분 | 비고 |
|---|---|---|
| #109 | **변경** | `local-skills/` 배치 = 등록이지 활성 아님(W-S1 배너); guard `test_placement_registers_but_never_attaches` |
| #95 | 유지 | profile 필터는 kit tier만; local/project 등록·export는 reinstall 뒤 유지 |
| #362 | 유지(3단계) | task ws local 사본(.env·symlink 제외); 주입은 bundle |
| #135·#227·#273·#47·#49·#51·#69·#71·#23·#148·#150·#174·#220·#258 | 유지(5단계) | `routed` 출처로 가시화·pin; "catalog만으로 required 금지"는 attach 선언 = live 선언으로 충족; #150 reachability는 W-S1 |
| #166 | **변경(예산 부분)** + 유지(파서·fixture) | 초과 = 오류, 강등 없음; 파서는 Rust 하나·행동 fixture 유지 |
| #181 | **변경(skill read 게이트 부분)** + 유지(prune 부분) | 게이트 폐지(주입은 제어기 fact, 읽기 관측은 측정 전용) — R12의 "유지(degraded 정식)"와 같은 목적, r1에서 문구 합침 |
| #233 | **변경(5단계)** | `project.yaml` 모드 → attach 선언 이관 안내; pending의 조용한 clean 대체 금지는 유지(아무것도 안 붙음 + 배너) |
| #354 | 유지(1b) | Codex export는 `allow_implicit_invocation: false` 기본·팀 정책 파일 보존 |
| #232·#344·#209 | 유지 | reviewer는 host 스킬 미로딩·제어기 프롬프트로만; `review_evidence` 스키마 불변(`render.emitted{role: reviewer}` 별도) |
| #101·#108 | 유지 | kit tier 단일 원천(바이너리); team/project tier의 원천은 source pin |
| #156·#157·#176·#106·#43·#266·#1 | 유지 | receipt·백업·세탁 금지 규칙을 `team-skills/`·export 트리에 그대로 |
| #4·#12·#17 | 유지 | host 공용 경로의 receipt 없는 항목 보존, root symlink 건너뜀, 중복 사본 금지(host tier 관측) |
| #100·#103·#42·#270 | 유지 | export는 hook이 아니라 integrity 대상 밖; exclude는 installer 소유 entry만 |
| #224·#265 | 유지 | bundle pin; 진행 중 run의 prompt/skill 교체 없음 |
| #228 | 유지 | export는 스킬 파일만, workflow·hook·MCP 자동 등록 없음 |
| #98·#147 | 유지(1b) | profile `skills.install`은 kit tier 추출 범위 |
| #147 | 유지 | custom profile prune 금지는 `project-skills/`·`local-skills/`에도 |
| #64·#97 | 유지 | 손상 metadata fail-closed; record-skill-read는 5단계 측정 전용 |
| #18 | 유지 | `status`의 스킬 줄은 관측 사실만, install 재실행 유도 없음 |
| #355 | v1잔류 | 변경 없음 |
| `test_cli.py:4810`·`test_start_without_composition_lists_and_exits_2_while_default_is_null`(원장 번호 없음) | 비고 수정 | 후자는 "팀 pin도 없을 때"로 좁힘(D-S19) |

---

## 14. 미검증·`[추정]`
- LangGraph 문서 미열람(두 host DNS 불가) — §0.1 설명은 알려진 모델에 근거. Codex 스킬 문서 미열람 — 사용자·시스템 경로·우선순위·`[[skills.config]]`·`$skill-installer`. OMP `--no-extensions`·trust와 skill의 관계. Pi 정확한 user/project skill 경로·탐색 순서·`pi install`.
- 예산 기본값(32/96/192 KiB), Claude `disable-model-invocation`이 파생 사본에서 기대대로 설명을 context에서 빼는지(문서 기준 예), Claude `!`command`` 블록 비활성 가능 여부, clap_complete 동적 완성, `inquire`/`dialoguer` 의존 트리 크기, C-skill 비용.
- `render.emitted` 1건/attempt 규칙이 1단계 bound host 세션(제어기 비spawn)에서 `continue`의 어느 호출에 걸리는지 — `feat/1-cost-graph`에서 fixture로 확정.
- 동료 간 `team.yaml` 충돌(두 사람이 같은 노드에 다른 스킬을 붙인 PR)은 git 충돌로만 — 자동 병합 규칙 없음(의도).
