# 배포 채널·설치 레이아웃 결정 제안 — PyPI 단일 채널 · repo-local 설치본 · launcher pin (§6·§10.3·§11·§13·§15·§16·§20 보강)

상태: **r0, 적대적 리뷰 전**. 정본(`docs/design/agent-flow-v2-design.md` v2.3)과 `AGENTS.md`는 수정하지 않는다(§10 개정이 별도로 진행 중이라 정본 파일에 쓰지 않는다). 적대적 리뷰 2건 뒤 반영 여부를 정한다.
입력: 정본 §3·§5·§6·§7.1·§7.2·§8.2·§9·§10.3·§11·§13·§14.1·§15·§16·§20·§21, `AGENTS.md`, r2(`stage1-gaps-recommendation.md`; G4 4등급·G9 `af`·G10 Python 하한·G21 제어기 gitconfig·G22 임시 checkout 위치·G24 설치본 소실·D7·D15·D19), 대응표 `docs/regression-ledger/v2-mapping.md`의 installer(27)·installer-host(3)·installer/*(3)·hooks-host(28)·worktree-leader-isolation 중 설치 행(#15·#19·#27·#29·#116·#140·#226·#315), 원장 `references/v1@b421c977/regression-ledger/ledger.md`의 installer(35)·hooks-host(15)·"루트 컨텍스트·설치·host 전달 계보"·2026-10-18 managed launcher 항목(#368·#371·#372), v1 `AGENTS.md` Architecture·Gotchas, v1 guard 원문(`tests/test_hook_integrity.py:440-610,700-830`·`test_cli.py:2099-2260,4810-4860`·`test_host_write_boundary.py:2558-2720`·`test_cli_install_shorthand.py`·`test_custom_skill_install.py:982-1025,4598-4660`·`test_worktree_layout.py:60-110,310-345`·`test_worktree_isolation.py:2487-2560`·`test_python_compatibility.py`·`test_brew_formula.py`), v1 `hooks/*`·`skills/agent-flow/SKILL.md`·`profiles/_schema.yaml`(전부 읽기 전용). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**이 컨테이너에서 실측한 환경 사실**: `uv 0.11.32`(`uv tool dir` = `~/.local/share/uv/tools`, `uv tool dir --bin` = `~/.local/bin`; `uv tool install -p/--python·--offline·--force·--reinstall·-c/--constraints·-e`, `uv tool run`(`uvx`) `--from·--isolated·-p`, `uv build`(sdist+wheel), `uv publish --trusted-publishing automatic|always|never`·attestation 기본 업로드(`--no-attestations`로만 끔), `uv init --build-backend uv|hatch|flit|pdm|poetry|setuptools` 존재, `uv lock --check`·`uv export`), `pipx` 없음, `python3.11.17`·`3.12.3`·`3.13.17` 전부 `-I`에서 `sys.flags.safe_path=True`(3.11부터 `-I`가 `-P`를 포함 — #333의 `-P`는 `-I`로 충족되지만 아래에서는 둘 다 명시한다), `git 2.43.0`, `node v22.22.0`(개발 컨테이너에만 있고 v2 런타임은 쓰지 않는다). `[추정]`으로 남는 것: `UV_TOOL_DIR`/`UV_TOOL_BIN_DIR` env 이름(`--help`에 나오지 않음), uv-managed Python 설치 디렉터리(`~/.local/share/uv/python/cpython-<ver>-…/`)가 버전 단위로 불변인지, Claude hook 명령의 `$CLAUDE_PROJECT_DIR` 치환.

**사용자 요구(원문 취지)**: v2는 대상 프로젝트에 설치되는 kit이고 프로덕트 수준이어야 한다. 개발·CI는 Linux 컨테이너(Python 3.11–3.13, uv 가용). 잠정 추천 (A) Python 단일 채널을 근거로 검증하고, v1의 npm+Python 이중 구조가 남긴 parity 계약을 항목별로 처분한다.

**이 제안이 정하는 것**: 배포 채널(§2), 대상 프로젝트 설치 레이아웃과 launcher·kit.json·host 등록·상태 위치(§3), 업그레이드·롤백·제거·활성 run 차단·공존·CI(§4), kit 소스 저장소 레이아웃(§5), 1단계 범위(§6), 기각 대안(§7), 공격면(§8), 결정 필요 항목(§9). **바꾸지 않는 것**: INV-1~6, 사전 차단 2규칙, lifecycle 면제 4동사, `af` = 설치 launcher alias(§6·G9), 실행 파일 4등급(§13·G4), 활성 run 중 install 차단에 예외 없음(§15·G24), hook·launcher는 bundle이 아니라 leader 설치본에서 실행(§13), 상태 루트의 v1 경로 해석 규칙(§16·#315·#330), 설치본 소실 복구 절차(§14.1).

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 절 |
|---|---|---|
| K1 | **채널 (A) PyPI 단일.** 배포물은 pure-Python wheel+sdist 하나(배포 이름 잠정 `agent-flow`, P1), console script는 `agent-flow` 하나. 설치 진입은 `uv tool install agent-flow && agent-flow install` / `uvx --from agent-flow==<ver> agent-flow install` / `pip install agent-flow`. npm·Homebrew·Claude plugin은 1단계 채널이 아니다(brew 6단계, plugin 보류) | §2 |
| K2 | **전역 도구는 설치기(kit origin)일 뿐 실행 표면이 아니다.** `agent-flow install`이 kit 런타임을 `<leader>/.agent-flow/runtime/python/`에 복사하고 launcher·hook은 그 사본만 실행한다(#164 repo-local, §13·§15). 전역 `uv tool upgrade`는 어떤 프로젝트의 활성 run도 건드리지 않는다 | §3.2·§4.2 |
| K3 | **런타임은 stdlib + vendored 순수 Python**(`agent_flow/_vendor/yaml`), 배포 `dependencies = []`. launcher는 venv가 아니라 **실제 인터프리터 realpath**를 리터럴로 pin하고 `-I -P -B`로 exec한다. 전역 도구 venv가 재생성·삭제돼도 설치본은 독립이다 | §3.2 |
| K4 | **kit.json schema 2** = 4등급 pin 기록의 단일 위치. v1 필드명(`installed_at`·`updated_at`·`hooks`·`managed_hook_digests`·`project_launcher_digest`·`project_launcher_python`·`kit_source_digest`) 유지 + 신설(`af_launcher_digest`·`hook_launcher_digest`·`runtime_digest`·`kit_origin`·`toolchain`·`providers`·`git_config_global_digest`). v1 형식 kit.json은 설치 거부(마이그레이션은 6단계, P8) | §3.3 |
| K5 | **설치 레이아웃**: `.agent-flow/{kit.json, kit-assets.json, bin/{agent-flow,af,agent-flow-hook}, runtime/python/, hooks/, profiles/, skills/, templates/, local-skills/, project.yaml, backups/, runs/}` + host 등록 3종 + `.git/info/exclude`의 `/.agent-flow/`(#270). runtime root는 `<git common dir>/agent-flow/`(git-private, #27), 중앙 ws 루트는 XDG 상태 루트(#6·#153·#161) | §3.1·§3.7 |
| K6 | **install 알고리즘은 v1 계약 집합 그대로**: inode 결속 lease(#140·#226) → 활성 run이면 쓰기 0으로 거부(#216) → receipt 기반 동기화(갱신·사용자 편집 보존 1회 알림·byte-exact 백업 뒤 prune·git 추적 보존·세탁 금지, #106·#156·#157·#176·#181·#266·#43·#100) → 원자적 publish → kit.json은 마지막. root 문서 무변경(#228·#335) | §4.1 |
| K7 | **업그레이드·롤백 = 전역 도구 교체 + 프로젝트 `install` 재실행(같은 알고리즘)**; 진행 중 run은 bundle pin·schema N-1로 끝까지(§15). **다중 버전 공존 = 프로젝트별 사본**. **제거 = `agent-flow uninstall`**: receipt 소유분·managed 등록 항목만 제거, 상태(ledger·archive)는 기본 보존 | §4.2–§4.6 |
| K8 | **CI**: `uvx --from agent-flow==<ver> agent-flow install --root . --ci` 뒤 §16 명령. kit 공급망은 1단계에서 `==` 정확 pin + install이 wheel digest를 kit.json에 기록; hash-required 모드(`uv pip install --require-hashes`)는 문서화된 선택; PyPI attestation 검증은 6단계(P7). 4등급과의 관계: 전역 도구는 gate·hook 경로에 없고, gate 경로에 있는 것은 런타임 사본(i)과 인터프리터(ii)뿐이다 | §4.7 |
| K9 | **소스 저장소**: `pyproject.toml`(backend `uv_build`, `requires-python >= 3.11`, deps 없음), `src/agent_flow/{cli.py, core/, install/, review/, hooks/, launchers/, profiles/, compositions/, skills/, templates/, _vendor/}`, 배포 제외 `references/·docs/·maintainer/·tests/·tools/·evals/`(#339·#230·#317). `KIT_SOURCE_DIGEST_ROOTS`는 패키지 내부 상대 경로로 열거하고 wheel 파일 목록과 1:1(guard) | §5 |
| K10 | **parity 원장 처분**: JS/Python 이중 구현을 전제한 계약(#4·#80·#88·#103·#107·#108·#128·#137·#138·#158·#166·#176·#195·#200·#363·#382의 해당 문장)은 **변경(구현이 하나)** 로 표기하되, 각 항목의 의도(단일 원천·동일 판정·래퍼 투명성)는 "구현이 하나뿐임"과 "생성물이 원천과 같음"을 고정하는 black-box guard로 대체한다. OMP TS extension은 Python MANAGED 목록에서 **생성**한다 | §2.3·§11 |

---

## 1. 요구·제약

### 1.1 정본이 이미 정한 것 (이 제안의 전제)
| 출처 | 내용 | 이 제안에서 |
|---|---|---|
| §6·G9 | `af`는 설치 launcher `agent-flow`의 alias, `<leader>/.agent-flow/bin/af`는 MANAGED 파일(kit.json digest·interpreter pin), argv[0] 인식 집합 {`agent-flow`, `af`} 열거, `_LIFECYCLE_COMMANDS` 4개 불변 | §3.2 launcher 2개 + hook launcher 1개 |
| §13·G4 | 실행 파일 4등급: (i) kit 소유 = sha256 pin + 실행 전 검증 + `python -P` + portable launcher, (ii) host toolchain = install 시 경로 pin + digest 관측(launcher가 exec하는 Python만 integrity), (iii) 프로젝트 도구 = 대상 sha provisioning, (iv) provider CLI = 경로 pin + 기록 | §3.3 kit.json이 (i)(ii)(iv)의 pin 기록 |
| §13·§15 | hook·launcher·`af` 런타임은 bundle 밖, leader 설치본에서 실행; 활성 run 중 install 차단이 INV-2의 전제; 완화 안 철회 | §4.5 예외 없음 |
| §14.1·G24 | 설치본·claim 소실 → `blocked(hook_integrity\|claim_missing)`, 출구 `abort` → 재설치 → `start --reuse-existing-worktree` | §4.5 |
| §5·§16·#27·#315·#330 | ledger는 v1 경로 해석기의 runtime root(checkout 밖 git-private); 상태 루트는 XDG·HOME 판정 #315 그대로; 실시간 공유 root 금지 | §3.7 |
| §7.2 | 보호 집합 (a)에 `.agent-flow/`의 **설치본**(`hooks/`·`bin/`·`runtime/`·`kit.json`·profiles) 포함, 런타임 기록 경로(`runs/` claim·spool·`skills-read.jsonl`·stamp cache)는 제외 | §3.1 트리에서 둘을 분리 표기, launcher `-B`(§3.2) |
| §7.2·G21 | 제어기 git env `GIT_CONFIG_GLOBAL=<runtime root의 제어기 소유 config>`(install이 생성, kit.json digest) | §3.7 `<common>/agent-flow/gitconfig` |
| §10.3·§11 | compositions·`enabled.json`·`eval_status.json`·skills·manifest는 배포 자산, `KIT_SOURCE_DIGEST_ROOTS` 포함; `maintainer/`는 비배포 | §5.3 |
| §16.1·G10 | `requires-python >= 3.11`, launcher·relay는 3.11 미만 후보 건너뜀(#329) | §3.2·§4.1 (3) |
| §20 | 1단계 산출물에 `af` launcher 파일·Stop gate·spool·SessionStart render·integration ws claim 포함 | §6 |

### 1.2 v1 설치 구조의 사실 (원장·guard 원문에서)
- 진입점 둘: `bin/agent-flow-kit.mjs`(npm, install·asset sync·push-watch; phase routing 없음)와 Python CLI(`src/agent_flow`, routing authority). JS는 Python `workflow export` JSON을 소비한다(v1 AGENTS.md Architecture). Homebrew formula(`Formula/agent-flow.rb`)는 소스 tarball에서 `libexec/.venv`를 만들고 launcher를 opt 링크에 pin한다(#200·#269·#279). Claude plugin pack(`bin/agent-flow-plugin.mjs pack`)은 workflow·hook·MCP를 자동 등록하지 않는다(#228).
- install이 쓰는 것: `.agent-flow/{kit.json, kit-assets.json, bin/agent-flow, bin/agent-flow-hook, runtime/python/agent_flow/…, scripts/hooks/*, skills/, local-skills/, profiles/, templates/, prompts/, project.yaml, backups/}`, host 등록 `.claude/settings.json`·`.codex/hooks.json`·`.Codex/hooks.json`·`.omp/extensions/agent-flow-hooks.ts`·`.Codex/agents/code-reviewer.md`, entry skill 링크 `.claude/skills/agent-flow`·`.agents/skills/agent-flow`·`.omp/skills/agent-flow`, `.git/info/exclude`의 `/.agent-flow/`(tracked `.gitignore`는 건드리지 않음, #270).
- launcher(`test_node_installers_write_the_managed_launcher`): 인터프리터를 `python='/…'` 리터럴로 pin, `AGENT_FLOW_PYTHON`·`command -v` 없음(#151), `-I`(가능하면)로 exec, `PYTHONPATH`의 가짜 `agent_flow`·cwd의 `argparse.py`에 지지 않음, `kit.json.project_launcher_digest = sha256(launcher)`, `project_launcher_python{path, flag, sha256}`; hook launcher는 항상 `exec "$python" -I "$script"`(#177). 무결성(`test_hook_integrity.py`): launcher 부재·비실행·group/world-writable·내용 교체·digest 없음·digest 형식 오류·runtime 부재·인터프리터 교체·symlink target 교체를 전부 잡고, 인터프리터 권한 비트는 위반이 아니다(GitHub runner의 Python이 world-writable). 자동 복구 없음(= 승인 세탁).
- 경계(`test_host_write_boundary.py:2558-2720`, #372·#371): 명령 이름 자리의 설치 launcher는 설치 기록과 일치하고 `${0%/*}/../..`가 leader일 때 bare `agent-flow`와 같게 판정; 인수·리다이렉션 자리의 launcher 경로는 R1; 설치 기록과 다른 launcher는 bare가 아니다; bare 이름은 own-abort 특권이 없다.
- 설치 root 탐색(#314·#315·#330): git common root에서 멈춤 → git 밖이면 HOME → HOME 밖이면 시작점; HOME은 후보가 아니고 HOME-only 설치는 run 거부; HOME 판정 불가 → `None` + run 거부; linked worktree는 leader 설치본만(worktree 안 `kit.json`이 가리지 못함); 알려진 빈틈: `XDG_STATE_HOME` 부재 시 traceback, `HOME=""`의 Python/Node 불일치.
- 상태 루트(`test_worktree_layout.py`): `$XDG_STATE_HOME/worktrees/<repo-id>/`, XDG 없으면 `~/.agent-flow/worktrees/`; 중앙 컨테이너가 symlink이거나 shared-write면 `unsafe parent` 거부(#161); run 상태는 `<common>/agent-flow/worktrees/<name>/.agent-flow/runs/`(git-private, #27 — `test_active_run_blocks_install_before_any_project_write`의 fixture 경로).
- install↔run 상호배제: 활성 run(`.agent-flow/runs/*/active` + meta)이 있으면 install은 어떤 프로젝트 쓰기 전에 거부(#216); lease는 inode 결속·상속 fd는 실제 잠긴 descriptor만(#226·#140); `AGENT_FLOW_INSTALL_LEASE_FD`로 설치 안전성 probe가 lease를 상속.

### 1.3 평가 기준 (채널·레이아웃을 가르는 것)
E1 INV-2·§15 — 활성 run 동안 실행 표면(hook·launcher·런타임)이 바뀔 수 있는 경로의 수. E2 4등급 분류 — 미분류 실행 파일 0. E3 원장 — installer·hooks-host 영역 유지 계약의 수와 변경 사유의 좁음. E4 구현 수 — 같은 계약을 두 언어로 쓰는 횟수(v1 parity 계약 ≥16건의 유지 비용). E5 설치 ergonomics — zero-install 1줄, headless CI 1줄. E6 공급망 — 서명·불변 버전·digest 기록. E7 호스트 매트릭스 — Linux 1순위, macOS 2순위, Windows 비범위.

---

## 2. 배포 채널

### 2.1 후보 비교
| 기준 | **(A) PyPI 단일** | (B) npm + Python (v1) | (C) 단일 바이너리(PyInstaller/Nuitka) 또는 zipapp |
|---|---|---|---|
| E1 실행 표면 변경 경로 | 프로젝트 `install` 하나(lease로 차단). 전역 도구 교체는 설치본과 무관(K2·K3) | 둘(npm 패키지 갱신 → JS installer 재실행, pip/brew 갱신). JS relay가 Python을 매 호출 탐색(#329) | 하나. 단 hook 스크립트는 여전히 Python이 필요(hook은 host가 셸로 실행) |
| E2 4등급 | (i) 런타임 사본·launcher·hook, (ii) python·git·uv. Node 없음 | Node가 (ii)에 추가되고 npm 캐시 launcher가 (i)/(ii) 경계에 걸림(v1 SKILL.md "plugin-cache launcher가 다른 runtime을 고르지 않게") | (i) 바이너리 + (ii) python(hook용). OS·arch별 digest |
| E3 원장 | installer 27·hooks-host 28 유지 가능; parity 문장 16건은 공허 참 또는 단일 원천 guard로 대체(§2.3) | 전부 그대로 유지(비용 E4) | launcher·runtime 관련 guard(#151·#177·#333·#368·#372)를 바이너리 의미로 재해석해야 함 |
| E4 구현 수 | 1 | 2 (+ parity 테스트 `test_installer_single_source.py` 60여 건) | 1 + 빌드 파이프라인 OS별 |
| E5 ergonomics | `uvx --from agent-flow==X agent-flow install .` 1줄(zero-install), `pip`·`pipx`도 가능 | `npx agent-flow-kit install` 1줄 — 같은 ergonomics를 uvx가 제공 | `curl \| sh` 류. 서명 검증을 사용자가 해야 함 |
| E6 공급망 | PyPI 불변 버전 + Trusted Publishing + attestation(`uv publish` 기본) + wheel `RECORD` digest 기록 | npm provenance + PyPI 둘 다 관리 | 아티팩트 서명 별도(sigstore) |
| E7 매트릭스 | pure wheel 1개(`py3-none-any`). macOS는 같은 wheel | npm tarball 1개 + Python | OS×arch 빌드·notarization |
| v1이 그 채널을 택한 이유의 잔존 | — | (a) JS-first 팀의 `npx` 진입, (b) JS installer, (c) push-watch. (a)는 uvx가 대체, (b)는 v2가 Python으로 다시 쓰므로 소멸, (c)는 6단계 `ci_watch`(§7.4·§10) | — |

### 2.2 (A) 채택 근거 (검증)
1. **E1·§15가 요구하는 "실행 표면은 설치본에만"을 (A)가 가장 짧게 만족한다.** v1도 npm 패키지를 실행하지 않고 `.agent-flow/runtime/python`에 복사해 실행했다(hook이 `install_root/runtime/python`에서 `host_write_boundary.py`를 찾는다, `hooks/guard-host-worktree.sh:12-21`). (A)는 이 모델을 유지하면서 "복사 원천"을 npm 대신 PyPI wheel로 바꾸는 것뿐이다. #164("hook runtime·installer를 사용자 전역 공유 runtime으로 재중앙화하지 않음", 1단계 유지)는 **전역 `uv tool` venv를 직접 실행하는 설계를 금지**한다 — 그래서 K2·K3이 필요하다.
2. **런타임 의존성 0이 가능하다.** v2 코어가 쓰는 것은 json·hashlib·hmac·fcntl·tomllib(3.11+)·ctypes(Landlock syscall, §9)·subprocess·pathlib뿐이고 YAML(profile·composition·manifest)은 PyYAML 순수 Python 모드로 충분하다(C 확장 `_yaml`은 선택). #300의 중복 키 거부는 어차피 커스텀 loader hook이다. vendoring(K3)으로 런타임 사본이 인터프리터 하나만 요구하게 되면 launcher가 venv 경로를 pin할 이유가 없어지고, **brew #269/#279가 겪은 "venv·keg 경로가 upgrade로 사라짐" 문제의 뿌리가 없어진다**.
3. **parity 계약의 유지 비용이 0이 된다.** v1 `test_installer_single_source.py`만 60여 테스트가 "JS와 Python이 같은 답"을 고정한다. (A)에서는 그 계약의 **의도**(단일 원천·동일 판정)가 구현 하나로 구성적으로 성립한다(§2.3).
4. **ergonomics는 동등하다.** `uvx --from agent-flow==2.0.0a1 agent-flow install .`는 `npx agent-flow-kit install`과 같은 zero-install이다. uv가 없는 환경은 `python3 -m pip install --user agent-flow`로도 설치되며(deps 0), `pipx`도 동작한다. CI는 §4.7.
5. **공급망이 한 곳**: 버전 정본 하나(`pyproject.toml`; #363·#345의 "두 manifest 버전 일치" 계약이 공허해진다), PyPI 불변 버전, `uv publish` Trusted Publishing(OIDC)과 attestation.
6. **(B)를 택할 유일한 이유였던 JS installer를 v2는 어차피 다시 쓴다**(AGENTS.md "v1 코드를 복사하지 않는다"). 두 언어로 다시 쓰는 것은 E4의 순수 비용이다.

### 2.3 parity 계약의 처분 — 항목별
처분 원칙: (a) 계약 문장 중 "JS와 Python이 같다"는 부분은 **변경(사유: 구현이 하나)** 이고, 남는 부분(단일 원천·래퍼 투명성·거부 조건)은 **유지**; (b) 대체 guard는 "구현이 하나뿐임"(두 번째 파서·resolver·installer 진입점이 저장소에 없음을 `test_*_is_defined_once`로 고정)과 "생성물 == 원천"(OMP extension·host 인덱스·launcher 템플릿이 Python 상수에서 생성됨)으로 쓴다.

| 원장 | v1 문장(요지) | 처분 | 대체 guard(v2 `tests/`) |
|---|---|---|---|
| #4 | 두 Node 진입점은 같은 계약·자산 소비; native skill·규칙 묵시 덮기 금지; `linkOrCopyDir` symlink 밖 쓰기 금지 | 변경(진입점 1) / 유지(덮기 금지·symlink 밖 쓰기 금지) | `test_install.py::test_symlinked_host_skill_root_is_skipped_not_written_through`, `test_install.py::test_install_entry_point_is_defined_once` |
| #16 | `agent-flow-kit run install` alias, `--root` 미유실 | 유지 — `agent-flow run install [--root]`는 install로 동작, `--root` 보존 | `test_install.py::test_run_install_alias_keeps_root_option` |
| #38 | 모든 진입점 같은 route·marker·gate 판정 | 유지(진입점 = 하나의 해석기, §10 제안 K2) | `test_composition.py::test_every_entrypoint_shares_one_interpreter` |
| #80 | 복구 안내는 read-only; Node/Python resolver 같은 iterable | 유지 / 변경(resolver 1) | `test_cli_lifecycle.py::test_drift_refresh_guidance_points_to_read_only_status` |
| #88 | 명령별 쓰기 추측·launcher trust·마커 금지; Node/Python hook projection 동일 | 유지 / 변경(projection 1) | `test_boundary.py::test_pre_block_surface_stays_two_rules`, `test_boundary.py::test_recovery_command_passes_in_every_blocked_state` |
| #103 | hook 무결성 '기록과 다르면 위반', 관측 hook은 PostToolUse만, Python·Node provenance 일치 | 유지 / 변경(provenance 판정기 1) | `test_hooks.py::test_recovery_commands_survive_a_hook_integrity_violation`, `test_hooks.py::test_observation_hook_on_pretooluse_is_detected` |
| #107·#128 | 두 installer 모두 `installed_at` 보존·`updated_at`만 갱신 | 유지(installer 1에서 같은 규칙) | `test_install.py::test_reinstall_keeps_installed_at_and_bumps_updated_at` |
| #108·#101 | JS installer가 skill 본문을 재생성해 두 원천 만들지 않음 | 유지(공허 참) → 단일 원천 guard | `test_skills.py::test_installed_skill_bytes_come_from_the_bundled_source` |
| #137 | 래퍼가 모르는 명령은 stdin과 함께 Python CLI로 전달; help만 실행은 승인 증거 아님 | 변경(Node 래퍼 없음) → launcher가 argv·stdin을 그대로 CLI에 전달 | `test_install.py::test_launcher_forwards_all_argv_and_stdin_to_the_cli`, `test_approval.py::test_help_invocation_is_never_approval_evidence` |
| #138 | QA green은 `--phase all`; Py/Node 동일; JS git env 제거 | 유지(§9 all phase) / 변경(JS 없음) | `test_stop_gate.py::test_partial_gate_phase_never_routes_green` |
| #158 | 두 JS 진입점 공유 resolver 한 벌; `<marker>/worktrees` 컨테이너 설치 금지 | 변경(resolver 1) / 유지 | `test_install.py::test_worktrees_container_is_not_an_install_target`, `test_install.py::test_install_root_resolver_is_defined_once` |
| #166 | JS·Python 같은 SKILL.md metadata, 파서 한 벌, 의존성 표 금지 | 변경(파서 1) / 유지(의존성 표 금지·예산) | `test_skills.py::test_skill_metadata_parser_is_defined_once`, `test_skills.py::test_host_facing_skill_index_is_generated_from_the_python_parser` |
| #176 | 두 진입점이 기록된 kit 자산을 같은 방식으로 동기화 | 유지(진입점 1) | `test_install.py::test_unrecorded_assets_upgrade_once_inside_and_untouched_outside` |
| #195 | matcher·command tool 목록은 host 셸 tool 이름 전부, 정확 일치 alternation, Python/JS parity | 유지 / 변경(목록 원천 1 = Python 상수, OMP TS는 생성) | `test_hooks.py::test_hook_accepts_host_specific_command_tool_names`, `test_hooks.py::test_omp_extension_is_generated_from_the_python_managed_list` |
| #200 | `agent-flow <dir>`은 Node installer 위임, 둘째 flag schema 금지; known subcommand 비가림; HOME·FS root 거부; 대상 안 `node` 거부 | 변경(위임 대상 = 같은 프로세스의 `install`) / 유지(지름길·비가림·HOME 거부) / 일반화(installer는 대상 안의 **어떤** 실행 파일도 실행하지 않음) | `test_cli_lifecycle.py::test_known_subcommand_is_never_shadowed_by_a_directory`, `test_install.py::test_home_and_filesystem_root_are_refused_as_projects`, `test_install.py::test_installer_executes_nothing_inside_the_target` |
| #226 | 두 atomic writer가 권한에 같은 답 | 유지(writer 1) | `test_install.py::test_recovery_snapshot_binds_the_judged_inode_and_lease_needs_a_held_fd` |
| #329 | Node relay·managed launcher·안전성 probe 모두 3.11 미만 건너뜀 | 유지(relay 부분 공허) | `test_install.py::test_python_below_minimum_is_skipped_with_diagnostic` |
| #345·#363 | `package.json`·`package-lock.json`·`pyproject.toml` 버전 일치 | 변경(버전 정본 1) → "버전은 한 곳에만 선언" | `test_release.py::test_release_version_is_declared_exactly_once`(brew stamper는 6단계) |
| #382 | Python·Node 두 router 모두 `blocked` | 유지(router 1) | `test_stop_gate.py::test_unavailable_required_gate_blocks_without_consuming_attempt` |
| #62 | Node routing authority·26줄 wrapper 복원 금지 | 유지(공허 참 — 저장소에 JS 진입점 없음) | `test_install.py::test_install_entry_point_is_defined_once` |
| #269·#279 | brew venv 위치·opt 링크 pin·alias 유지 규칙 | 유지, **6단계**(brew formula는 PyPI wheel 기반으로 재작성, P10). alias 유지 규칙("realpath가 같은 인터프리터일 때만 alias 유지")은 §3.2 인터프리터 pin에 1단계부터 적용 | `test_install.py::test_interpreter_alias_is_kept_only_for_the_same_realpath`(1단계), brew guard(6단계) |

### 2.4 버전·릴리스 정책
- 버전 정본 `pyproject.toml` 하나. 버전 줄 `2.0.0a<n>`(1–4단계) → `2.0.0b<n>`(5단계) → `2.0.0`(6단계 migration 뒤). ledger `schema`와 binding `_BINDING_VERSION`은 별개 정수이며 상승은 메이저에서만(§15).
- 릴리스 = 태그 → CI `uv build` → wheel/sdist 파일 목록 guard(§5.5) → `uv publish --trusted-publishing always`(attestation 포함). 결과 아티팩트는 커밋하지 않는다(§16.1 규약과 동일).
- "Not in this release" 절(§22 차용)을 릴리스 노트에 둔다.

---

## 3. 대상 프로젝트 설치 레이아웃

### 3.1 디렉터리 트리 (leader, git 저장소)
```
<leader>/
  .agent-flow/                         # .git/info/exclude "/.agent-flow/" (#270); tracked .gitignore 불변
    kit.json                           # MANAGED 설치 기록(§3.3). 보호 집합 (a)
    kit-assets.json                    # receipt: install이 쓴 파일+digest(#157·#176·#181). 보호 집합 (a)
    bin/agent-flow                     # launcher(§3.2). MANAGED
    bin/af                             # 같은 바이트의 launcher(G9). MANAGED
    bin/agent-flow-hook                # hook launcher: exec "$python" -I -P -B "$script" "$@" (#177). MANAGED
    runtime/python/agent_flow/…        # kit 런타임 사본(wheel의 agent_flow 패키지 전체: core·install·review·profiles 전체 카탈로그(#147)·compositions·skills·templates·hooks 원본·_vendor). runtime_digest 대상. __pycache__ 없음(-B)
    hooks/                             # MANAGED hook 스크립트(§3.6). digest = managed_hook_digests
    profiles/<id>.yaml                 # 프로젝트 scope 설치 profile(감지 스택 + generic 상시, #147)
    profiles/<id>.local.yaml           # 사용자 소유 override(_schema.yaml 규약). receipt 밖
    skills/<name>/{SKILL.md,manifest.yaml,…}   # bundled skill 사본(profile scope). receipt 대상(사용자 편집 보존 #156)
    local-skills/<name>/               # 사용자 소유(#95·#362). receipt 밖
    templates/_shared/review/*.md      # 리뷰 각도 템플릿. receipt 대상
    project.yaml                       # 사용자 소유 architecture 선택(#233). receipt 밖
    backups/                           # prune·갱신 백업(미러 트리 밖, #157)
    runs/<run_id>/{active,meta.json}   # v1 형식 claim — **런타임 기록 경로**(보호 집합 제외, §7.2)
    skills-read.jsonl, commands-run.jsonl(호환), tripwire stamp cache   # 런타임 기록 경로
  .claude/settings.json                # hooks 블록에 managed 항목 merge(#42). custom 보존
  .claude/skills/agent-flow            # entry skill 링크(또는 복사; host root가 symlink면 건너뜀 #4)
  .codex/hooks.json, .Codex/agents/code-reviewer.md, .agents/skills/agent-flow   # #17·#354; Codex trust 미등록(#44)
  .omp/extensions/agent-flow-hooks.ts, .omp/skills/agent-flow                     # Python MANAGED 목록에서 생성(#195)
  .git/info/exclude                    # "/.agent-flow/" + install이 만든 host 항목(프로젝트가 이미 가린 이름은 중복 기재 안 함, #270)
<git common dir>/agent-flow/           # runtime root(git-private, #27·#19): 사용자 git clean으로 소실되지 않음(G24)
  runs/<run_id>/{ledger.jsonl, secret, checkouts/<seq>/, cache/}   # §5·G22; 0600/0700
  worktrees/<ws>/…                     # v1 형식 checkout manifest·claim(#140·#323)
  gitconfig                            # 제어기 소유 GIT_CONFIG_GLOBAL(G21), kit.json digest
  install.lock                         # install↔run lease(inode 결속, #140·#226)
$AGENT_FLOW_STATE_ROOT | $XDG_STATE_HOME/agent-flow | ~/.local/state/agent-flow/   # 사용자 상태 루트(P5)
  worktrees/<repo-id>/{int-<run>, t-<run>-<task>-<gen>}   # 중앙 ws 루트(#6·#153·#161; 0700, symlink·shared-write 거부)
  provider-home/<run>/…                # reviewer·verify sandbox의 provider state home(G6)
```
- `.agent-flow/`에 v1의 `scripts/hooks/`·`prompts/`·`workflows/`는 없다(`hooks/`로 이름 정리 — 정본 §7.2 표기와 일치; `workflows/` 미생성은 #242 유지; `prompts/`는 v1 runner 전용). 프로젝트 로컬 composition(`.agent-flow/compositions/`, 사용자 소유)은 5단계.
- linked worktree(int·task·adopted)에는 `.agent-flow/`를 만들지 않는다(#15·#27). 받는 것은 host hook 등록(leader 설치본의 절대 경로를 가리킴, #151 `test_managed_checkout_gets_the_host_hook_registrations`) + entry skill 안내 + Codex metadata + machine config carry(#142) + local skill 사본(#362, 3단계)뿐. verify·reviewer 임시 checkout은 **아무것도** 받지 않는다(§7.1·G6).

### 3.2 launcher — 무엇을 pin하는가
세 파일은 install이 템플릿(`agent_flow/launchers/*.tmpl`)에서 생성하는 `/bin/sh` 스크립트다(portable, #177). 생성 규칙:
- **인터프리터**: `python='/abs/realpath/python3.12'` 한 줄 리터럴. `command -v`·`AGENT_FLOW_PYTHON`·`PYTHON`·PATH 참조 없음(#151). 선택 규칙은 §4.1 (3). kit.json `project_launcher_python = {path, realpath, sha256, version, flags}`; `path`는 설치기가 고른 alias(uv-managed Python의 버전 디렉터리, 또는 `/usr/bin/python3.12`), `realpath`는 그 실체. 무결성은 `path`의 바이트 digest와 `realpath` 동일성을 본다(v1 `test_replaced_launcher_interpreter_is_detected`·`test_launcher_interpreter_symlink_target_swap_is_detected`); 권한 비트는 보지 않는다(`test_writable_launcher_interpreter_is_not_a_violation`). **venv의 python을 pin하지 않는다**(K3) — `uv tool` venv는 `uv tool upgrade`가 재생성하고 `uv tool uninstall`이 지운다.
- **flags**: `-I -P -B`. `-I`(user-site·env 무시, 3.11+에서 `-P` 포함)·`-P`(명시, #333)·`-B`(`.agent-flow/runtime/`에 `__pycache__`를 쓰지 않음 — 보호 집합 (a)의 설치본에 v2 프로세스가 쓰지 않는다는 INV-3′을 launcher 자신이 지킨다). 시작 비용은 install 시 `compileall`로 선컴파일한 `__pycache__`로 상쇄할 수 있으나 runtime_digest·tripwire에서 제외해야 하므로 1단계는 선컴파일 없이 측정한다 `[추정: 모듈 수십 개, 수십 ms]`.
- **root**: `${0%/*}/../..`로 계산(#372 — lifecycle 인식은 이 root가 leader일 때만). `sys.path`는 `<root>/.agent-flow/runtime/python` 하나를 맨 앞에 넣고 `-c` 진입(cwd shadow 방지는 `-P`).
- **`af`**: `bin/agent-flow`와 바이트 동일(G9 "같은 내용"). kit.json에 `af_launcher_digest`를 **별도 항목**으로 둔다 — `af`만 삭제·교체돼도 "managed launcher is missing/does not match"가 난다. argv[0] 인식은 host 경계(`_launcher_as_bare`)가 하며 CLI 안에서는 두 이름이 같다.
- **`agent-flow install` 위임(#368)**: launcher로 부른 `install`은 런타임 사본이 아니라 kit.json `kit_origin.path`의 설치기(`<origin python> -I -P -m agent_flow.install`)에 위임한다. origin이 없거나 버전이 설치본보다 낮으면 "`uv tool install agent-flow` 뒤 다시"로 진단하고 아무것도 쓰지 않는다. 그 외 모든 명령·stdin은 런타임 사본의 CLI로 그대로(#137).
- **hook launcher**: `exec "$python" -I -P -B "$script" "$@"`; hook 스크립트는 자기 경로(`parents[1]` = `.agent-flow/`)로 `runtime/python`을 찾는다(v1 `guard-host-worktree.sh` 규약). `PYTHONPATH`·`${flag}` 치환 없음(v1 guard 문장 그대로).
- **권한**: 0755, group/other write 비트 제거(위반 시 "group or world writable").

| pin 대상 | 기록 위치 | 검증 시점 | 변화 시 |
|---|---|---|---|
| launcher 3종 바이트 | `project_launcher_digest`·`af_launcher_digest`·`hook_launcher_digest` | run gate(`start`), 매 `continue`·`status` 관측, hook 자신(`_is_bound_own_abort`) | `blocked(hook_integrity)`, approval_command 없음, 복구 명령 통과 |
| 인터프리터 | `project_launcher_python` + launcher 리터럴 | 동일 | 동일(G4 (ii)의 유일한 integrity 예외) |
| 런타임 사본 | `runtime_digest` = sha256(정렬된 (relpath, sha256) 목록, `__pycache__`·`*.pyc` 제외) | `start`·`continue`(stamp cache #167 규칙: 상한 없음·mtime 복원·device 불일치 불신) | `blocked(hook_integrity)` |
| hook 스크립트·등록 | `managed_hook_digests` + placement + 등록 명령 문자열 정확 일치(#100·#103) | 동일 | 동일 |
| 제어기 gitconfig | `git_config_global_digest` | `start`·`continue` | `blocked(hook_integrity)` |
| kit origin | `kit_origin{kind, path, version, wheel_sha256}` | launcher `install` 위임 시만 | 진단(차단 없음) |
| git·uv 경로 | `toolchain{git{path,version,sha256}, uv{…}\|null}` | `toolchain.observed` fact(§9 캐시 키 입력) | 차단 없음(D7) |
| provider CLI | `providers{claude\|codex\|omp: {path,version,sha256}\|null}` | `evidence.review.provenance`·`cost.call` 기록 | 차단 없음(D7) |

### 3.3 kit.json (schema 2)
```json
{"schema": 2,
 "kit": {"name": "agent-flow", "version": "2.0.0a1", "kit_source_digest": "<64hex>"},
 "kit_origin": {"kind": "uv-tool|pip|wheel|editable", "path": "/home/u/.local/share/uv/tools/agent-flow", "wheel_sha256": "<64hex>|null"},
 "installed_at": "2026-10-27T06:00:00Z", "updated_at": "2026-10-27T06:00:00Z",
 "profile": {"selected": "python", "selected_by": "auto|explicit", "installed": ["generic", "python"]},
 "hooks": {"enabled": true, "hosts": ["claude", "codex", "omp"]},
 "managed_hook_digests": {"guard-host-worktree.sh": "<64hex>", "…": "…"},
 "project_launcher_digest": "<64hex>", "af_launcher_digest": "<64hex>", "hook_launcher_digest": "<64hex>",
 "project_launcher_python": {"path": "/…/python3.12", "realpath": "/…/python3.12", "sha256": "<64hex>", "version": "3.12.3", "flags": ["-I", "-P", "-B"]},
 "runtime_digest": "<64hex>",
 "git_config_global_digest": "<64hex>",
 "toolchain": {"git": {"path": "/usr/bin/git", "version": "2.43.0", "sha256": "<64hex>"}, "uv": {"path": "…", "version": "0.11.32", "sha256": "…"}},
 "providers": {"claude": {"path": "…", "version": "…", "sha256": "…"}, "codex": null, "omp": null},
 "root_context": "opt-in"}
```
- 읽는 쪽: hook integrity(`hooks`·`managed_hook_digests`·launcher 3 digest·`project_launcher_python`·`runtime_digest`·`git_config_global_digest`), `start`의 `bundle.pinned`(profile digest는 §7.1 G8 규칙대로 **원문 바이트**에서 다시 계산하고 kit.json은 선택 입력일 뿐), 제어기 git 호출(`toolchain.git.path`), reviewer launcher(`providers`), launcher `install`(`kit_origin`), `status` stale 경고(`kit.kit_source_digest` vs origin 현재 digest — v1 `warn_if_installed_kit_is_stale`, 차단 없음).
- 쓰는 쪽: install·uninstall만. `installed_at`은 최초 설치(#107·#128), `updated_at`은 마지막 install. 레코드 부재(`hooks` 키 없음)는 "대조할 기록 없음"이지 위반이 아니다(v1 `test_install_without_hooks_record_is_not_verified`); `hooks.enabled=false` 설치본은 run 시작 거부(`test_run_gate_rejects_hooks_disabled_install`).
- v1 kit.json(`schema` 없음, `project_launcher_python.flag` 단수)은 install이 **거부**한다(P8; 6단계 `install --migrate-from-v1`). 구버전 v2 설치본(schema 2 안의 필드 부재)은 "predates …"로 구분해 변조 조사로 보내지 않는다(v1 `test_kit_json_without_launcher_digest_reads_as_an_old_install`).
- 모든 경로는 절대 경로다(kit.json은 checkout 밖 git-private가 아니라 `.agent-flow/` 안이지만 ignore되므로 #14·#131의 "추적 artifact 절대 경로 금지"에 걸리지 않는다). `policy.pinned`에는 digest만 간다(#14·#131·G4).

### 3.4 receipt(`kit-assets.json`)·백업
- `{"version": 1, "files": {"<relpath>": "<sha256>"}}`(v1 형식 유지). receipt 대상 = `RECORDED_KIT_ASSET_TREES`(§5.4)에서 복사된 파일. 손상 receipt → 덮어쓰기 중단 + 보고(#172 `test_a_corrupt_receipt_stops_the_overwrite`).
- 판정: 기록 없음+존재 → `.agent-flow/` 안이면 백업 뒤 1회 갱신, 밖이면 미변경(#176); 기록과 같음 → 갱신; 다름 → 보존 + 1회 알림(#156·#157); kit이 더는 배포하지 않는 기록 자산 → byte-exact 백업이 디스크에 닿은 뒤 prune, git 추적·git 오류·stat 불가·백업 슬롯 소진은 보존+기록(#181·#266·#43·#106). 백업은 `.agent-flow/backups/`(미러 트리 밖, #157).
- 기록과 다른 내용을 기록으로 승격하지 않는다(#100·#157 세탁 금지) — `--force-managed`도 백업 없이 지우지 않는다(#147).

### 3.5 skills·profiles·compositions 배치
- **profiles**: 전체 카탈로그는 `runtime/python/agent_flow/profiles/`(좁히지 않음 — `--profile`/`AGENT_FLOW_PROFILE` override가 살아 있어야 함, #147), 프로젝트 scope 사본은 `.agent-flow/profiles/`(감지 스택 + `generic` 상시), 사용자 override는 `<id>.local.yaml`. 거부 규칙(#300·G15)은 설치본·배포본·`.local.yaml` 전부. `start`는 G8 규칙으로 1회 선택·pin.
- **skills**: 원천은 wheel 안 `agent_flow/skills/<name>/`(§5.3). install은 profile `skills.install` 목록 + 의존 closure를 `.agent-flow/skills/`에 복사하고 host entry를 링크한다(#95·#98·#354·#12 중복 금지). 1단계는 entry skill `agent-flow`와 `core-stage1` composition이 참조하는 skill만(§6). manifest.yaml(§11)은 SKILL.md와 같은 디렉터리, 같은 receipt.
- **compositions**: `agent_flow/compositions/<id>/<ver>.yaml`·`enabled.json`·`eval_status.json`은 런타임 사본 안에만 있다(설치본 validator가 읽는 위치, §10.3). `.agent-flow/compositions/`(사용자 로컬 그래프)는 5단계이고 install이 건드리지 않는다(#242 확장).
- **templates**: `.agent-flow/templates/_shared/review/`(reviewer 각도, #180·#206 artifact 규약).

### 3.6 host hook 등록 (Claude · Codex · OMP)
| hook | 이벤트(Claude 기준) | 역할 | 출처 | 단계 |
|---|---|---|---|---|
| `guard-host-worktree.sh` | PreToolUse(command tool alternation #195) | 사전 차단 2규칙·lifecycle 면제·own-abort; 판정기 예외는 exit 0(#203·§7.2) | v1 계약 재작성 | 1 |
| `guard-protected-branch.sh` | PreToolUse | 보호 브랜치 commit·leader 복귀 형태 차단(#169) | v1 | 1 |
| `bind-host-worktree.py` | PostToolUse | 세션↔checkout binding·continue 안내(#327·#328) | v1 | 1 |
| `worktree-tripwire.py` | PostToolUse | leader 사후 탐지(1단계 worker = bound int ws, G17); `.agent-flow/` 설치본(`bin/`·`hooks/`·`runtime/`·`kit.json`·profiles)은 **감시 범위**, 런타임 기록 경로·`__pycache__`는 제외(v1 `test_tripwire_watches_installed_runtime_code`·`test_tripwire_ignores_generated_bytecode`) | v1 | 1 |
| `spool-command-run.py` | PostToolUse | `<ws>/.agent-flow-scratch/commands.jsonl` append, 항상 exit 0, exit code 부재는 null(#196); `commands-run.jsonl`은 호환 읽기(§9) | 신규(v1 `record-command-run.py` 대체) | 1 |
| `comment-checker.py` | PostToolUse(Write/Edit/MultiEdit/apply_patch) | #39(spool·`.agent-flow-scratch/` 제외) | v1 | 1 |
| `stop-gate.py` | Stop | ledger projection(`status_json`)만 읽어 안내, 시간 상한·부분 출력 폐기(#228·§9) | 신규 | 1 |
| `session-render.py` | SessionStart·PreCompact | `af render --task` → `additionalContext`; attempt token 없으면 빈 출력(§8.3·#232·#344) | 신규 | 1 |
| `record-skill-read.py` | PostToolUse(Read) | skill 읽기 관측(자기신고 탈출구 #181) | v1 | 5 |

- 등록 명령은 `<abs>/.agent-flow/bin/agent-flow-hook <abs>/.agent-flow/hooks/<script> [--host <h>]` — cwd 독립 절대 경로, host별 1회, custom hook 보존(#42), 트레일링 셸 문법 없음(`test_trailing_shell_syntax_on_a_managed_command_is_detected`), `--host`는 recorder 2종에만 정확한 값으로(`test_recorder_host_arguments_preserve_exact_invocation`).
- **placement(MANAGED_HOOK_PLACEMENT)**: Claude `.claude/settings.json`; Codex `.codex/hooks.json`(v1 `JSON_REGISTRATION_FILES` 집합을 그대로 옮기고 **늘리지 않는다** #197 — v1은 `.Codex/hooks.json`도 읽는다 `[추정: 정확한 집합은 v1 `hook_integrity` 상수에서 옮긴다]`); OMP `.omp/extensions/agent-flow-hooks.ts`(Python `MANAGED_HOOK_SCRIPTS`에서 생성, `--no-hooks`면 파일째 없음). 세 host의 pre-block·tripwire·binding·명시 재개는 동일(#295 행렬).
- Codex: `.Codex/agents/code-reviewer.md`(누락·빈 본문은 정상 설치 아님 #17), `.agents/skills/agent-flow`에 `allow_implicit_invocation: false`(#354), broad trust·`trusted_hash`는 제거만 하고 추가하지 않음(#44), 실제 HOME의 Codex 설정 불변.
- OMP: root context 주입 없음, AF 잔여 메시지만 제거(#52·#54·#50), Bash 결과는 명시 성공만 exit 0(#160).
- entry skill: `disable-model-invocation: true`, 세 host에 링크(`.claude/skills`·`.agents/skills`·`.omp/skills`); host skill root가 symlink면 건너뛰고 밖에 쓰지 않음(#4); managed checkout에는 leader entry 안내만(#50 main `.claude/skills` fallback 비가림).
- 1단계 hook 경로 분류: 전부 (i) kit 소유 — `managed_hook_digests` pin + 실행 전 검증. Codex `run-command` bridge의 인증은 G16(3단계).

### 3.7 런타임 상태 위치 · HOME/XDG 판정 · 중앙 worktree 루트
- **runtime root(repo별, git-private)** = `<git common dir>/agent-flow/`. ledger·secret·checkouts·cache·worktree manifest·claim·gitconfig·install.lock. 보호 집합 (b)에 없으므로 제어기가 쓸 수 있고, 사용자 `git clean -fdx`로 지워지지 않는다(G24). 제어기는 common dir을 `git rev-parse --git-common-dir`(§7.2 env)로 얻고 실패하면 leader 안으로 접지 않고 멈춘다(v1 `test_state_root_refuses_to_fall_back_into_the_leader`). 비git 디렉터리 install은 허용하되 run `start`는 거부(§7.1 저장소 거부 조건과 같은 자리) `[추정: v1은 비git에서도 run을 허용했으나 v2 §7.1은 leader = main worktree를 전제]`.
- **사용자 상태 루트** = `AGENT_FLOW_STATE_ROOT`(명시) → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`(P5). 중앙 ws 루트 `worktrees/<repo-id>/`(repo-id는 #140 registration identity, 유도값 금지), provider state home, skill source 캐시. 컨테이너가 symlink·shared-write면 `unsafe parent` 거부(#161), 0700 생성. v1 위치(`$XDG_STATE_HOME/worktrees/`, `~/.agent-flow/worktrees/`, `<repo>.worktrees/`, `.agent-flow/worktrees/`)는 **인식·adopt·정리 대상으로만** 유지하고 새로 만들지 않는다(#6·#153 "former locations are still recognized").
- **HOME 판정(#315·#314·#330)**: install root 탐색은 git common root에서 멈추고, git 밖이면 HOME, HOME 밖이면 시작점에서 멈춘다. HOME은 탐색 후보가 아니며 HOME-only 설치본은 run 거부. HOME env와 passwd 항목이 모두 없으면 `find_install_root → None` + "home directory could not be determined"로 **설치본 확인 전** 정지. v1의 알려진 빈틈을 닫는다: `XDG_STATE_HOME` 부재는 `~/.local/state`로 접되 HOME도 없으면 같은 정지(traceback 금지), `HOME=""`는 "정할 수 없음"과 같게(Node 분기가 사라졌으므로 Python 규칙 하나). HOME이 symlink여도 디렉터리 동일성으로 비교(#330). `~/.agent-flow/kit.json`이 HOME 아래 모든 저장소의 설치본이 되는 경로는 없다(`test_run_gate_rejects_a_home_only_install`).
- **linked worktree 안의 CLI·hook**: leader 설치본만 인정(worktree 안 `kit.json`이 가리지 못함 #314·#330); managed worktree에서 `install`은 rc 2 + 쓰기 0(#15·#27·#29); submodule은 가장 바깥 superproject 기준(#330).

### 3.8 managed worktree 안 install skip (#15·#27·#29)
`agent-flow install`의 대상 판정은 cwd(또는 `--root`)가 (1) git 저장소의 main worktree → 설치, (2) linked worktree(managed 중앙 루트·adopted·int ws·legacy 위치·외부 `git worktree add`) → **rc 2, "install from the leader checkout: <path>"**, 어떤 파일도 쓰지 않음(`test_install_in_managed_worktree_writes_nothing`), (3) `<marker>/worktrees` 컨테이너·HOME·파일시스템 루트·symlink root·비디렉터리 → 거부(#158·#200·#155). (2)의 `run`/`status`/`continue`는 leader 설치본·leader 쪽 runtime root를 쓴다(#19·#27). 활성 run이 있는 leader에서의 install은 §4.5.

### 3.9 git에 커밋되는 것 / ignore되는 것
| 경로 | 커밋 | 근거 |
|---|---|---|
| `.agent-flow/**` | 아니오 — `.git/info/exclude`에 `/.agent-flow/`(루트 고정 패턴 #22). tracked `.gitignore`는 install이 고치지 않는다 | #270·#83 |
| `.agent-flow/profiles/*.local.yaml`·`project.yaml`·`local-skills/` | 사용자 선택. 팀 공유를 원하면 프로젝트가 **자기 `.gitignore`에서 `/.agent-flow/`를 좁히는 것**이 아니라 `.agent-flow/`를 추적하지 않는 전제를 유지해야 한다 — `.agent-flow`를 추적하는 저장소에서는 worker merge가 중간에 실패한다는 v1 관측(원장 #314 보충) | #314 |
| `.claude/settings.json` 등 등록 파일 | **기계 로컬**(절대 경로, #42). install은 자기가 만든 host 항목(`.claude/skills/agent-flow`·`.agents/skills/agent-flow`·`.omp/…`)만 exclude에 올리고, 프로젝트가 이미 가린 이름은 중복 기재하지 않으며(#270 `test_install_adds_no_exclude_entry_a_project_already_carries`), `.agents/skills/` 전체를 가려 팀 skill을 숨기지 않는다(`test_git_install_leaves_team_codex_skills_visible`). 팀 커밋 가능한 등록 형식(`$CLAUDE_PROJECT_DIR` 상대 명령)은 P6 | #42·#270 |
| `AGENTS.md`·`CLAUDE.md` | fresh install 무변경; `--migrate-root-context` 명시 시에만 receipt 소유 블록 정리, 사용자 바이트·import 보존 | #228·#335·#172·#184·#201 |
| `<common>/agent-flow/`·사용자 상태 루트 | git 밖 | #27 |

---

## 4. 수명주기

### 4.1 install 알고리즘 (순서가 계약이다)
1. **인자**: `agent-flow install [--root <dir>] [--profile <id>…] [--hosts claude,codex,omp] [--no-hooks] [--ci] [--force-managed] [--migrate-root-context]`; 지름길 `agent-flow <dir>`·`agent-flow .`(known subcommand가 우선, 없는 경로는 설치로 읽지 않음, #200). `--help`/`-h`는 root 오류보다 먼저 usage만 출력하고 무기록, 모르는 인자·값 없는 옵션은 거부(#187). `--root`는 모든 진입점에서 그 경로 또는 실패(#155).
2. **대상 판정**(§3.8). HOME 판정(§3.7). 비git은 경고와 함께 설치(run은 거부).
3. **인터프리터 선택(#329·G10)**: 후보 순서 = 설치기 자신의 base interpreter(`sys._base_executable` realpath — `uv tool`/venv의 실체) → uv-managed Python(`uv python find`, uv가 (ii)로 pin돼 있을 때, P4) → `PYTHON`·`PYTHON_EXECUTABLE`·`VIRTUAL_ENV`·PATH 후보. 각 후보는 **실제 실행**해 버전을 읽고 3.11 미만은 건너뛴다. 적격 없음 → "Python >=3.11"과 시도 후보를 진단(#329). alias 유지: 호출 alias의 realpath가 같으면 alias를 `path`로, 다르면 보고된 경로(#279). `-I -c "import yaml"`로 vendored YAML import를 검증하고 `flags`를 기록.
4. **lease·활성 run**: `<common>/agent-flow/install.lock`(비git은 `<root>/.agent-flow/install.lock`)에 inode 결속 lease(#140·#226; `AGENT_FLOW_INSTALL_LEASE_FD` 상속은 실제 잠긴 fd만). 활성 run claim(`.agent-flow/runs/*/active` ∨ runtime root의 v1 형식 claim) → `rc≠0 "active run …"`, **프로젝트 쓰기 0**(#216 `test_active_run_blocks_install_before_any_project_write`). 예외 없음(§15·G24). run 생성과 install은 상호배제(`test_install_and_run_creation_are_mutually_exclusive`).
5. **기존 설치본 판정**: v1 kit.json → 거부(P8). 손상 kit.json/receipt → 멈춤·보고(#172·#64). `installed_at` 보존.
6. **계획(dry)**: origin 자산 트리에서 `kit_source_digest` 계산; receipt 대조로 파일별 처분(§3.4); host 등록 파일은 일반 파일만 열고 symlink/FIFO면 거부(#226·#295); host skill root symlink는 건너뜀(#4); profile 스택 감지(#10 Android는 plugin 있는 Gradle만)·`generic` 상시(#147); Android 등 upstream 외부 skill은 vendoring하지 않음(#32·#1468 계열).
7. **쓰기**(원자적 publish = 임시 파일 + rename + fsync, symlink 경유 금지, 소유자 증명 #226·#176): `runtime/` → `hooks/` → `profiles/` → `skills/`·`templates/` → launcher 3종(0755) → host 등록 merge(managed 항목만; Codex broad trust 제거) → OMP extension 생성 → entry skill 링크 → `.git/info/exclude` → `<common>/agent-flow/gitconfig`(G21: `[user] name/email = <kit identity>`, `commit.gpgsign=false`, `core.hooksPath=/dev/null` 등 §7.2 env의 config 형태) → **kit.json 마지막**(모든 digest 계산 후) → receipt. 중단되면 이전 설정이 계속 읽히고(`test_interrupted_publish_keeps_the_previous_config_readable`) 재개가 사용자 변경을 보존한다(`test_recovery_preserves_post_crash_user_changes`).
8. **자기 검증**: `verify_managed_hooks(root)` 위반 0이어야 rc 0. 위반이면 되돌리지 않고(= 세탁 금지) rc≠0 + 위반 목록.
9. **출력**: 설치 root 배너(#158), 변경·보존·백업 목록, stale 여부. root 문서는 손대지 않았음을 명시(#228).
10. **실행하는 외부 프로그램**: 선택된 인터프리터 후보(`--version`·import 검증), pin된 git(`rev-parse`), provider CLI `--version`(등급 (iv) pin), uv(`uv python find`). **대상 디렉터리 안의 파일은 어떤 것도 실행하지 않는다**(#200 `node` 거부의 일반화, #146 `run_npm_install` 미노출).

### 4.2 업그레이드
`uv tool upgrade agent-flow`(또는 `uv tool install agent-flow==<ver>` / `uvx --from agent-flow==<ver> agent-flow install`) → leader에서 `agent-flow install`(또는 `af install` → origin 위임 #368). §4.1 그대로다. 활성 run이 있으면 거부(쓰기 0) — run이 끝나거나 `abort`한 뒤. 진행 중 run은 `bundle.pinned` 사본·설치본 digest 그대로 끝까지 돈다(§15). stale 경고(`status`): kit.json `kit.kit_source_digest` ≠ origin 현재 digest면 "재설치 권고", 차단 없음(v1 `test_install_records_a_kit_source_digest_and_warns_when_stale`). 재설치는 미편집 관리 파일만 갱신(#1·#156), 진행 run의 pin은 교체하지 않는다(#265 `test_upgrade_does_not_replace_in_flight_run_pinned_definition`).

### 4.3 롤백
`uv tool install agent-flow==<old> --force` → `agent-flow install`. 같은 알고리즘(receipt가 "kit이 더는 배포하지 않는 자산"을 백업 뒤 prune). ledger `schema`가 설치본보다 높은 run은 `blocked(schema_ahead)`로 남고 복구 명령은 통과(§5·§15); 낮거나 같은 run은 재개 가능(N-1 하위 호환). `.agent-flow/backups/`에서 사용자가 자산을 되돌릴 수 있지만 install은 백업을 자동 복원하지 않는다(세탁 금지).

### 4.4 제거
`agent-flow uninstall [--root <dir>] [--purge-state]`: (1) 활성 run → 거부. (2) receipt에 기록된 파일만 삭제(사용자 편집본은 보존+보고), launcher 3종·`hooks/`·`runtime/`·kit.json·receipt 삭제, managed hook 등록 항목만 제거(custom 보존 #42), OMP extension·entry 링크·`.git/info/exclude`의 자기 항목 제거, `<common>/agent-flow/gitconfig`·`install.lock` 삭제. (3) `profiles/*.local.yaml`·`project.yaml`·`local-skills/`·`backups/`는 보존(디렉터리가 비면 `.agent-flow/`도 지움). (4) runtime root(`runs/` ledger·archive)·중앙 ws는 `--purge-state`에서만, 그것도 활성 run·미머지 ws가 없을 때만(§7.5 정리 계약, `--force` 없음). 전역 도구 제거는 `uv tool uninstall agent-flow`(설치본과 무관).

### 4.5 활성 run 중 차단 (§15·G24)
install·uninstall·`--migrate-root-context`·provider 재pin은 모두 "설치 등급" 쓰기이며 활성 run이 있으면 쓰기 0으로 거부한다. 설치본·claim이 소실된 run(`blocked(hook_integrity|claim_missing)`)도 예외가 아니다 — 출구는 `abort`(ledger archive·int ws·run ref 보존) → 재설치 → `start --reuse-existing-worktree`(#116). lifecycle 명령(`status`/`continue`/`run`/`start`)은 installer repair·root migration을 **실행하지 않는다**(#200·#215).

### 4.6 다중 프로젝트·다중 kit 버전 공존
- 프로젝트마다 `.agent-flow/runtime/` 사본과 kit.json이 있으므로 같은 머신에서 프로젝트별로 다른 kit 버전이 동시에 돈다(I1). 전역 도구는 설치 시점에만 쓰이고 그 버전은 설치본과 무관하다.
- 전역 도구는 `uv tool`이 이름당 하나다. 특정 버전으로 설치하려면 `uvx --from agent-flow==<ver> agent-flow install`(일회성 환경, 캐시됨)을 쓴다. `kit_origin.kind=uvx`면 launcher `install` 위임은 불가능(origin이 캐시) → 진단으로 `uvx` 재실행을 안내.
- 같은 프로젝트에 v1 kit과 v2 kit은 공존하지 않는다(`.agent-flow/`·kit.json 하나). §20 "제품에서는 v1 runner와 병행"은 **프로젝트 단위 선택**으로 읽는다(P8).
- 사용자 상태 루트의 `worktrees/<repo-id>/`는 repo identity로 분리돼 같은 이름의 clone이 섞이지 않는다(v1 `test_repository_ids_separate_clones_with_the_same_directory_name`).

### 4.7 CI에서의 설치 — `uvx` pin과 4등급
```yaml
- uses: actions/checkout@v4
  with: {fetch-depth: 0}                      # shallow는 start가 거부(§7.1·§16)
- run: uvx --from agent-flow==2.0.0a1 agent-flow install --root . --ci --hosts claude
- run: |
    agent-flow start --composition core-stage1 --no-approval --budget "$AF_RUN_BUDGET_USD" \
    && agent-flow run-tasks --until-idle && agent-flow verify-done      # §16: 0=done 2=blocked 1=error
- run: agent-flow export --run "$RUN_ID"      # 아티팩트
```
- `--ci`: TTY·host env 없는 principal 전제를 기록(`--no-approval`의 허용 조건 §6), host 등록은 worker host만, root 문서 무변경, 배너 대신 기계 출력. `start` 뒤 checkout 무변경 전제(D13)이므로 install은 `start` 전에만.
- **pin 방식과 4등급의 관계**: `uvx`가 받는 wheel은 **설치기**이지 gate·hook 경로의 실행 파일이 아니다. gate·hook 경로에 있는 것은 (i) 런타임 사본·launcher·hook(kit.json sha256, 실행 전 검증)과 (ii) 인터프리터·git(경로 pin)뿐이다. 따라서 `uvx` 단계의 요구는 "같은 바이트의 설치기"이고 이는 (a) PyPI 불변 `==` 버전 + (b) install이 origin wheel의 `RECORD`에서 계산한 `kit_origin.wheel_sha256`·`kit.kit_source_digest`를 kit.json에 기록하고 `af export`가 그것을 아티팩트에 싣는 것으로 1단계를 만족한다. 강화 모드(P7): 저장소에 `agent-flow.lock.txt`(`agent-flow==<ver> --hash=sha256:…`)를 두고 `uv venv .af-tool && uv pip install --require-hashes -r agent-flow.lock.txt && .af-tool/bin/agent-flow install …`; PyPI attestation 검증은 6단계.
- CI runner의 Python(`/opt/hostedtoolcache/...`, world-writable)은 등급 (ii) 그대로 — 권한 비트는 위반이 아니다(v1 실측 주석).
- harness arm(§5·§17): `--state-root`로 project 내 `.agent-flow/runs/` 매핑은 harness 전용 옵션이며 제품 install에는 없다(일회용 checkout, 사용자 없음).

---

## 5. kit 소스 저장소 레이아웃 (1단계 scaffold)

### 5.1 `pyproject.toml`
```toml
[project]
name = "agent-flow"                 # P1: PyPI 가용성 확인 후 확정(대안 agentflow)
version = "2.0.0a0"
requires-python = ">=3.11"
dependencies = []                   # 런타임 deps 0. YAML은 agent_flow/_vendor/yaml
license = "MIT"
[project.scripts]
agent-flow = "agent_flow.cli:main"  # `af`는 전역 script로 두지 않는다(P2)
[build-system]
requires = ["uv_build>=0.11,<0.12"]   # [추정: uv_build의 include/exclude 키 이름]
build-backend = "uv_build"
[tool.uv.build-backend]
module-root = "src"
# sdist/wheel 제외: references/ docs/ maintainer/ tests/ tools/ evals/ (§5.3). 패키지 데이터(yaml·md·sh·tmpl)는 포함
[dependency-groups]
dev = ["pytest", "hypothesis", "ruff", "mypy", "packaging"]   # uv.lock에 고정(개발 전용)
[tool.pytest.ini_options]
addopts = "-q"                      # 강제 병렬 기본값 없음(#85)
```
- backend 대안: `hatchling`(`force-include`로 패키지 밖 트리를 넣을 수 있음). 추천은 `uv_build`(의존 0·빠름)이되 패키지 밖 자산을 넣을 필요가 없도록 **모든 배포 자산을 패키지 안에 둔다**(§5.3). backend 확정은 scaffold PR에서 `uv build` 산출물 목록 guard로 검증.

### 5.2 `src/agent_flow/` 하위 패키지
```
src/agent_flow/
  __init__.py  __main__.py  cli.py            # argv[0] {agent-flow, af} 열거, known subcommand 집합(#200), _LIFECYCLE_COMMANDS 4(§6), _foreign_checkout_target
  core/
    ledger.py        # append(record, expected_prev_hash) CAS, hash chain, O_NOFOLLOW/O_EXCL/fsync/0600(§5)
    decision.py      # next(ledger_bytes, policy) 순수 함수(INV-1·2), blocked enum(§6)
    policy.py  render.py  projection.py       # status_json v1 바이트 호환(§5)
    runtime_root.py  # find_install_root(#315·#330), runtime root(<common>/agent-flow), state root(P5), managed_worktrees_root
    kit_digest.py    # KIT_SOURCE_DIGEST_ROOTS, RECORDED_KIT_ASSET_TREES, runtime_digest
    hook_integrity.py# MANAGED_HOOK_SCRIPTS·OBSERVATIONAL_HOOK_SCRIPTS·MANAGED_HOOK_PLACEMENT·launcher 상수, verify/assert(#100·#103)
    host_write_boundary.py   # 2규칙·lifecycle 면제·_launcher_as_bare·_is_bound_own_abort(#87·#165·#371·#372)
    worktree_isolation.py    # tripwire snapshot·leader drift 3축(§7.2), stamp cache(#167)
    worktrees.py     # create(base_oid 신설)·adopt·list·remove·cleanup 계약(§7.1·§7.5)
    git_env.py       # §7.2 제어기 git env 한 곳
    evidence/ {verify.py, test_first.py, spec.py, review.py, tree.py, integrity.py}
    sandbox/ {landlock.py (ctypes 444–446 + prctl), seatbelt.py, probe.py}
    spool.py  cost.py  export.py  fsck.py
  install/
    __init__.py      # `python -m agent_flow.install` 진입(launcher 위임 대상 #368)
    installer.py     # §4.1 순서
    target.py        # 대상 판정(§3.8), HOME·root·symlink 거부
    python_select.py # #329·#279
    lease.py         # inode 결속 lease(#140·#226)
    assets.py        # receipt·prune·backup(#106·#156·#157·#176·#181·#266·#43)
    atomic.py        # publish-by-rename, owner proof(#226)
    launcher.py      # 템플릿 렌더·digest
    hosts/ {claude.py, codex.py, omp.py}   # 등록 merge·trust 제거(#44)·OMP TS 생성(#195)
    root_context.py  # --migrate-root-context(#172·#184·#228)
    uninstall.py
  review/ {launcher.py, pool.py, provenance.py}   # multi_review 계약(§9·#216·#406)
  hooks/           # 배포되는 hook 스크립트 원본(§3.6). 패키지 데이터
  launchers/ {agent-flow.sh.tmpl, agent-flow-hook.sh.tmpl, omp-extension.ts.tmpl}
  profiles/ {_schema.yaml, generic.yaml, python.yaml, …}   # test_paths[]·test_config_paths[] 신설(D11)
  compositions/ {core-stage1/1.yaml, enabled.json, eval_status.json}   # 1단계는 core-stage1만(§10 제안 K9)
  skills/ {agent-flow/SKILL.md, <name>/{SKILL.md,manifest.yaml}, UPSTREAM.md}
  templates/_shared/review/*.md
  pricing.json     # §16.2 가격표(digest pin)
  _vendor/ {yaml/ (PyYAML 순수 Python, LICENSE, VENDOR.md에 upstream sha256)}
```
- `hooks/`·`skills/`·`templates/`·`profiles/`·`compositions/`를 **패키지 안**에 둔다(v1은 저장소 루트 `skills/`·`templates/`·`scripts/hooks/`를 `package.json.files`로 실었다). 이유: wheel이 곧 kit origin이고, `importlib.resources`로 install이 읽으며, `KIT_SOURCE_DIGEST_ROOTS`와 wheel 파일 목록이 1:1이 된다(#377 "sdist로 만든 wheel에도 진입 스킬이 들어가야" 일반화). 사람이 편집하는 위치가 `src/agent_flow/skills/`로 바뀌는 것 외에 단일 원천 계약(#108·#101)은 그대로다.

### 5.3 배포 자산 트리 / 배포 제외 트리
| 트리 | wheel | sdist | 비고 |
|---|---|---|---|
| `src/agent_flow/**`(위 전부, `__pycache__` 제외) | 포함 | 포함 | = kit origin |
| `pyproject.toml`·`README.md`·`LICENSE` | 메타 | 포함 | |
| `tests/` | 제외 | 제외(P: 배포판 빌더용 sdist 포함은 결정 필요 없음 — 제외) | guard는 저장소에서 돈다 |
| `references/`(v1 스냅샷) | **제외** | **제외** | 읽기 전용 스냅샷(AGENTS.md); #339와 같은 성질 |
| `docs/`·`maintainer/` | 제외 | 제외 | #230·#317·#339 |
| `tools/`(harness, skill-noop)·`evals/` | 제외 | 제외 | v1 AGENTS.md Gotcha: `scripts/` 안의 harness가 모든 설치본에 들어가고 digest root를 매번 고쳐 stale 경고를 냈던 사고 |
| `.github/`·`.agent-flow/`·`.claude/` 등 | 제외 | 제외 | #83(install이 다시 쓰는 관리 파일은 kit 저장소 미추적 — v2 `.gitignore`에 이미 `.agent-flow/ .claude/ .codex/ .Codex/ .omp/`) |

### 5.4 `KIT_SOURCE_DIGEST_ROOTS` / `RECORDED_KIT_ASSET_TREES` / `runtime_digest`
- `KIT_SOURCE_DIGEST_ROOTS = ("agent_flow",)` 하위 전체를 하나의 root로 하되 **열거 guard**는 하위 트리를 적는다: `core install review hooks launchers profiles compositions skills templates _vendor cli.py __init__.py __main__.py pricing.json`. `kit_source_digest` = sha256(정렬된 `(relpath, sha256(bytes))` 줄). `__pycache__`·`*.pyc`·`.DS_Store` 제외. wheel에서는 `RECORD`와 교차 검증(둘이 다르면 install 거부 — origin 변조).
- `RECORDED_KIT_ASSET_TREES = ("hooks", "profiles", "skills", "templates")` + launcher 3종 → receipt 대상. `runtime/`는 receipt가 아니라 `runtime_digest` 하나로(파일 수백 개를 receipt에 넣지 않음; 사용자 편집 보존 대상도 아님 — 런타임을 고친 설치본은 위반).
- guard: `test_package.py::test_wheel_file_list_equals_digest_roots`(wheel ⊆ roots ∧ roots ⊆ wheel), `test_package.py::test_wheel_and_sdist_exclude_references_docs_maintainer_tests_tools`(#339), `test_package.py::test_harness_tree_is_outside_every_digest_root`, `test_install.py::test_kit_source_digest_matches_wheel_record`.

### 5.5 CI 잡 (kit 저장소)
| job | 내용 | required |
|---|---|---|
| `python-minimum` | Python 3.11, 전체 pytest + CLI `--help`·`status`·`install` smoke | 예(#329) |
| `tests-3.12`, `tests-3.13` | 동일 | 예 |
| `package` | `uv build` → wheel/sdist 파일 목록 guard(§5.4) → `uvx --from dist/*.whl agent-flow install --root <tmp git repo>` → `af status` rc 0, kit.json `kit_source_digest == RECORD 기반 digest`, `verify_managed_hooks` 위반 0 | 예 |
| `landlock` | ubuntu-24.04에서 ABI probe + fixture reviewer done 경로(§20) | 예(§16.1) |
| `inv-property` | INV-1~6 property(100 replay) | 예 |
| `release`(태그) | build → `uv publish --trusted-publishing always` | 수동 승인 환경 |

---

## 6. 1단계 최소 범위

| 기능 | 1단계 | 미루는 단계·사유 |
|---|---|---|
| `agent-flow install`(§4.1 1–10 전부) · `uninstall`(상태 보존 기본) · `agent-flow <dir>` 지름길 · `--help` 무기록 | **포함** | — (재설치·receipt·prune·백업·lease는 첫 업그레이드부터 필요) |
| launcher 3종 + kit.json schema 2 + runtime 사본 + runtime_digest + hook integrity(부재·교체·권한·interpreter·runtime 부재) | **포함** | — (§20 `af` launcher 파일) |
| host 등록: Claude(필수)·Codex·OMP 등록 파일·extension 생성·entry skill 링크·exclude | **포함** | Codex `run-command` bridge 인증 → 3단계(G16) |
| hook 8종(§3.6 단계 1) | **포함** | `record-skill-read` → 5단계 |
| profiles 전체 카탈로그 + scope 사본 + `.local.yaml` + 거부 규칙 + `test_paths` 신설 | **포함** | — |
| skills: entry `agent-flow` + `core-stage1` 참조 skill + manifest | **포함(최소)** | profile `skills.install` 전체·외부 skill 라우팅·`skills sync` → 5단계 |
| compositions: 런타임 내장 `core-stage1`·`enabled.json`·`eval_status.json` | **포함(내장만)** | registry·사용자 로컬 그래프 → 5단계 |
| `<common>/agent-flow/gitconfig` 생성 + digest | **포함** | — (G21 1단계) |
| provider CLI 경로 pin(iv)·toolchain pin(ii) | **포함** | — (G4 1단계) |
| stale 경고 · `--ci` · `kit_origin.wheel_sha256` 기록 | **포함** | hash-required 문서·attestation 검증 → 6단계 |
| Homebrew formula · Claude plugin pack · v1→v2 migration(`--migrate-from-v1`) · push-watch | 제외 | 6단계(#269·#279·#228 plugin·P8·§7.4) |
| local skill 사본·machine config carry를 task ws에 | 제외(int ws는 §7.1대로 carry) | 3단계(#362·#142 task ws) |
| `AGENT_FLOW_STATE_ROOT`·XDG 상태 루트·중앙 ws 루트·legacy 위치 인식 | **포함** | — (int ws가 1단계에 생김, G17) |

---

## 7. 대안 기각 사유
- **(B) npm + Python 유지**: JS installer를 v2가 다시 써야 하고(v1 코드 복사 금지), parity 계약 16건의 유지 비용이 영구적이며, Node가 등급 (ii)에 추가돼 kit.json·stale 판정·hook launcher 경로가 늘어난다. v1이 npm을 택한 세 이유(§2.1 표) 중 남는 것이 없다.
- **(C) 단일 바이너리(PyInstaller/Nuitka)**: hook·판정기는 host가 셸로 실행하므로 Python이 어차피 필요하고, OS×arch digest·notarization·시작 시간 비용이 추가되며, 정본이 전제하는 `runtime/` 트리(tripwire 감시·`python -P`·#333)의 의미가 바뀐다. zipapp(`runtime/agent_flow.pyz`)은 채널이 아니라 **런타임 사본의 포장 형식**이며 6단계 이후 최적화 후보로만 남긴다.
- **전역 `uv tool` venv를 launcher가 직접 exec**(복사 없음): #164 위반(사용자 전역 공유 runtime 재중앙화), `uv tool upgrade` 한 번으로 모든 프로젝트의 활성 run이 `blocked(hook_integrity)`(= brew #269 재현), 프로젝트별 버전 공존 불가(I1).
- **launcher가 venv python을 pin**: venv 재생성·삭제가 interpreter 교체로 잡혀 run이 죽는다(#269·#279가 겪은 문제). vendoring(K3)으로 제거.
- **런타임 digest를 `bundle.pinned` drift 축에**: 리뷰 D11이 기각한 안("업그레이드마다 전 run blocked"). 여기서는 drift가 아니라 hook integrity(위반 = 변조)이며 install 차단이 정상 변경을 막는다.
- **kit.json을 runtime root(checkout 밖)에**: hook이 자기 경로에서 설치본을 찾는 규약(`parents[1]`)과 #314의 "checkout `.agent-flow` 거부 / leader `.agent-flow` 허용" 경계, G24의 복구 절차가 전부 leader `.agent-flow/`를 전제한다. 설치본이 지워지는 비용은 G24로 이미 처분됐다.
- **host 등록을 `settings.local.json`로 옮기거나 상대 명령으로**: #42 cwd 독립 + hook integrity의 정확 일치 + 세 host 동형(#295)을 깨거나 host별 분기를 만든다. P6으로 보류.
- **전역 `af` console script**: `af`가 다른 도구(`af` CLI들)와 충돌하고, 프로젝트 밖의 bare `af`가 lifecycle 면제 이름이 된다. `af`는 프로젝트 launcher로만 두고 entry skill의 PATH 선행으로 노출한다(v1 SKILL.md 규약).
- **install 시 `uv sync`/`npm install` 등 프로젝트 setup 실행**: #146(`run_npm_install` 미노출)·#200(`node` 거부). 프로젝트 도구는 verify checkout에서 대상 sha로부터 만든다(G4 (iii)).

---

## 8. 공격면

| 공격 | 1단계 방어 | 잔여·단계 |
|---|---|---|
| launcher 위조(`.agent-flow/bin/af`를 worker가 덮어씀) | R1 리터럴(인수·리다이렉션 자리의 launcher 경로 차단, #372 `test_launcher_paths_outside_the_command_name_stay_protected`); 동적 경로 쓰기는 leader tripwire(설치본 감시 범위, `test_tripwire_watches_installed_runtime_code`) + 매 `continue`·`status`의 integrity 대조(`project_launcher_digest`·`af_launcher_digest`); own-abort는 설치 기록과 같은 바이트·인터프리터일 때만(#371) | 1단계 worker는 OS 강제 없음(D15) — 탐지 뒤 `blocked(hook_integrity)`. 3단계 sandbox는 leader `.agent-flow/` 쓰기 자체를 거부(#314) |
| 런타임 사본 변조(`runtime/python/agent_flow/*.py`) | `runtime_digest` 대조(`start`·`continue`), tripwire 감시, launcher `-I -P -B`(PYTHONPATH·cwd shadow·user-site 차단, v1 `argparse.py` 실측) | 비용 측정 `[추정: 수백 파일 sha256 < 100ms, stamp cache로 상수화]`(P9) |
| PATH 하이재킹(worker가 `af`·`agent-flow`·`python3`를 PATH 앞에 심음) | launcher는 PATH를 보지 않음(#151·#177); bare 이름은 own-abort 특권 없음(#371); entry skill은 `.agent-flow/bin`을 PATH **앞**에 두되 그것도 설치본 경로(v1 SKILL.md) | bare `af`/`agent-flow`가 lifecycle 4동사 면제를 받는 것은 §6에서 수용한 위험 |
| 인터프리터 교체(`apt upgrade python3`·`uv python uninstall`) | `project_launcher_python` digest·realpath 대조 → `blocked(hook_integrity)`; 복구 통과; 승인 불가 | 정상 업그레이드도 run을 죽인다(D7이 수용). P4(uv-managed Python 기본)로 빈도 축소 |
| 전역 도구(kit origin) 변조 | 설치 시 `RECORD` ⊕ 실제 바이트 digest 교차 검증, `kit_origin.wheel_sha256` 기록; origin은 실행 표면이 아님(K2) | PyPI 측 공급망은 attestation(6단계) |
| HOME 오판(HOME 없음·`HOME=""`·symlink HOME·HOME-only 설치·`~/.agent-flow/kit.json`) | #315·#314·#330 규칙(§3.7), Node 분기 제거로 규칙 하나, XDG 부재 traceback 폐기 | — |
| worktree 안 `kit.json` 심기 | leader 설치본만 인정(`test_worktree_local_kit_json_does_not_shadow_the_leader_install`) | — |
| host 등록 파일 변조(hook 삭제·unapproved hook 추가·interpreter 교체) | #100·#102·#103 guard 전부(등록 1줄 삭제·파일 삭제·관리 디렉터리 스크립트 심기·trailing 문법·`python3` 치환), 자동 복구 없음 | hooks 비활성 설치본은 run 거부 |
| symlink 경유 쓰기(`.agent-flow`·host skill root·등록 파일) | 일반 파일만·O_NOFOLLOW·소유자 증명(#176·#226·#4·#155 `test_install_root_pointing_at_the_marker_dir_is_blocked`) | — |
| Codex trust 확대 | 추가 금지·제거만(#44) | — |
| install 대상 안의 실행 파일 실행 | installer는 대상 안 파일을 실행하지 않음(§4.1 (10)) | provider CLI `--version`은 PATH 실행이지만 install 시점(사용자 행위, run 밖) |
| 상태 루트 탈취(symlink·shared-write 컨테이너) | `unsafe parent` 거부·0700(#161) | — |
| `.agent-flow/`를 추적하는 저장소 | install이 경고(원장 #314 보충 관측: worker merge 실패) | 거부 여부는 미정 — 1단계는 경고 |

---

## 9. 결정 필요 항목

| # | 항목 | 추천 | 대안 |
|---|---|---|---|
| P1 | PyPI 배포 이름·버전 줄 | `agent-flow`(가용하면) `2.0.0a<n>`; v1은 PyPI에 없고 npm `agent-flow-kit`·brew만 `[추정]` | `agentflow`·`agent-flow-kit` |
| P2 | 전역 `af` console script | **두지 않음**(`af`는 프로젝트 launcher만) | `af`도 전역(이름 충돌·bare 면제 확대 수용) |
| P3 | 런타임 deps 0 + PyYAML vendoring | **채택**(`_vendor/yaml`, upstream sha 기록) | 최소 YAML 서브셋 자체 구현(중복 키 거부가 더 쉬움, 외부 skill YAML 호환 위험) / venv python pin(기각 §7) |
| P4 | 기본 인터프리터 | uv가 있으면 **uv-managed Python 우선**(버전 디렉터리 불변 `[추정]`, `apt upgrade` 무관), 없으면 설치기 base interpreter | 항상 시스템 python |
| P5 | 사용자 상태 루트 해석 | `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `~/.local/state/agent-flow`; v1 위치는 인식·adopt·정리만 | v1 그대로(`$XDG_STATE_HOME` 직접·`~/.agent-flow`) — 정본 §3 `~/.agent-flow/state/<repo_id>/` 문구와 §5 "하드코딩 금지"의 불일치를 어느 쪽으로든 정정해야 함 |
| P6 | host 등록 파일의 팀 커밋 가능성 | 1단계는 v1대로 **기계 로컬**(절대 경로, `.claude/settings.json`) | `$CLAUDE_PROJECT_DIR` 상대 명령·`settings.local.json`(Codex·OMP 동형 필요, #42·#295 재판정) |
| P7 | CI kit 공급망 모드 | 1단계 `==` pin + digest 기록; `--require-hashes` 모드 문서 | attestation 검증 자동화(6단계) |
| P8 | v1 설치본과의 관계 | v2 install은 v1 kit.json **거부**; `--migrate-from-v1`은 6단계; "병행"은 프로젝트 단위 | 같은 프로젝트 공존(둘째 `.agent-flow` 필요 — 기각 권고) |
| P9 | `runtime_digest` 대조 시점 | `start` + 매 `continue`(stamp cache) | `start`만(활성 run 중 변조 탐지를 tripwire에만 의존) |
| P10 | Homebrew 채널 | 6단계, PyPI wheel 기반 Python formula; opt 링크 pin 규칙(#269·#279) 이관 | 채널 폐지 |
| P11 | Claude plugin marketplace | 보류; 둔다면 "설치 안내만, 자동 등록 없음"(#228) | — |
| P12 | 비git 디렉터리 install | 허용(경고) + run 거부 | install도 거부 |

---

## 10. 정본 반영 시 바뀌는 절(채택 시)
§3 개념 모델 Repository 행(상태 루트 문구 → runtime root `<common>/agent-flow/` + 사용자 상태 루트 P5) · §6(`af` 문단에 launcher 생성 규칙·`-I -P -B`·`install` 위임 한 줄; 새 동사 `install`·`uninstall`은 lifecycle 면제 밖·설치 등급) · §7.2 보호 집합 (a) 설치본 목록을 §3.1 트리 이름(`hooks/`)과 일치 · §10.3(`KIT_SOURCE_DIGEST_ROOTS` 정의를 §5.4로) · §11(skills 원천 위치 `src/agent_flow/skills/`) · §13(kit.json schema 2가 4등급 pin 기록의 단일 위치; `runtime_digest`·`git_config_global_digest`) · §15(채널·업그레이드·롤백·제거 절차 §4, 버전 줄 §2.4) · §16(CI 설치 1줄·`--ci`·공급망 §4.7) · §16.1(Node 불필요 명시) · §18.2에 G25 "배포 채널·설치 레이아웃" 행(해결) · §20 1단계 산출물에 §6 표 · §21에 `[추정]` 4건(uv env 이름·uv Python 불변성·`$CLAUDE_PROJECT_DIR`·digest 비용) · AGENTS.md 환경 절에 "배포는 PyPI 단일, 런타임 deps 0, Node 비필수" 1줄.

---

## 11. 회귀 원장 처분표 (이 제안이 건드리는 항목)

`#N — 유지|변경(사유)`. "유지"는 v2 `tests/`에 같은 의미의 black-box guard를 먼저 쓴다(§18·§23 정정). 변경은 대응표 비고에 사유를 적는다.

| 원장 | 처분 | 근거 |
|---|---|---|
| #4 | 변경(진입점 1) / 유지(묵시 덮기·symlink 밖 쓰기 금지) | §2.3 |
| #10·#11·#12·#17·#22·#24·#32·#43·#64·#69·#71·#83·#95·#98·#101·#106·#107·#108·#147·#155·#156·#157·#168·#172·#175·#176·#181·#184·#187·#189·#201·#228·#231·#233·#242·#265·#266·#335·#342·#390 | 유지 | installer 영역 그대로(§3.4·§3.5·§4.1) |
| #15·#19·#27·#29·#116 | 유지 | §3.7·§3.8 |
| #16 | 유지 | `run install` alias |
| #38 | 유지 | 해석기 하나 |
| #39·#42·#44·#50·#52(superseded)·#54·#81·#100·#102·#103·#146·#160·#169·#177·#195·#197·#203·#215·#270·#295·#318·#319·#327·#328 | 유지 | §3.6 hook 집합·등록·integrity |
| #62 | 유지(공허 참) | JS 진입점 없음 |
| #80·#88 | 유지 / 변경(Node projection·resolver 없음) | §2.3 |
| #85 | 유지 | pytest 기본 비병렬 |
| #87·#89·#165·#222·#371·#372·#373 | 유지 | launcher = bare, own-abort, 2규칙·4동사 불변 |
| #112·#122·#123·#124·#128·#140·#226 | 유지 | lease·atomic·installed_at |
| #137 | 변경(Node 래퍼 없음 → launcher 투명 전달) | §2.3 |
| #138 | 유지(all phase) / 변경(JS 없음) | §2.3 |
| #151 | 유지 | launcher env 무관·교체 탐지 |
| #158 | 변경(resolver 1) / 유지(컨테이너 설치 금지) | §2.3 |
| #164 | 유지 — 이 제안의 K2·K3이 이 계약의 실현 | §2.2 |
| #166 | 변경(파서 1) / 유지(의존성 표 금지·예산) | §2.3 |
| #200 | 변경(Node 위임 → 같은 프로세스) / 유지(지름길·비가림·HOME 거부) / 일반화(대상 안 실행 금지) | §2.3·§4.1 (10) |
| #216 | 유지 | 활성 run 중 install 쓰기 0 |
| #218 | 유지 | install이 legacy 빈 worktrees·memory 디렉터리를 선생성하지 않음 |
| #230·#317·#339 | 유지 | 배포 제외 트리(§5.3), v2 `references/` 동일 |
| #269·#279 | 유지(6단계) / alias 유지 규칙은 1단계 적용 | §2.3·P10 |
| #286·#377 | 변경(r2 G4 그대로) / #377의 "wheel에 진입 스킬 포함"은 유지·일반화 | §5.4 |
| #300 | 유지 | profile 거부 규칙 |
| #314·#315·#330 | 유지 + 알려진 빈틈 해소(XDG 부재·`HOME=""`) | §3.7 |
| #329 | 유지(relay 부분 공허) | §4.1 (3) |
| #333 | 유지(`-I -P` 명시) | §3.2 |
| #345·#363 | 변경(버전 정본 1곳) | §2.4 |
| #354 | 유지 | Codex 암묵 카탈로그 제외 |
| #362 | 유지(3단계) | task ws local skill 사본 |
| #368 | 유지(kit origin 위임·digest·Python pin·갱신은 run 종료 후) | §3.2 |
| #382 | 유지(router 1) | §2.3 |
| #406 F1 | 유지 | sandbox 없음 → review_unavailable·start 배너(설치와 무관) |
