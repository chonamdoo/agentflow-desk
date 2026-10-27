# R14 skill-sources 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/skill-sources.md` r0. 처분은 r1 끝 처분표.

# R14 제안(`docs/design/proposals/skill-sources.md` r0) 적대적 리뷰 — Fable 5.1

리뷰 기준: 정본 `docs/design/agent-flow-v2-design.md` **v2.7 작업본**(HEAD는 v2.6; 작업 트리에서 R12·R13 r1이 반영돼 §6·§8.3·§15·§16이 바뀌었다 — 제안은 r0 R12를 입력으로 썼으므로 그 차이를 먼저 짚는다), `multi-host.md` r1(작업본)·`multi-work.md` r1(작업본)·`midrun-conversation.md` r1·`composition-graph.md` r1·`packaging-install.md` r1, `docs/regression-ledger/v2-mapping.md`, `references/v1@b421c977/`(읽기 전용, 실행·import 없음). 저장소 파일은 수정하지 않았다. `[추정]` = 문서·코드에서 도출했으나 실행으로 확인하지 않음. `[관측]` = 이 리뷰 세션에서 직접 관측.

요약: 제안의 구조(선언 파일 → `start` pin → bundle → `render` 주입 → `render.emitted` fact)는 원칙 1·INV-1·INV-2와 정합하고, "자기 신고 아님"·"`done` 전제 아님"의 선 긋기도 옳다. 결함은 **(1) 1단계 전달 채널**(제어기가 worker를 spawn하지 않는 1단계에서 "무조건 주입"이 성립하는 채널이 없고, 정본이 그 채널의 상한을 2KiB로 못박았다), **(2) R13 다중 run(M≥2, 1a)과 D-S6 staging의 정면 충돌**, **(3) 같은 문서 안의 §5·§8.3 모순**(bound int ws 세션의 `af skill attach`가 staging되는가 rc 2인가), **(4) 파생 사본을 통한 실행 코드 반입**(frontmatter `hooks`), **(5) 기본 shadowing 정책이 "동료 동일 집합" 요구를 기본값에서 깨는 것**, **(6) R12 r1·v2.7과 어긋난 스키마**다. 아래 항목은 severity 순.

---

## 1. 지적 사항

### C-1. critical / K-S2·§2.4·§2.5·guard `test_render_in_degraded_host_contains_the_same_skill_bytes` / "LangGraph처럼 무조건 전달"은 1단계에서 `render()` 함수의 성질일 뿐 전달의 성질이 아니다
- **주장**: K-S2는 "노드 invocation의 `render(ledger, invocation)`는 … 바이트를 반드시 포함한다 … degraded host에서도 같은 바이트가 간다"라고 쓴다. 그러나 1단계 worker는 제어기가 spawn하지 않는 **bound host 세션**이다(정본 §7.1·§10.1 `agent_step` "1단계 bound host 세션"). 제어기는 그 세션의 프롬프트를 조립하지 않는다. 모델에 바이트가 닿는 채널은 (a) `continue` stdout, (b) Claude PostToolUse `additionalContext`(명시 `continue` 뒤에만, 1a), (c) `session-render`(1b), (d) 에이전트가 스스로 부르는 `af render --task`(attempt token 필요)뿐이다. 이 넷 중 어느 것도 "제어기가 반드시 넣는다"가 아니다 — (a)(b)는 에이전트가 `continue`를 불러야 생기고, (d)는 K-S2가 폐기한다고 한 "모델 선택형"이다.
- **근거**:
  - 정본 v2.7 §8.3(작업본 325행): "**host 불변 채널(R12 K2)**: 모든 host에서 `continue` stdout 머리에 render 요약(**상한 2KiB**)을 항상 낸다 … **degraded host(hook 0)는 R2를 보장하지 않는다**". 같은 절 326행: 1a 주입 지점은 `continue` PostToolUse `additionalContext`(attempt token 전달 `[추정]`)·entry skill·`status.detail`뿐, `session-render`는 1b.
  - `multi-host.md` r1 §2.3(101–102행): degraded 행 "render 재주입 … 없음 → entry skill '매 턴 `af status`' + `continue` stdout 요약; **R2 비보장**".
  - 제안 §2.4 (5)(147행): "degraded host에서는 entry skill '매 턴 `af status`' 규칙 + `af render --task`로 **에이전트가 다시 받는다**" — 제안 스스로 전달 주체를 에이전트로 적고 있다. 그리고 `af render --task`는 "token 없으면 빈 출력"(정본 §6 `render` 행)인데 1단계 host 세션에 token이 어떻게 도달하는지는 정본 §8.3이 `[추정]`으로 남긴 항목이다.
  - 예산 K-S7(146행)은 노드당 96 KiB·render당 192 KiB를 허용하는데 정본의 stdout 채널 상한은 2 KiB다. 둘은 양립하지 않는다.
  - `[관측]` 이 리뷰 세션에서 Claude Code Bash 도구는 37.5 KB 출력을 "Output too large … saved to file, Preview (first 2KB)"로 잘랐다. 즉 stdout에 96 KiB 스킬 본문을 실어도 host가 모델에 보여주는 것은 미리보기 수 KB다(임계값은 `[추정]`; host·버전별 상이). `continue` stdout은 바이트 보존 채널이 아니다.
  - guard 이름 `test_attached_skill_bodies_are_in_render_output_byte_exact`·`test_render_in_degraded_host_contains_the_same_skill_bytes`는 **함수 출력**을 검사한다. 사용자 요구 2("로드해야 할 것은 무조건 LLM에게 전달")가 묻는 것은 모델 입력이다.
