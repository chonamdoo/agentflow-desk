# 설치 형태 적대적 리뷰 — 프로젝트별 install(현행) vs 전역·host-native·하이브리드·서버 (2026-10-29, Fable 5.1)

대상: 정본 `docs/design/agent-flow-v2-design.md` v2.10.15 §3·§6·§7.2–§7.4·§8.2·§13·§14.1·§15·§16·§20·§21, 제안 `packaging-install.md` r1(K4·K5·K8·P16·§4·§5·§9·§10), `multi-host.md` r1(U2·§5), `multi-work.md`, `skill-sources.md`, `AGENTS.md` 불변식·"하지 않을 것", 구현 `crates/af-install/src/{lib,install,claude,toolchain,state_root}.rs`, guard `tests/test_install*.py`·`test_hooks.py`·`test_installer_script.py`, 대응표 `docs/regression-ledger/v2-mapping.md`, 에픽 `chonamdoo/agentFlow#12`와 하위 #30·#31·#32·#2–#11, `docs/epic/origin-agent-flow-468.md`(외부 하네스 조사 53건), `docs/references/thinkrail-7c9150c.md`. 저장소 파일은 이 보고서 외에 수정하지 않았다. 표기: `[doc]` 외부 공식 문서에서 이 라운드에 읽음 · `[source]` 이 저장소의 정본·제안·코드·guard에서 확인 · `[observed]` 이 컨테이너에서 실행·관측 · `[estimate]` 코드·문서에서 도출했으나 실행 확인 없음.

사용자 질문: "프로젝트별 설치가 맞는 형태인가, 다른 권장 구조가 더 나은가. 에픽·이슈에 나온 다른 코딩 에이전트 하네스를 포함해 적대적으로 검토하고, 영향 범위·장단점을 비교한 제안을 내라."

## 0. 결론 한 줄

**프로젝트별 install(A, `<git common dir>/agent-flow/kit/` + 기계 로컬 등록 + 팀 pin 파일 1개)을 유지한다.** 대안 B·C·D는 각각 INV-8(run 간 공유 입력 확대)·kit 소유 등급(sha256 pin + 실행 전 검증)·원장 #164·#228·#177 중 적어도 하나를 깨고, E(서버·daemon)는 에픽 D1(harness turn namespace)과 §6 "daemon 없음" 원칙에 막힌다. 다만 적대적 검토가 현행 A에서 찾은 **구멍 4건**(noexec·quarantine 위치, leader 이동, 업그레이드 N회 마찰, 온보딩 "install 없는 clone")은 설계 1~2줄과 guard 2개로 닫고, D(전역 content-addressed 바이너리 저장소 + repo별 pin)는 **2단계 측정 뒤 재개 조건**을 적어 둔다(§7).

---

## 1. 현행 형태 — 소스로 확인한 것 (요약을 믿지 않고 다시 읽음)

