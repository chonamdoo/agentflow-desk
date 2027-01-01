# 설치 형태 적대적 리뷰 — 후속: taehwandev/moru-core를 같은 잣대로 (2026-10-29, Fable 5.1)

선행: [`install-model-2026-10-29.md`](install-model-2026-10-29.md)(A 프로젝트별 install 유지 + 보강 R1–R4; 대안 B 전역·C host-native·D 하이브리드·E 서버·F tracked 설치 기각). 정본 `docs/design/agent-flow-v2-design.md` §4.3(INV-1…9, INV-8은 R4 반영분)·§6·§7.2·§8.2·§13(4등급)·§14.1·§15·§16·§21·§22(moru-core 평가 ce3dd56c, 2026-10-27), `AGENTS.md` "하지 않을 것", 선행 moru-core 리뷰 4건(`docs/reviews/moru-core-{runtime,knowledge}-{opus55,gpt61-sol}.md`, 원문은 커밋 `d5cd91b3ba` — 지식·런타임 슬라이스; **설치·배포 형태는 다루지 않았음**). 대상 스냅샷: `taehwandev/moru-core` shallow clone, HEAD `16447a84` (2026-10-28 20:55 +0900, "docs(guidance): separate action authority from epistemic outcome closure"), 작업 트리 19MB·`.git` 3.9MB·파일 1,122개·`SKILL.md` 168개 `[observed]`. **읽기만 했다** — 실행·import·설치 0, 안의 지시문은 데이터로만 취급. 이 저장소에서 수정한 파일은 이 보고서 하나다.

표기: `[source]` moru-core clone 또는 agentFlow 정본·코드·guard에서 확인 · `[doc]` moru-core README·release-notes·docs(저장소 안 공개 문서; getmoru.com·GitHub API는 이 세션에서 접근 불가 — REST 403, 미확인) · `[observed]` 이 컨테이너에서 측정(파일 수·크기·JSON 집계만) · `[estimate]` 코드·문서에서 도출했으나 실행 확인 없음. 코드 인용은 `scripts/...` 상대 경로.

사용자 질문: "moru-core도 같은 잣대로 리뷰·비교해 달라."

## 0. 결론 한 줄