- **대안**: (1) K-S2 문안을 "제어기 산출(`render`)에 반드시 포함 + **단계별 전달 채널과 그 바이트 상한을 명시**"로 고친다. 3단계 spawn(`--append-system-prompt-file <render>`, R12 D-H12)과 reviewer(launcher argv)는 제어기 소유 채널이므로 거기서만 "무조건"을 주장한다. (2) 1a는 채널 상한을 명시한다: `continue`가 Decision `render`를 낼 때 stdout 머리 2KiB 요약과 별도로 **render 전문을 runtime root `runs/<run>/render/<invocation>-<attempt>.md`에 쓰고**(제어기 소유 경로, INV-3′ 밖) PostToolUse `additionalContext`에는 본문 또는 경로+digest를 싣는다 — host가 additionalContext에 상한을 두는지 1a probe 항목으로. (3) `per_render` 기본값을 채널 상한에 결속한다(채널 상한을 모르면 `start` 배너 "주입 바이트 N KiB > host 채널 상한 미확인"). (4) C-skill의 (a) 조건을 "1단계 host 세션 전달"로 분리해 **전달률**(render 전문이 transcript에 도달한 비율)을 먼저 잰다. (5) 정직 서술: "1단계는 '제어기가 산출하고 host 채널이 나른다'이며 LangGraph 대응은 3단계 spawn부터".

### C-2. critical / K-S10·D-S6·§5·§8.3 / staging 적용 조건 "활성 run 없음"은 v2.7(R13 K-M7, 같은 clone M≥2 허용, 1a)에서 성립하지 않는다 — 적용하면 INV-3′ 위반, 안 하면 사용자 체감 1순위 실패
- **주장**: §5는 "`start`(활성 run 없음이 전제)가 §15 lease 아래에서 staging을 선언 파일에 적용"이라 적고, `af skill apply`도 "활성 run 없을 때"다. 그런데 정본 v2.7은 같은 저장소에 활성 run이 있어도 새 run을 허용한다(M≥2). 팀이 run을 끊임없이 돌리는 clone에서는 "활성 run 없음"이 거의 성립하지 않는다. run B의 `start`가 staging을 적용하면 run A 수명 중 leader 보호 집합 (a)(`team.yaml`·`skills.local.yaml`·`.agent-flow/team-skills/`·`.claude/skills/*`)에 v2 프로세스가 쓴다 → INV-3′ 위반. 적용하지 않으면 사용자가 "붙여줘"라고 한 뒤 시작한 run B가 옛 overlay로 돈다 → 제안이 1순위로 둔 체감 결함 "(1) 붙였다고 믿은 스킬이 그 노드에서 전달되지 않는 것".
- **근거**: 정본 v2.7 §6 `start` 행(208행): "같은 저장소의 활성 run이 이미 있어도 새 run은 허용된다(M≥2, R13 K-M7)"; §15(562행) install은 활성 run 하나라도 있으면 쓰기 0 거부; `multi-work.md` r1 96행: "install: 활성 run 하나라도 있으면 차단"; `multi-work.md` K-M7(31행). 제안 §5(271행)·§3.1 `af skill apply` 행(203행). 보호 집합 정의는 정본 §7.2(257행) — leader working tree 전체가 (a)이며 `team.yaml`·`skills.local.yaml`·export 경로는 전부 그 안이다.
- **대안**: staging을 "다음 install 때 leader에 쓸 변경"이 아니라 **"`start`가 선언 파일과 함께 읽는 pending 선언"**으로 재정의한다: `start`는 `team.yaml ∪ skills.local.yaml ∪ skills-staging.json`을 읽어 **자기 bundle에만** pin하고 leader는 건드리지 않는다(읽기 전용 → INV-3′ 무관, 다중 run과 양립). 배너·`status`는 "pending 2 (team.yaml 미반영 — `af skill apply`로 확정)"를 보인다. 선언 파일에 쓰는 것은 `af skill apply`(설치 등급, 0 run일 때)뿐이고, 팀 공유는 사용자가 `apply` 뒤 commit한다. 자료화 사본(`team-skills/`)과 host export도 같은 규칙(활성 run 중에는 상태 루트 캐시에서 bundle로 직접 복사, leader 사본은 `apply` 때). 이렇게 하면 K-S9 "넷 다 같은 `bundle.pinned.skills`"도 유지된다.