| 항목 | 확인 | 근거 |
|---|---|---|
| 설치본 위치 | `<git common dir>/agent-flow/kit/{bin/af, kit.json(schema 2), kit-assets.json, install.journal.json}`; 작업 트리 `.agent-flow/bin/{af,agent-flow}`는 그 바이너리로의 symlink | `[source]` §3 Repository 행·§6 `af` 문단·packaging §4.1 K4·`install.rs` sweep 목록 `".git/agent-flow/kit"`·`claude.rs` 명령 = 설치 바이너리 절대 경로 |
| 전역 실행 파일 | `~/.local/share/agent-flow/versions/<ver>/af` + `~/.local/bin/agent-flow-kit`(origin). 전역 `af`·`agent-flow` 없음(K3). lifecycle 명령은 cwd의 설치본을 검증한 fd로 exec(relay) | `[source]` §15·packaging §3.2·§4.2·`lib.rs::relay`·`test_installer_script.py` |
| host 등록 | Claude `.claude/settings.local.json`만(local_only; tracked·`.claude` symlink면 rc 2) + entry 링크 `.claude/skills/agent-flow`; Codex·OMP·Pi는 1b, adapter `register`가 위치·`info/exclude` 보장·degraded 판정 | `[source]` §8.2 표·§13·multi-host U2·`claude.rs::SETTINGS`·`install.rs` ls-files 검사·`test_claude_registration_is_machine_local_and_untracked` |
| 팀 공유 | tracked는 `.agent-flow/team.yaml`(+ compositions·node-types·project-skills·spec.md)만; exclude 6패턴 | `[source]` §16·`test_exclude_keeps_team_pin_spec_compositions_and_project_skills_trackable` |
| run 상태 | runtime root `<common>/agent-flow/{runs,install.lock,gitconfig,*-staging.json}` + 사용자 상태 루트(`AGENT_FLOW_STATE_ROOT`→XDG→`~/.local/state/agent-flow`: 중앙 ws·archive·verify 임시 checkout) | `[source]` §3·§16·packaging §4.7·`state_root.rs` |
| install 차단·트랜잭션 | inode lease + durable active-run 판정(ledger tail) → journal 세대 → 쓰기 → receipt → kit.json rename commit; 활성 run이면 쓰기 0 | `[source]` §15·`install.rs::install` 557–700행·`test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count` |
| 업그레이드 | origin 교체 → leader에서 `install`(설치본 `install`은 origin 위임 #368) → 세대 N+1; run 중 kit 혼합은 `continue` rc 2 "kit mismatch"; `runtime_replaced`는 abort-only | `[source]` §15 v2.10·§21 G44 |
| 실측 숫자 | hook 모양 바이너리 k=1 7.6ms·k=6 13.7ms; musl static stripped 505KB(hook stub), 제품 3–8MB `[estimate]` | `[source]` packaging §0.1(그 라운드의 `[observed]`) |

현행 형태의 **설계 근거**는 세 가지로 압축된다: (1) `git clean -fdx`가 실행 표면을 지우지 못함(P16 (B)), (2) linked worktree의 설치본 탐색 = common dir 해석 하나(#314·#330), (3) 원장 #164 "hook runtime·installer를 사용자 전역 공유 runtime으로 재중앙화하지 않음"(guard `test_hook_runtime_stays_repo_local_not_user_global`이 `binary.path`가 `<leader>/.git/` 아래이고 install이 HOME·XDG에 아무것도 쓰지 않음을 고정 `[source]`).

---

## 2. 외부 하네스의 설치·배포 형태 (에픽·이슈·참고 문서에 나온 것)

| 하네스 | 설치·배포 형태 | 확장(hook·skill) 위치 | 버전·갱신 | agentFlow와의 관계 | 태그 |
|---|---|---|---|---|---|
| **Claude Code plugins/marketplace** | 사용자 범위 캐시 `~/.claude/plugins/cache/<marketplace>/<plugin>/<version>/`, `installed_plugins.json`·`known_marketplaces.json`은 **사용자당 1개**; `enabledPlugins`는 6 소스(user·project `.claude/settings.json`·local `.claude/settings.local.json`·flag·managed·`--add-dir`) merge; 프로젝트 `settings.json`의 `true`만으로는 외부 소스 plugin을 **가져오지 않음**("isn't installed here"); `bin/`은 Bash PATH에 들어가지만 그 디렉터리가 있으면 claude.ai·Cowork는 설치하지 않음 | plugin `hooks/hooks.json` + `${CLAUDE_PLUGIN_ROOT}`(**버전마다 바뀌는 경로**); `.claude/settings.local.json`은 CC가 쓰면 gitignore, 저장소 루트에서 worktree를 거쳐 main checkout으로 해석 | 매니페스트 `version`이 pin; auto-update는 첫 메시지 뒤 ≤10분 랜덤 지연에 백그라운드 교체(공식 marketplace 기본 on, 그 외 off), 실행 중 세션의 hook은 옛 경로 유지, 옛 버전 디렉터리는 **14일 뒤 삭제**; Node 의존은 `--ignore-scripts`·60s·레지스트리만 | 호스트 1개 전용. hook·skill 배포 채널로는 "기계 로컬·untracked"를 만족하지만 kit 소유 등급(kit.json sha256 pin·`<common>` 절대 경로·실행 전 검증)과 양립하지 않음(§4 C) | `[doc]` |
| **Claude Code 자체** | Native install(`curl … \| bash`) 권장, npm은 같은 native 바이너리, Linux 바이너리 비서명 | — | — | 배포 채널 선례(K2) | `[source: packaging §0.1 doc]` |
| **Codex CLI** | `install.sh`·npm·brew·Release tarball; hook은 `.codex/hooks.json`, hook trust는 **사용자별 해시 영속·TUI에서만 승인** → `codex exec` headless는 degraded by construction; `--ignore-user-config`는 user config만 | 프로젝트 `.codex/`·`.agents/skills/`(+`agents/openai.yaml` implicit 정책) | plugin 시스템(0.110+: `.codex-plugin/plugin.json`, `hooks/`, `codex plugins install <dir>`)은 **제3자 글만** 확인 — 공식 문서 호스트가 이 세션에서 해석되지 않음 | reviewer(1a)·session(1b) host; 등록은 adapter 1b | hook·trust `[source: multi-host §0.1 doc]`, plugin `[estimate]` |
| **oh-my-pi(OMP)** | `curl -fsSL https://omp.sh/install \| sh`, brew tap, `bun install -g @oh-my-pi/pi-coding-agent`, Nix·mise; bun 없으면 prebuilt 바이너리 + **SHA-256 대조**; npm 패키지 + N-API addon + standalone 바이너리 **혼합** | extension = TS 모듈; 저장소를 열면 settings·extensions·hooks·tools·skills·rules·MCP를 "by design" 로딩; `--no-extensions`·`--trusted-extension <abs>`(allowlist, sandbox 아님); 첫 실행에 `.claude`·`.cursor`·`.codex` 상속 | — | session host 1b; `.omp/extensions/agent-flow-hooks.ts`는 (i) 생성 실행 자산; `info/exclude`가 discovery를 가리는지 1b 실측(D-H16) | README `[doc]`, gitignore 상호작용 `[estimate]` |
| **Pi(earendil-works/pi)** | `pi install npm:<pkg>@<ver> \| git:<url>@<tag> \| ./path`; `-l`이면 **프로젝트 `.pi/settings.json`**, 개인은 `~/.pi/agent/settings.json`; npm 버전·git tag/commit은 pin, update는 ref를 옮기지 않음 | 패키지 루트 `extensions/`·`skills/`; **프로젝트 패키지는 project trust 뒤에만 로딩**; "패키지는 코드를 실행한다 — 설치 전 소스 검토" | pin + 명시 update | 이후 단계 host; `.pi` deny(#197) | `[doc]` |
| **ThinkRail(JetBrains)** | pi in-process; Desktop(Electrobun) 또는 CLI launcher가 host **서버**를 띄우고 브라우저 UI; workspace = git worktree | 스킬을 Claude(`~/.claude/skills`·설치된 plugin `installPath`)·Codex(`~/.codex/skills`)·프로젝트(`.claude/skills` 등) 위치에서 **제자리 읽기**, 스킬별 admission gate `load\|untrusted\|pending-ack\|disabled`("trust 부여 시점의 스킬만 승인"), repo는 shadow 불가 | — | 비교 근거(§28): worktree 안전 규칙 차용, "한 worktree 다중 세션" 기각; 설치 형태는 IDE/서버라 kit에 해당 없음 | 스킬 gate `[source: docs/references]`, 배포 `[estimate: 제3자 요약]` |
| **LangGraph** | `langgraph.json`(cwd) + `langgraph dev`(in-process 로컬 서버, "development only") / `langgraph up`(Docker) / `build`·`deploy`(이미지 → LangSmith) | 그래프 코드 = 패키지 | 이미지 태그 | §8.3 "노드가 조립한 프롬프트가 곧 모델 입력"의 비교 대상; **서버 배포 모델**은 (E) | `[doc]` |
| 에픽 조사 53건(Gas Town·Agent Orchestrator·vibe-kanban·claude-squad·Paradev·oh-my-claudecode/codex·GSD·CCPM·Superpowers·Prime Agent·Hive…) | 대부분 (a) 전역 CLI/앱 + 저장소 안 worktree, (b) Claude plugin/skill 폴더 배포, (c) 데몬·REPL·DB tracker | `.claude/` skill·command 파일 또는 앱 내부 | — | 에픽 D1 "Controller daemon·N worker는 arm harness에서 불가"(turn마다 PID·mount namespace) — (c)는 원칙 7과 충돌 | `[source: docs/epic]` |

**읽어낼 것**: 모든 host가 "확장은 사용자 범위 캐시 + 프로젝트 단위 **활성화 선언**(settings.json·`.pi/settings.json`) + trust gate"로 수렴하고 있고, 바이너리 배포는 "curl 스크립트 + SHA-256 + 버전 디렉터리"다. agentFlow의 origin(`versions/<ver>/af`)·`install.sh`(checksum 선대조)는 이미 그 모양이다. 다른 점은 **hook이 실행하는 바이너리를 저장소 안(git-private)에 복사**한다는 것 하나이고, 이 리뷰의 질문은 결국 "그 복사가 필요한가"다.

---

## 3. 현행 A를 깨 보기 — 실패 시나리오

| # | 시나리오 | 결과(현행) | 판정 | 태그 |
|---|---|---|---|---|
| A1 | `.git`이 `noexec` 마운트(홈 전체 noexec 정책·일부 컨테이너 볼륨)이거나 macOS에서 origin에서 복사된 바이너리에 quarantine xattr가 따라와 첫 exec가 거부됨 | install은 성공(사본·--version은 **origin**으로 실행, 설치본 사본은 실행하지 않음 — `install.rs` 10단계는 toolchain `--version`만); 이후 hook은 host가 실행 → 실패 시 Claude는 hook 오류를 기록하지만 §6 "hook은 rc 2 금지"로 **조용히 exit 0 모양**; `af start`는 relay exec 실패 rc 2 "installation could not be found/verified" | **구멍**: 설치 시점에 잡히지 않는 환경 결함이 run 시점 blocked로 미뤄진다. 수정: install 7.5단계에 **설치본 사본 자기 실행 1회**(`<common>/agent-flow/kit/bin/af --version`, exit·digest 확인) 추가 → 실패면 commit 전 중단 + 사유. guard 신설 | `[estimate]` |
| A2 | 사용자가 저장소 디렉터리를 이동(`mv ~/a ~/b`) | kit.json `root.leader`·`binary.path`·`.claude/settings.local.json` 절대 경로가 전부 옛 경로 → hook 명령이 없는 파일을 가리켜 실행 실패(exit 0 모양), `start`는 relay가 common dir로 설치본을 찾되 `binary.path` 불일치 → damaged/unverified rc 2 | 복구는 `install`(활성 run 0일 때) — 사람 파일 편집 0이라 INV-9는 유지되지만 **`doctor`(1b)에 "leader root moved → `af install`" 행이 없음**. 수정: §14.1 행 1개 + `doctor` 진단. B·D는 hook 경로가 전역이라 이 축만 덜 깨진다(§4) | `[source]`(경로 기록 위치) + `[estimate]`(host 동작) |
| A3 | 개발자 1인·저장소 20개: kit 업그레이드 = origin 1회 + **leader 20곳에서 `install` 20회**, 각각 활성 run이 있으면 거부 | 설계대로 동작(I1 "프로젝트마다 다른 버전" 보장의 대가). "stale 경고"는 `start`에서만(1b) | **마찰**이지 결함은 아님. `--all-known`류 일괄 install은 저장소 **목록**이 필요 → #164가 금지하는 중앙화의 첫걸음이라 두지 않는다. 2단계 측정 항목(§7 m1·m3) | `[source]` |
| A4 | 동료가 clone만 하고 `install` 없이 `af start` | `team.yaml`은 있으나 설치본 없음 → origin이 있으면 "installation could not be found" rc 2, origin도 없으면 `af`가 없다 | 온보딩 2단계(`install.sh <ver>` → `agent-flow-kit install .`)는 Claude plugin의 "project settings만으로는 fetch하지 않음" `[doc]`·Pi의 "trust 뒤 로딩" `[doc]`과 **같은 수준** — host-native도 자동 설치를 주지 않는다. 남는 개선: rc 2 메시지에 `team.yaml.kit.min_version`을 함께 출력(현재 min_version 검사는 `start`가 설치본 안에서 수행) | `[source]` |
| A5 | `git clone --mirror`·`.git` 백업 도구가 `.git/agent-flow/kit/bin/af`(3–8MB)와 ledger·secret(0600)을 함께 복사 | 백업 복원은 `runtime_replaced`(abort-only, G44)·동일 hash chain 과거 prefix는 비검출(§21 명시) | 알려진 한계. 바이너리가 `.git` 안에 있어 **백업 크기**만 늘어난다. secret은 어느 형태든 runtime root에 있으므로 형태 무관 | `[source]` |
| A6 | 같은 저장소 clone N개(한 기계) | clone마다 사본·repo_id·runtime root; 서로 간섭 0(INV-8) | 디스크 N×(3–8MB). ssd 기준 무시 가능 `[estimate]`; 측정 항목 m2 | `[source]` |
| A7 | NFS·SMB 위 저장소 | hook마다 5MB 바이너리를 네트워크 fs에서 exec(페이지 캐시 뒤 17ms 예산 안일 가능성) + `btime` 없는 fs의 ws identity 약화(§21 L7) | 측정 전 판단 불가(m4). D라면 바이너리는 로컬 디스크 | `[estimate]` |
| A8 | 서브모듈 안에서 `install` | common dir = `<super>/.git/modules/<name>/` → 사본이 거기 생김(#330 "가장 바깥 superproject" 규칙과 충돌 가능) | 정본 §16 "submodule은 가장 바깥 superproject"는 **설치 탐색** 규칙; `target.rs`가 이를 구현하는지 이 라운드에 확인하지 않음 → 1b `doctor` fixture 항목 | `[estimate]` |
| A9 | 설치 바이너리 교체(같은 uid) | 검증자 = 피검증자(K6) — 어느 형태든 동일. 전역 저장소(B·D)는 **한 번 교체로 모든 repo**가 영향 | A가 유리(피해 범위 = repo 1개) | `[source]` |
| A10 | 사용자가 `rm -rf .git/agent-flow` | relay·hook 검증 실패 → `status`·`abort`만 origin에서 동작, `install --recover` | 설계대로(§14.1). INV-9 유지 | `[source]` |
| A11 | 저장소 안 바이너리를 사람이 "이상한 파일"로 보고 지움·EDR이 `.git` 안 ELF를 격리 | A10과 같음 + 보안 도구 오탐 가능성 | `.git` 안 실행 파일의 "낯섦"은 P16 비용으로 이미 기록. 측정 m4에 "EDR 격리 사례" 추가 | `[estimate]` |

**결론(§3)**: A에서 불변식을 깨는 시나리오는 없다. 결함은 A1(설치 시 미탐지)·A2(이동 진단 부재) 2건이고 둘 다 설치 등급 안에서 닫힌다. A3·A4·A7은 측정 대상이다.

---

## 4. 대안을 깨 보기

### B. 사용자 전역 install(바이너리 1개 `~/.local/share/agent-flow/bin/af` 또는 PATH; repo에는 활성화 기록만)

| 공격 | 결과 | 깨지는 것 |
|---|---|---|
| repo X에 활성 run, repo Y에서 업그레이드 | 전역 바이너리 교체 → X의 hook·`continue`가 digest 불일치(`hook_integrity`, **abort-only**) 또는 kit mismatch rc 2 | **INV-8**("다른 run의 동작이 이 run의 Decision 입력·쓰기 허용을 바꾸지 않음" — 바이너리는 INV-8의 열거된 공유 입력이 아니다) · §15 "origin 갱신은 어떤 프로젝트의 run도 건드리지 않는다" · **원장 #164 변경** |
| install 차단(활성 run이면 쓰기 0)의 범위 | 전역 바이너리 교체를 막으려면 **모든 repo의 활성 run**을 봐야 함 → 저장소 목록(registry) 필요 | #164가 금지한 중앙 registry; INV-9(사람이 registry 파일을 고치는 단계 0)에 새 상태 |
| 프로젝트별 다른 kit 버전(I1·`team.yaml.kit.pin: exact`) | 불가능(바이너리 1개) → 팀 A는 alpha.7, 팀 B는 alpha.9를 요구하면 한 기계에서 둘을 못 씀 | §16 `kit.min_version`·`pin: exact` 공허 |
| PATH 이름 | 전역 `af`가 다른 도구와 겹치면 lifecycle 4동사 면제가 그 도구에 걸림(§6 수용 위험이 **전역**이 됨); v1 `agent-flow`와 병행 충돌(K3 기각 사유 재발) | `test_only_one_runtime_claims_the_agent_flow_name` 계보 |
| 장점으로 남는 것 | 디스크 1회·업그레이드 1회·repo 이동 내성 | — |

**판정: 기각.** INV-8 확대와 #164 변경을 모두 요구하고, 1a 종료 조건의 전제(run 중 kit 고정)를 무너뜨린다.

### C. host-native 배포(Claude plugin/marketplace, Codex plugin, Pi/OMP 패키지) — af를 의존성으로

| 공격 | 결과 | 깨지는 것 |
|---|---|---|
| plugin hook은 `${CLAUDE_PLUGIN_ROOT}/bin/af hook …`로 등록되고 그 경로는 **버전마다 바뀜** `[doc]` | §6 "항상 `<common>/agent-flow/kit/bin/af` 절대 경로로 등록" 위반; managed 목록 정규화 비교(#100·#103)가 host 캐시 경로를 신뢰해야 함 | kit 소유 등급(kit.json pin 밖의 실행 파일), #177("하드코딩 경로·PATH 의존 금지"의 의도 = 설치 절대 경로 하나) |
| auto-update(공식 marketplace 기본 on, ≤10분 랜덤 지연, 백그라운드 교체) `[doc]` | run 수명 중 바이너리가 host 판단으로 바뀜 → `runtime_replaced`/kit mismatch가 **host 정책**에 의해 발생; 옛 버전 디렉터리 14일 뒤 삭제 → `stale_run_days`(7)을 넘긴 run은 실행 표면 소실 | §15 "install은 활성 run이 있으면 차단"을 host가 우회; INV-8(host 캐시는 모든 repo 공유) |
| plugin `bin/` 디렉터리 | "claude.ai and Cowork don't install a plugin that has this directory" `[doc]` → 클라우드 세션(§16.1)에서 배포 불가 | §16.1 클라우드 경로 |
| 진정성 | marketplace `github`/`git` 소스는 commit SHA가 버전이고 바이너리 sha256 pin은 `archive` 소스만 `[doc]`; Codex plugin·Pi 패키지는 각자 별도 신뢰 모델 | K2 "Release `SHA256SUMS` 실행 전 대조"가 host별로 N개 신뢰 경로가 됨; 4등급 (i) pin root가 host 수만큼 |
| host 수 × 배포물 | 같은 바이너리를 Claude plugin·Codex plugin·OMP/Pi 패키지로 4번 포장·4번 conformance | AGENTS.md "팀이 저장소로 공유하는 것은 host 무관 pin 파일 하나" 정신·R12 host 중립 |
| 원장 | #228 "plugin 자동등록 금지"(1b 유지) · P11 Claude plugin 보류 | #228 변경 필요 |
| 장점으로 남는 것 | 발견성(/plugin Discover), 조직 managed settings로 강제 배포(`synced`·required) `[doc]` — **원장 #164와 정면 충돌하는 방향**이지만 기업 팀에는 매력 | — |

**판정: 설치 형태로는 기각. 배포 채널(origin 전달)로는 2단계 재평가.** plugin이 `bin/agent-flow-kit`(origin)만 싣고 hook을 **등록하지 않으며**(`hooks/` 없음), 설치는 그대로 `agent-flow-kit install .`이 하도록 하면 npm wrapper(1b)와 같은 "보조 채널"이 된다 — 그래도 `bin/` 때문에 claude.ai·Cowork 배포는 안 된다 `[doc]`.

### D. 하이브리드 — 전역 **content-addressed 버전 저장소**(`versions/<ver>/af`, 불변) + repo별 pin(kit.json `binary.path`·sha256) + 기계 로컬 hook(명령은 `versions/<ver>/af` 절대 경로)

B의 "교체" 문제를 **불변 버전 디렉터리**로 피한 형태. origin이 이미 이 모양이므로 "복사 생략"이 전부다.

| 공격 | 결과 | 깨지는 것 |
|---|---|---|
| 사용자가 `install.sh`로 구버전 디렉터리를 지움·`~/.local/share` 정리 도구(`bleachbit`류)·HOME 재생성 | 그 버전을 pin한 **모든 repo**의 hook·relay가 실행 표면을 잃음 → `hook_integrity`(abort-only) | INV-8의 공유 입력에 "사용자 전역 버전 저장소"가 추가됨(설계 §4.3 열거 변경); 환경 조치 범주 신설 |
| GC: 어느 버전이 아직 쓰이는지 | repo 목록 없이는 모름 → "지우지 않음"(디스크 누적) 또는 registry | #164 재중앙화 압력 |
| 3단계 worker Landlock | `<common>/agent-flow/` 쓰기 거부에 `~/.local/share/agent-flow/` 거부를 추가해야 함 | `test_worker_sandbox_denies_host_config_dirs_under_home_leader_and_worktree` 확장(가능) |
| 다른 uid·공유 기계 | 전역 저장소 0700이면 다른 uid는 못 읽음(현행 runtime root 0700과 동일) | — |
| 공급망 | 교체 1회 = 그 버전을 pin한 모든 repo(A9) | 피해 범위 확대 |
| `git clean`·`.git` 백업 | 실행 표면이 `.git` 밖이라 백업이 가벼워지고(A5), repo 이동에 hook 경로가 살아남음(A2) | 장점 |
| 원장 | #164 **변경**(hook runtime이 사용자 전역 공유 runtime으로) — guard `test_hook_runtime_stays_repo_local_not_user_global`의 두 단정(`binary.path` ⊂ `.git/`, HOME 무변경) 모두 깨짐 | 변경 1건 |

**판정: 지금은 기각, 2단계 측정 뒤 재개 조건을 명시.** 깨는 것이 INV-8 열거 + #164 1건으로 "국소"이고 얻는 것(디스크·업그레이드 1회·이동 내성·NFS 성능)이 **측정 가능**하므로 §7의 m1–m4 결과가 임계를 넘으면 별도 제안(packaging r2)으로 다룬다.

### E. 서버·daemon(LangGraph `langgraph dev`식 로컬 서버, ThinkRail host 서버, 에픽 조사의 orchestrator 앱)

| 공격 | 결과 | 깨지는 것 |
|---|---|---|
| harness turn namespace | 턴마다 PID·mount namespace, 남은 프로세스는 namespace와 함께 사망(에픽 D1) | 원칙 7 "arm과 제품은 같은 코드" |
| hook 지연 예산 | hook → 로컬 서버 RPC는 소켓 1홉이 늘고 서버 부재 시 fail-closed/open 결정이 생김 | §6 "hook은 항상 exit 0"·§7.3 예산 |
| INV-1·INV-2 | 서버 메모리 상태가 Decision 입력에 끼어드는 경로가 열림 | `next()`는 ledger 바이트만 |
| 상태·버전 | 서버 1개가 모든 repo를 섬김 → B와 같은 공유 입력 | INV-8 |

**판정: 기각(이미 §6 "daemon 없음이 기본", `af supervise`는 같은 코드의 루프).** LangGraph의 모델은 그래프 코드 = 서비스 배포이고, agentFlow는 "제어기가 산출하고 host 채널이 나른다"(§8.3)라 비교 대상이 아니다.

### F(추가). 저장소 **tracked** 설치(`.agent-flow/bin/af`를 커밋, 또는 bootstrap 스크립트 커밋)

깨지는 것: U2 "tracked 공유 파일에 절대 경로·실행 파일 금지", 보호 집합 (a), `test_reinstall_leaves_tracked_tree_clean`, Claude "repository-supplied → trust 보류" `[doc]`, 4등급 (i)의 "checkout 코드가 kit 코드를 대신하지 못함"(#333). **기각**(r0 (A)보다 더 나쁜 형태).

---

## 5. 불변식·규칙별 대조표

| 기준 | A 현행 | B 전역 | C host-native | D 하이브리드 | E 서버 |
|---|---|---|---|---|---|
| INV-1·2 (next는 ledger+policy만) | 무관 | 무관 | 무관 | 무관 | **위험**(서버 상태) |
| INV-3 (leader 보호 집합) | (d) `<common>/agent-flow/kit/` 설치 등급 쓰기만 | (d) 축소(repo에 pin만) | plugin 캐시가 HOME — leader 밖 | (d) 축소 | — |
| INV-4·7 (attempt·binding) | 무관 | 무관 | 무관 | 무관 | 무관 |
| INV-5·6 | 무관 | 무관 | 무관 | 무관 | 무관 |
| **INV-8 (run 간 공유 입력)** | 바이너리 repo별 → 공유 0 | **위반**(바이너리 공유·교체) | **위반**(host 캐시·auto-update) | 공유 입력 **추가**(불변 저장소 삭제) | **위반** |
| **INV-9 (사람 파일 편집 0)** | 유지(`install`·`--recover`·`abort`) | registry 복구 단계 신설 위험 | host가 지운 버전 복구 = host 명령 | GC·삭제 복구 = 환경 조치 범주 | — |
| kit 소유 등급(sha256 pin + 실행 전 검증, 절대 경로 등록) | 충족 | 충족 가능(경로 1개) | **불충족**(`${CLAUDE_PLUGIN_ROOT}` 가변·host 소스 신뢰) | 충족(불변 경로) | — |
| hook·skill 등록 기계 로컬·untracked | 충족 | 충족 | 충족(사용자 캐시) | 충족 | — |
| 업그레이드·run 중 drift(§15 `kit mismatch`·`runtime_replaced`) | install 차단이 고정 | **차단 불가**(다른 repo의 install) | **host 정책이 교체** | 불변 디렉터리라 drift 없음, 삭제만 | — |
| "하지 않을 것": 사전 차단 2규칙·lifecycle 면제 불확대 | 유지 | 전역 `af` 이름 면제 범위 확대 | 유지 | 유지(전역 bin 없음, 경로만) | — |
| 원장 | 전부 유지 | **#164 변경** | **#228·#177 변경**, P11 재개 | **#164 변경** | 원칙 7 |
| 다중 repo·버전 공존(I1) | 지원 | 불가 | host가 1버전 | 지원 | — |
| 모노레포 | 무관(`team.yaml.stacks[]`) | 동일 | 동일 | 동일 | — |
| linked worktree | common dir 유일성(#314) | 동일 | Claude는 main checkout settings를 worktree에 적용 `[doc]` | 동일 | — |
| CI | tarball + `--ci`(hosts none) | 동일 | plugin은 `-p`/`--bare`·cloud 제약 | 동일 | 불가 |
| 팀 온보딩 | 2단계(origin·install) | 1단계 + 활성화 | marketplace add + install + trust | 2단계 | 서버 기동 |
| uninstall | kit/·symlink·등록 제거, lock 보존 | 전역 1회 | host plugin uninstall(+ data 14일) | repo pin 제거, 저장소 GC 미정 | — |
| 디스크 | 3–8MB × repo `[estimate]` | 1× | 1× + Node deps | 1× per version | — |
| 공급망 피해 범위 | repo 1개 | 전부 | host 캐시 전부 | 그 버전 pin 전부 | 전부 |
| repo 이동 내성(A2) | 재install 필요 | 좋음 | 좋음 | 좋음 | — |
| noexec·NFS(A1·A7) | `.git` 위치에 의존 | 로컬 디스크 | 로컬 디스크 | 로컬 디스크 | — |

---

## 6. 권고 — A 유지 + 보강 4건

**R1. 설치본 자기 실행 probe(A1).** `install` 7단계 "바이너리 사본" 직후, commit 전에 `<common>/agent-flow/kit/bin/af --version`을 **그 경로로** 실행해 exit 0·버전 문자열·실행 inode == 사본 inode를 확인한다. 실패면 쓰기를 더 하지 않고 rc 2 "installed binary is not executable at <path> (noexec mount / quarantine?)". 이것은 §13 4등급 (i)의 "실행 전 검증"을 설치 시점으로 앞당기는 것이지 새 규칙이 아니다. 설계 §15 "install은 트랜잭션" 문단 1문장 + packaging §5.1 7.5단계.

**R2. leader 이동 진단(A2).** §14.1에 행 "leader 디렉터리 이동·rename — kit.json `root.leader`·`binary.path`·등록 명령이 옛 경로 → relay `unverified`·hook 실행 실패(exit 0 모양) — 복구: 활성 run 0이면 `af install`(재pin, 세대 N+1), 활성 run이 있으면 `abort` 뒤 `install`; 사람 파일 편집 0". `doctor`(1b)에 "root moved" 행. INV-9 분류: resume-closed가 아니라 **환경 조치 뒤 install**(기존 "설치 바이너리 손상" 행과 같은 계열).

**R3. 온보딩 메시지(A4).** 설치본 부재 rc 2 메시지에 `.agent-flow/team.yaml.kit.min_version`(있으면)을 읽어 "install `agent-flow-kit install .` (team requires kit ≥ <ver>)"를 함께 낸다. origin의 `status`/`abort`가 runtime root를 읽는 것처럼 **읽기만**이고 Decision 입력이 아니다. 자동 설치·자동 다운로드는 두지 않는다(Claude plugin·Pi도 두지 않음 `[doc]`).

**R4. 정본 명문화.** §4.3 INV-8 "run 사이 공유 입력" 열거에 **"설치본 바이너리는 repo별이며 공유 입력이 아니다(#164)"**를 적고, §16 팀 절에 "host-native plugin은 origin 배포 채널로만 재평가(hook 등록 0·`bin/agent-flow-kit`만), 설치 형태로는 채택하지 않음(P11 사유 갱신: `${CLAUDE_PLUGIN_ROOT}` 가변·auto-update·`bin/` 클라우드 제약)"을 적는다. §21에 §7의 측정 항목.

### 6.1 영향 범위

| 영역 | 변경 | 종류 |
|---|---|---|
| 정본 §4.3 INV-8 | 공유 입력 열거에 "설치본은 repo별, 공유 입력 아님" 1구 | 명문화(의미 불변) |
| 정본 §14.1 | "leader 이동" 행 1개 | 추가 |
| 정본 §15 | install 트랜잭션에 "사본 자기 실행 probe(commit 전)" 1문장; `doctor` 행에 root moved | 추가 |
| 정본 §16 | plugin 채널 재평가 조건·P11 사유 갱신 1문단 | 추가 |
| 정본 §21 | 측정 항목 m1–m4 | 추가 |
| `packaging-install.md` | §5.1 7.5단계·§9 공격면에 A1·A2 행 | 근거 기록 |
| `crates/af-install/src/install.rs` | 7단계 뒤 probe(`Command::new(layout.binary()).arg("--version")`, fstat inode 비교, 실패 시 journal 미commit·rc 2) | 코드 ≈ 40행 |
| `crates/af-install/src/status.rs`(doctor 1b) | `root.leader != 현재 leader` 진단 | 코드 ≈ 20행 |
| `crates/af-cli` relay 메시지 | 설치본 부재 rc 2에 `team.yaml.kit.min_version` 병기(읽기만) | 코드 ≈ 20행 |
| guard(신설) | `tests/test_install_integrity.py::test_install_runs_the_installed_copy_once_and_refuses_a_non_executable_location`(fixture: 사본 경로를 noexec bind mount 또는 mode 0644 강제 — 컨테이너에서 bind mount 불가면 mode 축만), `tests/test_install.py::test_moved_leader_is_reported_and_reinstall_repins_without_file_edits`, `tests/test_cli_lifecycle.py::test_missing_installation_message_names_the_team_min_version` | RED 먼저 |
| guard(유지·재확인) | `test_hook_runtime_stays_repo_local_not_user_global`(#164)·`test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count`(#216)·`test_installed_binary_delegates_install_to_the_recorded_kit_origin`(#368)·`test_managed_hooks_route_through_portable_launcher`(#177)·`test_claude_registration_is_machine_local_and_untracked`(U2)·`test_install_inside_managed_worktree_uses_leader_install_or_blocks`(#15) | 변경 0 |
| 회귀 원장 | #164 유지 · #15·#19·#27·#29 유지 · #216 유지 · #368 유지 · #177 유지 · #228 유지(plugin 자동등록 금지) · #314·#330 유지 · #100·#103·#42 유지 · #200 유지 | **변경 0건** |
| 단계 | R1·R3은 1a(PR 4 `feat/1-install-min` 후속 또는 PR 15 전 작은 PR), R2는 1b(`doctor`), R4는 설계 PR | — |

### 6.2 장단점 비교(최종)

| | A 유지+보강(권고) | B 전역 | C host-native | D 하이브리드 | E 서버 |
|---|---|---|---|---|---|
| 불변식 | 전부 유지 | INV-8 위반 | INV-8·kit 등급 위반 | INV-8 열거 확대 | INV-1·2·8 위험 |
| 원장 변경 | 0 | #164 | #228·#177 | #164 | 원칙 7 |
| 1a 종료 조건 영향 | 0(guard 3개 추가) | install 차단 전제 붕괴 | Claude 전용·클라우드 불가 | kit.json 스키마·guard 재작성 | 불가 |
| 다중 버전 공존 | ○ | × | × | ○ | × |
| 업그레이드 마찰 | repo당 1회(측정) | 1회 | host 자동(위험) | 1회 + 저장소 GC 문제 | — |
| 디스크 | repo당 3–8MB | 1× | 1× | 버전당 1× | — |
| 공급망 피해 범위 | repo 1 | 전부 | 전부 | 버전 pin 전부 | 전부 |
| repo 이동·noexec·NFS | 약함(R1·R2로 진단·복구 폐쇄) | 강함 | 강함 | 강함 | — |
| 온보딩 | origin + install(2단계) | 1+활성화 | marketplace+trust | 2단계 | 서버 |
| host 중립 | ○ | ○ | × | ○ | — |
| 구현 비용 | ≈ 80행 + guard 3 | 재설계 | host별 포장 4종 | kit.json·install·sandbox·guard 개정 | 재설계 |

### 6.3 이행 비용·순서

1. **설계 PR**(R4 + R1·R2·R3 문장, §21 측정): 정본 §4.3·§14.1·§15·§16·§21, packaging §5.1·§9. PR 본문: `원장 #164 — 유지`, `#228 — 유지`, `#216 — 유지`.
2. **코드 PR(1a 소형)**: `install.rs` probe + relay 메시지 + guard 2개 RED→GREEN. 의존: PR 4 머지 상태(현재 완료). `install-smoke` CI에 probe 통과 확인 1줄.
3. **1b `doctor`**(기존 1b 범위 안): root moved 행 + guard 1개.
4. **2단계 측정**(§7) 뒤 D 재개 여부 결정. 재개 시 별도 제안 `packaging-install.md` r2(변경: #164 1건·INV-8 열거·kit.json `binary.path` 의미·worker Landlock deny 집합·GC 정책) — 1a·1b 종료 조건과 독립.

비용 합계(권고안): 설계 1 PR + 코드 1 PR(≈ 80행·guard 3) + 1b 1 항목. 대안 B·D는 install 트랜잭션·kit.json·relay·hook integrity·sandbox deny·guard 6개 이상 개정과 원장 변경 1건, C는 host별 포장 4종 + 원장 변경 2건 + 클라우드 경로 포기.

---

## 7. 미결·측정 항목(§21 추가 제안)

| # | 측정 | 재개 임계(잠정 `[estimate]`) | 어디서 |
|---|---|---|---|
| m1 | 개발자 기계당 agentFlow 설치 repo 수 분포, 업그레이드 1회당 `install` 호출 수·활성 run 거부 횟수 | 중앙값 > 10 repo이고 거부로 인한 업그레이드 지연이 C-multi S-M 지표에서 체감 | 2단계 L1/C-multi 설문·`af export` 집계(가명화) |
| m2 | 설치본 바이트(제품 바이너리 실측 — 현재 3–8MB `[estimate]`) × repo 수 | 기계당 > 1GB | `build-linux-x64` 크기 기록·m1 |
| m3 | "install 없는 clone에서 `start`" 발생률·R3 메시지 뒤 복구 시간 | — (UX 지표만) | C-multi onboarding 시나리오 |
| m4 | `.git` 위치가 noexec·NFS·EDR 격리인 비율, hook p95(NFS) | p95 > 2s(§7.3 예산) 또는 noexec 비율 > 1% | R1 probe 실패 로그·`doctor` |
| m5 | Claude plugin `bin/` 제약·auto-update 기본값·`${CLAUDE_PLUGIN_ROOT}` 수명(14일)의 변화 | 변화 시 C(origin 채널) 재평가 | `host-canary` 주 1회 문서 diff |
| m6 | Codex plugin 공식 문서(이 세션에서 호스트 미해석)·OMP `.omp/extensions` gitignore discovery(D-H16) | 1b adapter PR | 1b 실측 |
| m7 | 서브모듈 안 install 대상 판정(A8) | `target.rs` fixture | 1b `doctor` fixture |

**이 리뷰가 주장하지 않는 것**: A가 모든 환경에서 가장 편하다는 것(이동·noexec·NFS는 D가 낫다), host-native 배포가 영원히 부적합하다는 것(hook 등록 없는 origin 채널은 2단계 재평가), D의 비용이 크다는 것(국소 변경이지만 INV-8 열거와 #164를 건드리므로 측정 뒤에만).

---

## 8. 외부 출처(이 라운드 `[doc]`)

- Claude Code plugin manifest reference — https://code.claude.com/docs/en/plugins-reference (`.claude-plugin/plugin.json`, `hooks/hooks.json`, `${CLAUDE_PLUGIN_ROOT}` "changes when the plugin updates", `bin/` "claude.ai and Cowork don't install a plugin that has this directory")
- Claude Code plugin loading reference — https://code.claude.com/docs/en/plugins/loading (`~/.claude/plugins/cache/<marketplace>/<plugin>/<version>/`, `installed_plugins.json` 사용자당 1개, enabledPlugins 6 소스, "enabled in project settings but isn't installed here", auto-update ≤10분 랜덤 지연, 옛 버전 14일 뒤 삭제, Node 의존 `--ignore-scripts` 60s)
- oh-my-pi README — https://github.com/can1357/oh-my-pi (`curl -fsSL https://omp.sh/install | sh`, brew tap, `bun install -g @oh-my-pi/pi-coding-agent`, 바이너리 폴백 SHA-256, `--no-extensions`·`--trusted-extension`)
- pi packages — https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/packages.md (`pi install npm:|git:|./path`, `-l` → `.pi/settings.json`, pin, project trust 뒤 로딩)
- LangGraph CLI/local server — https://docs.langchain.com/langsmith/local-server · https://docs.langchain.com/langsmith/cli (`langgraph dev` in-process·development only, `langgraph up` Docker, `build`/`deploy`)
- Codex plugin(제3자, `[estimate]`) — https://codex.danielvaughan.com/2026/04/09/building-codex-cli-plugin-skills-hooks-mcp/ ; 공식 `developers.openai.com`은 이 세션 네트워크에서 해석되지 않아 미확인
- ThinkRail(제3자 요약, `[estimate]`) — https://deepwiki.com/JetBrains/thinkrail ; 저장소 내부 조사는 `docs/references/thinkrail-7c9150c.md` `[source]`
