# 구현 언어·배포 채널·설치 레이아웃 결정 제안 — Rust 단일 바이너리 · npm wrapper + GitHub Releases · repo-local 설치본 · launcher pin (§6·§9·§10.4·§10.6·§11·§13·§15·§16·§20 보강)

상태: **r0, 적대적 리뷰 전**. 정본(`docs/design/agent-flow-v2-design.md` **v2.4**)과 `AGENTS.md`는 수정하지 않는다(초안은 v2.3 기준으로 썼고 작성 중 v2.4(§10 전면 개정)가 merge됐다 — 정본 § 번호는 v2.4로 재대조했으며 registry·`enabled.json`·`eval_status.json`은 §10.4·§10.6, 1단계 내장 그래프는 §10.3이다). 적대적 리뷰 2건 뒤 반영 여부를 정한다.
입력: 정본 §1(원칙 7)·§3·§5·§6·§7.1·§7.2·§7.3·§8.2·§9·§10.3·§10.4·§10.6·§11·§13·§14.1·§15·§16·§17·§20·§21, `AGENTS.md`, r2(`stage1-gaps-recommendation.md`; G4 4등급·G6 Landlock A′·G9 `af`·G10 Python 하한·G21 제어기 gitconfig·G22 임시 checkout·G24 설치본 소실·D2·D7·D15·D19), 대응표 `docs/regression-ledger/v2-mapping.md`의 installer(27)·installer-host(3)·installer/*(3)·hooks-host(28)·설치 관련 worktree 행(#15·#19·#27·#29·#116·#140·#226·#315), 원장 `references/v1@b421c977/regression-ledger/ledger.md`의 installer(35)·hooks-host(15)·"루트 컨텍스트·설치·host 전달 계보"·managed launcher 항목(#368·#371·#372), v1 `AGENTS.md`, v1 guard 원문(`tests/test_hook_integrity.py:120-230,440-610,700-830`·`test_cli.py:2099-2260,4805-4860`·`test_host_write_boundary.py:2558-2720`·`test_cli_install_shorthand.py`·`test_custom_skill_install.py:982-1025,4598-4660`·`test_worktree_layout.py:60-110,310-345`·`test_worktree_isolation.py:2487-2560`·`test_python_compatibility.py`·`test_brew_formula.py`), v1 `hooks/*`·`skills/agent-flow/SKILL.md`·`profiles/_schema.yaml`(전부 읽기 전용, 실행·import 없음). `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**전제 정정(코디네이터 지시)**: (1) v1 코드는 재사용하지 않고 새로 만든다 — AGENTS.md도 복사하지 않으며 계약 테스트(black-box)만 이관한다. (2) 원칙 7 "arm과 제품은 같은 코드"는 harness가 **제품의 같은 빌드(설치본 CLI·hook)** 를 구동한다는 뜻이지 같은 언어 요구가 아니다 — #409 harness(Python, v1 experiment branch)는 제품 바이너리를 경로로 부른다(`arm_compare.py:2617` 승인 접두어·`:278` 자기 승인 정규식은 명령 **이름** `agent-flow`에 걸린다).

**이 컨테이너에서 실측한 환경 사실**: `rustc 1.97.0`·`cargo 1.97.0`·`bun 1.4.4`·`node v22.22.0`·`uv 0.11.32`·`python3.11.17/3.12.3/3.13.17`·`git 2.43.0`, `pipx` 없음. 기동 지연(50~20회 평균, stdin `{}` 전달): hook 모양 Rust 바이너리(`rustc -O`, stdin 읽기 + `current_exe`) **2.7ms**(프로세스 바닥 `/bin/true` 2.2ms), `bun -e ''` 3.9ms, `python3.12 -I -P -B -c 'import json,sys; json.load(sys.stdin)'` **26.6ms**, guard hook이 쓰는 모듈(json·hashlib·subprocess·pathlib·hmac·fcntl·re·shlex·ctypes·tomllib) import 포함 **41–60ms**(3.11은 56ms), `node -e ''` 40–48ms. git 호출: `rev-parse --git-common-dir` 3.1ms, `worktree list --porcelain` 2.9ms, `status --porcelain --untracked-files=all`(402 tracked) 6.6ms. Python 파일 해시: 366 파일 5.9MB에 sha256 25ms(파일당 68µs), coreutils `sha256sum` 30ms. uv: `uv tool install -p·--offline·--force·-c`, `uvx --from·--isolated`, `uv build`, `uv publish --trusted-publishing`·attestation 기본 업로드; `python -I`는 3.11부터 `safe_path`(= `-P`)를 포함. `[추정]`으로 남는 것: crates.io `landlock`·`rustix`·`saphyr`·`include_dir` crate의 현재 API, musl static 바이너리 크기(hello 4.3MB unstripped → 제품 6–12MB stripped), npm `optionalDependencies` 플랫폼 패키지 패턴의 Codex CLI 정확한 패키지명, GitHub artifact attestation·sigstore 번들 형식, Claude hook 명령의 `$CLAUDE_PROJECT_DIR` 치환, uv-managed Python 디렉터리 불변성.

**사용자 요구(원문 취지)**: 프로덕트 수준. 구현 언어는 Python / TypeScript(Node·Bun) / Rust / Python 코어+Rust hot-path 중 결정. 사용자에게 제시된 잠정 결론 "재사용 없으면 Rust + npm wrapper 배포, guard는 Python pytest black-box"를 근거로 검증한다(§2.4). 배포 채널은 잠정 추천 (A) Python 단일을 근거로 검증한다(§3) — 언어 결정이 바뀌면 채널의 전제도 바뀐다.

**이 제안이 정하는 것**: 구현 언어(§2), 배포 채널(§3), 대상 프로젝트 설치 레이아웃·launcher·kit.json·host 등록·상태 위치(§4), 업그레이드·롤백·제거·활성 run 차단·공존·CI(§5), kit 소스 저장소 레이아웃(§6), 1단계 범위(§7), 기각 대안(§8), 공격면(§9), 결정 필요 항목(§10). **바꾸지 않는 것**: INV-1~6, 사전 차단 2규칙, lifecycle 면제 4동사, `af` = 설치 launcher alias(§6·G9), 실행 파일 4등급의 **구조**(§13·G4; 등급 (ii)의 integrity 예외 하나가 사라지는 것은 §2.6), 활성 run 중 install 차단에 예외 없음(§15·G24), hook·launcher는 bundle이 아니라 leader 설치본에서 실행(§13), 상태 루트의 v1 경로 해석 규칙(§16·#315·#330), 설치본 소실 복구 절차(§14.1), Landlock allow-list 2 profile 1단계(D2 A′).

---

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 절 |
|---|---|---|
| K1 | **구현 언어 = Rust 단일 바이너리 `af`**(static musl, 인터프리터 없음). hook·판정기·launcher·설치기·제어기가 한 바이너리의 서브커맨드. guard는 **pytest black-box**(Python 3.11+, 구현과 독립). TypeScript·하이브리드 기각. 잠정 결론 "Rust + npm wrapper + pytest"에 **동의하되 세 가지를 정정**(npm은 채널 중 하나이지 Rust의 귀결이 아님·canonical은 GitHub Release 서명 아티팩트·wrapper는 hook 경로 밖) | §2 |
| K2 | **채널**: canonical 아티팩트 = GitHub Release(`af-<ver>-<target>.tar.gz` + `SHA256SUMS` + attestation). 1단계 primary wrapper = **npm**(`npx agent-flow@<ver> install .`; 플랫폼 바이너리는 `optionalDependencies`; wrapper JS는 install 시점에만 돌고 hook·launcher 경로에 없음). CI는 release tarball + checksum(Node 불필요) 또는 `npx` 정확 pin. PyPI 플랫폼 wheel(`uvx`)은 2단계 harness 편의용 선택, Homebrew 6단계, Claude plugin 보류 | §3 |
| K3 | **전역 wrapper·origin 바이너리는 설치기(kit origin)일 뿐 실행 표면이 아니다.** `agent-flow install`이 바이너리를 `<leader>/.agent-flow/bin/af`로 **복사**하고 hook·launcher·제어기는 그 사본만 실행(#164 repo-local, §13·§15). 전역 `npm i -g` 갱신은 어떤 프로젝트의 활성 run도 건드리지 않는다 | §4.2·§5.2 |
| K4 | **launcher = 바이너리 자신.** `.agent-flow/bin/af`(사본)·`bin/agent-flow`(hardlink, 불가 FS면 사본). 인터프리터 pin·`python -I -P`·hook launcher sh·`runtime/` 트리가 **없다**. root는 `current_exe()`의 realpath(`<root>/.agent-flow/bin/`)에서. hook 등록 명령은 `<abs>/.agent-flow/bin/af hook <name> [--host <h>]` | §4.2 |
| K5 | **kit.json schema 2** = 4등급 pin 기록의 단일 위치. v1 필드명 중 의미가 남는 것(`installed_at`·`updated_at`·`hooks`·`kit_source_digest`·`root_context`) 유지 + `binary{path,sha256,aliases}`·`managed_hooks{name→event,hosts}`·`kit_origin`·`toolchain`·`providers`·`git_config_global_digest`. `managed_hook_digests`·`project_launcher_python`·`runtime_digest`는 **바이너리 digest 하나로 접힌다**. v1 kit.json은 설치 거부(P8) | §4.3 |
| K6 | **설치 레이아웃**: `.agent-flow/{kit.json, kit-assets.json, bin/{af,agent-flow}, profiles/, skills/, templates/, local-skills/, project.yaml, backups/, runs/}` + host 등록 3종 + `.git/info/exclude`의 `/.agent-flow/`(#270). 전체 profile 카탈로그·compositions·pricing은 바이너리에 **내장**(#147 비축소 충족). runtime root `<git common dir>/agent-flow/`, 중앙 ws 루트는 XDG 상태 루트 | §4.1·§4.7 |
| K7 | **install 알고리즘 = v1 계약 집합 그대로**(inode 결속 lease → 활성 run이면 쓰기 0 거부 → receipt 동기화·사용자 편집 보존·byte-exact 백업 뒤 prune·git 추적 보존·세탁 금지 → 원자적 publish → kit.json 마지막 → 자기 무결성 검증). 인터프리터 선택 단계(#329)는 **사라진다** | §5.1 |
| K8 | **업그레이드·롤백 = origin 교체 + 프로젝트 `install` 재실행**; 진행 중 run은 bundle pin·schema N-1(§15). **다중 버전 공존 = 프로젝트별 사본**. **제거 = `af uninstall`**(receipt 소유분·managed 등록만, 상태 보존 기본). 설치본 밖에서 실행된 바이너리(origin·전역)는 `install`·`uninstall`·`doctor`·`--version`만 자기 코드로 돌리고 나머지 명령은 cwd의 설치본 `.agent-flow/bin/af`로 **exec**(v1 relay 의미, #15·#200) | §5.2–§5.6 |
| K9 | **4등급 재정의(언어 귀결)**: (i) kit 소유 = `af` 바이너리 하나(sha256 pin, 실행 전 검증, 동적 로딩 없음); (ii) host toolchain = git·uv(+ node는 install 시점 wrapper만) — 경로 pin + digest 관측, **차단 0**(D7의 "launcher Python integrity 예외" 삭제); (iii)·(iv) 불변. G10 Python 하한은 guard·harness·(iii) Python 프로젝트 gate에만 | §2.6 |
| K10 | **소스 저장소**: Cargo workspace(`crates/af-{core,git,boundary,sandbox,evidence,install,review,cli}`), `assets/`(profiles·skills·templates·compositions·host 템플릿, `include_dir`로 내장), `npm/` wrapper, `tests/` pytest(uv 관리), 배포 제외 `references/·docs/·maintainer/·tools/·evals/`(#339·#230). `kit_source_digest = sha256(바이너리)`; `KIT_SOURCE_DIGEST_ROOTS`는 빌드가 내장하는 소스 트리 열거 guard로 남는다 | §6 |
| K11 | **parity 원장 처분**: JS/Python 이중 구현을 전제한 문장은 **변경(구현이 하나)**, 의도(단일 원천·동일 판정·래퍼 투명성)는 "구현이 하나뿐임"·"생성물 == 원천" guard로 대체. 단 **Rust+npm에서 되살아나는 것**: 버전 두 곳(`Cargo.toml`·`npm/package.json`) 일치(#345·#363), npm wrapper가 `agent-flow` 이름을 소유해도 두 번째 런타임이 아님 | §3.3·§12 |

---

## 1. 요구·제약

### 1.1 정본이 이미 정한 것 (이 제안의 전제)
| 출처 | 내용 | 이 제안에서 |
|---|---|---|
| §1 원칙 7 | arm과 제품은 같은 코드 — **같은 빌드**를 harness가 구동(코디네이터 정정) | 언어는 자유. harness(Python)는 `af` 바이너리를 `--kit <path>`로 호출(§17 L2) |
| §6·G9 | `af` = 설치 launcher alias, `<leader>/.agent-flow/bin/af` MANAGED(kit.json digest), argv[0] {`agent-flow`,`af`} 열거, 4동사 불변 | §4.2 — launcher = 바이너리, digest 하나 |
| §7.3 | hook 지연 예산: PreToolUse survey는 활성 run 1개라 N에 비례하지 않음; N=32에서 p95 < 2s(index 경로 <1s `[추정]`), M4 측정 | §2.2 기동 지연 실측이 입력 |
| §9·G6·D2 | reviewer·verify Landlock allow-list profile 2종 1단계, ABI ≥ 2 probe, `prctl(PR_SET_NO_NEW_PRIVS)`, 실제 subprocess guard(rename/unlink/symlink/미존재) | §2.3 (2) — ctypes 문구는 `landlock` crate + `pre_exec`로 |
| §13·G4·D7 | 4등급; (ii)는 차단 없음 단 launcher가 exec하는 Python만 integrity | §2.6 — 그 예외가 사라짐 |
| §13·§15 | hook·launcher·`af` 런타임은 leader 설치본에서 실행, 활성 run 중 install 차단이 INV-2 전제, 완화 철회 | §5.5 예외 없음 |
| §14.1·G24 | 설치본·claim 소실 → `blocked(hook_integrity\|claim_missing)`, 출구 `abort` → 재설치 → `start --reuse-existing-worktree` | §5.5 |
| §5·§16·#27·#315·#330 | ledger는 runtime root(checkout 밖 git-private); 상태 루트는 XDG·HOME 판정 #315; 실시간 공유 root 금지 | §4.7 |
| §7.2 | 보호 집합 (a)에 `.agent-flow/` **설치본** 포함, 런타임 기록 경로 제외 | §4.1 트리에서 분리 표기 |
| §7.2·G21 | `GIT_CONFIG_GLOBAL=<runtime root의 제어기 소유 config>`(install 생성, kit.json digest) | §4.7 `<common>/agent-flow/gitconfig` |
| §10.4·§10.6·§11 | compositions·`enabled.json`·`eval_status.json`·skills·manifest는 배포 자산·digest root; `maintainer/` 비배포; 1단계 내장 그래프는 §10.3 | §6.3 내장 |
| §16.1·G10 | `requires-python >= 3.11`, CI matrix 3.11(required)·3.12·3.13 | §2.6 — guard·harness·(iii)에 국한 |
| §17 | L1-min·L1-crit는 **ledger 불필요**(v1 harness `GATE_ARMS` 안 gate 스크립트 교체) | 2단계 측정이 v2 구현 완성을 기다리지 않음 → 언어의 1단계 속도 비용이 측정 일정을 막지 않음(§2.3 (7)) |
| §20 | 1단계 산출물에 `af` launcher 파일·Stop gate·spool·SessionStart render·int ws claim | §7 |

### 1.2 v1 설치 구조의 사실 (원장·guard 원문)
- 진입점 둘: `bin/agent-flow-kit.mjs`(npm; install·asset sync·push-watch, routing 없음)와 Python CLI(routing authority). Homebrew formula는 소스 tarball에서 `libexec/.venv`를 만들고 launcher를 opt 링크에 pin(#200·#269·#279). Claude plugin pack은 자동 등록하지 않음(#228).
- install이 쓰는 것: `.agent-flow/{kit.json, kit-assets.json, bin/agent-flow, bin/agent-flow-hook, runtime/python/agent_flow/…, scripts/hooks/*, skills/, local-skills/, profiles/, templates/, prompts/, project.yaml, backups/}`, host 등록 `.claude/settings.json`·`.codex/hooks.json`·`.Codex/hooks.json`·`.omp/extensions/agent-flow-hooks.ts`·`.Codex/agents/code-reviewer.md`, entry 링크 `.claude/skills/agent-flow`·`.agents/skills/agent-flow`·`.omp/skills/agent-flow`, `.git/info/exclude`의 `/.agent-flow/`(#270).
- launcher(`test_node_installers_write_the_managed_launcher`): `python='/…'` 리터럴 pin, env·PATH 무관(#151), `-I`, PYTHONPATH decoy·cwd `argparse.py` shadow에 지지 않음, `project_launcher_digest`·`project_launcher_python{path,flag,sha256}`; hook launcher는 `exec "$python" -I "$script"`(#177). 무결성은 launcher 부재·비실행·group/world-writable·내용 교체·digest 없음/형식 오류·runtime 부재·인터프리터 교체·symlink target 교체를 잡고 인터프리터 권한 비트는 보지 않으며(GitHub runner Python이 world-writable) 자동 복구 없음(= 세탁).
- 경계(#372·#371): 명령 이름 자리의 설치 launcher는 설치 기록 일치 + `${0%/*}/../..`가 leader일 때 bare와 동치; 인수·리다이렉션 자리는 R1; bare 이름은 own-abort 특권 없음.
- 설치 root 탐색(#314·#315·#330): git common root에서 멈춤 → git 밖 HOME → HOME 밖 시작점; HOME은 후보 아님·HOME-only 설치 run 거부·HOME 판정 불가 `None`; linked worktree는 leader 설치본만. 알려진 빈틈: `XDG_STATE_HOME` 부재 traceback, `HOME=""` Python/Node 불일치.
- 상태 루트: `$XDG_STATE_HOME/worktrees/<repo-id>/`, 없으면 `~/.agent-flow/worktrees/`; symlink·shared-write 컨테이너 거부(#161); run 상태는 `<common>/agent-flow/worktrees/<name>/.agent-flow/runs/`(git-private, #27).
- install↔run: 활성 run이면 어떤 프로젝트 쓰기 전에 거부(#216); lease는 inode 결속, 상속 fd는 실제 잠긴 descriptor만(#226·#140).
- v1이 Python/Node 양쪽에서 겪은 런타임 사고: hook exec EPERM(#177), 3.10 relay(#329), brew venv/keg 경로(#269·#279), `usercustomize`·cwd shadow(`test_cli.py:2140-2205`), `-P` 누락(#333), HOME 없는 Node `os.homedir()` ENOENT(#315) — 전부 **인터프리터 간접**에서 온 것이다.

### 1.3 평가 기준
E1 실행 표면 변경 경로의 수(INV-2·§15). E2 4등급 미분류 0과 차단 가능한 (ii) 요소의 수. E3 원장 유지 수·변경 사유의 좁음. E4 같은 계약을 두 번 구현하는 횟수. E5 설치 ergonomics(zero-install 1줄·headless CI 1줄·모든 host 머신에 있는 런타임). E6 공급망(불변 버전·서명·digest 기록). E7 호스트 매트릭스(Linux 1순위·macOS 2순위·Windows 비범위). **언어 기준(코디네이터)**: L1 hook 기동 지연(도구 호출마다; §7.3 p95<2s), L2 Landlock·seatbelt sandbox, L3 공급망 pin·런타임 하한(4등급·G10), L4 ledger 저수준 정확성(O_EXCL·fsync·flock·CAS)·`next()` 순수성, L5 프로세스·pgid·signal 제어, L6 설치 UX(npm wrapper 선례), L7 1단계 개발 속도, L8 black-box 테스트 언어(구현과 독립).

---

## 2. 구현 언어

### 2.1 후보 × 기준
| 기준 | **Rust** | Python | TypeScript(Node) / Bun | Python 코어 + Rust hot-path |
|---|---|---|---|---|
| L1 hook 기동(실측) | **2.7ms**(바닥 2.2) | 27ms(최소) / 41–60ms(guard 모듈) | Node 40–48ms / **Bun 3.9ms** | hook만 Rust → 2.7ms |
| L1 도구 호출당 hook 수 6(Pre 2·Post 4, §4.5)의 기동 합 | ≈16ms | ≈250–360ms | Node ≈270ms / Bun ≈24ms | ≈16ms |
| L1 tripwire·digest(IO) | 파일당 ≈5–10µs `[추정]` | 68µs(실측; hashlib는 C) | 비슷 | Rust |
| L2 Landlock | `landlock` crate(allow-list API, ABI probe) + `pre_exec` | ctypes syscall 444–446 + struct 수동 배치 + `preexec_fn`(단일 스레드 전제) | FFI 전용(N-API addon / `bun:ffi`) | Rust 쪽에만 |
| L2 seatbelt | `sandbox-exec` spawn(v1 방식) 또는 `sandbox_init` FFI | 동일 | spawn 가능 | — |
| L3 런타임 하한 | **없음**(static musl; glibc 불필요). macOS 최소 `[추정 11+]` | Python ≥3.11 host 필요 — macOS CLT·Ubuntu 22.04는 미달(#329 사유) | Node ≥18(Claude Code 요구와 같음) / Bun 바이너리 ~50–100MB `[추정]` | 둘 다 |
| L3 4등급 | (i) 바이너리 1개; (ii) 차단 요소 0 | (i) 런타임 사본+launcher+hook, (ii)에 **python integrity 예외**(D7) | (ii) node 추가 — v1이 #177·#164로 hook 경로에서 제거한 것 | (i) 2종 + (ii) python |
| L4 ledger primitive | `rustix`/`nix`: `O_EXCL\|O_NOFOLLOW\|O_CLOEXEC`·`fsync`·`flock`·dir fsync | `os.open`·`os.fsync`·`fcntl.flock` — v1 runner journal이 이미 함 | `fs.open('wx')`·`fsync` 있음, **flock 없음**(core) → native addon 또는 pid lock(#124 금지) | — |
| L4 `next()` 순수성 | `fn next(&[u8], &Policy) -> Decision`, IO 타입 없음을 crate 경계로 강제(`af-core`는 `std::fs`·`std::env`·`std::time` 미사용 lint) + proptest | 규율 + hypothesis(100 replay) | 규율 | 경계 두 언어 |
| L4 닫힌 스키마(unknown field 거부, §8.3) | serde `deny_unknown_fields` | 수동 검증 | zod 등 | — |
| L5 pgid·signal·start_time | `CommandExt::process_group`/`pre_exec(setsid)`·`libc::killpg`·`/proc/<pid>/stat`·darwin `proc_pidinfo`(libc) | `start_new_session`·`os.killpg`·ctypes `proc_pidinfo` | `detached`·`process.kill(-pid)`; darwin start_time FFI | — |
| L6 설치 UX | npm wrapper(Codex 선례)·release tarball·brew·PyPI wheel 전부 가능; **host가 있는 모든 머신에 Node가 있다**(세 host 모두 npm 배포) | PyPI pure wheel 1개, `uvx` 1줄; Python 없는 머신은 `uv python install` 필요 | npm 네이티브 | 둘 다 관리 |
| L7 1단계 속도 | 느림(`[추정]` 1.3–1.5×: 셸 낱말 파서·installer receipt·worktree 정리) | 가장 빠름(v1 idiom 전이·harness 동거) | 빠름(저수준에서 막힘) | 가장 느림(경계 두 번) |
| L8 black-box guard | pytest(구현 독립) | pytest | pytest | pytest |
| E4 구현 수 | 1 | 1 | 1 | **2**(파서·binding이 CLI와 hook에 공유되므로 parity 계약 부활: #88·#103·#166·#195의 재현) |
| 공급망 | `Cargo.lock`·`cargo deny`·`cargo auditable` `[추정]`, 직접 deps ≈12 | deps 0(vendored YAML) | npm 의존 트리 또는 0 | 둘 |

### 2.2 실측이 말하는 것
- 인터프리터 기동은 hook 비용의 **지배항**이다: Python guard hook 하나가 git 호출 15개 값이고, 도구 호출 하나에 hook 6개가 붙으면 Python은 호출당 ≈0.3s를 인터프리터 기동에만 쓴다. v1이 실측한 10.7–11.6s(§7.3)는 survey(git+run 디렉터리 스캔)였고 v2는 구조로 없앴으므로, 남는 지배항이 곧 기동이다. 예산(p95<2s)은 Python도 지키지만 "체감 지연 0"은 Rust·Bun만 가능하다.
- Rust 바이너리 기동은 프로세스 생성 바닥에 붙어 있다(2.7 vs 2.2ms). hook이 하는 실제 일(JSON 파싱·binding 조회·git 1–2회)을 더해도 10ms 안쪽 `[추정]`.
- Bun은 기동이 빠르지만(3.9ms) flock·Landlock·`proc_pidinfo` 전부 FFI이고 단일 바이너리가 수십 MB다. 보안 경계를 FFI 위에 세우는 선택은 Rust에 strictly dominated된다(§8).

### 2.3 항목별 판정
1. **L1**: Rust ≫ Bun > Python ≈ Node. Rust 채택 시 §7.3의 "index 경로 <1s `[추정]`"은 "hook 1회 < 20ms"로 바뀐다(M4에서 측정).
2. **L2**: Rust ≥ Python. Landlock은 Rust 쪽에 공식 crate가 있고 ctypes 구조체 수동 배치·`preexec_fn`의 스레드 제약이 없다. seatbelt는 양쪽 동일(`sandbox-exec`). r2 D2 A′(1단계 reviewer·verify profile 2종)는 어느 쪽이든 성립.
3. **L3**: Rust가 결정적으로 낫다. 등급 (ii)에서 **유일하게 차단 가능한 요소**(launcher가 exec하는 Python, D7)가 사라지고, v1의 인터프리터 간접 사고 계열(#151·#177·#269·#279·#329·#333·usercustomize·cwd shadow·HOME 없는 Node)이 **원천에서** 사라진다. 제품은 glibc도 요구하지 않는다(musl static). Python은 host 머신에 3.11+가 없을 수 있다는 v1의 실제 문제를 그대로 가진다.
4. **L4**: 동률에 가깝고 Rust가 근소 우위(serde `deny_unknown_fields`, `af-core`의 IO 금지를 crate 의존 그래프로 강제). TS는 flock 부재로 #124("PID 회수 금지, inode 결속 lease")를 core API로 만족하지 못한다.
5. **L5**: 동률(둘 다 libc 수준). TS는 darwin start_time이 FFI.
6. **L6**: Rust가 우위 — 바이너리는 어떤 wrapper로도 싸진다(npm·brew·PyPI·tarball). 특히 **세 host 모두 npm으로 배포되므로 host가 설치된 머신에는 Node가 반드시 있고**, Rust+npm은 그 사실을 쓰되 Node를 실행 경로에 두지 않는다. Python은 `uv`(그 자체가 Rust 바이너리)로 인터프리터를 끌어와야 하는 머신이 있다.
7. **L7**: Python이 우위, 그러나 비용은 1단계에 국한되고 2단계 측정(L1-min·L1-crit, §17 "ledger 불필요")을 막지 않는다. 계약 테스트는 언어 중립이라 어느 쪽이든 먼저 쓴다. Rust 비용의 큰 몫은 셸 낱말 파서(#203·#373; v1 `host_write_boundary.py` 2.5k줄 의미)와 installer receipt 로직이며, 둘 다 입출력이 닫힌 순수 함수에 가까워 pytest guard로 수렴시키기 좋다.
8. **L8**: pytest로 확정. 이유: #409 harness·기존 guard 원문·대응표 275건이 전부 Python/pytest 어휘이고, black-box(CLI·파일·종료 코드) 테스트는 구현 언어와 무관해야 §23 정정("white-box guard를 행동 테스트로")과 맞는다. Rust 내부 unit·proptest는 보조이며 **기록되는 guard는 pytest**다. property test(INV-2 100 replay)는 `af next --ledger <file> --policy <file>`(dry-run, §6)을 subprocess로 100회 — Rust 2.7ms라 0.3s, Python이면 5s.

### 2.4 잠정 결론 "Rust + npm wrapper 배포, guard는 pytest black-box"의 검증
- **동의 1 — Rust.** 결정 요인은 L1(기동 지배항)과 L3(차단 가능한 (ii) 요소 제거·인터프리터 사고 계열 소멸)이며 둘 다 "보안 경계가 도구 호출마다 돈다"는 제품의 본질에 직접 닿는다. L7 비용은 2단계 측정을 막지 않는다.
- **동의 2 — pytest black-box.** §2.3 (8).
- **정정 1 — "npm wrapper 배포"는 Rust의 귀결이 아니라 채널 선택이다.** Rust 바이너리는 PyPI 플랫폼 wheel(uv·ruff 선례)·npm(Codex·esbuild·Biome 선례)·GitHub Release·brew 어디로든 간다. 채택 근거는 "host 머신에 Node가 반드시 있다"(L6)이지 언어가 아니다 → §3에서 canonical은 **GitHub Release 서명 아티팩트**, npm은 1단계 primary **wrapper**, CI는 Node 없이 tarball+checksum.
- **정정 2 — wrapper는 hook·launcher 경로에 들어오지 않는다.** v1이 #177·#164로 Node를 실행 경로에서 뺀 계약은 그대로다: install이 바이너리를 `.agent-flow/bin/af`로 복사하고 등록 명령은 그 절대 경로만 가리킨다. `npx agent-flow status`처럼 전역 wrapper로 lifecycle 명령을 부르면 wrapper → origin 바이너리 → **설치본 바이너리로 exec**(K8).
- **정정 3 — "재사용 없으면"이라는 조건은 결정과 무관하다.** 재사용이 있었더라도(없다, 전제 정정 (1)) 계약 테스트만 이관되므로 언어 자유도는 같다. 오히려 재사용이 없기 때문에 Python의 L7 우위는 "v1 idiom이 눈에 익다" 수준으로 줄어든다.
- **반박하지 않는 이유(기록)**: Python을 고를 수 있는 유일한 정당화는 L7(1단계 속도)과 harness 동거인데, §17이 2단계 측정을 v2 구현에서 분리했고 harness는 바이너리를 경로로 부른다(전제 정정 (2)). 남는 Python 우위는 없다.

### 2.5 Rust 채택 시 형상
- **바이너리 하나** `af`(`agent-flow`는 같은 파일의 hardlink/사본, argv[0]로 구분하지 않음 — 둘 다 같은 CLI). 서브커맨드: §6 표 전부 + `install`·`uninstall`·`doctor`·`hook <name>`·`architecture-lint`(kit 소유 gate, v1 Python 도구의 Rust 재작성 — (i) 등급 그대로).
- **workspace crate**(§6.2): `af-core`(ledger·decision·policy·projection·render·schema; `std::fs`·`std::env`·`std::time`·`std::process` 미사용 — CI `cargo deny`의 `[bans]`가 아니라 crate 소스 grep guard `test_af_core_has_no_io_imports`), `af-git`(§7.2 env·관측 fail-closed·worktrees·보안 digest), `af-boundary`(2규칙·셸 낱말 파서·lifecycle 면제·`launcher_as_bare`·own-abort·tripwire snapshot·stamp cache), `af-sandbox`(landlock·seatbelt·pre_exec·pgid·start_time), `af-evidence`(verify·test_first·spec·review·tree·integrity·provisioning), `af-install`(§5.1), `af-review`(multi_review launcher·pool·provenance), `af-cli`(bin).
- **직접 의존(잠정, Cargo.lock 고정·`cargo deny` 라이선스/advisory·`cargo auditable`로 바이너리에 의존 목록 내장 `[추정]`)**: `serde`·`serde_json`·YAML(`saphyr` 또는 `yaml-rust2`: 이벤트 수준 파서라 #300 중복 키·비문자열 키·merge 거부 구현 가능; `serde_yaml`은 비유지 `[추정]`)·`sha2`·`hmac`·`rustix`(flock·openat O_NOFOLLOW·fsync)·`landlock`·`libc`·`clap`(긴 옵션 축약 비활성 — #371 "argparse 축약 거절")·`include_dir`·`uuid`(v7)·`hex`. 네트워크·async·TLS 없음(push-watch는 6단계, `gh` CLI 경유 `[추정]`).
- **빌드 타깃**: `x86_64-unknown-linux-musl`·`aarch64-unknown-linux-musl`(static, Ubuntu runner에서 `cross` 또는 zig `[추정]`), `aarch64-apple-darwin`·`x86_64-apple-darwin`(macOS runner, 2순위). `rust-toolchain.toml`로 stable 버전 고정, MSRV = 그 버전. 바이너리 크기 6–12MB stripped + 내장 자산 ≈2–5MB `[추정]`; 기동 < 5ms.
- **동적 로딩 없음**: 플러그인·`dlopen`·cwd 설정 파일 읽기 없음(정본 v2.4 §10.4 "in-process 노드 플러그인 없음"과 일치). 자산은 빌드 시 내장; 런타임에 읽는 외부 파일은 설치본 `.agent-flow/{profiles,skills,templates,project.yaml}`·runtime root·ledger뿐.
- **harness**: `arm_compare.py`는 `--kit <path>`의 `af`를 `agent-flow` 이름으로 PATH 앞에 두고 부른다(현행 v1 kit 지정 방식과 동형 `[추정]`).

### 2.6 언어 결정이 바꾸는 정본·AGENTS.md 지점
| 지점 | 현재 문구 | 바뀌는 문구 | 사유 |
|---|---|---|---|
| AGENTS.md 환경 줄 | "CI·개발은 Linux 컨테이너(Python 3.11–3.13, 런타임 하한 3.11; git ≥ 2.43 …)" | "구현은 Rust(stable, `rust-toolchain.toml` 고정, 타깃 musl static); **제품 런타임 하한 없음**(인터프리터·glibc 불요). Python 3.11–3.13은 guard(pytest)·harness·Python 프로젝트 gate (iii)의 하한. git ≥ 2.43 …" | L3 |
| AGENTS.md "하지 않을 것" L23 4등급 | "kit 소유: sha256 pin + 실행 전 검증 / host toolchain: install 시 경로 pin + digest 관측 / …" | kit 소유에 "(바이너리 하나, 인터프리터 간접 없음)" 보강; host toolchain에 "차단 없음(예외 없음)" | K9 |
| §13 (i) | "hook·판정기·vendored 도구·launcher — kit.json sha256 pin + 실행 전 검증(차단), `python -P`(#333), portable launcher(#177)" | "`af` 바이너리(hook 서브커맨드·판정기·architecture-lint·launcher 전부) — kit.json sha256 pin + 실행 전 검증, 동적 로딩 없음. #333·#177의 의도(checkout 코드가 kit 코드를 대신하지 못함, PATH·하드코딩 경로 비의존)는 static 바이너리와 절대 경로 등록으로 충족" | K9 |
| §13 (ii)·G4·D7 | "digest는 관측·차단 없음, 단 launcher가 exec하는 Python만 hook integrity" | "digest는 관측·차단 없음(예외 없음). node는 install 시점 wrapper 실행용 (ii)이며 제품 실행 경로에 없음" | K9 |
| §16.1·G10 | "런타임 하한 `requires-python >= 3.11`, CI matrix 3.11(required)·3.12·3.13; launcher·relay는 3.11 미만 후보 건너뜀(#329)" | "`tests/pyproject.toml` `requires-python >= 3.11`(guard·harness); CI = cargo(build 타깃 4·clippy·deny·test) + pytest 3.11(required `python-minimum`)·3.12·3.13. 인터프리터 선택 로직 없음" | L3·#329 변경 |
| §9 Landlock 구현 | "Python 표준 라이브러리에 바인딩이 없으므로 ctypes syscall 444–446 + prctl을 launcher `preexec_fn`에서" | "`landlock` crate(ABI probe·allow-list)를 `CommandExt::pre_exec`에서 + `prctl(PR_SET_NO_NEW_PRIVS)`; 실제 subprocess guard 조건은 그대로" | L2 |
| §6 `af` | "`<leader>/.agent-flow/bin/af`는 `agent-flow` launcher와 같은 내용의 MANAGED 파일(kit.json digest·interpreter pin, #368)" | "`bin/af`·`bin/agent-flow`는 설치 바이너리 자신(hardlink/사본, kit.json `binary.sha256`); interpreter pin 없음. `_launcher_as_bare`·`${0%/*}/../..` root 규칙은 `current_exe` realpath 규칙으로 동치" | K4 |
| §7.2 보호 집합 (a) | "설치본(`hooks/`·`bin/`·`runtime/`·`kit.json`·profiles)" | "설치본(`bin/`·`kit.json`·`kit-assets.json`·`profiles/`·`skills/`·`templates/`)" | K6 |
| §7.3 hook 지연 행 | "index 경로로 N=32에서 <1s `[추정]`" | "hook 1회 기동 2.7ms 실측(Rust); N=32 p95 < 100ms `[추정]`, M4 측정" | L1 |
| §15 | "`af` 바이너리는 ledger `schema` 하위 호환 유지(N-1)" | 문자 그대로 성립 | — |
| §16 배포 채널(정본 미기술) | — | §3 | K2 |
| §21 미해결 | — | `[추정]` 추가: musl 바이너리 크기·macOS 최소 버전·landlock crate ABI 7 호환·cross 빌드 | — |
| 원장 | #151·#177·#329·#333·#368·#269·#279·#345·#363·`test_cli.py:4810`(npm bin `agent-flow` 금지) | §12 처분표 | — |

### 2.7 Python으로 결정될 경우의 차이(대안 기록)
K1이 거부되면 이 문서의 나머지는 다음 치환으로 성립한다: 채널 = PyPI pure wheel 단일(`uvx --from agent-flow==<ver> agent-flow install`), 런타임 = `.agent-flow/runtime/python/agent_flow/`(stdlib + vendored PyYAML, deps 0), launcher = `/bin/sh` 3종(`agent-flow`·`af`·`agent-flow-hook`)이 **실제 인터프리터 realpath**를 리터럴 pin하고 `-I -P -B`로 exec(venv python pin 금지 — brew #269·#279 재현 방지), kit.json에 `project_launcher_python{path,realpath,sha256,version,flags}`·`runtime_digest`, install 알고리즘에 인터프리터 선택 단계(#329: 설치기 base interpreter → uv-managed Python → env·PATH 후보, 3.11 미만 건너뜀, alias 유지 규칙 #279), hook 등록은 `<abs>/.agent-flow/bin/agent-flow-hook <abs>/.agent-flow/hooks/<script>`, 4등급 (ii)에 D7 예외 유지. 기각 사유는 §2.4.

---

## 3. 배포 채널

### 3.1 후보 비교 (Rust 바이너리 전제)
| 기준 | npm wrapper(플랫폼 `optionalDependencies`) | GitHub Release tarball + checksum | PyPI 플랫폼 wheel(`uvx`) | Homebrew | (참고) Python pure wheel — §2.7 |
|---|---|---|---|---|---|
| E5 zero-install 1줄 | `npx agent-flow@<ver> install .` — **host 머신에 Node 항상 있음** | `curl … \| tar` + `sha256sum -c` 2줄 | `uvx --from agent-flow==<ver> agent-flow install .` — uv 있는 머신(harness·CI) | `brew install` | `uvx` |
| 실행 경로 오염 | 없음(설치 시점만; K3) | 없음 | 없음 | 없음 | 인터프리터 (ii) |
| E6 | npm provenance(`--provenance`) + 패키지 안 바이너리 digest 목록 | **canonical**: `SHA256SUMS` + attestation/sigstore | PyPI attestation | formula sha256 | PyPI |
| E7 | 플랫폼 패키지 4개 | tarball 4개 | wheel 4개(`maturin build --bindings bin` `[추정]`) | bottle | 1개 |
| 선례 | Codex CLI(Rust→npm), esbuild, Biome | 대부분의 Rust CLI | uv·ruff | — | — |
| 1단계 | **primary wrapper** | **canonical**(CI 기본) | 2단계 선택 | 6단계 | — |

### 3.2 결정
- **canonical = GitHub Release**: 태그마다 `af-<ver>-<target>.tar.gz`(바이너리 1개 + LICENSE) ×4, `SHA256SUMS`, GitHub artifact attestation(또는 sigstore 번들) `[추정]`. npm·brew·PyPI 패키지는 전부 **이 바이트**를 싸는 wrapper이며 자기 안에 digest 목록을 가진다.
- **npm = 1단계 primary wrapper**(P1 이름: `agent-flow`가 비어 있으면 그것, 아니면 `@agentflow/cli`; 플랫폼 패키지 `agent-flow-linux-x64-musl`·`-linux-arm64-musl`·`-darwin-arm64`·`-darwin-x64`). wrapper `bin/agent-flow.js`는 (1) 플랫폼 패키지의 바이너리를 찾고 (2) 패키지에 박힌 sha256과 대조하고 (3) `spawnSync`한다. **`af` bin은 전역에 두지 않는다**(P2; `af`는 프로젝트 launcher로만, entry skill이 `.agent-flow/bin`을 PATH 앞에 둔다 — v1 SKILL.md 규약). v1 guard `test_cli.py:4810`("npm이 `agent-flow` 이름을 가로채면 status/run이 죽는다")의 사유는 "두 런타임이 한 이름을 다툼"이었고 v2는 런타임이 하나라 **변경**(§12).
- **CI 기본은 tarball + checksum**(Node 불필요, hash 검증이 본질): §5.7. `npx agent-flow@<ver>`도 허용(정확 버전 pin).
- **PyPI**: 2단계에 harness·uv 환경 편의로 플랫폼 wheel을 **선택** 추가(P7). 1단계에는 없다.
- **Homebrew**: 6단계(#269·#279 이관 — formula는 release tarball의 바이너리를 `bin/`에 두는 단순 형태; venv·opt 링크 pin 규칙은 공허해진다).
- **Claude plugin marketplace**: 보류(P11). 둔다면 설치 안내만, workflow·hook·MCP 자동 등록 없음(#228).

### 3.3 parity 계약의 처분 — 항목별
처분 원칙: "JS와 Python이 같다"는 문장은 **변경(사유: 구현이 하나)**, 남는 의도(단일 원천·래퍼 투명성·거부 조건)는 **유지**; 대체 guard는 "구현이 하나뿐임"(두 번째 파서·resolver·installer 진입점이 저장소에 없음)과 "생성물 == 원천"(OMP extension·host 인덱스·npm wrapper의 digest 목록이 Rust 상수·릴리스 산출물에서 생성됨). **Rust+npm에서 되살아나는 계약**은 표에 굵게 표시.

| 원장 | v1 문장(요지) | 처분 | 대체 guard(v2 `tests/`) |
|---|---|---|---|
| #4 | 두 Node 진입점 같은 계약; native skill·규칙 묵시 덮기·symlink 밖 쓰기 금지 | 변경(진입점 1) / 유지 | `test_install.py::test_symlinked_host_skill_root_is_skipped_not_written_through`, `test_install.py::test_install_entry_point_is_defined_once` |
| #16 | `run install` alias, `--root` 미유실 | 유지 | `test_install.py::test_run_install_alias_keeps_root_option` |
| #38 | 모든 진입점 같은 판정 | 유지(해석기 1) | `test_composition.py::test_every_entrypoint_shares_one_interpreter` |
| #80·#88 | 복구 안내 read-only; Node/Python resolver·projection 동일 | 유지 / 변경 | `test_cli_lifecycle.py::test_drift_refresh_guidance_points_to_read_only_status`, `test_boundary.py::test_pre_block_surface_stays_two_rules` |
| #103 | 무결성 '기록과 다르면 위반'·PostToolUse만·Python/Node provenance 일치 | 유지 / 변경 | `test_hooks.py::test_recovery_commands_survive_a_hook_integrity_violation`, `test_hooks.py::test_observation_hook_on_pretooluse_is_detected` |
| #107·#128 | 두 installer `installed_at` 보존 | 유지(installer 1) | `test_install.py::test_reinstall_keeps_installed_at_and_bumps_updated_at` |
| #108·#101 | JS가 skill 본문 재생성 금지(두 원천) | 유지(공허 참) → 단일 원천 | `test_skills.py::test_installed_skill_bytes_come_from_the_embedded_source` |
| #137 | 래퍼가 모르는 명령은 stdin과 함께 CLI로; help는 승인 증거 아님 | 변경(래퍼 없음) → origin/전역 바이너리는 argv·stdin을 설치본 바이너리로 exec | `test_install.py::test_global_binary_execs_the_installed_binary_with_argv_and_stdin`, `test_approval.py::test_help_invocation_is_never_approval_evidence` |
| #138 | `--phase all`; Py/Node 동일; JS git env 제거 | 유지 / 변경 | `test_stop_gate.py::test_partial_gate_phase_never_routes_green` |
| #158 | 두 JS 진입점 공유 resolver; `<marker>/worktrees` 설치 금지 | 변경 / 유지 | `test_install.py::test_worktrees_container_is_not_an_install_target` |
| #166 | JS·Python 같은 SKILL.md 파서 한 벌 | 변경(파서 1) / 유지(의존성 표 금지) | `test_skills.py::test_skill_metadata_parser_is_defined_once`, `test_skills.py::test_host_facing_skill_index_is_generated_from_the_binary` |
| #176 | 두 진입점 같은 receipt 동기화 | 유지 | `test_install.py::test_unrecorded_assets_upgrade_once_inside_and_untouched_outside` |
| #195 | matcher·tool 목록 Python/JS parity | 유지 / 변경(원천 = Rust 상수, OMP TS 생성) | `test_hooks.py::test_omp_extension_is_generated_from_the_managed_hook_list` |
| #200 | `agent-flow <dir>` Node 위임; known subcommand 비가림; HOME 거부; 대상 안 `node` 거부 | 변경(위임 = 같은 바이너리 `install`) / 유지 / 일반화(대상 안 실행 파일 실행 금지) | `test_cli_lifecycle.py::test_known_subcommand_is_never_shadowed_by_a_directory`, `test_install.py::test_installer_executes_nothing_inside_the_target` |
| #226 | 두 atomic writer 같은 답 | 유지 | `test_install.py::test_recovery_snapshot_binds_the_judged_inode_and_lease_needs_a_held_fd` |
| #329 | relay·launcher·probe 3.11 미만 건너뜀 | **변경(제품에 인터프리터 없음)**; guard·harness의 `requires-python`만 | `test_dev_config.py::test_tests_requires_python_matches_ci_minimum_job` |
| **#345·#363** | `package.json`·lock·`pyproject.toml` 버전 일치 | **유지(되살아남)**: `Cargo.toml` workspace version = `npm/package.json` = 플랫폼 패키지 4개; 릴리스 워크플로가 Cargo.toml에서 stamp | `test_release.py::test_npm_wrapper_and_platform_packages_match_cargo_version` |
| #382 | 두 router 모두 blocked | 유지(router 1) | `test_stop_gate.py::test_unavailable_required_gate_blocks_without_consuming_attempt` |
| #62 | Node routing authority 복원 금지 | 유지(공허) | `test_install.py::test_install_entry_point_is_defined_once` |
| #269·#279 | brew venv·opt 링크·alias 규칙 | **변경(venv·인터프리터 없음)**, 6단계 formula는 바이너리 설치 | `test_release.py::test_brew_formula_installs_the_release_binary_digest`(6단계) |
| `test_cli.py:4810` | npm `bin`에 `agent-flow` 금지(Python CLI 단독 소유) | **변경**(런타임 1; npm wrapper가 소유) — 의도 "두 런타임이 한 이름을 다투지 않음"은 유지 | `test_release.py::test_only_one_runtime_claims_the_agent_flow_name` |

### 3.4 버전·릴리스 정책
- 버전 정본 `Cargo.toml`(workspace). `2.0.0-alpha.<n>`(1–4단계) → `-beta`(5단계) → `2.0.0`(6단계). ledger `schema`·binding `_BINDING_VERSION`은 별개 정수, 상승은 메이저만(§15). npm wrapper·플랫폼 패키지 버전은 릴리스 워크플로가 Cargo.toml에서 stamp(#363 유지).
- 릴리스 = 태그 → `cargo build --release` 4타깃 → `cargo test`·pytest(§6.5) → tarball·`SHA256SUMS`·attestation → GitHub Release → npm `publish --provenance`(플랫폼 4 + wrapper 1, wrapper의 digest 목록은 Release의 `SHA256SUMS`에서 생성). 결과 아티팩트는 커밋하지 않는다. "Not in this release" 절(§22 차용).

---

## 4. 대상 프로젝트 설치 레이아웃

### 4.1 디렉터리 트리 (leader, git 저장소)
```
<leader>/
  .agent-flow/                         # .git/info/exclude "/.agent-flow/" (#270); tracked .gitignore 불변
    kit.json                           # MANAGED 설치 기록(§4.3). 보호 집합 (a)
    kit-assets.json                    # receipt: install이 쓴 파일+digest(#157·#176·#181). 보호 집합 (a)
    bin/af                             # 설치 바이너리 사본(0755, 사용자 소유, group/other write 없음). kit.json binary.sha256
    bin/agent-flow                     # bin/af의 hardlink(불가 FS면 사본; 둘 다 digest 검증). G9 "같은 내용"
    profiles/<id>.yaml                 # 프로젝트 scope 설치 profile(감지 스택 + generic 상시, #147). receipt 대상
    profiles/<id>.local.yaml           # 사용자 소유 override(_schema.yaml 규약). receipt 밖
    skills/<name>/{SKILL.md,manifest.yaml,…}   # 내장 자산에서 추출(profile scope). receipt 대상(사용자 편집 보존 #156)
    local-skills/<name>/               # 사용자 소유(#95·#362). receipt 밖
    templates/_shared/review/*.md      # 리뷰 각도 템플릿. receipt 대상
    project.yaml                       # 사용자 소유 architecture 선택(#233). receipt 밖
    backups/                           # prune·갱신 백업(미러 트리 밖, #157)
    runs/<run_id>/{active,meta.json}   # v1 형식 claim — 런타임 기록 경로(보호 집합 제외, §7.2)
    skills-read.jsonl, commands-run.jsonl(호환), tripwire stamp cache   # 런타임 기록 경로
  .claude/settings.json                # hooks 블록에 managed 항목 merge(#42). custom 보존
  .claude/skills/agent-flow            # entry skill 링크(host root가 symlink면 건너뜀 #4)
  .codex/hooks.json, .Codex/agents/code-reviewer.md, .agents/skills/agent-flow   # #17·#354; trust 미등록(#44)
  .omp/extensions/agent-flow-hooks.ts, .omp/skills/agent-flow                     # MANAGED 목록에서 생성(#195)
  .git/info/exclude                    # "/.agent-flow/" + install이 만든 host 항목(이미 가려진 이름 중복 기재 안 함, #270)
<git common dir>/agent-flow/           # runtime root(git-private, #27·#19): git clean으로 소실되지 않음(G24)
  runs/<run_id>/{ledger.jsonl, secret, checkouts/<seq>/, cache/}   # §5·G22; 0600/0700
  worktrees/<ws>/…                     # v1 형식 checkout manifest·claim(#140·#323)
  gitconfig                            # 제어기 소유 GIT_CONFIG_GLOBAL(G21), kit.json digest
  install.lock                         # install↔run lease(inode 결속, #140·#226)
$AGENT_FLOW_STATE_ROOT | $XDG_STATE_HOME/agent-flow | ~/.local/state/agent-flow/   # 사용자 상태 루트(P5)
  worktrees/<repo-id>/{int-<run>, t-<run>-<task>-<gen>}   # 중앙 ws 루트(#6·#153·#161; 0700, symlink·shared-write 거부)
  provider-home/<run>/…                # reviewer·verify sandbox의 provider state home(G6)
```
- 없는 것: v1 `runtime/`·`scripts/hooks/`·`bin/agent-flow-hook`·`prompts/`·`workflows/`(#242 유지). 전체 profile 카탈로그·compositions·`enabled.json`·`eval_status.json`·`pricing.json`은 바이너리 내장(`af kit assets --list`로 열람; §10.4·§10.6 "설치본 validator가 읽을 수 있음" 충족). 프로젝트 로컬 composition(`.agent-flow/compositions/`, 사용자 소유)은 5단계.
- linked worktree(int·task·adopted)에는 `.agent-flow/`를 만들지 않는다(#15·#27). 받는 것은 leader 설치본 절대 경로를 가리키는 host hook 등록(#151 `test_managed_checkout_gets_the_host_hook_registrations`) + entry 안내 + Codex metadata + machine config carry(#142) + local skill 사본(#362, 3단계). verify·reviewer 임시 checkout은 아무것도 받지 않는다(§7.1·G6).

### 4.2 launcher — 무엇을 pin하는가
- **launcher = 바이너리 자신.** 인터프리터·`sys.path`·sh 간접이 없으므로 pin 대상은 (1) 바이너리 바이트, (2) 그것이 자기 root를 정하는 규칙, (3) 등록 명령 문자열이다.
- **root 규칙**: `current_exe()` realpath가 `<root>/.agent-flow/bin/{af,agent-flow}`이면 설치본 호출 — root는 그 `parents[2]`. v1 `${0%/*}/../..`(#372)와의 차이: 다른 checkout에 둔 symlink로 불러도 realpath는 leader 바이너리라 **설치본이 실행된다**(v1은 symlink 위치의 runtime을 찾아 실패). 경계(host hook)는 여전히 **명령 텍스트**를 판정하므로 `test_lifecycle_exemption_requires_the_launcher_to_pick_the_leader_runtime`의 의미(설치 경로 그대로의 launcher만 bare·lifecycle 면제)는 그대로 성립한다 — 판정 기준이 "launcher의 `$0` 규칙"에서 "명령 텍스트가 설치 기록의 경로와 바이트 단위로 같은가"로 옮겨간다.
- **설치본 밖 호출(origin·전역 wrapper·`npx`)**: `install`·`uninstall`·`doctor`·`--version`·`help`만 자기 코드로 실행. 나머지는 cwd(또는 `--root`)에서 `find_install_root`(§4.7) → `.agent-flow/bin/af`를 **exec**(argv·stdin 그대로, #137). 설치본 없음 → "installation could not be found"(#314 보충 관측과 동일 문구). origin 버전 ≠ 설치본 버전은 stale 경고만(차단 없음).
- **`install` 위임(#368)**: 설치본 바이너리로 부른 `install`은 kit.json `kit_origin.path`의 바이너리(origin)에 **위임**한다(설치본이 자기 자신으로 재설치하면 업그레이드가 불가능). origin이 없거나(`uvx`·`npx` 캐시) 버전이 설치본보다 낮으면 "`npx agent-flow@<ver> install`을 다시"로 진단하고 쓰기 0.
- **`af`·`agent-flow`**: 같은 inode(hardlink). hardlink가 안 되는 FS(일부 overlay·네트워크 FS)면 사본 2개. kit.json `binary.aliases`에 둘 다 digest 기록 → `af`만 삭제·교체돼도 "managed launcher is missing/does not match".
- **hook 등록 명령**: `<abs>/.agent-flow/bin/af hook <name> [--host claude|codex|omp]`. 트레일링 셸 문법·다른 경로·다른 서브커맨드는 위반(`test_trailing_shell_syntax_on_a_managed_command_is_detected`의 의미). `--host`는 recorder 2종(`bind-host-worktree`·`spool-command-run`)에만.
- **권한**: 0755, group/other write 비트 있으면 위반("group or world writable"). 바이너리는 `O_NOFOLLOW`로 열어 digest(symlink 교체 탐지).

| pin 대상 | 기록 위치 | 검증 시점 | 변화 시 |
|---|---|---|---|
| 바이너리 바이트(`bin/af`·`bin/agent-flow`) | `binary.sha256`(+ `aliases`) | run gate(`start`), 매 `continue`·`status` 관측(stamp cache #167: size·mtime·inode·ctime 일치 시 생략, 상한 없음·mtime 복원·device 불일치 불신), hook 자신(`_is_bound_own_abort`) | `blocked(hook_integrity)`, approval_command 없음, 복구 명령 통과 |
| hook 등록(이름·placement·명령 문자열) | `managed_hooks{name→{event, hosts}}` + 바이너리 경로 | 동일(#100·#103 — 등록 1줄 삭제·파일 삭제·미등록 명령 추가·`python3` 치환 전부) | 동일 |
| 제어기 gitconfig | `git_config_global_digest` | `start`·`continue` | `blocked(hook_integrity)` |
| kit origin | `kit_origin{kind, path, version, sha256}` | `install` 위임 시만 | 진단(차단 없음) |
| git·uv·node 경로 | `toolchain{git{path,version,sha256}, uv, node}` | `toolchain.observed` fact(§9 캐시 키 입력) | 차단 없음(D7, 예외 없음) |
| provider CLI | `providers{claude\|codex\|omp}` | `evidence.review.provenance`·`cost.call` | 차단 없음 |

### 4.3 kit.json (schema 2)
```json
{"schema": 2,
 "kit": {"name": "agent-flow", "version": "2.0.0-alpha.1", "target": "x86_64-unknown-linux-musl", "kit_source_digest": "<sha256 of origin binary>"},
 "kit_origin": {"kind": "npm|release|path", "path": "/…/node_modules/agent-flow-linux-x64-musl/bin/af", "sha256": "<64hex>"},
 "installed_at": "2026-10-27T06:00:00Z", "updated_at": "2026-10-27T06:00:00Z",
 "profile": {"selected": "python", "selected_by": "auto|explicit", "installed": ["generic", "python"]},
 "hooks": {"enabled": true, "hosts": ["claude", "codex", "omp"]},
 "managed_hooks": {"guard-host-worktree": {"event": "PreToolUse", "hosts": ["claude","codex","omp"]}, "spool-command-run": {"event": "PostToolUse", "hosts": ["claude","codex","omp"]}, "…": {}},
 "binary": {"path": "<abs>/.agent-flow/bin/af", "sha256": "<64hex>", "size": 9876543, "aliases": {"agent-flow": "<64hex>"}},
 "git_config_global_digest": "<64hex>",
 "toolchain": {"git": {"path": "/usr/bin/git", "version": "2.43.0", "sha256": "<64hex>"}, "uv": {"path": "…", "version": "0.11.32", "sha256": "…"}, "node": null},
 "providers": {"claude": {"path": "…", "version": "…", "sha256": "…"}, "codex": null, "omp": null},
 "root_context": "opt-in"}
```
- 읽는 쪽: hook integrity(`hooks`·`managed_hooks`·`binary`·`git_config_global_digest`), `start`의 `bundle.pinned`(profile digest는 G8대로 **원문 바이트**에서 다시 계산), 제어기 git 호출(`toolchain.git.path`), reviewer launcher(`providers`), `install` 위임(`kit_origin`), `status` stale 경고(`kit.kit_source_digest` vs origin 현재 digest, 차단 없음).
- 쓰는 쪽: install·uninstall만. `installed_at`은 최초 설치(#107·#128). 레코드 부재(`hooks` 키 없음)는 위반이 아니라 "대조할 기록 없음"(`test_install_without_hooks_record_is_not_verified`); `hooks.enabled=false`는 run 거부(`test_run_gate_rejects_hooks_disabled_install`).
- v1 kit.json(`schema` 없음·`project_launcher_digest`)은 **거부**(P8; 6단계 `install --migrate-from-v1`). schema 2 안의 필드 부재(구버전 v2)는 "predates …"로 변조와 구분(`test_kit_json_without_launcher_digest_reads_as_an_old_install`의 의미).
- 절대 경로는 kit.json에만(ignore 경로라 #14·#131 무관); `policy.pinned`에는 digest만(G4).

### 4.4 receipt(`kit-assets.json`)·백업
- `{"version": 1, "files": {"<relpath>": "<sha256>"}}`. 대상 = `RECORDED_KIT_ASSET_TREES`(`profiles`·`skills`·`templates`, §6.4) + `bin/af`·`bin/agent-flow`. 손상 receipt → 덮어쓰기 중단 + 보고(#172).
- 판정: 기록 없음+존재 → `.agent-flow/` 안이면 백업 뒤 1회 갱신, 밖이면 미변경(#176); 기록과 같음 → 갱신; 다름 → 보존 + 1회 알림(#156·#157); 더는 배포하지 않는 기록 자산 → byte-exact 백업이 디스크에 닿은 뒤 prune, git 추적·git 오류·stat 불가·슬롯 소진은 보존+기록(#181·#266·#43·#106). 백업은 `.agent-flow/backups/`(#157). 세탁 금지(#100·#157), `--force-managed`도 백업 없이 지우지 않음(#147).

### 4.5 skills·profiles·compositions·hook 집합
- **profiles**: 전체 카탈로그 내장(좁히지 않음 — override 생존, #147), 프로젝트 scope 사본 `.agent-flow/profiles/`(감지 스택 + `generic`), `<id>.local.yaml`. 거부 규칙(#300·G15: 중복 키·비문자열 키·merge, 파일·줄·키 진단)은 내장·설치본·`.local.yaml` 전부. `start`는 G8 규칙으로 1회 선택·pin. `test_paths[]`·`test_config_paths[]` 신설(D11).
- **skills**: 내장 `assets/skills/<name>/`에서 profile `skills.install` + 의존 closure를 `.agent-flow/skills/`로 추출, host entry 링크(#95·#98·#354·#12). 1단계는 entry `agent-flow` + `core-stage1`이 참조하는 skill만(§7). manifest.yaml(§11)은 같은 디렉터리·같은 receipt.
- **compositions**: 내장(`core-stage1`·`enabled.json`·`eval_status.json`). `.agent-flow/compositions/`는 5단계, install이 건드리지 않음(#242 확장).
- **templates**: `.agent-flow/templates/_shared/review/`(reviewer가 파일로 읽음, #180·#206).
- **hook 집합(`af hook <name>`)**:

| name | 이벤트(Claude) | 역할 | 단계 |
|---|---|---|---|
| `guard-host-worktree` | PreToolUse(command tool alternation #195) | 사전 차단 2규칙·lifecycle 면제·own-abort; 판정기 예외는 exit 0(#203·§7.2) | 1 |
| `guard-protected-branch` | PreToolUse | 보호 브랜치 commit·leader 복귀 형태 차단(#169) | 1 |
| `bind-host-worktree` | PostToolUse | 세션↔checkout binding·continue 안내(#327·#328) | 1 |
| `worktree-tripwire` | PostToolUse | leader 사후 탐지(bound int ws, G17); `.agent-flow/` 설치본은 감시 범위, 런타임 기록 경로 제외 | 1 |
| `spool-command-run` | PostToolUse | `<ws>/.agent-flow-scratch/commands.jsonl` append, exit 0, exit code 부재 null(#196); `commands-run.jsonl` 호환 읽기 | 1 |
| `comment-checker` | PostToolUse(Write/Edit/MultiEdit/apply_patch) | #39(spool·scratch 제외) | 1 |
| `stop-gate` | Stop | ledger projection(`status_json`)만 읽어 안내, 시간 상한·부분 출력 폐기(#228·§9) | 1 |
| `session-render` | SessionStart·PreCompact | `af render --task` → `additionalContext`; token 없으면 빈 출력(§8.3·#232·#344) | 1 |
| `record-skill-read` | PostToolUse(Read) | skill 읽기 관측(#181) | 5 |

- placement: Claude `.claude/settings.json`; Codex `.codex/hooks.json`(v1 `JSON_REGISTRATION_FILES` 집합 그대로, **늘리지 않음** #197 `[추정: `.Codex/hooks.json` 포함 여부는 v1 상수에서 옮긴다]`); OMP `.omp/extensions/agent-flow-hooks.ts`(Rust 상수에서 생성; `--no-hooks`면 파일째 없음). 세 host 동형(#295). Codex: `.Codex/agents/code-reviewer.md`(#17), `.agents/skills/agent-flow` `allow_implicit_invocation: false`(#354), broad trust 제거만(#44). OMP: root context 주입 없음·잔여 메시지만 제거(#52·#54·#50), Bash 결과는 명시 성공만 exit 0(#160). entry skill `disable-model-invocation: true`, host root symlink면 건너뜀(#4), managed checkout은 leader entry 안내만(#50).
- 등급: 전부 (i) — 바이너리 digest 하나. Codex `run-command` bridge 인증은 G16(3단계).

### 4.6 managed worktree 안 install skip (#15·#27·#29)
`af install`의 대상 판정: (1) git main worktree → 설치; (2) linked worktree(중앙 루트·adopted·int ws·legacy 위치·외부 `git worktree add`) → **rc 2 "install from the leader checkout: <path>"**, 쓰기 0(`test_install_in_managed_worktree_writes_nothing`); (3) `<marker>/worktrees` 컨테이너·HOME·파일시스템 루트·symlink root·비디렉터리 → 거부(#158·#200·#155). (2)에서의 `run`/`status`/`continue`는 leader 설치본·leader 쪽 runtime root(#19·#27).

### 4.7 runtime root · HOME/XDG 판정 · 중앙 worktree 루트
- **runtime root(repo별, git-private)** = `<git common dir>/agent-flow/`. 보호 집합 (b)에 없으므로 제어기가 쓰고, `git clean`으로 지워지지 않는다(G24). common dir은 §7.2 env로 `rev-parse --git-common-dir`; 실패 시 leader 안으로 접지 않고 멈춤(v1 `test_state_root_refuses_to_fall_back_into_the_leader`). 비git 디렉터리 install은 허용(경고)하되 `start`는 거부(§7.1 거부 조건과 같은 자리, P12).
- **사용자 상태 루트** = `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`(P5). `worktrees/<repo-id>/`(repo-id = #140 registration identity), provider state home, skill source 캐시. symlink·shared-write 컨테이너 `unsafe parent` 거부(#161), 0700. v1 위치(`$XDG_STATE_HOME/worktrees/`·`~/.agent-flow/worktrees/`·`<repo>.worktrees/`·`.agent-flow/worktrees/`)는 **인식·adopt·정리만**(#6·#153).
- **HOME 판정(#315·#314·#330)**: install root 탐색은 git common root에서 멈춤, git 밖 HOME, HOME 밖 시작점. HOME은 후보 아님, HOME-only 설치본 run 거부, HOME env·passwd 모두 없으면 `None` + "home directory could not be determined"로 설치본 확인 **전** 정지. v1 빈틈 해소: `XDG_STATE_HOME` 부재는 `~/.local/state`로 접되 HOME도 없으면 같은 정지(traceback 금지); `HOME=""`는 "정할 수 없음"과 같게(Node 분기가 사라져 규칙 하나). symlink HOME은 디렉터리 동일성(#330). `~/.agent-flow/kit.json`이 HOME 아래 모든 저장소의 설치본이 되는 경로 없음(`test_run_gate_rejects_a_home_only_install`).
- **linked worktree 안의 CLI·hook**: leader 설치본만(worktree 안 `kit.json`이 가리지 못함 #314·#330); submodule은 가장 바깥 superproject(#330).

### 4.8 git에 커밋되는 것 / ignore되는 것
| 경로 | 커밋 | 근거 |
|---|---|---|
| `.agent-flow/**` | 아니오 — `.git/info/exclude` `/.agent-flow/`(루트 고정 #22). tracked `.gitignore` 불변 | #270·#83 |
| `.agent-flow/profiles/*.local.yaml`·`project.yaml`·`local-skills/` | 사용자 선택이나 `.agent-flow/` 추적은 비권장(v1 관측: 추적 저장소에서 worker merge 실패, 원장 #314 보충) | #314 |
| `.claude/settings.json` 등 등록 파일 | **기계 로컬**(절대 경로 #42). install은 자기가 만든 host 항목만 exclude에 올리고 이미 가린 이름은 중복 기재하지 않으며(#270) `.agents/skills/` 전체를 가려 팀 skill을 숨기지 않음(`test_git_install_leaves_team_codex_skills_visible`). 팀 커밋형 등록(`$CLAUDE_PROJECT_DIR`)은 P6 | #42·#270 |
| `AGENTS.md`·`CLAUDE.md` | fresh install 무변경; `--migrate-root-context` 명시 시에만 receipt 소유 블록 정리, 사용자 바이트·import 보존 | #228·#335·#172·#184·#201 |
| `<common>/agent-flow/`·사용자 상태 루트 | git 밖 | #27 |

---

## 5. 수명주기

### 5.1 install 알고리즘 (순서가 계약)
1. **인자**: `af install [--root <dir>] [--profile <id>…] [--hosts claude,codex,omp] [--no-hooks] [--ci] [--force-managed] [--migrate-root-context]`; 지름길 `agent-flow <dir>`·`agent-flow .`(known subcommand 우선, 없는 경로는 설치로 읽지 않음 #200). `--help`는 root 오류보다 먼저 usage만·무기록, 모르는 인자·값 없는 옵션 거부(#187). `--root`는 그 경로 또는 실패(#155).
2. **대상 판정**(§4.6)·HOME 판정(§4.7).
3. **(인터프리터 선택 없음.)** 대신 **origin 자기 검증**: `current_exe()` 바이트의 sha256이 바이너리에 내장된 자기 digest 목록(릴리스 `SHA256SUMS`에서 빌드 시 주입 — 자기 digest는 빌드 후에만 알 수 있으므로 `cargo auditable`식 trailer 또는 별도 `af.sha256` sidecar 비교 `[추정]`)과 다르면 경고(개발 빌드) 또는 `--ci`에서 거부.
4. **lease·활성 run**: `<common>/agent-flow/install.lock`(비git은 `<root>/.agent-flow/install.lock`) inode 결속 lease(#140·#226; `AGENT_FLOW_INSTALL_LEASE_FD` 상속은 실제 잠긴 fd만). 활성 claim → `rc≠0 "active run …"`, **쓰기 0**(#216). run 생성과 상호배제(`test_install_and_run_creation_are_mutually_exclusive`).
5. **기존 설치본**: v1 kit.json → 거부(P8); 손상 kit.json/receipt → 멈춤·보고(#172·#64); `installed_at` 보존.
6. **계획(dry)**: receipt 대조로 파일별 처분(§4.4); host 등록 파일은 일반 파일만, symlink/FIFO 거부(#226·#295); host skill root symlink 건너뜀(#4); profile 감지(#10)·`generic` 상시(#147); 외부 skill vendoring 없음(#32).
7. **쓰기**(원자적 publish = 임시 + rename + fsync, symlink 경유 금지, 소유자 증명 #226·#176): `bin/af` 사본(0755) → `bin/agent-flow` hardlink → `profiles/` → `skills/`·`templates/` → host 등록 merge(managed 항목만; Codex broad trust 제거) → OMP extension 생성 → entry 링크 → `.git/info/exclude` → `<common>/agent-flow/gitconfig`(G21) → **kit.json 마지막** → receipt. 중단 시 이전 설정이 계속 읽히고 재개가 사용자 변경을 보존(`test_interrupted_publish_keeps_the_previous_config_readable`·`test_recovery_preserves_post_crash_user_changes`).
8. **자기 검증**: `verify_managed_hooks(root)` 위반 0이어야 rc 0; 위반이면 되돌리지 않고 rc≠0 + 목록.
9. **출력**: 설치 root 배너(#158), 변경·보존·백업 목록, stale 여부, root 문서 무변경 명시(#228).
10. **실행하는 외부 프로그램**: pin할 git(`--version`·`rev-parse`), uv·node(`--version`, (ii) 관측), provider CLI `--version`((iv) pin). **대상 디렉터리 안의 파일은 어떤 것도 실행하지 않는다**(#200 `node` 거부의 일반화, #146).

### 5.2 업그레이드
origin 교체(`npm i -g agent-flow@<ver>` 또는 `npx agent-flow@<ver>`·새 release tarball) → leader에서 `install`(설치본 `af install`은 origin 위임 #368). §5.1 그대로. 활성 run이 있으면 쓰기 0 거부; 진행 중 run은 `bundle.pinned`·설치본 바이너리 그대로 끝까지(§15). stale 경고는 차단 없음(v1 `test_install_records_a_kit_source_digest_and_warns_when_stale`). 재설치는 미편집 관리 파일만 갱신(#1·#156), 진행 run의 pin 교체 없음(#265).

### 5.3 롤백
구버전 origin으로 `install`. receipt가 "더는 배포하지 않는 자산"을 백업 뒤 prune. ledger `schema`가 설치본보다 높은 run은 `blocked(schema_ahead)`, 복구 명령 통과(§5·§15); 같거나 낮으면 재개(N-1). 백업 자동 복원 없음.

### 5.4 제거
`af uninstall [--root <dir>] [--purge-state]`: 활성 run → 거부. receipt 기록 파일만 삭제(사용자 편집본 보존+보고), `bin/`·kit.json·receipt 삭제, managed 등록만 제거(custom 보존 #42), OMP extension·entry 링크·exclude 자기 항목 제거, `<common>/agent-flow/gitconfig`·`install.lock` 삭제. `*.local.yaml`·`project.yaml`·`local-skills/`·`backups/` 보존. runtime root(ledger·archive)·중앙 ws는 `--purge-state`에서만, 활성 run·미머지 ws 없을 때만(§7.5, `--force` 없음). 전역 wrapper 제거는 npm 쪽(설치본과 무관).

### 5.5 활성 run 중 차단 (§15·G24)
install·uninstall·`--migrate-root-context`·provider 재pin은 설치 등급 쓰기이며 활성 run이면 쓰기 0 거부, 예외 없음. 설치본·claim 소실 run도 같다 — 출구 `abort` → 재설치 → `start --reuse-existing-worktree`(#116). lifecycle 명령은 installer repair·root migration을 실행하지 않는다(#200·#215).

### 5.6 다중 프로젝트·다중 kit 버전 공존
- 프로젝트마다 `.agent-flow/bin/af` 사본과 kit.json → 같은 머신에서 프로젝트별 다른 버전이 동시에 돈다(I1). origin 버전은 설치 뒤 무관.
- 특정 버전 설치는 `npx agent-flow@<ver> install`(캐시 origin; 이후 설치본 `install` 위임은 불가 → 진단) 또는 release tarball 경로의 바이너리로 `install`(`kit_origin.kind=path`).
- 같은 프로젝트에 v1 kit과 v2 kit 공존 없음(`.agent-flow/`·kit.json 하나). §20 "제품에서는 v1 runner와 병행"은 **프로젝트 단위 선택**(P8).
- 중앙 ws 루트는 repo identity로 분리(v1 `test_repository_ids_separate_clones_with_the_same_directory_name`).

### 5.7 CI에서의 설치 — pin과 4등급
```yaml
- uses: actions/checkout@v4
  with: {fetch-depth: 0}                       # shallow는 start가 거부(§7.1·§16)
- run: |
    curl -fsSLO "$AF_RELEASE/af-$AF_VER-x86_64-unknown-linux-musl.tar.gz"
    echo "$AF_SHA256  af-$AF_VER-x86_64-unknown-linux-musl.tar.gz" | sha256sum -c
    tar xzf af-$AF_VER-*.tar.gz && ./af install --root . --ci --hosts claude   # 또는: npx --yes agent-flow@$AF_VER install --root . --ci
- run: |
    .agent-flow/bin/af start --composition core-stage1 --no-approval --budget "$AF_RUN_BUDGET_USD" \
    && .agent-flow/bin/af run-tasks --until-idle && .agent-flow/bin/af verify-done   # §16: 0=done 2=blocked 1=error
- run: .agent-flow/bin/af export --run "$RUN_ID"
```
- `--ci`: TTY·host env 없는 principal 기록(`--no-approval` 허용 조건 §6), worker host만 등록, root 문서 무변경, 기계 출력, origin 자기 digest 불일치는 거부(§5.1 (3)). `start` 뒤 checkout 무변경 전제(D13)이므로 install은 `start` 전.
- **pin과 4등급**: 받은 tarball은 **설치기이자 (i) 바이너리의 원천**이다. CI가 checksum으로 검증하고 install이 `kit_origin.sha256`·`binary.sha256`을 기록해 `af export`가 싣는다 → 4등급 (i)의 "sha256 pin + 실행 전 검증"이 CI 입구에서 사람이 적은 digest로 시작한다. attestation 검증(`gh attestation verify` `[추정]`)은 6단계(P7). `npx` 경로는 정확 버전 pin + npm provenance.
- harness arm(§5·§17): project 내 `.agent-flow/runs/` 매핑은 harness 전용 옵션(일회용 checkout).

---

## 6. kit 소스 저장소 레이아웃 (1단계 scaffold)

### 6.1 루트
```
agentFlow/
  Cargo.toml                 # [workspace] members = crates/*, workspace.package.version = "2.0.0-alpha.0"
  Cargo.lock                 # 커밋
  rust-toolchain.toml        # channel = "stable" 고정 버전 (= MSRV)
  deny.toml                  # cargo deny: licenses·advisories·bans(네트워크·async crate 금지)
  crates/af-{core,git,boundary,sandbox,evidence,install,review,cli}/
  assets/                    # 바이너리 내장(include_dir): profiles/ skills/ templates/ compositions/ pricing.json host-templates/{omp-extension.ts.tmpl, claude-hooks.json.tmpl, codex-hooks.json.tmpl, code-reviewer.md}
  npm/                       # wrapper: package.json(optionalDependencies 4), bin/agent-flow.js, platform/<target>/package.json 템플릿
  tests/                     # pytest black-box guard. pyproject.toml(requires-python >=3.11), uv.lock(dev), conftest(AF_BIN 또는 cargo build --release 산출물)
  tools/ evals/ docs/ references/ maintainer/   # 비배포(#339·#230·#317)
  .github/workflows/{ci.yml, release.yml}
```

### 6.2 crate 책임(§2.5)과 경계 guard
- `af-core`: IO 금지(`test_af_core_has_no_io_imports`: 소스에 `std::fs`·`std::env`·`std::time`·`std::process`·`std::net` 없음). `next()`·ledger 레코드 타입(serde, `deny_unknown_fields`)·hash chain·projection·render.
- `af-boundary`: 셸 낱말 파서(#203·#373 전 사례를 pytest 데이터 테이블로)·2규칙·lifecycle 면제 집합 {`status`,`continue`,`run`,`start`} 상수·이름 집합 {`agent-flow`,`af`}·`launcher_as_bare`·own-abort·tripwire. `test_lifecycle_exemption_stays_narrow`는 바이너리에 `af boundary --dump-constants`(진단, 쓰기 없음)를 두어 black-box로 읽는다.
- `af-sandbox`: landlock(allow-list profile 2종·ABI probe)·seatbelt(`sandbox-exec`)·`pre_exec`·pgid·start_time(Linux `/proc`, darwin `proc_pidinfo`).
- `af-install`: §5.1. `af-cli`: 서브커맨드 라우팅, `hook <name>`, known subcommand 집합 export.

### 6.3 배포 자산 / 배포 제외
| 트리 | 바이너리 내장 | 설치본 추출 | 비고 |
|---|---|---|---|
| `assets/profiles/**` | 전체 | 감지 스택 + generic | #147 |
| `assets/skills/**`·`templates/**` | 전체 | profile scope / 전체 | #108·#101 단일 원천, #377 일반화 |
| `assets/compositions/**`·`pricing.json` | 전체 | 없음(5단계 로컬 그래프는 사용자 소유) | §10.3·§10.4·§10.6 |
| `assets/host-templates/**` | 전체 | 생성물만(OMP ts·등록 fragment) | #195 |
| `tests/`·`tools/`·`evals/`·`docs/`·`references/`·`maintainer/`·`npm/` | 없음 | 없음 | #339·#230; v1 `scripts/` harness 사고 재발 방지 |

### 6.4 `KIT_SOURCE_DIGEST_ROOTS` / `RECORDED_KIT_ASSET_TREES` / digest
- `kit_source_digest = sha256(origin 바이너리)`(내장 자산 포함이므로 단일 값). `KIT_SOURCE_DIGEST_ROOTS = ("crates", "assets")`는 **빌드가 내장하는 소스 트리의 열거 guard**로 남는다: `test_package.py::test_embedded_asset_list_equals_assets_tree`(`af kit assets --list` ⊆⊇ `assets/**`), `test_package.py::test_harness_and_references_are_not_embedded`.
- `RECORDED_KIT_ASSET_TREES = ("profiles", "skills", "templates")` + `bin/af`·`bin/agent-flow` → receipt. 런타임 트리·hook 스크립트 receipt는 없다(바이너리 digest 하나).

### 6.5 CI 잡
| job | 내용 | required |
|---|---|---|
| `rust` | `cargo fmt --check`·`clippy -D warnings`·`cargo deny check`·`cargo test`(unit·proptest) | 예 |
| `build` | 4타깃 release 빌드(linux musl ×2는 ubuntu, darwin ×2는 macos runner), 크기·기동(`hyperfine` `[추정]`) 기록 | 예(linux) / macOS 2순위 |
| `python-minimum`(3.11)·`pytest-3.12`·`pytest-3.13` | pytest black-box guard 전체(`AF_BIN`=build 산출물), INV property 100 replay | 예(3.11) |
| `install-smoke` | 산출물로 `af install --root <tmp git repo>` → `af status` rc 0, kit.json digest == 산출물 sha256, `verify_managed_hooks` 위반 0, npm wrapper로 같은 설치 1회 | 예 |
| `landlock` | ubuntu-24.04 ABI probe + fixture reviewer done 경로(§20) | 예(§16.1) |
| `release`(태그) | §3.4 | 수동 승인 환경 |

---

## 7. 1단계 최소 범위

| 기능 | 1단계 | 미루는 단계·사유 |
|---|---|---|
| Rust workspace scaffold(§6) + pytest harness(`AF_BIN`) + CI(§6.5) | **포함** | — |
| `install`(§5.1 전부)·`uninstall`(상태 보존 기본)·`agent-flow <dir>` 지름길·`--help` 무기록·origin→설치본 exec | **포함** | — |
| 바이너리 사본·hardlink·kit.json schema 2·hook integrity(부재·교체·권한·등록 문자열) | **포함** | — |
| host 등록: Claude(필수)·Codex·OMP 등록·extension 생성·entry 링크·exclude | **포함** | Codex `run-command` bridge 인증 → 3단계(G16) |
| hook 8종(§4.5 단계 1) | **포함** | `record-skill-read` → 5단계 |
| profiles 내장 카탈로그 + scope 추출 + `.local.yaml` + 거부 규칙 + `test_paths` | **포함** | — |
| skills: entry `agent-flow` + `core-stage1` 참조 skill + manifest | **포함(최소)** | `skills.install` 전체·외부 라우팅·`skills sync` → 5단계 |
| compositions 내장 `core-stage1`·`enabled.json`·`eval_status.json` | **포함(내장만)** | registry·로컬 그래프 → 5단계 |
| `<common>/agent-flow/gitconfig` + digest | **포함** | — (G21) |
| provider CLI 경로 pin(iv)·toolchain pin(ii) | **포함** | — (G4) |
| stale 경고·`--ci`·origin 자기 digest·`kit_origin.sha256` | **포함** | attestation 검증 → 6단계 |
| npm wrapper + GitHub Release 워크플로(linux musl ×2) | **포함** | darwin 2타깃은 2단계(macOS 2순위), PyPI wheel 2단계 선택, brew 6단계, plugin 보류, v1 migration 6단계 |
| local skill 사본·machine config carry를 task ws에 | 제외 | 3단계(#362·#142) |
| 상태 루트·runtime root·중앙 ws 루트·legacy 위치 인식 | **포함** | — (G17) |

---

## 8. 대안 기각 사유
- **Python 런타임**(§2.7): L1 지배항(도구 호출당 ≈0.3s 기동)과 L3(차단 가능한 (ii) 요소·인터프리터 간접 사고 계열·host 머신의 3.11 부재)이 남는다. 1단계 속도 우위는 2단계 측정을 앞당기지 못한다(§17).
- **TypeScript(Node)**: flock 없음(#124 inode lease를 core API로 못 만듦), Landlock·darwin start_time FFI, 기동 40–48ms, v1이 #177·#164로 Node를 hook 경로에서 뺀 역사.
- **Bun 단일 바이너리**: 기동 3.9ms로 경쟁력이 있으나 flock·Landlock·`proc_pidinfo` 전부 `bun:ffi`, 바이너리 수십 MB, 보안 경계 런타임으로서의 성숙도 `[추정]`. Rust에 모든 기준에서 strictly dominated(개발 속도 제외).
- **Python 코어 + Rust hot-path**: hot path(PreToolUse 판정)는 셸 낱말 파서·binding 조회·`launcher_as_bare`를 CLI(`_foreign_checkout_target`·own-abort)와 공유하므로 두 언어 구현 = v1 parity 함정(#88·#103·#166·#195)의 재현. Rust helper를 Python이 호출하는 "가속기"는 언어 결정이 아니며, 그 형태도 (i) 등급 파일이 둘이 돼 pin·digest·placement가 늘어난다.
- **npm 없이 release tarball만**: zero-install 1줄이 사라지고 host 머신의 Node를 쓰지 않는 이유가 없다. 반대로 **npm만**(Release 없음)은 canonical digest의 출처가 npm 레지스트리에 종속된다.
- **전역 origin 바이너리를 launcher가 직접 exec**(복사 없음): #164 위반, `npm i -g` 한 번으로 모든 프로젝트의 활성 run이 `blocked(hook_integrity)`(brew #269 재현), 프로젝트별 버전 공존 불가(I1).
- **`.agent-flow/runtime/` 트리 유지(바이너리 + 자산 디렉터리)**: 자산을 바이너리 밖에 두면 digest root가 둘(바이너리·자산 트리)이고 stale·receipt·tripwire 범위가 늘어난다. 내장이 (i) 등급을 파일 하나로 만든다.
- **런타임 digest를 `bundle.pinned` drift 축에**: 리뷰 D11 기각 사유 그대로. 변조는 hook integrity, 정상 변경은 install 차단.
- **kit.json을 runtime root(checkout 밖)에**: hook이 자기 경로(`current_exe` → `.agent-flow/`)에서 설치본을 찾는 규약·#314 경계·G24 복구가 전부 leader `.agent-flow/` 전제.
- **host 등록을 `settings.local.json`·상대 명령으로**: #42 cwd 독립 + 정확 일치 + 세 host 동형(#295)을 깨거나 host별 분기. P6 보류.
- **전역 `af` bin**: 다른 `af` 도구와 충돌, 프로젝트 밖 bare `af`가 lifecycle 면제 이름이 됨.
- **install 시 프로젝트 setup 실행**(`uv sync`·`npm install`): #146·#200. 프로젝트 도구는 verify checkout에서 대상 sha로부터(G4 (iii)).

---

## 9. 공격면

| 공격 | 1단계 방어 | 잔여·단계 |
|---|---|---|
| launcher(바이너리) 위조·교체(`.agent-flow/bin/af`를 worker가 덮어씀) | R1 리터럴(인수·리다이렉션 자리의 설치 경로 차단, #372); 동적 경로 쓰기는 leader tripwire(설치본 감시, stamp cache) + 매 `continue`·`status` integrity(`binary.sha256`·`aliases`); own-abort는 설치 기록과 같은 바이트일 때만(#371) | 1단계 worker는 OS 강제 없음(D15) — 탐지 뒤 `blocked(hook_integrity)`. 3단계 sandbox는 `<checkout>/.agent-flow` 쓰기 거부(#314) |
| hardlink 분리 공격(`bin/agent-flow`만 교체) | aliases 각각 digest; 둘 다 `O_NOFOLLOW`로 열어 검증 | — |
| PATH 하이재킹(`af`·`agent-flow` 심기) | 등록 명령은 절대 경로(#177 의도); bare 이름은 own-abort 특권 없음(#371); entry skill은 설치본 `.agent-flow/bin`을 PATH 앞에 | bare `af`/`agent-flow`의 lifecycle 4동사 면제는 §6 수용 위험 |
| 인터프리터 교체 | **해당 없음**(인터프리터 없음) — v1·Python안의 `apt upgrade python3`→run 사망 경로 소멸 | glibc 교체도 무관(musl static) |
| origin(npm 패키지·tarball) 변조 | wrapper의 digest 목록 대조, Release `SHA256SUMS`, install 시 origin 자기 digest, `kit_origin.sha256` 기록 | attestation 검증 6단계 |
| cargo 의존 공급망 | `Cargo.lock` 고정·`cargo deny`·`cargo auditable`·네트워크/async crate 금지·직접 deps ≈12 | `cargo vet` 도입 여부(P13) |
| 동적 로딩·cwd 설정 파일 | 없음(플러그인·dlopen·cwd rc 파일 없음); 자산 내장 | — |
| HOME 오판 | §4.7 규칙, 분기 하나 | — |
| worktree 안 `kit.json` 심기 | leader 설치본만(`test_worktree_local_kit_json_does_not_shadow_the_leader_install`) | — |
| host 등록 파일 변조(삭제·unapproved 추가·명령 치환) | #100·#102·#103 guard 전부, 자동 복구 없음 | hooks 비활성 설치본은 run 거부 |
| symlink 경유 쓰기 | 일반 파일만·O_NOFOLLOW·소유자 증명(#176·#226·#4·#155) | — |
| Codex trust 확대 | 제거만(#44) | — |
| install 대상 안 실행 파일 | installer는 대상 안 파일을 실행하지 않음(§5.1 (10)) | provider `--version`은 PATH 실행(install 시점) |
| 상태 루트 탈취 | `unsafe parent` 거부·0700(#161) | — |
| `.agent-flow/`를 추적하는 저장소 | 경고(원장 #314 보충) | 거부 여부 미정(1단계 경고) |

---

## 10. 결정 필요 항목

| # | 항목 | 추천 | 대안 |
|---|---|---|---|
| P0 | **구현 언어** | **Rust 단일 바이너리**(§2.4) | Python(§2.7 치환으로 이 문서 성립) |
| P1 | npm 패키지 이름·버전 줄 | `agent-flow`(가용 시) / `@agentflow/cli`; 플랫폼 `agent-flow-<target>`; `2.0.0-alpha.<n>` | — |
| P2 | 전역 `af` bin | **두지 않음** | 전역 `af`(충돌·면제 확대 수용) |
| P3 | 바이너리 자기 digest 검증 방식(§5.1 (3)) | sidecar `af.sha256` + `cargo auditable` 의존 목록 | 자기 검증 없음(Release checksum만) |
| P4 | macOS 타깃 시점 | 2단계(개발자 로컬 2순위) | 1단계 포함(macos runner 비용) |
| P5 | 사용자 상태 루트 | `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `~/.local/state/agent-flow`; v1 위치 인식만 | v1 그대로(`$XDG_STATE_HOME` 직접·`~/.agent-flow`) — 정본 §3·§5 불일치 정정 필요 |
| P6 | host 등록 팀 커밋 가능성 | 1단계 기계 로컬(절대 경로) | `$CLAUDE_PROJECT_DIR`·`settings.local.json`(세 host 동형 필요) |
| P7 | 공급망 검증 단계 | 1단계 checksum + digest 기록; attestation 검증·PyPI wheel 2–6단계 | 1단계부터 attestation 필수 |
| P8 | v1 설치본 관계 | v2 install은 v1 kit.json 거부; migration 6단계; "병행"은 프로젝트 단위 | 같은 프로젝트 공존(기각 권고) |
| P9 | 바이너리 digest 대조 시점 | `start` + 매 `continue`(stamp cache) | `start`만 |
| P10 | Homebrew | 6단계, release 바이너리 formula | 폐지 |
| P11 | Claude plugin | 보류; 둔다면 안내만(#228) | — |
| P12 | 비git install | 허용(경고) + `start` 거부 | install도 거부 |
| P13 | `cargo vet` 도입 | 2단계 | 1단계 |
| P14 | YAML crate | `saphyr`(이벤트 파서, #300 구현) `[추정]` | `yaml-rust2` / 자체 서브셋 |

---

## 11. 정본 반영 시 바뀌는 절(채택 시)
§2.6 표 전부 + §3 개념 모델 Repository 행(상태 루트 문구 → runtime root + 사용자 상태 루트 P5) · §6(`install`·`uninstall`·`doctor`·`hook` 동사는 lifecycle 면제 밖·설치 등급; 설치본 밖 호출의 exec 규칙) · §7.2 보호 집합 (a) 목록 · §10.4·§10.6(`KIT_SOURCE_DIGEST_ROOTS`를 §6.4 정의로; 자산 내장) · §11(skills 원천 `assets/skills/`) · §13(kit.json schema 2 = 4등급 pin 기록의 단일 위치) · §15(채널·업그레이드·롤백·제거 §5, 버전 §3.4) · §16(CI 설치·`--ci`·공급망 §5.7) · §18.2에 G25 "구현 언어·배포 채널·설치 레이아웃" 행 · §19 테스트 전략에 "guard는 pytest black-box, Rust unit·proptest는 보조" · §20 1단계 산출물에 §7 표 · §21 `[추정]` 추가 · AGENTS.md 환경 줄·L23(§2.6).

---

## 12. 회귀 원장 처분표 (이 제안이 건드리는 항목)

`#N — 유지|변경(사유)`. "유지"는 v2 `tests/`에 같은 의미의 black-box pytest guard를 먼저 쓴다. 변경은 대응표 비고에 사유를 적는다.

| 원장 | 처분 | 근거 |
|---|---|---|
| #4 | 변경(진입점 1) / 유지(묵시 덮기·symlink 밖 쓰기 금지) | §3.3 |
| #10·#11·#12·#17·#22·#24·#32·#43·#64·#69·#71·#83·#95·#98·#101·#106·#107·#108·#147·#155·#156·#157·#168·#172·#175·#176·#181·#184·#187·#189·#201·#228·#231·#233·#242·#265·#266·#335·#342·#390 | 유지 | installer 영역 그대로(§4.4·§4.5·§5.1) |
| #15·#19·#27·#29·#116 | 유지 | §4.6·§4.7 |
| #16 | 유지 | `run install` alias |
| #38 | 유지 | 해석기 하나 |
| #39·#42·#44·#50·#52(superseded)·#54·#81·#100·#102·#103·#146·#160·#169·#195·#197·#203·#215·#270·#295·#318·#319·#327·#328 | 유지 | §4.5 hook 집합·등록·integrity(MANAGED = 서브커맨드 이름 + 바이너리 digest) |
| #62 | 유지(공허 참) | JS 진입점 없음 |
| #80·#88 | 유지 / 변경(Node projection·resolver 없음) | §3.3 |
| #85 | 유지 | `tests/pyproject.toml` pytest 비병렬 기본 |
| #87·#89·#165·#222·#371·#372·#373 | 유지 | launcher = bare, own-abort, 2규칙·4동사 불변; `${0%/*}` 규칙은 명령 텍스트 일치로 동치(§4.2) |
| #112·#122·#123·#124·#128·#140·#226 | 유지 | lease·atomic·installed_at(Rust `rustix` flock) |
| #137 | 변경(래퍼 없음 → origin/전역 바이너리가 설치본으로 exec) | §3.3 |
| #138 | 유지(all phase) / 변경(JS 없음) | §3.3 |
| #151 | 유지(실행 코드가 env로 바뀌지 않음·내용 교체 탐지) / 변경(인터프리터 항 공허) | §4.2 |
| #158 | 변경(resolver 1) / 유지(컨테이너 설치 금지) | §3.3 |
| #164 | 유지 — K3이 이 계약의 실현 | §2.4 정정 2 |
| #166 | 변경(파서 1) / 유지 | §3.3 |
| #177 | 유지(의도: hook은 PATH·하드코딩 경로 아닌 설치 절대 경로) / 변경(portable launcher sh·pin 인터프리터 공허) | §4.2 |
| #200 | 변경(Node 위임 → 같은 바이너리) / 유지 / 일반화(대상 안 실행 금지) | §3.3·§5.1 (10) |
| #216 | 유지 | 활성 run 중 install 쓰기 0 |
| #218 | 유지 | legacy 빈 디렉터리 선생성 금지 |
| #230·#317·#339 | 유지 | 배포 제외(§6.3) |
| #269·#279 | **변경(venv·인터프리터 없음; brew는 6단계 바이너리 formula)** | §2.6·§3.3 |
| #286·#377 | 변경(r2 G4 그대로) / #377 "wheel에 진입 스킬" → "바이너리에 내장" 일반화 | §6.4 |
| #300 | 유지(Rust 이벤트 파서로 중복 키·비문자열 키·merge 거부) | §4.5 |
| #314·#315·#330 | 유지 + 빈틈 해소(XDG 부재·`HOME=""`) | §4.7 |
| #329 | **변경(제품 런타임에 Python 없음; 하한은 guard·harness·(iii)에만)** | §2.6 |
| #333 | **변경(공허: kit 소유 gate는 바이너리 서브커맨드, checkout 코드 로드 경로 없음)** — 대체 guard `test_kit_gate_never_loads_code_from_the_checkout` | §2.6 |
| #345·#363 | **유지(되살아남: Cargo.toml ↔ npm 5 패키지 버전 일치, 릴리스 stamp)** | §3.3·§3.4 |
| #354 | 유지 | Codex 암묵 카탈로그 제외 |
| #362 | 유지(3단계) | task ws local skill 사본 |
| #368 | 유지(origin 위임·digest·갱신은 run 종료 후) / 변경(Python pin 삭제) | §4.2 |
| #382 | 유지(router 1) | §3.3 |
| #406 F1 | 유지 | sandbox 없음 → review_unavailable·배너 |
| `test_cli.py:4810`(원장 번호 없음, #200 계보) | 변경(npm wrapper가 `agent-flow` 이름 소유; 런타임은 하나) | §3.2 |
| G4·D7(r2) | 변경((ii) integrity 예외 삭제 — 차단 가능한 (ii) 요소 0) | §2.6 |
| G10(r2) | 변경(범위 축소: guard·harness·(iii)) | §2.6 |
| G6·D2(r2) | 유지(구현 수단만 `landlock` crate + `pre_exec`) | §2.6 |