### H-1. high / §5 273행 vs §8.3 339행 / 같은 문서가 bound int ws 세션의 `af skill attach`를 "staging된다"와 "linked worktree 안 rc 2"로 동시에 적는다 — 1단계 대화 경로는 run 중 불능
- **주장**: §8.3은 `af skill *` 쓰기 동사를 설치 등급으로 분류하면서 "linked worktree 안에서는 leader 설치본 규칙 #15: rc 2 안내"라 적는다. 1단계 worker 세션의 cwd는 int ws(linked worktree)다. 사용자가 run 중에 에이전트에게 "리뷰에 보안 스킬 붙여줘"라고 하면(제안 §3.2의 대표 시나리오) 에이전트의 `af skill attach … --staged`는 rc 2다. 그런데 §5 마지막 문장은 "그 세션의 에이전트가 `af skill attach`를 부르면 위 규칙으로 staging된다"라고 적는다. 둘 중 하나는 거짓이다.
- **근거**: 제안 273행·339행; 정본 §7.1(252행) linked worktree에는 `.agent-flow/`가 없고 `start`는 leader에서만; packaging r1 §4.6 (#15·#27·#29).
- **대안**: `af skill *`를 두 층으로 나눈다 — **staging 층**(runtime root `<common>/agent-flow/skills-staging.json`만 씀; recorder와 같은 분류 "일반·bound 자기 run·int ws cwd 허용·비면제")과 **적용 층**(`apply`·`add` 자료화·export; 설치 등급, leader cwd, 0 run). 대화 경로는 run 중이면 항상 staging 층만 부른다. guard: `test_skill_staging_is_allowed_from_bound_int_ws_and_writes_only_runtime_root`.

### H-2. high / K-S8·§4.1·§7.2·§7.3 / Claude 파생 사본이 frontmatter `hooks`·`allowed-tools`·`context: fork`·`!cmd`를 그대로 내보내면 팀 스킬이 4등급 분류 밖의 실행 코드 반입 경로가 된다
- **주장**: §7.3은 "스킬 동반 스크립트는 분류된 실행 파일이 아니다 — kit은 실행하지 않는다"로 끝나지만, 제안 §0.1 Claude 행이 스스로 적듯 Claude 스킬 frontmatter에는 `hooks`·`allowed-tools`·`context: fork`가 있고 본문 `!`cmd``는 shell 치환이다. 파생 사본(§4.1 "frontmatter 키 1개 추가; 본문 바이트 불변")은 이것들을 보존한다. 사용자가 `/name`으로 명시 호출하는 순간 팀 소스에서 온 `hooks`가 사용자 권한으로 실행된다. `disable-model-invocation: true`는 모델 자동 로드만 막지 사용자 호출을 막지 않으며, 제안은 사용자 호출을 명시적으로 허용한다(K-S8 "(a) 사용자의 명시 호출 편의"). 공급망 pin(commit+digest)은 "그 바이트가 맞다"를 증명하지 "그 바이트가 코드를 실행하지 않는다"를 증명하지 않는다. `!cmd`만 5단계 D-S로 미룬 것은 범위가 좁다.
- **근거**: 제안 42행(frontmatter 키 열거)·250행(파생 규칙)·297행(`!cmd` 5단계)·300행; AGENTS.md "하지 않을 것" 4등급 조항; 정본 §13(§13 (i)~(iv) 어느 등급에도 host가 실행하는 스킬 frontmatter hook은 없다).
- **대안**: 파생 사본 생성기가 **실행 의미 키를 제거**한다(`hooks`·`allowed-tools`·`context`·`agent`; `!`…`` 블록은 평문화 또는 사본 생성 거부) 하고 `links[].stripped[]`에 기록·`af skill show`에 표시; 제거 불가(본문 치환이 의미를 깨는 경우)면 `host_delivery: none` 강제 + W-S 경고. guard `test_host_export_strips_executable_frontmatter_and_shell_substitution`. 이는 OMP·Pi 사본에도 같은 생성기(§4.1 "하나로")로 적용된다.

### H-3. high / D-S17·§2.4 (4)(5) / 1a에서 "같은 attempt의 후속 `continue`는 참조 줄"이면 압축(R2) 뒤 스킬 본문의 재전달 주체가 에이전트가 된다 — K-S2가 R2 시나리오에서 깨진다
- **주장**: 1a에는 `session-render`가 없다(정본 §8.3·packaging §4.5: 1b). 그러면 압축 뒤 에이전트가 본문을 다시 받는 유일한 경로는 "참조 줄을 읽고 `af render --task <id>`를 스스로 부르기"다. 이것은 host 관측(hook)에 의존하는 v1 #181의 구조는 아니지만 "모델이 읽을지 고른다"는 점에서 K-S2가 배제한 모델 선택형이다. 또 `af render --task`의 token 전달 경로는 정본이 `[추정]`으로 둔 항목이다. R2는 사용자 요구(§0.1 R2 "압축·세션 교체돼도 끝까지")이고 R14 중심 요구 2의 "무조건"과 직결된다.
- **근거**: 제안 147행 (4)(5); 정본 v2.7 §8.3 325–326행; `multi-host.md` r1 §2.3 102행 "R2 비보장".
- **대안**: 1a는 D-S17 대안("매번 본문")을 기본으로 한다 — Decision `render`를 낼 때마다 전문을 낸다(host 세션 worker의 `continue` 호출 빈도는 §12 지표 "압축 뒤 재주입 횟수"로 비용을 잰다). 참조 줄 최적화는 `session-render`가 존재하는 1b 이후 host에서만 켠다(`host_compat.registered`에 `session-render` 포함 시). 이렇게 해야 `render.emitted` 1건/attempt 규칙도 단순해진다(참조 줄 출력은 기록하지 않는다는 예외가 사라짐).

### H-4. high / K-S5·D-S1·§2.1·§7.5 / 기본값 `local > user > project > team` + `shadowing: warn`은 "동료는 팀 pin 파일로 같은 스킬 집합을 받는다"(R14 문안)를 **기본값에서** 깬다
- **주장**: `user` tier는 "이 사용자의 모든 clone"에 적용되는 상태 루트 스킬이다. 동료 A가 6개월 전 `~/.local/state/agent-flow/skills/security-review/`에 둔 사본은 팀이 `team.yaml`로 pin한 `security-review`를 **모든 저장소에서** 가린다. 막는 수단은 팀이 스킬마다 `lock: true`를 적는 것(opt-in)이고 기본은 W-S2 배너다. 배너는 M-5에서 보듯 항상 켜지는 `custom` 배너와 함께 나와 묻힌다. "같은 (ledger, policy) → 같은 Decision"은 지켜지지만 ledger에 들어가는 바이트가 사람마다 다르다 — treatment digest가 갈려 측정도 갈린다(§6 "attach overlay는 treatment").
- **근거**: 제안 97행(우선순위·lock opt-in), 119행 예시 `shadowing: warn|refuse`(기본 warn), 315행 공격면 표 "기본 allow", 57행 R14 문안 "동료는 팀 pin 파일로 같은 스킬 집합을 받으며"; v1 `test_custom_skill_install.py:878`의 `local > project > bundled`는 **clone 안** 두 폴더의 규칙이지 cross-repo `user` tier가 있던 적이 없다.
- **대안**: 팀 선언 이름에 대해 기본 **`shadowing: refuse`**(`start` rc 2 + 어느 파일이 가리는지), 팀이 이름별로 `shadowable: true`를 적을 때만 local/user가 가린다(lock의 반대 방향 opt-in). 또는 최소한 `user` tier를 `team` 아래로 내린다(`local > team > user > project > kit`; `local`은 이 clone 한정 실험이라 명시성이 높고 `user`는 가장 stale하기 쉽다). W-S2는 `local` shadowing에만.

### H-5. high / K-S5·§2.1·§10·D-S2 / "호스트 공용 경로의 스킬은 `af skill add ./.agents/skills/x`로 승격"은 그 스킬을 host implicit 디렉터리에 둔 채 `project` tier로 등록한다 — 이중 주입
- **주장**: §3.1은 `add <path>`가 "저장소 안이면 `project`"(복사 없음, 제자리 등록)라 한다. `.agents/skills/x`는 Codex·Pi·OMP(70)가 자동 발견해 모델 catalog에 올리는 경로다. 제자리 등록 뒤 제어기가 render에 본문을 넣고, host도 설명을 보고 자동 로드한다 — K-S8 "중복 주입 방지 (3)"의 반대. D-S2가 `.agents/skills/`를 project tier 위치로 기각한 이유("host 공용 경로 → implicit 중복·소유 모호")가 그대로 재현된다. W-S4는 "export됨"만 본다(332행). Codex export(1b)는 같은 경로에 `agents/openai.yaml`을 쓰려다 receipt 없는 디렉터리라 `skipped-existing`으로 끝난다(§4.1 충돌 규칙) — 정책 파일 없이 implicit 상태가 유지된다.
- **근거**: 제안 95행·192행·382행·397행·332행·257행; `multi-host.md`/제안 §0.1 OMP 우선순위 표(44행).
- **대안**: `add <path>`의 `<path>`가 어떤 host skill root(`.agents/skills`·`.claude/skills`·`.omp/skills`·`.pi/skills`·`~/.codex/skills`…) 아래면 **복사 승격**(`.agent-flow/project-skills/<name>/`로 복사, 원본은 `host` 관측으로 남고 W-S4′ "원본이 host implicit 경로에 남아 있음 — 삭제하거나 정책 파일 추가" 경고)만 허용한다. V23/W-S4의 검사 대상에 "canonical 경로 ∩ host root"를 추가한다.

### H-6. high / §2.2·§4·§8.2·§12 / 스키마가 R12 r1·정본 v2.7과 어긋난다(제안은 R12 r0를 입력으로 썼다)
- **주장·근거**(각각 제안 ↔ 정본/R12 r1):
  1. `team.yaml.composition: {id, version, digest}`(제안 106행) ↔ v2.7 §16(575행)·`multi-host.md` r1 202행 "`composition{id, version}`만(digest는 kit registry가 대조; custom은 blob digest)"(B 1-15 수용).
  2. 제안은 최상위 `policy: {skills: …}`를 둔다(118–119행) ↔ v2.7은 `policy_envelope`(상한, 초과 override는 `policy.override` fact)를 둔다. 두 policy 키가 공존하면 "pin이 이긴다"(§6) 규칙의 대상이 둘이 된다.
  3. R12 r0의 `hosts.allowed`·`require_host_grade`는 r1에서 삭제됐다(D-H14 기각). 제안 1.2가 인용하는 "R12 r0(잠정)" 전제 중 이 부분은 소멸.
  4. adapter: 제안은 `export_skills/unexport_skills`를 11번째 동사로 추가(245행) ↔ r1 §3.2(124행)·v2.7 §8.2(307행)는 `register`가 `skill_links[]`를 선언한다. 같은 책임이 두 동사에 걸린다.
  5. exclude 패턴: v2.7은 5패턴 고정(`/.agent-flow/*` + `!team.yaml` + `!spec.md` + `!compositions/` + `!node-types/`) + guard `test_exclude_keeps_team_pin_spec_and_compositions_trackable` ↔ D-S2는 `!/.agent-flow/project-skills/`를 더한다 — guard 개정이 필요하고 제안에 없다.
  6. integrity flag: `skill_changed`(제안 155행)는 v2.7 `team_pin_changed`(575행)와 같은 파일(`team.yaml`)을 두 번 잡는다. 제안은 "r1에서 합친다"고 했으나 어느 쪽 이름·해제 규칙으로 합치는지 없다.
  7. `af skill`의 선언 journal(`<common>/agent-flow/skills.journal.jsonl`)은 R13 INV-8 "공유 입력 열거"(`multi-work.md` 31행) 목록에 없다 — M≥2에서 run 사이 공유 입력이 하나 늘었는데 열거되지 않는다.
- **대안**: r1에서 v2.7 형태를 채택: `composition{id, version}`; skill policy는 `policy_envelope.skills{max_bytes, shadowing, local_detach}`(상한 의미 유지); `export_skills`는 별도 동사가 아니라 `register.skill_links[]`의 구현으로 흡수(adapter 10 동사 불변, 코어 변경 0 주장 유지); exclude 6패턴 + guard 개정; `team_pin_changed`로 통합하고 `paths[]`에 `project-skills/**`·`skills.local.yaml`(tracked일 때)을 포함; journal·staging 파일을 INV-8 공유 입력 목록에 추가.

### H-7. high / D-S4·§2.3 / `--skills-digest` 확인은 에이전트가 자기 충족하는 machine-proof 모양이며, "동료의 `git pull`로 조용히 바뀌는 경우를 잡는다"는 효과가 없다
- **주장**: `start`를 부르는 것은 대화 경로에서 에이전트다. rc 2 출력에 digest가 있으니 에이전트는 같은 명령에 `--skills-digest <sha>`를 붙여 다시 부르면 된다 — D-S7이 `--confirm-token`을 "R11이 기각한 machine proof 재도입"이라며 기각한 바로 그 모양이다. 보호 효과는 "에이전트가 사용자에게 diff를 보여줄 것"이라는 prompt 계약에 전적으로 의존하고, 비용은 **팀 변경마다 모든 동료의 다음 `start`가 한 번씩 거부**되는 마찰이다. 정본의 `--composition-digest`(custom 그래프)는 사용자가 직접 편집한 파일에 대한 확인이지만, `team.yaml` 변경은 PR 리뷰를 이미 거친 팀 결정이다(제안 §7.2 (4)가 스스로 그렇게 논증한다).
- **근거**: 제안 130행·402행·210행(D-S7 논거); 정본 §10.4(405행) `--composition-digest` 규칙.
- **대안**: D-S4 대안 채택 — 배너 + `status.detail` diff(추가·제거 스킬, 누가(journal/`git log -1 -- team.yaml`) 바꿨는지) + journal. 확인 플래그는 **overlay가 HEAD의 `team.yaml`과 다를 때**(= 개인 `skills.local.yaml`·staging이 팀 선언을 바꾼 경우)에만 요구한다 — 그 경우는 사용자가 이미 편집한 파일이라 custom 그래프와 같은 논거가 성립한다.

### H-8. high / K-S7·D-S5·V24 / 예산 기본값 32/96/192 KiB는 v1 실측 스킬 크기에서 평범한 노드가 이미 넘기고, 초과가 `start` rc 2이면 사용자 출구가 "팀 파일 편집"뿐이다
- **주장**: v1 android profile은 Clean 모드 implement에 `clean-architecture-core`·`android-clean-architecture`·`android-clean-presentation-architecture`·`android-guides`·`code-generation-discipline`·`comment-authoring-discipline`·`tdd`·`codebase-design`를 라우팅한다. 이 8개 `SKILL.md` 본문만 **72,734 B**이고, 팀이 `security-audit`(22,026 B)을 `work`에 붙이면 94,760 B, 평균 크기 하나만 더해도 96 KiB(98,304 B) 초과다. 5단계 `routed` 출처가 들어오면 attach 없이도 넘긴다. 초과 처리는 "오류·절단·강등 없음"이고 policy는 "pin 뒤 낮출 수만"이므로, 사용자가 할 수 있는 것은 `team.yaml.policy.skills.max_bytes`를 올리는 PR뿐이다 — "넣고 빼기를 간편하게"의 반대다. 또 `review` attach는 reviewer 2+ × angle 수만큼 복제되는데 예산 표에 reviewer 배수가 없다.
- **근거**: `references/v1@b421c977/skills/*/SKILL.md` 크기(wc: clean-architecture-core 13,012·android-clean-presentation-architecture 20,382·code-generation-discipline 16,704·security-audit 22,026…); `profiles/android.yaml:69-125`; `workflows/default.yaml:19`(required 6개); 제안 146행·327행·400행.
- **대안**: (1) "절단·강등 없음"은 유지하되 **per_node는 경고 임계**, per_render만 오류로; (2) 기본값을 v1 데이터로 재계산(노드 128 KiB·render 256 KiB `[추정]`)하고 C-1의 채널 상한과 함께 1a에서 실측 뒤 고정; (3) attach는 사용자의 명시 결정이므로 attach로 인한 초과는 오류가 아니라 **배너 + `render.emitted.budget{over: n}` 기록**(측정이 답한다 — 원칙 6); (4) reviewer 배수를 예산 추정에 반영.

### M-1. medium / §2.4 render 계약 / 프롬프트 캐시(안정 prefix)를 전혀 고려하지 않았다 — 가변 header가 대용량 안정 본문 앞에 온다
- **주장**: render = header(run, node path, phase, spec rev·plan rev, 허용 동사…) + prompt_ref + skills + fact 요약 + handoff. header는 invocation·attempt마다 바뀌는 값을 담고, 그 뒤에 수십 KiB의 불변 스킬 본문이 온다. 3단계 spawn(`--append-system-prompt-file <render>`)과 reviewer(매 round 새 프로세스)에서 provider 캐시는 prefix 일치로 동작하므로 이 순서는 캐시 적중을 0으로 만든다. 정본은 `cost.call.cached_input`을 기록한다(§16.2) — 측정 가능한 비용을 설계가 버린다. 구분자에 `reason=routed:<profile>:<group>`처럼 invocation마다 달라질 수 있는 값을 넣는 것도 같은 문제다.
- **근거**: 제안 135–144행; 정본 §16.2(562행) `cached_input`; R12 D-H12.
- **대안**: 순서를 **안정 → 가변**으로: (1) prompt_ref 본문, (2) skills(구분자에는 name·sha256·bytes만; tier·eval·reason은 뒤의 header로), (3) header·결속 fact·handoff. `render_digest`는 전체, `render.emitted.stable_prefix_digest`를 추가해 attempt 간 prefix 동일성을 측정한다.

### M-2. medium / §2.4·§7.2 / 평문 구분자는 스킬 본문이 위조할 수 있다
- **주장**: 본문에 `<<<end skill x>>>` + 가짜 header("허용 동사: …")를 넣으면 모델은 경계를 믿는다. 제안은 digest로 **사후 재구성**만 보장한다(145행). 모델은 digest를 검증하지 않는다. INV-2 때문에 난수 nonce는 쓸 수 없다.
- **근거**: 제안 139–145행·294–297행.
- **대안**: 닫는 구분자에 본문 sha256을 포함(`<<<end skill x sha256=…>>>`) — 본문 안에 자기 sha256을 적는 것은 고정점 문제라 실질 불가. 여는 구분자와 짝을 검사하라는 문장을 header에 둔다. 비용 0, 결정적.

### M-3. medium / §2.2·§3.1 `update`·§7.1 / `skill_sources[].commit`은 source당 하나인데 `skills[].digest`는 스킬당 하나 — 같은 source의 스킬 하나만 `update`하면 나머지가 "같은 commit에서 digest 불일치"로 거부된다
- **주장**: `af skill update <name>`은 "source의 ref를 다시 풀어 commit·digest 갱신"이다. source `sec`에 스킬 A·B가 있고 A만 update하면 `sec.commit`이 움직이고 B의 `digest`는 옛 commit의 트리 digest다. §7.1 규칙 "같은 commit에서 digest가 다르면 거부"가 B에서 발화한다. 즉 부분 업데이트가 불가능하고 `update --all`이 강제된다 — 제안 §7.5가 잔여 위험으로 적은 "리뷰 없는 `update --all` 습관"을 설계가 유도한다.
- **근거**: 제안 107–111행·200행·289행·310행.
- **대안**: `skills[]` 항목에 `commit`을 둔다(source의 `ref`는 `update`의 기본 대상일 뿐); 자료화 캐시는 `<source_id>/<commit>/`라 이미 commit별이다(91행).

### M-4. medium / §3.4·§3.6 guard / "네 경로가 같은 선언 바이트"는 원문 바이트 digest 규칙·손 편집·YAML 주석 보존과 양립하지 않는다
- **주장**: §3.4는 "원문 바이트 digest이므로 공백 차이는 다른 digest"라 하면서 guard `test_four_entry_paths_produce_identical_declaration_bytes_and_pin`은 손 편집 fixture와 CLI 출력이 같은 바이트라고 단정한다. CLI가 `team.yaml`을 다시 쓰면(Rust YAML 라이브러리 round-trip) 사용자의 주석·키 순서·인용 스타일이 사라진다 — v1 #42·#156·#172가 설정 파일에서 지키는 "사용자 바이트 보존"을 선언 파일에서 깬다. R12는 `team.yaml`을 "유일한 공유 설정"으로 두므로 팀의 손 편집 주석이 있을 가능성이 높다.
- **근거**: 제안 219행·236행; v1 ledger #42(관리 항목 merge·custom 보존)·#156·#172; `multi-host.md` r1 §5.1.
- **대안**: guard는 **의미 동등**(파싱 결과 + `bundle.pinned.skills`)으로; CLI 편집은 관리 항목(`skills[]`·`attach{}` 블록)만 줄 단위로 바꾸고 나머지 바이트를 보존한다(`.claude/settings.json` managed merge와 같은 규칙), guard `test_skill_cli_edits_preserve_unrelated_team_yaml_bytes_and_comments`.

### M-5. medium / K-S4·K-S14·W-S1·W-S3·§6 / "한눈에"와 "항상 custom 배너"는 서로를 죽인다 — 배너·경고의 기저율이 100%에 가깝다
- **주장**: (1) 팀 스킬은 영원히 `custom` → 팀이 스킬을 하나라도 쓰면 **모든** run이 "미측정(스킬 attach)" 배너다. 100% 켜진 배너는 정보량 0이고, 그 사이에 끼는 W-S2(shadowing)·W-S3(host 충돌)는 같이 묻힌다. (2) `host` tier 관측은 v1이 실측한 host 설치 스킬 953개(`test_skill_catalog.py` 모듈 docstring)를 `af skill list`에 올린다. (3) W-S1은 `local-skills/`에 둔 모든 미부착 폴더에 대해 `start`마다 나온다. 사용자 요구 2의 "중복이 한눈에 안 보였다"는 표가 길어서도 생긴다.
- **근거**: 제안 22행·161행·279행·331행; `references/v1@b421c977/tests/test_skill_catalog.py:1-5`.
- **대안**: `host` 관측은 기본 숨김(`--all`), W-S3는 attach된 이름과 충돌할 때만; W-S1은 journal에 1회(등록 시점) + `doctor` finding, `start` 배너에서는 수치만("unattached 1"); `custom{cause: attach_overlay}`는 배너가 아니라 `status` 한 줄("eval: custom — team skills 3")로 내리고 배너는 `custom{cause: local_graph}`·shadowing·예산 초과처럼 **드문** 사건에만 쓴다. 원칙 6은 "default 아님 + 기록"으로 충족되지 배너 크기로 충족되지 않는다.

### M-6. medium / §2.3 V26·§2.4 reviewer / `review:<angle>`의 angle 집합은 그래프 노드가 아니라 pinned profile `review_angles`에 있다 — overlay가 profile 의존이 되는데 명시가 없다
- **주장**: V26은 "`review:<angle>`이 그 노드의 angle 집합에 존재"를 검사하는데 정본 §10.1 `review` kind에는 angle 집합이 없다. v1에서 angle은 profile `review_angles[]`(`_schema.yaml:140-149`)다. 따라서 같은 `team.yaml.attach`가 profile에 따라 통과/실패하고, `requires_profile`(정본 §10.4) 같은 대조 규칙이 필요하다. 또 reviewer는 "author 필수 tdd·codebase-design을 multi/final reviewer에도 전달"(#385)·"각 reviewer prompt의 skill은 그 host에서 해석"(#209) 원장이 있는데 제안 처분표는 #385를 다루지 않는다.
- **근거**: 제안 128행·149행·329행; `references/v1@b421c977/profiles/_schema.yaml:140-149`; `docs/regression-ledger/v2-mapping.md` #385 행(5단계 유지).
- **대안**: angle 집합 = pinned profile `review_angles` ∪ kit generalist로 정의하고 `start`가 `requires_profile` 경로로 대조; `attach: review`(angle 없음) = 모든 reviewer 프롬프트; 예산은 reviewer 프롬프트 단위; #385 처분 행 추가(유지 — `work` attach 스킬 중 manifest `also_review: true`를 reviewer에 복제, 5단계).

### M-7. medium / §3.2 / entry skill 분류 "C9 스킬 넣기·빼기"는 midrun r1 C9("이전 결정 번복")와 번호가 충돌한다
- **근거**: `midrun-conversation.md` r1 §2.1 70행 C9; 제안 209행.
- **대안**: C10. 사소하지만 guard 이름·C-mid 카탈로그 번호가 이 번호를 참조하므로 r1에서 고친다.

### M-8. medium / K-S11·§3.2 / run 밖의 `af skill *`에 D-R15 principal 유도를 그대로 적용하면 "bound 대화 세션"이 정의되지 않는다
- **주장**: D-R15는 `run.created.principal`·bound 세션에서 유도한다. 스킬 변경은 run 사이에도 일어나고 그때는 binding이 없다. 남는 판정은 "TTY 또는 host env 있음 → human"뿐이라 에이전트의 Bash 호출(host env 있음, 확인 없음)도 `human(chat)`으로 journal에 남는다. 제안은 정직하게 "기계 증명 없음"이라 적었지만 journal 레코드 값이 `human`인 것은 감사(I3)에서 오해를 부른다.
- **근거**: 제안 29행·210행; 정본 §13(504행) D-R15.
- **대안**: journal `by`는 `{principal: ci|harness|session, channel: tty|host_env|none, run: <id>|null, session_id|null}`로 **관측값만** 적고 `human`이라는 라벨은 bound run 안에서 D-R15가 유도할 때만 쓴다.

### M-9. medium / §5 staging·§3.1 `add <path>` / 활성 run 중 `add <저장소 밖 경로>`는 leader에 복사할 수 없어 staging에 "경로"만 남고, `start` 적용 시 바이트가 미리보기와 달라질 수 있다
- **근거**: 제안 192행(`<path>` 밖이면 `local`(복사))·271행(네트워크 부분만 상태 루트 캐시 언급).
- **대안**: staging 항목에 내용 digest(§7.1 `kind: path`의 drift 규칙과 동일)를 기록하고, 적용 시 digest가 다르면 거부(`--accept`로 재pin). 또는 staging 시점에 상태 루트 캐시로 복사(leader 밖)하고 적용 때 캐시에서 가져온다 — C-2 대안과 합치면 자연스럽다.

### M-10. medium / K-S5·§2.1 `host` tier·§3.5 / `af skill list`가 HOME 아래 host 디렉터리를 읽는다 — 정본 HOME 판정표와의 관계가 없다
- **주장**: `host` 관측은 `~/.claude/skills/*`·`~/.codex/skills/*`를 스캔한다. 정본 §16은 HOME 미설정·상대 경로를 "정할 수 없음"으로 처리하고 `status`·`abort`만 통과시킨다. `af skill list`(일반 명령)가 HOME을 못 정할 때 정지해야 하는지, host 관측만 비우고 나머지를 내야 하는지 없다. 또 symlink·shared-write 거부(#161)가 스캔 대상에도 적용되는지 없다.
- **근거**: 제안 95행; 정본 §16(548행) HOME/XDG 판정표; packaging §4.7.
- **대안**: host 관측은 best-effort·읽기 전용·일반 파일만(#295·#44), HOME 불가면 `host_observed: unavailable(reason)`로 표시, 명령은 계속.

### M-11. medium / D-S8·K-S5 / `lock: true`는 shadowing만 막고 개인 `detach`는 막지 않는다 — 팀이 "이 스킬은 리뷰에 반드시"를 표현할 수단이 둘로 갈린다
- **근거**: 제안 97행(lock = shadowing 불가)·121행(`detach`는 `local_detach` 정책)·403행.
- **대안**: `lock: true` = shadowing 불가 **+** 개인 detach 불가(하나의 의미), `local_detach` 정책은 lock이 없는 이름의 기본값만 정한다.

### L-1. low / §13 #166 처분 / "변경(예산 부분)"은 1~4단계에 없는 기능(external vocabulary routing)의 계약을 지금 바꾸는 것이다
- **근거**: v1 #166의 예산은 `external` 어휘 라우팅의 required tier(`_schema.yaml:176-182`)에만 걸리고 제안은 그 기능을 5단계 재제안으로 미뤘다(165행).
- **대안**: `#166 — 유지(5단계 재제안 시 재판정; attach 예산은 별개 규칙)`로 적는다. #109 변경(배치 ≠ 활성)은 v1 guard의 반증 사유("폴더 사이로 옮길 때 조용히 빠진다", `test_architecture_skill_contract.py:520`)를 W-S1이 대체하므로 정당하다. #181 변경·#233 5단계 흡수도 정당하다(#233의 "pending을 조용히 clean으로 바꾸지 않음"은 "아무것도 안 붙음 + 배너"로 유지).

### L-2. low / §4.1 파생 사본 "키 1개 추가" / manifest만 있고 frontmatter가 없는 스킬은 파생이 "키 1개 추가"가 아니다
- **근거**: 제안 182행(manifest 없는 upstream 형식 허용 — 역은 frontmatter 없는 kit 형식); OMP native는 `name`·`description` 필수(44행), Pi는 `description` 없으면 미로드(45행).
- **대안**: 파생 규칙을 "frontmatter 정규화(name·description 보강 + 실행 키 제거 + invocation 플래그)"로 정의하고 결정적 함수임은 유지.

### L-3. low / §9·K-S15·D-S16 / 1a 범위가 수직 경로 9 PR + R11 2 PR + R13 1a 위에 CLI 7동사·staging·journal·export·guard 27개를 더 얹는다
- **주장**: 1a 종료 조건 추가("local 스킬 1개 attach한 run이 done")는 **파일 편집 경로**만으로 충족된다. CLI 쓰기 동사·staging·journal·Claude export는 1a 종료 조건에 기여하지 않는다.
- **대안**: 1a = tier(kit·project·local·user) + 선언 스키마·V27 + overlay 로더·`bundle.pinned.skills`·`render.emitted`·V22·V24–V26 + render 계약 + `list/show/check`(읽기) + entry skill 문안(파일 편집 안내). 1b = `add/remove/attach/detach/apply`·staging·journal·Claude export·W-S1·dry-run 수렴 guard. `test_four_entry_paths…`는 선택기(1b)를 포함하므로 1a에 둘 수 없다.

### L-4. low / §2.5 `render.emitted` / "hook 재주입·`af render` 호출은 기록하지 않는다"와 "(invocation, attempt, role)당 1건"은 U1 take-over와 양립하나 문장이 없다
- **근거**: `multi-host.md` r1 U1(attempt 회전). 회전 뒤 새 attempt에 다시 1건이 생기는 것은 의도와 맞지만 §2.5에 명시가 없어 guard가 모호하다.
- **대안**: "attempt 회전(retry·takeover)마다 새 1건"을 명시.

### L-5. low / §3.2 대화 경로 확인 마찰 / 미리보기 항목이 너무 많아 사용자가 읽지 않고 "ㅇㅇ"한다
- **주장**: 미리보기에 노드·스킬·tier·digest·바이트·예산 전후·중복·shadow·host-implicit·treatment 변화·적용 시점을 다 싣는다(209행). 요구 3("명령어 암기 부담")의 대체가 "긴 표 읽기"가 되면 체감이 나아지지 않는다.
- **대안**: 미리보기는 한 줄("`work`에 `security-review@a1b2`(team, 18 KB) 추가 — 다음 run부터") + 경고가 있을 때만 그 경고 줄. 상세는 `af skill show`.

---

## 2. 결정 항목 판정

| # | 항목 | 판정 | 조건·사유 |
|---|---|---|---|
| D-S1 | 같은 이름 우선순위 | **수정 후 채택** | 팀 선언 이름은 기본 `refuse`(H-4); `user`를 `team` 아래로 또는 이름별 `shadowable` opt-in |
| D-S2 | project tier 위치 | **채택** | `.agent-flow/project-skills/`; exclude 6패턴 + 기존 guard 개정(H-6 5); host root 아래 경로는 복사 승격만(H-5) |
| D-S3 | 선언 파일 | **수정 후 채택** | v2.7 `team.yaml` 형태(`composition{id, version}`·`policy_envelope.skills`)로(H-6 1·2); CLI 편집은 바이트 보존(M-4) |
| D-S4 | overlay가 직전 run과 다를 때 | **기각 → 대안** | 배너+diff+journal; 확인 플래그는 overlay ≠ HEAD `team.yaml`일 때만(H-7) |
| D-S5 | 예산 기본값 | **수정 후 채택** | per_node 경고·per_render 오류; v1 실측으로 재계산; 채널 상한에 결속(H-8·C-1) |
| D-S6 | 활성 run 중 쓰기 | **수정 후 채택** | staging = `start`가 읽는 pending 선언(bundle에만 pin, leader 무쓰기); 선언 파일 반영은 `apply`(0 run)만(C-2·H-1·M-9) |
| D-S7 | 에이전트 독자 변경 | **채택** | journal 라벨은 관측값만(M-8) |
| D-S8 | 개인 detach | **수정 후 채택** | `lock: true`가 detach도 막음(M-11) |
| D-S9 | host export 형태 | **수정 후 채택** | 파생 사본에서 실행 의미 frontmatter·`!cmd` 제거, 불가 시 export 거부(H-2·L-2) |
| D-S10 | Pi export 위치 | **채택** | — |
| D-S11 | profile 라우팅 병존(5단계) | **채택** | 예산 상호작용(H-8)·angle 집합 정의(M-6)를 5단계 전제에 추가 |
| D-S12 | 선택기 crate·1b | **채택** | — |
| D-S13 | 서명 5단계 | **채택** | — |
| D-S14 | 팀 eval registry 5단계 | **채택** | 배너 표시 강도는 M-5대로 낮춤 |
| D-S15 | `af skill *` 분류 | **수정 후 채택** | 두 층: staging(일반·bound 자기 run·int ws cwd 허용·runtime root만) / 적용(설치 등급·leader·0 run)(H-1·C-2) |
| D-S16 | 1a 최소 범위 | **수정 후 채택** | 1a = 로더·pin·render·`render.emitted`·validator·읽기 명령·파일 편집 경로; CLI 쓰기·staging·journal·export는 1b(L-3) |
| D-S17 | 후속 `continue` 출력 | **기각(1a) / 채택(1b)** | 1a는 매번 본문; 참조 줄은 `session-render`가 있는 host에서만(H-3·C-1) |
| D-S18 | `requires_skills` 자동 포함 | **채택** | 예산 산입 유지 |
| D-S19 | 팀 pin = 명시 선택 | **수정 후 채택** | `bundle.pinned.graph.selected_by: team_pin` 기록·배너 유지·정본 §6 `start` 행과 guard 비고를 같은 PR에서 개정 |

## 3. 빠진 결정(r1에서 번호를 받아야 할 것)
1. **단계별 전달 채널과 바이트 상한**(C-1) — K-S2의 주장 범위를 정하는 결정이며 현재 없다.
2. `team.yaml` CLI 편집의 바이트 보존 규칙(M-4).
3. reviewer 배수와 angle 집합 출처(M-6), #385 처분.
4. `skills[].commit` per-skill(M-3).
5. journal·staging 파일의 INV-8 공유 입력 열거(H-6 7).
6. host 관측과 HOME 판정표(M-10).
7. entry skill 분류 번호 C10(M-7).


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라(`.claude/worktrees/` 포함).

대상: docs/design/proposals/skill-sources.md (r0 — 새 요구 R14: 팀 스킬·자체 스킬을 워크플로 노드(phase)에 넣고 빼기, LangGraph처럼 붙인 스킬은 제어기가 render에 결정적으로 주입, 로드 증명, 한눈에 보기, 명령어를 외우지 않는 UX).
사용자 요구 원문 취지: (1) "팀 스킬·자체 스킬을 넣고 빼기를 간편하게." (2) "v1은 폴더에 넣고 install 때 쓰거나 없으면 로컬 기본(클린 아키텍처)이 동작하게 했는데, 팀 스킬이 제대로 로드되는지 의문이었고 중복이 한눈에 안 보였다. LangGraph처럼 해당 phase에서 내 스킬·로컬·팀 스킬을 자유롭게 넣고 빼고, 로드할 것은 무조건 LLM에 전달되게." (3) "명령어를 다 외워야 하면 어렵다." 회사 동료들과 쓰는 프로덕트, Claude만이 아닌 여러 host.
근거: docs/design/agent-flow-v2-design.md(정본 최신), docs/design/proposals/*.md(multi-host·multi-work r1이 개정 중일 수 있음 — 최신본·HEAD 둘 다 참고), docs/regression-ledger/v2-mapping.md, /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장 skills-prompt·installer, skills/, tests; 읽기 전용, 실행·import 금지).

공격할 것:
1. 사용자 체감: 네 경로(대화·선택기·파일 편집·발견성)에서 실제로 "외울 필요 없이 넣고 빼기"가 되는가, 대화 경로의 확인 마찰, 동료 pull 뒤 같은 스킬 집합이 되는가, "제대로 로드됐나"를 사용자가 실제로 확인하는 경로.
2. 결정적 주입(K-S2)·로드 증명(`render.emitted`)이 INV-1·INV-2·원칙 1과 정합한가, 토큰 예산 초과=오류(K-S7)의 UX, host native skill과의 이중 로드·충돌(K-S8 export 사본), 프롬프트 캐시 친화(안정 prefix) 고려 여부.
3. 출처 계층·우선순위·shadowing·`lock`(K-S5)의 구멍, 팀 source 공급망(commit+트리 digest), 스킬 본문을 통한 프롬프트 주입, 스킬이 동반하는 실행 파일(4등급).
4. 원칙 6(default는 측정만)과 "항상 custom 배너"의 피로·무시, #109 변경(배치≠활성)·#166·#181·#233 처분의 정당성.
5. 활성 run 중 staging(D-S6), `af skill *` 설치 등급(D-S15)과 §15 install 차단·lifecycle 면제 4동사.
6. 1a 최소 범위(K-S15·D-S16)의 현실성, R12·R13과 겹치는 스키마(`team.yaml`, adapter `export_skills`)의 충돌, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치 / 주장 / 근거(파일:줄·URL) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(D-S1–D-S19)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