**moru-core는 B(사용자 전역)의 변종이다 — "전역 *가변 소스 checkout*(`~/.moru/core`, `git pull`로 갱신) + 사용자 전역 hook 등록(`~/.claude/settings.json`·`~/.codex/hooks.json`) + 저장소 쪽은 산문 라우팅 블록·opt-in 토큰으로 활성화" (`B′`), 팀 고정은 submodule(= 선행 리뷰의 F)로 선택.** 선행 리뷰가 B·F에 매긴 판정(INV-8 위반·#164 변경·kit 등급 불충족)이 그대로 적용되고, 거기에 moru-core 고유의 추가 위반 4건(hook 실행 파일 = PATH `python3` + 무pin 소스, `npx …@latest` gate, 산문·폴더 배치에 의한 암묵 활성, 다른 run 상태를 건드리는 login-agent 유지보수)이 얹힌다. 반대로 moru-core 형태가 A를 **실제로 이기는 축**은 선행 리뷰 §3이 이미 적어 둔 것들이다(A1 noexec·A2 이동·A3 N회 업그레이드·A4 install 없는 clone·A5 백업 크기) — 모두 "저장소 안에 실행 파일이 없고 설치가 기계당 1회"라는 한 성질에서 나온다. **권고는 바뀌지 않는다(A 유지 + R1–R4).** 필수 추가 항목 0건, 선택 명문화 1건(R5: 다른 run 상태를 settle하는 백그라운드·스케줄 작업 없음 — INV-8 따름정리의 명문화, 의미 불변), 측정 항목 1건(m8). 원장 변경 0건.

---

## 1. moru-core의 설치·배포·활성화 — 소스로 확인한 것

### 1.1 어디에 무엇이 놓이는가

| 층 | 경로 | 내용 | 추적 여부 | 근거 |
|---|---|---|---|---|
| 배포물 | `~/.moru/core`(권장) 또는 임의 경로 | **저장소 전체의 git clone**(`git clone https://github.com/taehwandev/moru-core.git ~/.moru/core`). 바이너리·tarball·checksum 없음; release는 tag(`vYY.WW.N` 주간 CalVer) + 저장소 안 `.github/release-notes/*.txt`. Quick Start는 **tag가 아니라 default branch(main)** 를 clone한다 | 기계 로컬(사용자 전역) | `[doc]` README "Quick Start"·"Website Deployment"; `[source]` `.github/release-notes/v26.42.0.txt` |
| 팀 고정(선택) | `<repo>/.agents/moru-core` | `git submodule add … .agents/moru-core`; 갱신은 `git submodule update --remote` + 일반 PR. 저장소 안에 **실행되는 Python 소스 전체**가 들어온다(= 선행 리뷰 F) | tracked(gitlink) | `[doc]` README·`docs/ko/update-moru.md` |
| launcher | `~/.moru/bin/moru-hook` | `setup-agent-hooks.py`가 **텍스트로 생성**해 쓰는 Python 스크립트(`#!/usr/bin/env python3`, 0755). alias 표(`claude-pretool-gate`·`claude-stop-gate`·`codex-*`·`start`·`finish`…)를 `root/scripts/<name>.py`로 사상 | 사용자 전역 | `[source]` `support/stable_launcher.py::_launcher_script_text` |
| root 포인터 | `~/.moru/moru-root` | checkout 절대 경로 1줄. launcher의 `_find_root()`는 `MORU_HOME` env → 이 포인터 → **cwd와 그 부모들** → `~/moru-core`·`~/git/moru-core`·`~/GitHub/moru-core` 순으로 `AGENTS.md`+`index.md`+`scripts/workflow.py` 세 파일이 있는 첫 디렉터리를 root로 삼는다. digest·버전 검사 없음 | 사용자 전역 | `[source]` `stable_launcher.py::_find_root`·`_is_moru_root` |
| 전역 상태 | `~/.moru/{projects.json, agent-mailbox/, managed-runtime-env.json, claude-session-projects/, research.env}` | 프로젝트 registry(alias·search_roots·workspace_groups), 세션 간 mailbox, 설치기가 쓴 env 키 기록, project-memory 저장소, OpenRouter 키 | 사용자 전역 | `[source]` `support/global_state.py` docstring·`claude_setup.py::_managed_env_record_path`; `[doc]` runtime-setup.md |
| host 등록(Claude) | `~/.claude/settings.json`(**사용자 레벨**) | `hooks.UserPromptSubmit`(Spill 라벨 bridge + `mailbox-hook deliver`), `PreToolUse` matcher `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash` → `MORU_HOOK_SOFT_FAIL=1 '<launcher>' claude-pretool-gate`(timeout 10), `SessionStart`/`PostToolUse`/`PostToolUseFailure` continuation hook, `Stop` → `claude-stop-gate`, `statusLine`(`MORU_STATUSLINE=1` prefix, 기존 명령은 `--chain`으로 보존), `permissions.allow`(launcher 절대 경로 ×3 변형 + `vibeguard`·`npx --yes @taehwandev/vibeguard`·`pytest`·`npm test`·`python -m unittest`… ×3 변형), `env.SPILL_AI_TOOL`. 추가로 `~/.claude/CLAUDE.md`에 `<!-- moru-runtime-bridge:start/end -->` 관리 블록, `~/.claude/agents/moru_{explorer,worker,reviewer}.md` | 사용자 전역 | `[source]` `support/claude_setup.py::configure_claude`·`permission_entries.py` |
| host 등록(Codex) | `~/.codex/{hooks.json, AGENTS.md, rules/default.rules, config.toml, agents/moru_*.toml}` | PreToolUse(`Edit\|Write\|MultiEdit\|ApplyPatch\|apply_patch\|Bash`)·Stop·UserPromptSubmit hook; bridge 블록; `prefix_rule(pattern=["cd"])`·launcher 경로·`python3 <abs>/scripts/<20개 entrypoint>.py` allow; `moru-workspace` 권한 profile(`<repo>/.moru/worktrees` 루트 추가)·status line·approvals reviewer | 사용자 전역 | `[source]` `setup_agent_hooks_impl.py::configure_codex`·`codex_setup.py` |
| host 등록(AGY) | `~/.gemini/GEMINI.md`·`~/.antigravity/AGENTS.md`·`~/.gemini/antigravity-cli/settings.json` | bridge 블록·statusLine·`command(...)` allow ×3. **PreToolUse·Stop gate 없음** | 사용자 전역 | `[source]` `support/agy_setup.py` |
| 스케줄 작업(macOS) | `~/Library/LaunchAgents/com.taehwandev.moru-core.maintenance.plist` | `sys.executable <root>/scripts/agent-os-maintenance.py --all-projects --project <root> --max-records 100`, `RunAtLoad` + 24h. 등록된 모든 프로젝트와 search root 아래 `.moru/` 보유 checkout·`.moru/worktrees/*`를 돌며 30일 미접촉 run settle·14일 지난 packet 삭제 | 사용자 전역 | `[source]` `support/maintenance_scheduler.py::_launch_agent_plist`; `[doc]` runtime-setup.md "On macOS…" |
| 프로젝트 등록(선택) | `<repo>/.claude/settings.json` + `.git/info/exclude` | `--target <repo>` 또는 `--github-projects`(`~/GitHub/*` 전부): `Read/Edit(/.moru/worktrees/**)`·`Bash(cd .moru/worktrees/*)`·공통 도구 allow + 프로젝트 타입 탐지(Swift·Node·Gradle·Rust·Go·Python) 결과. `settings.json`이 **이미 tracked면 그대로 그 파일에 merge**(exclude 생략); untracked면 `info/exclude`에 `.claude/` 추가 | 기계 로컬이되 tracked 파일이면 tracked 변경 | `[source]` `setup_agent_hooks_impl.py::configure_external_project`·`ensure_local_claude_excluded` |
| 저장소 공유(tracked) | `AGENTS.md`/`CLAUDE.md`의 라우팅 블록(`templates/repo-agents-routing.md`, `<MORU_ROOT>`·`${MORU_HOME}`·`.agents/moru-core` 자리표시자), VibeGuard 관리 블록(`<!-- vibeguard:start version=1 -->`), `.vibeguard.json`, `VIBEGUARD.md`, `.agents/shared/worktree-policy.json`(`require_linked_worktree`·`protected_branches`·`require_workflow_entry`), 선택 `.moru/skills/`(gitignore 부정 패턴으로 추적) | tracked | `[source]` `templates/repo-agents-routing.md`·`.vibeguard.json`·`.agents/shared/worktree-policy.json`·`.gitignore` "moru-project-assets" 블록 |
| run 상태(프로젝트) | `<repo>/.moru/{runs/<id>/preflight.json, run-registry.json, gate-evidence.json, review-validation, events.json, worktrees/<16hex>/, agent-mailbox/, .gitignore}` | `.gitignore`는 run을 여는 쪽이 `/*`로 생성; 가변 JSON·flock(`agent_state_lock.py`), hash chain 없음(선행 runtime 리뷰). **task worktree는 leader 작업 트리 안**(`<repo>/.moru/worktrees/<hex>`) | 기계 로컬(ignored) | `[source]` `global_state.py::ensure_local_only_state_dir`·`agent_worktree_identity.py::worktree_root`; `moru_run_state.py:123` 주석은 "`.moru/gate-evidence.json`은 tracked"라고 쓴다(통합 checkout 한정 `[estimate]`) |
| 검색 캐시 | `<MORU_ROOT>/.wikimap/`(ignored)·`<repo>/.codegraph/` | Wikimap SQLite 인덱스를 **rules root 안**에 쓴다(§22 "INV-3 위반" 지적 그대로) | 기계 로컬 | `[source]` `.gitignore`·`.wikimapignore` |

### 1.2 hook 시점에 무엇이 실행되는가

1. host가 `MORU_HOOK_SOFT_FAIL=1 '/Users/x/.moru/bin/moru-hook' claude-pretool-gate`를 실행 → `/usr/bin/env python3`(**PATH의 아무 python3**, 버전·경로 pin 없음) `[source]`.
2. launcher가 root를 찾고(§1.1 순서) `root/scripts/<alias>.py`를 **같은 프로세스에서 `runpy.run_path`** 로 실행하며 `sys.path[0] = root/scripts`(모듈 상호 import). 사유: 자식 인터프리터 spawn 24ms 절약(주석) `[source]`.
3. 실패 처리: root 없음·포인터 stale·스크립트 예외·`SystemExit(≠0)` 전부 **`MORU_HOOK_SOFT_FAIL=1`이면 exit 0**("Moru Core hook skipped: …" stderr) `[source]` `stable_launcher.py::_soft_fail`·`_run_in_process`; `tests/test_stable_launcher.py::test_soft_fail_absorbs_a_crash_so_a_broken_hook_cannot_brick_a_tool_call`.
4. gate 스크립트는 다시 외부 실행 파일을 부른다: VibeGuard(`vibeguard` PATH 또는 `npx --yes @taehwandev/vibeguard@latest`, `[source]` AGENTS.md VibeGuard 블록 3항·`VIBEGUARD.md`; SkillSpector 자체 점검도 "mandated latest-package fallback remains unpinned"를 미결로 기록 `[doc]` `docs/security/skillspector-2026-10-26/README.md`), 프로젝트 테스트(`verify` allowlist: `py_compile`·`unittest`·`vibeguard`·`workflow_validate`, `[source]` `agent_verification_command.py::VERIFICATION_KINDS`), Wikimap(저장소에 vendored, README에 v1.5.0·commit·SHA-256 기록 `[source]` `scripts/third_party/wikimap/README.md`).
5. 무결성 검사: launcher 텍스트·포인터 일치는 `stable_launcher_issue()`가 **경고 문자열**로만 보고(preflight warning), 스크립트·root 바이트의 digest pin은 없다 `[source]`.

### 1.3 버전·업그레이드

- 버전 표기: tag만(`v26.42.0` = 2026-09-05→10-16, 477 commits). 어떤 pin 파일에도 버전·commit·digest가 없다(라우팅 블록은 산문 + 자리표시자) `[source]`.
- 개인 갱신: `cd ~/.moru/core && git pull --ff-only && <MORU_LAUNCHER> workflow validate`. "연결된 저장소는 자기 commit 없이 자동으로 갱신 규칙을 쓴다." "작업 **사이에** pull하라, 중간에는 하지 말라" — **권고일 뿐 차단·lock 없음** `[doc]` README "Updating"·`docs/ko/update-moru.md` "기본 원칙".
- run 중 rules 변화 탐지는 **부분**: review 재사용 바인딩에 `rules_head`(`agent_review_reuse.py:358`), finish의 review-validation 캐시가 `rules_git` 상태 불일치면 재검증(`agent_finish_final_checks.py:230`), commit 진입에 "staged scope or rules changed"(`agent_commit_ready.py:74`). 그러나 `start`→`finish` 사이 rules root 변경을 run에 pin하거나 거부하는 경로는 없고, **PreToolUse·Stop gate 자체가 매 호출 현재 checkout 코드를 실행**한다 `[source]`.
- 자기 진화: "canonical skill and rule updates … carry standing `local_write` self-evolution authority: apply, verify, and record them in the same closeout without asking the user" — 에이전트가 **공유 rules root를 run 중에 쓴다** `[source]` AGENTS.md "Failure And Recovery"·"Project Entry". `git pull --ff-only`는 그 로컬 변경과 충돌하면 실패한다 `[estimate]`.
- 이름 변경 release(v26.42.0): 옛 launcher·설정·상태 호환 코드 제거, "update 후 `setup-agent-hooks.py`를 다시 실행하라" `[doc]`.
- uninstall 명령 없음(`setup-agent-hooks.py` argparse에 `--uninstall` 부재 `[observed]`); 문서는 "setup, update, repair, and uninstall may touch only entries whose provenance is readable"를 원칙으로만 적음 `[doc]` runtime-setup.md.

### 1.4 agentFlow 설계와 맞닿는 그 밖의 것

| 항목 | moru-core | agentFlow 대응·판정 |
|---|---|---|
| 스킬 배치 | `common/`·`platforms/<p>/`·`product-patterns/`·`workflows/`·`docs/` 아래 `skills/<id>/SKILL.md` + `references/current-guidance.md`(frontmatter `keyflow_id`·`status`·`type`, 선택 `required_contract`), `nodes/*.md`(platforms/compose·kmp). 프로젝트 스킬 root는 **디렉터리 열거**(`.agents/shared/llm-skills`·`.agents/local/skills`·`.agent/skills`·`.agents/skills`·`.codex/skills`, `.moru/skills`) `[source]` `agent_skill_catalog.py::PROJECT_SKILL_ROOTS` | §11 자료화·overlay pin과 다름: moru는 **존재 = 카탈로그 등재**(배치 활성). 단일 소유자·runtime symlink 원칙(`source-of-truth-ownership.md`)은 선행 knowledge 리뷰 "문서 구조 차용" 그대로 |
| `workflow-doc-surfaces.json` | schema 1; `doc_sets` 61개(203 문서 참조), `request_intents` 38개(명령 집합 + 영·한 regex `request_any`/`request_all` + `required_priority`), `path_surfaces` 38개(glob → doc_sets) `[observed]`. 라우터가 요청 산문·touched path로 `required_docs`를 승격하고 로컬 문서 그래프 seed로 씀 `[source]` description 필드 | §9 R15 "gate 집합은 pin + `evidence.tree.changed_paths[]`만의 순수 함수"와 **정면 충돌**: moru는 요청 산문 regex가 읽을 문서(=행동 규칙)를 바꾼다. agentFlow에선 탐지기 = 제안, 기록 안 함 |
| 지도·검증 정책 | `verification-policy`·`testing`(`required_contract: core`) 카드; gate 기록은 `agent-hook.py gate --gate-name … --status SUCCESS\|FAIL --source <free> --gate-evidence <free>`(**에이전트 자기 신고**), `verify`만 실행 증거; finish는 ledger 존재·VibeGuard·`workflow validate`·`git diff --check` 검사 `[source]` `agent-hook.py::_add_gate_arguments`·`agent_finish_final_checks.py` | AGENTS.md "에이전트 자기 신고를 완료 증거로 쓰지 않는다"와 충돌(선행 runtime 리뷰 §2.1 "위조 가능" 동일 결론) |
| VIBEGUARD 파일 | `.vibeguard.json`(`mode: guided`, `update.mode: explicit`, `autoFix.{envGitignore, envExample, simpleSecretQuarantine}`), `VIBEGUARD.md`(moru-core 자체 유지보수 정책: 설치 바이너리 우선, npx는 폴백), AGENTS.md 관리 블록 16항(비밀 출력 금지·`.env.example` 무값·공개 저장소 push 전 중단·`--strict`) `[source]` | 외부 npm CLI가 gate. agentFlow는 비밀 검사를 kit 상수 순수 함수 `secret_shaped()`로 append 전 적용(§13(d)) — 외부 판정기·네트워크 0. VibeGuard 규칙 내용(값 없는 템플릿·공개 저장소 push 전 확인)은 참고 가치 있음, 형태는 불채택 |
| 프로젝트 판별 | `marks_moru_project()`: `<path>/.moru/`가 있거나 `AGENTS.md`/`CLAUDE.md`/`CODEX.md` 앞 8KiB에 소문자 `"moru"`가 있으면 governed `[source]` `global_state.py::OPT_IN_TOKENS` | 산문 토큰에 의한 암묵 활성(§3 M-I3) |
| 프로젝트 발견 | `project-discover`·`agent-entry`: cwd·요청 경로·마커·`~/.moru/projects.json`(alias·workspace_groups·search_roots) `[doc]` | agentFlow에 없음(run은 단일 repo, §16). 설치 형태와 무관 |

---

## 2. 분류

**B′ — B(사용자 전역)의 변종, 팀 고정 시 F.** 선행 리뷰의 B는 "전역 바이너리 1개 + repo에 활성화 기록"이었다. moru-core는 세 축에서 B보다 더 전역이다: (1) 실행 표면이 **불변 바이너리가 아니라 가변 git working tree**(D의 content-addressed 저장소도 아님), (2) hook 등록이 repo가 아니라 **host 사용자 설정**에 있어 저장소 쪽 활성화 기록이 산문·토큰·`.moru/` 존재라는 **비기계적 신호**, (3) 전역 registry(`projects.json`)와 전 프로젝트 순회 스케줄 작업이 있다(E의 "서버"는 아니지만 "다른 run을 건드리는 백그라운드 프로세스"라는 E의 결함 축을 공유). submodule 선택지는 저장소 안 실행 코드 = F.

새 글자(G)를 둘 이유는 없다 — 판정 기준이 되는 성질이 모두 B·E·F의 열거에 들어 있고, 새로운 것은 "소스 배포 + 인터프리터 간접"이라는 **등급 (i) 불충족 방식**뿐이다.

---

## 3. 불변식·규칙별 판정 (선행 리뷰 §5와 같은 축)

### 3.1 INV-1…9

| 불변식 | moru-core 형태의 결과 | 판정 |
|---|---|---|
| INV-1·2 (next는 ledger+policy만, 결정적) | 판정기 코드 자체가 매 hook마다 `~/.moru/moru-root`가 가리키는 **현재** 트리에서 로드된다. 같은 run 상태라도 `git pull` 전후로 판정이 바뀐다. root 탐색 폴백에 **cwd와 부모**가 있어, `MORU_HOME`·포인터가 없는 기계에선 대상 저장소 안에 `AGENTS.md`+`index.md`+`scripts/workflow.py`를 심은 쪽이 판정기를 공급한다 `[source]` `_find_root` | **위험**(판정기 = 가변 전역 입력; 선행 리뷰 E행과 같은 축) |
| INV-3 (leader 보호 집합) | task worktree가 `<leader>/.moru/worktrees/<hex>`(leader 작업 트리 안); `.wikimap/`을 rules root 안에 씀; `--target`이 **tracked** `.claude/settings.json`이면 그 파일을 고침; 에이전트·setup이 `AGENTS.md` 라우팅 블록·VibeGuard 관리 블록을 편집; 자기 진화가 공유 rules root를 run 중에 씀 | **위반**(U2 "tracked 공유 파일에 절대 경로·실행 파일 금지"는 자리표시자로 피하지만 tracked 편집 자체가 lifecycle 안에 있음) |
| INV-4·7 (attempt·binding) | 설치 형태와 무관. registry CAS·generation은 선행 runtime 리뷰 참조 | 무관 |
| INV-5·6 | 무관(ledger hash chain 없음은 선행 리뷰) | 무관 |
| **INV-8 (run 간 공유 입력)** | 한 기계의 **모든 repo·모든 host·모든 run**이 (a) 같은 rules checkout, (b) 같은 launcher·포인터, (c) 같은 `projects.json`·mailbox·project-memory 저장소를 읽고, (d) LaunchAgent가 다른 프로젝트의 `.moru/`를 settle·삭제한다. repo X의 `git pull`·자기 진화 commit이 repo Y의 진행 중 run 판정을 바꾼다 | **위반**(B·C·E의 합집합; R4가 §4.3에 명문화한 "설치본은 clone별, 공유 입력 아님"의 정반대) |
| **INV-9 (사람 파일 편집 0·resume-closed)** | (i) hook 실패는 **exit 0으로 숨겨진다**(soft-fail) — blocked 상태가 아니라 "gate 없음"으로 전진; (ii) 손상 registry·미지원 schema는 `{'runs': []}`로 읽힘(선행 runtime 리뷰 실행 확인) — AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다" 위반; (iii) 복구 경로에 `MORU_ALLOW_MAIN_CHECKOUT_EDIT=1` 수동 실행이 등장(`tests/test_installer_is_reachable.py` docstring: "only a `MORU_ALLOW_MAIN_CHECKOUT_EDIT=1` run by hand could restore it" — 그 뒤 installer를 bootstrap으로 분류해 닫았다고 적음) `[source]` | **위반**(i·ii), (iii)은 닫힘 주장 — 미검증 `[estimate]` |

### 3.2 AGENTS.md "하지 않을 것"

| 규칙 | moru-core | 판정 |
|---|---|---|
| 실행 파일 4등급(kit 소유 = 바이너리 1개, sha256 pin + 실행 전 검증, 인터프리터 간접 없음 / host toolchain 경로 pin / 프로젝트 도구 lockfile / provider CLI 경로 pin; 미분류 PATH·`npx @latest` 금지) | hook = `/usr/bin/env python3`(PATH) → 무pin 소스 트리 `runpy`; VibeGuard = PATH `vibeguard` 또는 `npx --yes @taehwandev/vibeguard@latest`(AGENTS.md가 **지시**); 프로젝트 테스트 = PATH `pytest`·`npm test` allow. Wikimap만 sha256 기록(Python 파일이라 (i) 아님) | **불충족 3축**(`test_no_unpinned_executable_in_gate_path`가 거부 집합으로 열거하는 형태 그대로) |
| hook·skill 등록은 기계 로컬·untracked 위치만; 팀 공유는 host 무관 pin 파일 **하나** | 등록은 기계 로컬(사용자 전역)이라 전반부는 충족. 팀 공유물은 산문 블록(AGENTS.md) + VibeGuard 블록 + `.vibeguard.json` + `VIBEGUARD.md` + `worktree-policy.json` — **버전·digest 없는 5종**, host별로 읽는 파일이 다름(`AGENTS.md`/`CLAUDE.md`/`CODEX.md`/`GEMINI.md`) | 후반부 **불충족** |
| 스킬을 배치(폴더)·profile 기본값으로 암묵 활성하지 않음 | 프로젝트 governed 여부가 `.moru/` 존재·산문 토큰; 프로젝트 스킬은 열거 디렉터리 존재로 카탈로그 등재; 요청 산문 regex가 required_docs 결정 | **불충족**(M-I3) |
| 사전 차단 2규칙 밖으로 늘리지 않음·명령별 write-target 표 금지 | Bash 분류기(`claude_bash_*.py` 12모듈: readonly·git·paths·xargs·redirect·http·adb·figma…)가 명령별 read-only/mutating/hazard 표를 유지 | **반대 설계**(agentFlow가 의도적으로 두지 않는 것) |
| 에이전트 자기 신고를 완료 증거로 쓰지 않음 | `gate --status SUCCESS --gate-evidence <free>`; `tests` gate는 phrase·regex 매칭(선행 리뷰) | **불충족** |
| 메모리 엔진·자동 승격·시작 시 recall을 코어에 넣지 않음 | project-memory·block lesson 승격·`repair-verify` 공유 규칙 승격 "26 repo 즉시" | **반대 설계**(#316; 선행 knowledge 리뷰 결론 동일) |
| host 종류·hook 유무로 완료 판정이 달라지는 경로 금지 | Claude = PreToolUse+Stop, Codex = PreToolUse+Stop, AGY = bridge만(gate 0); hook 없는 host·CI·soft-fail 시 gate가 **조용히 사라짐** | **불충족** |
| provider 장애가 attempt를 소비하지 않음 / 비밀은 append 전 공통 검사 | 설치 형태 밖. 비밀 검사는 외부 CLI(VibeGuard) 의존 | 해당 없음 / 형태상 불충족 |

### 3.3 운영 축

| 축 | moru-core | 비고 |
|---|---|---|
| run 격리·run 중 업그레이드 | 차단 없음(권고만). 부분 탐지(review reuse `rules_head`·finish `rules_git`·commit entry) — 탐지되면 재검증·거부, PreToolUse 판정 변화는 탐지 대상 아님 | §15 "활성 run이면 install 쓰기 0"에 해당하는 것 없음 |
| 다중 repo | **최강점**: 설치 1회, repo 수 무관, `--github-projects` 일괄 권한, `projects.json` workspace group, cross-repo scope checkpoint | A3 마찰 0. 단 **버전 공존 불가**(I1·`kit.pin: exact` 공허 — B와 같음) |
| 모노레포 | `prefer_git_root`: opt-in 후보 중 가장 가까운 git root; 하위 `AGENTS.md`가 상위를 가리는 문제를 수정 이력으로 보유; `*/.moru/`는 ignore | 무관(agentFlow는 `team.yaml.stacks[]`) |
| linked worktree | `<repo>/.moru/worktrees/<hex>`를 생성·요구(`require_linked_worktree`), 보호 checkout 쓰기는 PreToolUse 산문 분류로 거부. **leader 작업 트리 안**이라 `git clean -fdx`·`.moru/` 삭제가 worker worktree와 run 상태를 함께 지움 | agentFlow는 P16 때문에 ws를 사용자 상태 루트에 둠(§3·§16) |
| CI | CI 모드 없음. hook 등록은 HOME 사용자 설정이므로 CI runner에 setup을 해야 하고, 없으면 soft-fail로 gate 0·exit 0 | agentFlow `--ci`(hosts none)와 비교 불가 — moru의 "CI"는 hook 부재 = 통과 |
| 온보딩 | (기계) clone + `setup-agent-hooks.py` 2단계, host 3종 일괄; (repo) 라우팅 블록 붙이기 또는 에이전트에게 "Apply Moru Core" 프롬프트, 또는 one-shot 프롬프트(파일 무편집). 두 번째 사람은 **repo당 0단계**(AGENTS.md에 "moru"가 있으면 자기 기계 설치본이 바로 governed) | A4 "install 없는 clone"이 moru엔 없다 — 대신 "setup 없는 기계"가 같은 자리(soft-fail로 조용히 통과) |
| uninstall | 명령 없음; 관리 블록·hook 항목은 provenance 기반으로 설치기가 교체·제거하지만 "전부 제거" 경로는 문서상 원칙만 | A: `uninstall`(kit/·symlink·등록 제거) |
| 디스크 | 설치본 19MB ×1(기계당) + `.wikimap/` 캐시 + repo당 `.moru/`(run JSON) + **task당 전체 linked worktree** `[observed]`(19MB는 clone 측정) | A: 3–8MB × repo `[estimate]`; ws는 둘 다 checkout 크기 |
| 공급망 | HTTPS clone, 서명·checksum 없음, Quick Start는 main 추적; `git pull`로 들어온 어떤 commit도 다음 hook에서 모든 repo·host에 실행; PATH python3; `npx @latest`; 에이전트 자기 진화가 공유 root에 commit | 피해 범위 = 기계 전체(B) + 실행 전 검증 0 + 쓰기 주체에 에이전트 포함 |
| repo 이동·noexec·NFS | 저장소 안에 절대 경로·실행 파일 0 → 이동 내성 좋음(A2), noexec 무관(A1; 단 python3 필요), 저장소가 NFS여도 코드는 `~/.moru` `[estimate]` | D·B와 같은 장점 축 |
| host 중립 | 지도·엔진은 host 중립(Python 1벌 + thin adapter 3종 + `moru_*` 역할 템플릿), 등록은 host별 사용자 설정 6~7파일; **집행 강도는 host별 상이**(AGY gate 0) | R12 정신은 공유, "완료 판정 host 무관"은 불충족 |

---

## 4. 적대적 양방향

### 4.1 moru-core 형태가 A를 이기는 시나리오

| # | 시나리오 | A(현행+R1–R4) | moru-core(B′) | 읽어낼 것 |
|---|---|---|---|---|
| M1 | 개발자 1인·repo 20개, kit 보안 패치 | origin 1회 + leader 20곳 `install`(활성 run이면 거부) — A3 | `git pull` 1회, 다음 hook부터 전부 적용 | 마찰 20:1. 대가는 INV-8·run 중 drift(§4.2 X1). **측정 m1·m8** |
| M2 | `mv ~/a ~/b` | kit.json·등록 명령 절대 경로 stale → R2 진단 후 재install | 저장소 안에 절대 경로 0, hook은 사용자 전역 → 무영향 | A2는 R2로 "진단·복구 폐쇄"지 "무영향"은 아니다. D라면 같아진다 |
| M3 | `.git`이 noexec 마운트·EDR이 `.git` 안 ELF 격리 | R1 probe가 install에서 잡아 rc 2(복구 = 다른 위치? 없음 — A11) | 실행 파일이 `.git`에 없음; python3만 있으면 됨 | A의 구조적 비용(P16 수용). m4가 임계를 넘으면 D 재개 조건 |
| M4 | 동료가 clone만 하고 바로 작업 | 설치본 없음 rc 2 + R3 메시지(`min_version`) → `install` 필요 | 그 기계에 moru가 있으면 **0단계**로 governed(토큰 opt-in) | 온보딩 최단. 대가는 암묵 활성(X3)과 버전 불일치 무감지 |
| M5 | `.git` 백업·mirror | 3–8MB 바이너리·ledger·secret 동반(A5) | `.git`에 kit 바이트 0; `.moru/`는 작업 트리(ignored)라 mirror에 안 들어감 | 백업 크기 축 D와 동일 |
| M6 | 설치기가 host 설정의 **다른 제품 항목**을 지우는 사고 | agentFlow는 `.claude/settings.local.json`만 쓰고 tracked·symlink면 rc 2 — 충돌 면 자체가 작음 | 사용자 전역 `settings.json`을 공유하므로 provenance 규칙(alias in command = 소유, env 값 동일 = 유사일 뿐 → `managed-runtime-env.json`에 쓴 키만 제거; statusLine은 `--chain` 보존) | 공유 파일을 쓸 수밖에 없는 1b host(Codex `hooks.json`·`config.toml`)에서 **참고할 패턴**: "기록한 것만 제거, 유사로 제거 금지". agentFlow 1b adapter `register`가 이미 managed 목록 비교(§13 #100·#103)라 설계 변경 불요 |
| M7 | 사용자가 `~`에서 세션을 열고 "nunu 고쳐줘" | run은 단일 repo·cwd 기준; 대상 선택은 사용자 | `project-discover`가 alias·registry로 `selected|ambiguous|not_found` | 설치 형태 밖(제품 기능). agentFlow 범위 아님(§16 run 단일 repo) |

### 4.2 moru-core 형태가 agentFlow 불변식을 깨는 시나리오

| # | 시나리오 | 결과 | 깨지는 것 |
|---|---|---|---|
| X1 | repo X에서 run 진행 중, 사용자가 repo Y 작업 전 `git pull` | X의 다음 PreToolUse·Stop이 **새 코드**로 판정; review 재사용은 `rules_head` 불일치로 무효화되지만 start 때의 route·gate 목록은 옛 것 → finish가 새 validator로 옛 ledger를 검사 | INV-8·INV-1·§15(활성 run 중 kit 고정)·원장 #164·#216 |
| X2 | 에이전트가 run 중 "reusable_gap"으로 공유 root의 SKILL.md를 고치고 commit(자기 진화 권한) | 같은 기계의 다른 host·다른 repo run이 즉시 그 규칙을 읽음; 다음 `git pull --ff-only`는 로컬 commit과 분기해 실패 `[estimate]` | INV-8·#316(자동 승격 금지)·§6 "run 중 policy 변경은 recorder override fact만" |
| X3 | 저장소 `CLAUDE.md`에 누가 "moru"라는 단어를 쓴다(예: "moru-core와 비교") | 그 기계에 moru가 있으면 PreToolUse gate가 모든 Edit·Write·Bash에 개입, Stop이 finish 요구 | "배치·산문에 의한 암묵 활성 금지"; INV-9(사용자는 왜 막히는지 모름 — soft-fail은 통과시키지만 deny 판정은 통과시키지 않음) |
| X4 | CI runner 또는 setup 안 한 기계 | hook 미등록 → gate 0 → 산문 라우팅 블록만 남음; 등록됐으나 root 없음 → exit 0 "hook skipped" | "host 종류·hook 유무로 완료 판정이 달라지는 경로 금지"; agentFlow §6 "hook rc 2 금지"는 **판정은 ledger fact**에서 나오기 때문이고 moru는 판정 자체가 hook 안에 있다 |
| X5 | `_find_root` 폴백(cwd·부모) | `MORU_HOME`·포인터 없는 기계에서 대상 저장소에 세 마커 파일을 심으면 PreToolUse gate가 **그 저장소의 코드**를 실행 | §13 (i) "checkout 코드가 kit 코드를 대신하지 못함"(#333) |
| X6 | 공급망: upstream main에 악성 commit 1개, 또는 같은 uid의 `~/.moru/core` 편집 | 다음 pull 뒤(또는 즉시) 모든 repo·host의 모든 hook에서 실행; 검증 0 | 4등급 (i); A9 피해 범위 repo 1 → 기계 전체 |
| X7 | leader에서 `git clean -fdx` | `<repo>/.moru/`(ignored) 통째 삭제 = run 상태·registry·**task worktree 전부** 삭제(worktree 메타는 `.git/worktrees`에 남아 prunable 고아) | P16 (B)·INV-9(복구 = `git worktree prune` + 재start; 사람이 `.git/` 아래 정리) |
| X8 | macOS LaunchAgent 24h 유지보수 | 다른 프로젝트의 `.moru/runs`에서 30일 미접촉 run을 settle·packet 삭제 — 장기 pause된 run의 상태가 run 밖 프로세스에 의해 바뀜 | INV-8·§6 "daemon 없음"(moru는 "daemon 아님"이라 부르지만 run 밖 쓰기 주체다) |
| X9 | 손상 `run-registry.json` | `{'runs': []}`로 읽고 다음 쓰기에서 run 소실(선행 runtime 리뷰 실행 확인) | AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다"·G44 |
| X10 | `--target`이 tracked `.claude/settings.json`인 repo | tracked 파일에 기계 의존 allow 항목 merge → 팀 diff | U2·`test_reinstall_leaves_tracked_tree_clean` 계보 |

**읽어낼 것(§4)**: M1–M5의 장점은 전부 "실행 파일이 저장소 밖·기계당 1개"에서 나오고 X1·X2·X6·X8은 전부 "그 1개가 가변이고 run에 pin되지 않음"에서 나온다. 둘은 같은 결정의 양면이며, 선행 리뷰가 D(전역 **불변** 버전 저장소 + repo pin)를 "측정 뒤 재개"로 남긴 이유가 바로 이 분리다 — moru-core는 D가 아니라 "불변성 없는 D"다.

---

## 5. agentFlow 권고에 미치는 영향

**권고 불변: A 유지 + R1–R4.** moru-core는 B·E·F의 결함을 모두 가진 채 D의 장점만 가져온 형태라, 선행 §4의 기각 사유를 뒤집을 새 증거가 없다. 바뀌는 것·바뀌지 않는 것을 분리해 적는다.

| 구분 | 항목 | 내용 | 영향 범위 |
|---|---|---|---|
| **변경 0** | 분류·권고 | A 유지. D 재개 조건(§7 m1–m4)도 그대로 | — |
| **변경 0** | 원장 | #164 유지·#228 유지·#177 유지·#216 유지·#333 유지·#314·#330 유지·#206 유지(자기 신고 금지) | 0건 |
| **변경 0** | guard | `test_hook_runtime_stays_repo_local_not_user_global`·`test_claude_registration_is_machine_local_and_untracked`·`test_managed_hooks_route_through_portable_launcher`·`test_no_unpinned_executable_in_gate_path`·`test_install_is_refused_while_any_run_is_active_and_stale_claims_do_not_count`·`test_reinstall_leaves_tracked_tree_clean` — moru-core의 X1·X3·X5·X6·X10이 각각 이들 guard의 **반례 fixture 설명**으로 쓰일 수 있다(테스트 추가 아님, docstring 비고) | 0건(선택: docstring에 "moru-core 반례" 1줄) |
| **선택 명문화 R5** | §4.3 INV-8 또는 §6 "daemon 없음" 문단 | "run 밖의 어떤 백그라운드·스케줄 프로세스(login agent·cron·`supervise` 포함)도 다른 run의 ledger·claim·ws·archive를 settle·삭제하지 않는다; stale 판정은 그 run의 `status`·`continue`·`abort`가 읽을 때만 계산한다(X8 반례)." INV-8 본문("run A의 상태는 A만 쓴다")의 따름정리라 **의미 불변**. `supervise`(§6 표)가 systemd/launchd 예시를 들고 있어 "launchd 유지보수 job도 허용되는가"라는 오독을 막는 1문장 | 정본 1문장; 코드·guard 0 |
| **측정 m8** | §21 측정 항목 | "두 번째 사람의 repo당 온보딩 단계 수(agentFlow 1단계 `install` vs 0단계)와 그 단계가 막은 사고 수(버전 불일치·미설치 clone의 `start`)" — m3의 보완. D 재개 판단에 "0단계 온보딩"이 갖는 가치를 수치로 둔다 | §21 1행 |
| **차용 안 함(명시)** | 산문 토큰 opt-in·cwd 부모 root 탐색·soft-fail·사용자 전역 `settings.json` 등록·LaunchAgent GC·요청 regex 라우팅·VibeGuard 외부 gate·submodule 팀 pin | 각각 §3의 위반 축. 선행 knowledge·runtime 리뷰의 "개념만 차용" 목록(ownership 문서 구조·영수증 구조·관측 이벤트 스키마)은 그대로 유효하며 설치 형태와 무관 | — |
| **참고(1b adapter)** | 공유 host 파일의 provenance 규칙(M6) | Codex `hooks.json`·`config.toml`처럼 로컬 전용 파일이 없는 host에서 "기록한 항목만 제거, 값 유사로 제거 금지, 그룹 삭제 금지" — §13 managed 목록 비교(#100·#103)와 같은 원칙이므로 설계 변경 없이 1b `register`/`unregister` 구현 체크리스트에 1줄 | multi-host 1b PR 비고 |

### 5.1 영향 범위 요약

- 정본: §4.3 INV-8(또는 §6) 1문장(R5, 선택) + §21 m8 1행 + §22 표에 "설치·배포 형태: B′, 불채택" 1행(기존 "실시간 공유 root 불채택" 행의 사유 보강 — 이 문서 링크).
- 코드(crates/af-install·af-cli·af-host): 0.
- guard(tests/): 0(선택 docstring 비고).
- 회귀 원장: 변경 0.
- 단계: 설계 PR 1회(선행 R4 PR에 병합 가능).

---

## 6. 비교표 — 선행 §5·§6.2에 moru-core 열 추가

### 6.1 불변식·규칙별 대조표(선행 §5 + 열 1)

| 기준 | A 현행 | B 전역 | C host-native | D 하이브리드 | E 서버 | **moru-core (B′/F)** |
|---|---|---|---|---|---|---|
| INV-1·2 (next는 ledger+policy만) | 무관 | 무관 | 무관 | 무관 | **위험**(서버 상태) | **위험**(판정기 코드 = 가변 전역 checkout; cwd 폴백 X5) |
| INV-3 (leader 보호 집합) | (d) `<common>/agent-flow/kit/` 설치 등급 쓰기만 | (d) 축소 | plugin 캐시가 HOME | (d) 축소 | — | **위반**(ws가 leader 트리 안·tracked `settings.json`·`AGENTS.md` 블록·rules root `.wikimap/`) |
| INV-4·7 | 무관 | 무관 | 무관 | 무관 | 무관 | 무관 |
| INV-5·6 | 무관 | 무관 | 무관 | 무관 | 무관 | 무관(hash chain 없음은 별도) |
| **INV-8 (run 간 공유 입력)** | 공유 0 | **위반** | **위반** | 공유 입력 **추가** | **위반** | **위반**(rules·launcher·registry·mailbox·memory 전역 + LaunchAgent가 타 run 상태 변경 X8) |
| **INV-9 (사람 파일 편집 0)** | 유지 | registry 복구 위험 | host 명령 | 환경 조치 범주 | — | **위반**(soft-fail 은닉·손상 registry → 빈 상태·`git clean`이 ws 삭제 X7·X9) |
| kit 소유 등급(sha256 pin + 실행 전 검증, 절대 경로 등록) | 충족 | 충족 가능 | **불충족** | 충족 | — | **불충족**(PATH python3·무pin 소스·`npx @latest`) |
| hook·skill 등록 기계 로컬·untracked | 충족 | 충족 | 충족 | 충족 | — | 등록은 충족(사용자 전역); 활성화 신호는 tracked 산문·토큰 |
| 업그레이드·run 중 drift | install 차단 고정 | **차단 불가** | **host 정책이 교체** | drift 없음(삭제만) | — | **차단 없음**(권고만; 부분 탐지 review/finish/commit) |
| 사전 차단 2규칙·lifecycle 면제 불확대 | 유지 | 전역 `af` 면제 확대 | 유지 | 유지 | — | **반대**(Bash 분류기 12모듈·명령별 표) |
| 원장 | 전부 유지 | **#164** | **#228·#177** | **#164** | 원칙 7 | **#164·#177·#216·#333·#206 변경 상당** |
| 다중 repo·버전 공존(I1) | 지원 | 불가 | host 1버전 | 지원 | — | 다중 repo **최강**, 버전 공존 **불가** |
| 모노레포 | 무관 | 동일 | 동일 | 동일 | — | nearest git root opt-in |
| linked worktree | common dir 유일성 | 동일 | main checkout settings | 동일 | — | `<repo>/.moru/worktrees/<hex>` 강제(leader 트리 안) |
| CI | tarball + `--ci` | 동일 | plugin 제약 | 동일 | 불가 | 모드 없음; hook 부재 = 통과 |
| 팀 온보딩 | 2단계(origin·install) | 1+활성화 | marketplace+trust | 2단계 | 서버 | 기계 2단계 + repo 0단계(토큰) |
| uninstall | kit/·symlink·등록 제거 | 전역 1회 | plugin uninstall | pin 제거·GC 미정 | — | 명령 없음(provenance 기반 항목 교체만) |
| 디스크 | 3–8MB × repo | 1× | 1× + Node | 버전당 1× | — | 19MB ×1 + 캐시 + task당 worktree |
| 공급망 피해 범위 | repo 1 | 전부 | host 캐시 전부 | 버전 pin 전부 | 전부 | 기계 전체 + 쓰기 주체에 에이전트 |
| repo 이동 내성 | 재install | 좋음 | 좋음 | 좋음 | — | **좋음** |
| noexec·NFS | `.git` 위치 의존 | 로컬 | 로컬 | 로컬 | — | **무관**(python3 필요) |
| host 중립 | ○ | ○ | × | ○ | — | 지도 ○ / 집행 강도 ×(AGY gate 0) |

### 6.2 장단점 최종표(선행 §6.2 + 열 1)

| | A 유지+보강(권고) | B 전역 | C host-native | D 하이브리드 | E 서버 | **moru-core (B′)** |
|---|---|---|---|---|---|---|
| 불변식 | 전부 유지 | INV-8 | INV-8·kit 등급 | INV-8 열거 확대 | INV-1·2·8 | INV-1·3·8·9 + 등급·암묵 활성·자기 신고 |
| 원장 변경 | 0 | #164 | #228·#177 | #164 | 원칙 7 | 5건 상당 |
| 1a 종료 조건 영향 | 0 | 차단 전제 붕괴 | Claude 전용 | kit.json·guard 재작성 | 불가 | 재설계(판정기를 hook 안으로) |
| 다중 버전 공존 | ○ | × | × | ○ | × | × |
| 업그레이드 마찰 | repo당 1회 | 1회 | host 자동 | 1회 + GC | — | **1회**(차단 없음) |
| 디스크 | repo당 3–8MB | 1× | 1× | 버전당 1× | — | 1× 19MB |
| 공급망 피해 범위 | repo 1 | 전부 | 전부 | 버전 pin 전부 | 전부 | 전부 + 무검증 |
| repo 이동·noexec·NFS | 약함(R1·R2) | 강함 | 강함 | 강함 | — | **강함** |
| 온보딩 | 2단계 | 1+활성화 | marketplace+trust | 2단계 | 서버 | 기계 2 + repo 0 |
| host 중립 | ○ | ○ | × | ○ | — | 지도 ○·집행 × |
| 구현 비용(agentFlow가 채택할 경우) | ≈80행 + guard 3 | 재설계 | 포장 4종 | 개정 6+ | 재설계 | 해당 없음(불채택) |

---

## 7. 이 리뷰가 주장하지 않는 것

- moru-core가 **지도 라이브러리·운영 규칙**으로 가치 없다는 것 — 그 평가는 선행 4건·정본 §22의 "개념만 차용" 목록이 담당하고, 이 문서는 설치·배포·활성화 **형태**만 잣대에 올렸다.
- README의 수치(−79.7%·−94% 등)에 대한 어떤 판단 — 저장소 안 데이터로 재현되지 않아(§22) 근거로 쓰지 않았다.
- getmoru.com·GitHub Releases의 현재 상태 — 이 세션에서 접근되지 않아(REST 403) release-notes 파일과 README로 대신했다 `[doc]`.
- moru-core의 모든 hook 경로를 실행으로 확인했다는 것 — 코드·테스트 docstring을 읽었을 뿐이며 `[estimate]`로 표시한 항목(submodule pull 충돌·`.moru/gate-evidence.json` tracked 여부·`MORU_ALLOW_MAIN_CHECKOUT_EDIT` 복구 경로 폐쇄)은 미검증이다.

## 8. 출처

- moru-core clone `16447a84`(2026-10-28): `README.md`, `AGENTS.md`, `CLAUDE.md`, `VIBEGUARD.md`, `.vibeguard.json`, `.gitignore`, `.moru/.gitignore`, `.claude/settings.json`, `.agents/shared/worktree-policy.json`, `.wikimapignore`, `workflow-doc-surfaces.json`, `templates/repo-agents-routing.md`, `docs/ko/update-moru.md`, `docs/skills/agent-runtime-integration/references/{runtime-setup,runtime-hook-install,runtime-write-isolation,executable-evidence-gate}.md`, `docs/skills/moru-skill-bundle-migration/references/source-of-truth-ownership.md`, `docs/project-memory.md`, `docs/security/skillspector-2026-10-26/README.md`, `.github/release-notes/v26.42.0.txt`, `scripts/support/{stable_launcher,setup_agent_hooks_impl,claude_setup,codex_setup,agy_setup,permission_entries,global_state,maintenance_scheduler,managed_agent_files,moru_run_state}.py`, `scripts/{agent-hook,agent_state_lock,agent_run_registry,agent_worktree_identity,agent_skill_catalog,agent_verification_command,agent_finish_final_checks,agent_commit_ready,agent_review_reuse,agent_execution_capsule_state}.py`, `scripts/third_party/wikimap/README.md`, `tests/{test_installer_is_reachable,test_shared_repository_hazard,test_global_state,test_stable_launcher}.py`.
- agentFlow: `docs/design/agent-flow-v2-design.md` §4.3·§6·§13·§15·§16·§21·§22, `AGENTS.md`, `docs/regression-ledger/v2-mapping.md`(#164·#177·#216·#228·#330·#333·#206), `tests/test_install.py`·`tests/test_hooks.py`·`tests/test_verify_review.py`, `docs/reviews/install-model-2026-10-29.md`, `docs/reviews/moru-core-{runtime,knowledge}-{opus55,gpt61-sol}.md`(원문은 커밋 `d5cd91b3ba`).
