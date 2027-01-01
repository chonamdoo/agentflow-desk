# 구현 언어·배포 채널·설치 레이아웃 결정 — Rust 단일 바이너리 · GitHub Release + 설치 스크립트(npm은 보조) · 설치본은 git-private `<common>/agent-flow/kit/` · launcher = 바이너리 (§6·§7.2·§9·§13·§15·§16·§18·§20 개정)

상태: **r1 (r0 + 리뷰 G·H 반영, 채택)**. 사용자 승인("추천대로 진행")에 따라 정본(`docs/design/agent-flow-v2-design.md`) §3·§5·§6·§7.2·§7.3·§9·§10.4·§10.6·§11·§13·§14.1·§15·§16·§16.1·§18·§18.2·§19·§20·§21과 `AGENTS.md`(환경 줄·4등급 줄)에 반영했고(설계 **v2.5**), 대응표(`docs/regression-ledger/v2-mapping.*`)의 installer·hooks-host·gates·release 행과 1단계 분할(`1a`/`1b`)을 맞췄다. 이 문서는 근거 기록으로 남는다. 사용자가 직접 확정한 것: **P15**(architecture-lint는 1단계 gate 집합에서 제외), **G25**(PR lifecycle 경계 = 별도 PR run, 6단계). 사용자 확인이 아직 필요한 것은 §10 "확인 필요" 열(P16·P5·P4·P14 잠정 기본값).
입력: r0, 적대적 리뷰 G(GPT-6.1-sol, 22건 + 결정표)·H(Fable 5.1, 1-1~5·2-1~11·3-1~5·4-1~3·§5 빠진 결정 7건 + 결정표), 정본 v2.4, r2(`stage1-gaps-recommendation.md`), §10 r1(`composition-graph.md`), 대응표, `AGENTS.md`, 에픽 `agentFlow#2·#3·#4·#5`(REST로 본문 확인), `references/v1@b421c977/`(읽기 전용 — 원장·guard 원문·profiles·hooks·SKILL.md). 리뷰 지적은 전부 원문과 **이 컨테이너의 실측**(§0.1)으로 다시 확인했고 처분표는 §13에 있다. `[추정]` = 코드·문서에서 도출했으나 실행으로 확인하지 않음.

**전제(코디네이터·사용자)**: 프로덕트 수준. v1 코드 재사용 없이 새로 만든다(계약 테스트만 black-box로 이관). 원칙 7 "arm과 제품은 같은 코드"는 harness가 **같은 빌드**를 구동한다는 뜻이지 언어 요구가 아니다 — `arm_compare.py:2617`·`:278`은 명령 **이름** `agent-flow`에 걸린다.

## 0. 핵심 결정 (요약)

| # | 결정 | 근거 절 |
|---|---|---|
| K1 | **구현 언어 = Rust 단일 바이너리 `af`**(static musl, 인터프리터·glibc 불요). hook·판정기·launcher·설치기·제어기가 한 바이너리의 서브커맨드. guard는 **pytest black-box**. 결정 요인은 **L3(인터프리터 간접·런타임 하한 소멸)·L4(crate 경계로 INV-1 강제)·단일 툴체인**이고 L1(기동)은 보조 근거(G12·H1-1 수용: hook은 병렬 실행, 실측 도구 호출당 Rust ≈17ms / Python ≈170ms — 둘 다 예산 안) | §2 |
| K2 | **채널**: canonical = GitHub Release(`af-<ver>-<target>.tar.gz` + `SHA256SUMS` + attestation). **1a primary = 설치 스크립트 `install.sh`**(Release에서 받아 `SHA256SUMS` 대조, 버전 인자, `~/.local/share/agent-flow/versions/<ver>/af` + launcher `~/.local/bin/agent-flow-kit`). **npm은 1b 보조 채널**(패키지 `agent-flow-kit@2`, lifecycle script 0·플랫폼 바이너리 동봉·정확 버전 pin). CI는 tarball + 사용자가 적은 checksum. "host 머신에 Node가 반드시 있다"는 r0 근거는 철회(G13·H1-2) | §3 |
| K3 | **전역 실행 파일 이름 = `agent-flow-kit`**(install.sh·npm bin 공통; v1 npm 계보). 전역 `agent-flow`·`af`는 두지 않는다 — 병행 기간 같은 머신의 v1 `agent-flow`와 이름을 다투지 않는다(H2-2, `test_cli.py:4810` **유지**). 설치본 launcher 이름 `{af, agent-flow}`는 그대로 | §3.2 |
| K4 | **설치본 실행 파일·kit.json·receipt·journal·lock은 git-private `<git common dir>/agent-flow/kit/`에 둔다(P16 (B))**. leader 작업 트리 `.agent-flow/`에는 사용자 편집 대상(profiles·skills·templates·project.yaml·local-skills·backups)과 런타임 기록 경로(claim·spool·stamp cache)만 남고, `.agent-flow/bin/{af,agent-flow}`는 `<common>/agent-flow/kit/bin/af`를 가리키는 **symlink**(v1 SKILL.md의 `.agent-flow/bin` PATH 규약·harness 이름 유지). `git clean -fdx`로 실행 표면이 사라지지 않고(G24 축소), #314 "linked worktree의 kit.json이 leader를 가리지 못함"은 common dir 유일성으로 성립 | §4.1·§4.2 |
| K5 | **launcher = 바이너리 자신, 신뢰 판정은 경로 모양이 아니라 기록**. `current_exe`는 탐색 단서일 뿐(hardlink는 실행 경로를 돌려준다 — 실측). 설치본 호출 판정 = cwd의 git common dir → `<common>/agent-flow/kit/kit.json`의 `binary.path`·digest와 실행 inode 대조. 설치본 밖 호출(origin)은 대상을 **검증한 inode로 exec**하고(Linux `/proc/self/fd/N`), 설치본 부재·손상이면 `status`·`abort`만 origin 자기 코드로 runtime root에서 실행(G3·G4·H2-4) | §4.2 |
| K6 | **자기 검증은 진정성 증명이 아니다(P3 기각)**. origin 진정성은 Release `SHA256SUMS`(install.sh·CI가 **실행 전** 대조) + 2단계 `--verify-attestation`(`gh attestation verify`)로만. 설치 뒤 자기 digest 기록(`kit.artifact_digest`·`binary.sha256`)은 관측·사고 분석용. 1단계 실행 표면 무결성 검사는 **검증자 = 피검증자**(자기참조)임을 정본에 명시하고 "교체 후 반드시 blocked" 보장은 삭제(G1·G2·H2-1). 비순환 앵커 = `start` gate + §15 install 차단 + D15 명시 무강제 + 3단계 worker sandbox | §9 |
| K7 | **kit.json schema 2** = 4등급 pin 기록의 단일 위치. `kit{version,target,artifact_digest,build}`·`kit_origin`·`generation`·`binary{path,sha256,size,links[]}`·`managed_hooks`·`host_registrations{host→{file,digest,generated_from?}}`·`toolchain{git,uv,python,node}`·`providers`·`git_config_global_digest`·`root{leader,common_dir}`. OMP extension은 (i) 등급 **생성 실행 자산**으로 별도 기록(G11). v1 kit.json은 거부 + 쓰기 0(P8) | §4.3 |
| K8 | **install = 트랜잭션**: inode 결속 lease(runtime root, uninstall이 지우지 않음 G8) → **durable active-run 판정**(claim뿐 아니라 ledger tail; claim 소실·손상 = 복구 필요 ≠ inactive, G9) → install journal(세대 번호, commit 지점 = kit.json rename; 미완료 journal은 `start`·`run` 거부, 복구 명령 통과; G7) → receipt → kit.json → journal done. 실행 자산 digest 불일치는 **쓰기 전 중단·보고**(편집 자산의 보존 규칙과 분리, G10) | §5.1 |
| K9 | **4등급 재정의(언어 귀결)**: (i) kit 소유 = `af` 바이너리 + 바이너리가 생성한 host 실행 자산(OMP `agent-flow-hooks.ts`) — sha256 pin·실행 전 검증·동적 로딩 없음; (ii) host toolchain = git·uv·**python((iii) provisioning용)**·node(1b wrapper 설치 시점) — 경로 pin + digest 관측, **차단 0**(D7 예외 삭제, H3-2 수용); (iii)·(iv) 불변. G10 Python 하한은 guard·harness·(iii)의 프로젝트 하한에만 | §2.6 |
| K10 | **소스 저장소**: Cargo workspace(`crates/af-{core,git,boundary,sandbox,evidence,install,review,cli}`), `assets/`(내장), `installer/install.sh`, `npm/`(1b), `tests/` pytest(uv), 비배포 `references/·docs/·maintainer/·tools/·evals/`. `af-core` IO 금지는 clippy `disallowed-*` + `cargo deny [bans]`(grep은 보조, H1-7). `kit_source_digest` → `artifact_digest`(바이너리 식별자)와 `build` provenance 분리(G22) | §6 |
| K11 | **parity 원장 처분**: "JS와 Python이 같다"는 문장은 변경(구현 하나)이되, **행동 fixture는 유지**(#166 YAML scalar·CRLF·chomping, #195 실제 payload·exit code, #103 기록 차이 사례; G17). 되살아나는 것: 버전 두 곳 일치(#345·#363, Cargo ↔ npm 5 패키지), `test_cli.py:4810`(npm bin ≠ `agent-flow`) | §3.3·§12 |
| K12 | **1단계 = 1a + 1b**(H1-5·G15 수용). **1a** = Linux x86_64 musl 1타깃 · Release tarball + install.sh · Claude host만 · hook 5종 · install 핵심(journal·lease·kit.json·receipt 비교·심볼릭 링크·등록 1종) · ledger·해석기·verify·test_first·reviewer launcher·Landlock 2 profile · fixture reviewer `done`. **1b** = Codex·OMP 등록 + OMP TS 생성 · hook 3종(comment-checker·stop-gate·session-render) · prune·backups·`--force-managed`·root migration · uninstall · v1 잔재 규칙 · stale 경고·`doctor` · npm wrapper + linux-arm64·darwin-arm64 빌드 · `af export`. **architecture-lint는 1단계 어디에도 없다(P15, 사용자 확정)** | §7 |

---

## 0.1 이 라운드에서 실측·확인한 것 (`/tmp/afr1b`, 저장소 밖)

| 항목 | 결과 | 리뷰 지적 |
|---|---|---|
| hook 모양 실행(stdin PreToolUse JSON + kit.json 읽기 + `git rev-parse --git-common-dir` + `git worktree list --porcelain`), N=40, warm | **Rust**(`rustc -O`, std만) k=1 **7.6ms**(p95 8.6) · k=2 8.1 · k=3 8.6 · k=6 13.7(p95 16.2). **Python 3.12** `-I -P -B` + guard 모듈 10종 import + 같은 일: k=1 **69.9ms**(p95 81) · k=2 77.8 · k=3 90.2 · k=6 136.4. `/bin/true` 1.9ms | G12·H1-1 — H의 수치(7.7 / 73.9, k=6 15.0 / 116)와 일치. 도구 호출당 = Pre 단계 max + Post 단계 max(병렬): Bash 호출(Pre 2·Post 3) Rust ≈ **17ms**, Python ≈ **170ms** |
| Claude Code hooks 문서 | "When an event fires, its matching hooks run **in parallel**"; command hook 기본 timeout 600s; `${CLAUDE_PROJECT_DIR}`는 세션 시작 project root(worktree 세션에서도 main checkout). **multi r1 정정**: PostToolUse는 "After a tool call succeeds"에만 발화하고 실패는 `PostToolUseFailure{error: "Exit code N…"}` → §4.5의 PostToolUse hook 3종은 두 이벤트 모두 등록; `.claude/settings.local.json`은 hook 위치이자 Claude가 쓰면 gitignore(tracked·`.claude` symlink면 repository-supplied) — U2 로컬 등록의 Claude 예시 | H1-1 확인, P6 참고 |
| Claude Code 설치 문서 | Native Install(`curl … \| bash`) **권장**; Homebrew·WinGet·apt/dnf/apk 병기; npm 경로는 Node **22+** 필요하나 "installs the same native binary… does not itself invoke Node", 플랫폼 패키지(`-linux-x64-musl` 등)는 `optionalDependencies` + postinstall 링크; macOS signed+notarized, Linux 바이너리는 code-sign 없음·`manifest.json` GPG 서명; **Windows native 지원** | G13·H1-2·H2-11·H§5 Windows 확인 |
| Codex CLI README | `install.sh`·PowerShell·npm `@openai/codex`·brew cask·GitHub Releases `codex-x86_64-unknown-linux-musl.tar.gz` 등 5경로 | H1-2 확인 |
| `std::env::current_exe()` | hardlink로 실행 → **실행에 쓴 경로**; symlink → target | G4·H2-4 확인 |
| 바이너리 크기 | hook 모양 stub glibc 4.43MB → `strip` **398KB**; `x86_64-unknown-linux-musl` static-pie 4.62MB → **505KB**(`rustup target add` 뒤 추가 도구 없이 링크됨) | H1-6 확인(r0 "hello 4.3MB" 기준점은 strip 전) |
| crates(`cargo fetch`, 레지스트리 소스 열람) | `clap 4.6.7`: `infer_long_args`는 opt-in global setting(`clap_builder/src/builder/command.rs:1786`) — 기본 축약 없음(#371 자연 충족). `landlock 0.4.7`: `ABI` enum V1–**V9**(`compat.rs:51-81`, 개발 컨테이너 ABI 7 포함). `rustix 1.1.6`: `flock`·`openat`·`fsync`·`fdatasync`. `yaml-rust2 0.10.4`: loader가 "duplicated key in mapping" 거부(`yaml.rs:225`); `saphyr 0.0.6`: loader에 중복 키 처리 없음(이벤트 수준에서 직접 구현 필요). `include_dir 0.7.4`, `sha2 0.10.9`. `serde_yaml`은 2024-03-25 archive(확인) | P14·#371·§21 |
| 원장·guard 원문 | `test_cli.py:2895`·`:3733`: leader 설치본 있으면 managed worktree install은 **rc 0 + "worktree install skipped"**(G16 확인 — r0 "일괄 rc 2"는 오류). `test_installer_atomic_writes.py:703`: 중단된 install은 run을 막고 재개로 풀림(G7 확인). `test_hook_integrity.py:45-48`: hook 명령 문자열은 `shlex.quote`(H§5 확인). `test_host_write_boundary.py:2671-2705`: symlink된 root 디렉터리 경로는 허용, 자기 checkout 안 symlink·`~`·cwd 없는 상대 낱말 거부(H2-7 확인). `references/` 전수 grep `AGENT_FLOW_STATE_ROOT` 0건(H2-10 확인 — 신설). 배포 profile 13개 전부 `architecture-lint` gate(`required: true`)(H1-4 확인) | G7·G16·H2-7·H2-10·H1-4 |
| 에픽 본문 | #2는 `record`·`reconcile` 동사(v2.1 삭제)를 아직 인용; #5는 "Python 3.12·git ≥2.45·API 키 비전달"(정본 v2.3·§13과 불일치). 이슈 본문 정정 필요(이 PR 범위 밖) | §7.3 |

---

## 1. 요구·제약 (r0 §1에서 바뀐 것만)

- §1.1 전제 표는 r0 그대로. 바뀐 입력: 정본 §7.3 "index 경로 <1s"는 실측 수치로 대체(§2.6), §13 (ii) 예외 삭제, §16.1 환경 줄 재작성, §20 1단계 분할.
- §1.2 v1 사실에 추가: (a) managed worktree install skip의 rc는 **0**(leader 설치본 있음)/≠0(없음), (b) 중단된 install은 recovery manifest로 run 차단·재개, (c) hook 명령은 shell-quoted 절대 경로, (d) v1 npm 패키지 이름은 `agent-flow-kit`이고 bin에 `agent-flow`가 없다(`test_cli.py:4805-4810`), (e) v1 SKILL.md는 "절대 `.agent-flow/bin`을 PATH 앞에"를 요구한다(`skills/agent-flow/SKILL.md:11`).
- §1.3 평가 기준·언어 기준은 r0 그대로, 단 **L1의 가중치는 보조**로 내린다(§2.3).

---

## 2. 구현 언어

### 2.1 후보 × 기준 (r0 표의 정정분)
| 기준 | Rust | Python | TypeScript / Bun | Python 코어 + Rust 경계 모듈 |
|---|---|---|---|---|
| L1 도구 호출당 hook 지연(병렬 모델, 실측 §0.1) | ≈17ms | ≈170ms | Node ≈ Python급 `[추정]` / Bun ≈ 30ms `[추정]` | hook만 Rust → ≈17ms |
| L1 vs §7.3 예산(p95 < 2s) | 1/100 | 1/12 | — | — |
| L2 Landlock | `landlock` crate(ABI V1–V9 실측) + `pre_exec`(**unsafe**, fork 뒤 async-signal-safe 제약은 Python `preexec_fn`과 같음 — G14 수용) | ctypes syscall + `preexec_fn` | FFI | Rust 쪽 |
| L3 제품 런타임 하한 | **없음**(static musl) | host Python ≥3.11 필요 | Node ≥22(Claude npm 요구와 동일) / Bun 바이너리 | Python 하한 잔존 |
| L3 4등급 | (i) 파일 1(+생성 TS); (ii) 차단 요소 0 | (i) 런타임+launcher+hook; (ii) python integrity 예외 | (ii) node | (i) 2종 + (ii) python |
| L4 `next()` 순수성 | crate 의존 그래프 + af-core `#![no_std]`(IO가 컴파일되지 않음) | 규율 | 규율 | 경계 두 언어 |
| L7 1단계 속도 | 느림(1a 수직 경로로 위험 조기 노출, §7) | 가장 빠름 | 빠름(저수준 막힘) | 두 툴체인·두 (i) 파일·API 버전·오류 전달·Python provisioning |
| E4 구현 수 | 1 | 1 | 1 | 1(파서 중복은 **필연이 아님** — H1-3·G14 수용, r0 사유 철회) |

### 2.2 실측이 말하는 것 (r0 §2.2 정정)
- r0의 "도구 호출당 hook 6개 기동 합 ≈0.3s"는 **합산 모델이 틀렸다**: host는 같은 이벤트의 hook을 병렬로 띄우고(문서 §0.1), Bash 호출에 붙는 hook은 Pre 2 + Post 3이다(comment-checker는 Write/Edit). 실측 도구 호출당 Rust ≈17ms, Python ≈170ms. 둘 다 예산의 1/12 이하이고 모델 턴 지연 뒤에 숨는다 → **L1은 Rust 결정의 보조 근거**다.
- 남는 결정 요인: **L3**(launcher가 exec하는 인터프리터라는 차단 가능한 (ii) 요소와 v1의 인터프리터 간접 사고 계열(#151·#177·#269·#279·#329·#333·usercustomize·cwd shadow·HOME 없는 Node)이 원천에서 사라짐; host 머신에 3.11+가 없을 수 있다는 v1의 실제 문제 소멸), **L4**(`af-core`의 IO 부재를 빌드가 강제), **단일 툴체인·단일 (i) 파일**(digest root 1개).
- Rust의 `pre_exec`는 Python의 `preexec_fn`과 같은 fork-safety 제약을 가진 `unsafe` API다 — "스레드 제약이 없다"는 r0 문장은 철회(G14). 우위는 Landlock 공식 crate의 ABI probe·allow-list API를 직접 쓴다는 점뿐이다.

### 2.3 항목별 판정 (변경분)
1. **L1**: Rust > Bun > Python ≈ Node, 단 보조 근거. §7.3 행은 "도구 호출당 Rust ≈17ms / Python ≈170ms 실측(병렬), N=32 p95 < 2s 예산 유지, M4 측정"으로.
2. **L2**: 동률에 가까움(seatbelt 동일, Landlock은 crate 유무 차이).
3. **L3**: Rust 결정적 우위(위).
4. **L4**: Rust 근소 우위.
5. **L6**: "host 머신에 Node 필수"는 **사실이 아니다**(Claude native 권장, Codex install.sh/brew) → npm은 채널 선택이지 근거가 아니다(§3).
6. **L7**: Python 우위. 1a 수직 경로(§7)로 Rust 비용을 첫 2–3 PR에서 실측한다 — **재판정 조건이 아니라 기록**이다(사용자가 Rust를 확정했고, G15 "수직 경로 결과로 Rust 재판정"은 그 범위에서 기각).
7. **L8**: pytest black-box 확정(r0 그대로). property test는 `af next --ledger <file> --policy <file>` 100회 subprocess.
8. **하이브리드 기각 사유(정정)**: v1에서 셸 파서·`_launcher_as_bare`·own-abort는 **hook 쪽** 함수이고 `_foreign_checkout_target`은 **CLI 쪽**이며, #166(SKILL.md 파서: installer↔CLI)·#195(matcher 데이터)·#103(provenance)은 installer·CLI가 Python에 남는 하이브리드에서 재현되지 않는다 — r0 "parity 함정" 인용은 틀렸다(H1-3). 실제 기각 사유: 툴체인 둘·(i) 등급 파일 둘(pin·placement·digest root 증가)·`-I` Python 런타임 하한 잔존(L3)·Rust↔Python API 버전·오류 전달 계약·Python provisioning. 결정은 K1 유지.

### 2.4 잠정 결론 "Rust + npm wrapper + pytest"의 검증 (r0 정정 포함)
- 동의 1 Rust(근거 L3·L4·단일 툴체인), 동의 2 pytest. 정정 1 npm은 채널 선택이며 **primary도 아니다**(§3). 정정 2 wrapper는 hook·launcher 경로 밖(유지). 정정 3 재사용 조건 무관(유지).

### 2.5 Rust 채택 시 형상
- **바이너리 하나** `af`. 서브커맨드: 정본 §6 표 + `install`·`uninstall`(1b)·`doctor`(1b)·`hook <name>`·`kit assets --list`·`boundary --dump-constants`(진단). **`architecture-lint` 서브커맨드는 없다**(P15; 재도입은 5단계 exec 노드(T1) 또는 Rust 포팅 판정).
- workspace crate(§6.2). 직접 의존(Cargo.lock 고정·`cargo deny`·`cargo auditable`): `serde`·`serde_json`·YAML(P14: `yaml-rust2`/`saphyr` 중 #300 fixture 7종 실측 후 PR `feat/1-profile-yaml`에서 확정)·`sha2`·`hmac`·`rustix`·`landlock`·`libc`·`clap`(축약 off 기본)·`include_dir`·`uuid`(v7)·`hex`. 네트워크·async·TLS 없음.
- 빌드 타깃: **1a** `x86_64-unknown-linux-musl`; **1b** `aarch64-unknown-linux-musl`·`aarch64-apple-darwin`(macos runner 1 job, 미서명 — ad-hoc 서명 유지, 공증은 2단계 결정 P4); `x86_64-apple-darwin` 2단계. `rust-toolchain.toml` stable 고정 = MSRV. 크기 `[추정]` 3–8MB(내장 자산 ≈2.4MB 포함).
- 동적 로딩 없음(플러그인·dlopen·cwd 설정 파일). 런타임이 읽는 외부 파일: `<common>/agent-flow/kit/kit.json`·receipt, 설치본 `.agent-flow/{profiles,skills,templates,project.yaml}`, runtime root, ledger.
- harness: `--kit <path>`의 `.agent-flow/bin`(symlink)을 PATH 앞에 두고 이름 `agent-flow`로 부른다(SKILL.md 규약과 동형).

### 2.6 언어 결정이 바꾸는 정본·AGENTS.md 지점 (적용됨, v2.5)
| 지점 | 바뀐 문구(요지) |
|---|---|
| AGENTS.md 환경 줄 | 구현 Rust(stable, `rust-toolchain.toml`, 타깃 musl static), 제품 런타임 하한 없음; Python 3.11–3.13은 guard(pytest)·harness·(iii) 프로젝트 도구 용도; git ≥ 2.43; Landlock ABI ≥ 2 |
| AGENTS.md 4등급 줄 | kit 소유 "(바이너리 하나 + 바이너리가 생성한 host 실행 자산)", host toolchain "차단 없음(예외 없음)" |
| §6 `af` | launcher = 설치 바이너리(`<common>/agent-flow/kit/bin/af`), `.agent-flow/bin/{af,agent-flow}` symlink, bare 판정 = realpath·기록 일치, origin relay·복구 규칙 |
| §7.2 보호 집합 (a)·(d) | (a) 작업 트리의 편집 가능 설치 자산; (d) `<common>/agent-flow/kit/`는 설치 등급 쓰기만 |
| §7.3 hook 지연 | 실측 수치 |
| §9 Landlock | `landlock` crate + `CommandExt::pre_exec`(unsafe, async-signal-safe) + `prctl(PR_SET_NO_NEW_PRIVS)` |
| §13 (i)·(ii) | K9; 자기참조 명시 |
| §15·§16·§16.1 | 채널·업그레이드·롤백·제거·설치 위치·환경 |
| §20 | 1a/1b |

### 2.7 Python으로 결정될 경우의 차이(대안 기록)
r0 §2.7 그대로(치환 규칙). 기각 사유는 §2.3·§2.4.

---

## 3. 배포 채널

### 3.1 후보 비교 (Rust 바이너리 전제)
| 기준 | 설치 스크립트 `install.sh` | GitHub Release tarball | npm(`agent-flow-kit@2`) | PyPI 플랫폼 wheel | Homebrew |
|---|---|---|---|---|---|
| zero-install 1줄 | `curl -fsSL <release>/install.sh \| sh -s 2.0.0-alpha.3` | 2줄(`curl` + `sha256sum -c`) | `npx agent-flow-kit@2.0.0-alpha.3 install .` | `uvx --from agent-flow-kit==… agent-flow-kit install .` | `brew install` |
| 전제 | `sh`·`curl`·`sha256sum`/`shasum` | 동일 | Node 22(+optional deps 허용) | uv | brew |
| 실행 경로 오염 | 없음(origin은 설치기) | 없음 | 없음 | 없음 | 없음 |
| origin 안정 경로(#368 위임) | `~/.local/share/agent-flow/versions/<ver>/af` **안정** | 사용자 지정 경로 | 전역 node_modules(안정) / `npx` 캐시(**비안정**) | uv tool dir | Cellar |
| 공급망 | Release `SHA256SUMS` 대조 내장 | 사용자 대조 | wrapper 안 digest 목록 + lifecycle script 0 | PyPI attestation | formula sha |
| 선례 | Claude Code·Codex 권장 경로 | 대부분의 Rust CLI | Codex·Claude npm | uv·ruff | — |
| 단계 | **1a primary** | **canonical(1a)** | **1b 보조** | 2단계 선택 | 6단계 |

### 3.2 결정
- **canonical = GitHub Release**: 태그마다 `af-<ver>-<target>.tar.gz`(바이너리 + LICENSE) × 타깃, `SHA256SUMS`, `install.sh`(같은 Release의 자산; 스크립트 자신도 `SHA256SUMS`에 포함), GitHub artifact attestation `[추정]`.
- **`install.sh`(1a primary)**: (1) OS·arch 판정(Linux x86_64만 1a; 그 외 "unsupported platform: <os>/<arch>" rc 2 — Windows 포함, H§5), (2) 버전 인자(없으면 거부 — `latest` 없음, 불변 버전만), (3) tarball + `SHA256SUMS` 다운로드, `sha256sum -c`(없으면 `shasum -a 256`) **실행 전** 대조, (4) `~/.local/share/agent-flow/versions/<ver>/af`(0755) + `~/.local/bin/agent-flow-kit` symlink(Claude native installer와 같은 배치), `--prefix`로 변경 가능, (5) 아무것도 실행하지 않고 끝(`--version` 확인만). 설치 뒤 프로젝트 설치는 `agent-flow-kit install <dir>`.
- **전역 이름 = `agent-flow-kit`**(K3). bin에 `agent-flow`·`af`를 두지 않는다(P1·P2). 근거: 정본 §20 "제품에서는 v1 runner와 병행"은 같은 머신에 v1 Python `agent-flow`(console script·brew)와 v2가 공존한다는 뜻이고, 전역 `agent-flow`가 둘이면 PATH 순서에 따라 v1 프로젝트의 bare `agent-flow status`가 v2 origin으로 가서 죽는다 — `test_cli.py:4810`이 막던 사고 그대로. harness(`arm_compare.py:2617`)도 이름 `agent-flow`를 본다.
- **npm(1b 보조)**: 패키지 `agent-flow-kit`(major 2; v1 npm과 같은 이름·같은 역할 = 설치기/origin), bin `agent-flow-kit`, 플랫폼 패키지 `agent-flow-kit-<target>` 4개(이름 가용성 `[추정]`). 규칙(G5·H2-8): wrapper·플랫폼 패키지 **lifecycle script 0**(`preinstall/install/postinstall` 없음), 바이너리는 플랫폼 패키지에 **동봉**(다운로드·native build 없음), `optionalDependencies`는 **정확 버전 `=x.y.z`**, 플랫폼 패키지 부재·digest 불일치·`--omit=optional`·미지원 플랫폼은 **PATH fallback 없이 실패**(메시지에 install.sh 안내). wrapper `bin/agent-flow-kit.js`는 (1) 플랫폼 패키지 경로 → (2) 패키지에 박힌 sha256 대조 → (3) `spawnSync`(argv·stdin 투명). `npx` 일회 실행의 origin은 `kit_origin.kind=ephemeral`로 기록(#368 위임 불가 → 진단). release guard: `test_release.py::test_npm_packages_have_no_lifecycle_scripts_and_exact_platform_pins`, `test_release.py::test_npm_wrapper_fails_closed_without_platform_binary`, `test_release.py::test_only_one_runtime_claims_the_agent_flow_name`(= `test_cli.py:4810` 유지).
- **CI 기본 = tarball + 사용자가 적은 checksum**(§5.7). `install.sh`도 허용(버전 고정).
- **PyPI**: 2단계 선택(P7). **Homebrew**: 6단계 바이너리 formula(P10). **Claude plugin**: 보류(P11, #228).

### 3.3 parity 계약의 처분 — 항목별 (r0 표의 정정분; 나머지 r0 그대로)
| 원장 | 처분(r1) | 대체·유지 guard |
|---|---|---|
| #137 | 유지(의도: 투명 전달) — "래퍼 없음"이라는 r0 사유는 틀림(npm wrapper JS + origin → 설치본 **두 홉**, H3-1) | `test_install.py::test_origin_and_wrapper_forward_argv_and_stdin_to_the_installed_binary`, `test_approval.py::test_help_invocation_is_never_approval_evidence` |
| #166 | 유지(파서 1 + **행동 fixture 유지**: folded/literal/CRLF/chomping/more-indented/설치된 description 값 — G17) | `test_skills.py::test_skill_frontmatter_scalar_shapes_match_fixtures`, `test_skills.py::test_skill_metadata_parser_is_defined_once` |
| #195 | 유지(원천 = Rust 상수; OMP TS 생성) + **실제 payload fixture**(tool 이름 alternation·exit code 전달, G17) | `test_hooks.py::test_hook_accepts_host_specific_command_tool_names`, `test_hooks.py::test_omp_extension_is_generated_from_the_managed_hook_list` |
| #103 | 유지 — 기록 부재·삭제·추가·placement·잘못된 provenance 사례 각각 fixture(G17) | r0 guard + `test_hooks.py::test_each_record_difference_kind_is_a_violation` |
| #314 | 유지 + **OMP extension에 resolver·matcher 로직 0**(spawn shim)을 guard로 고정해 "Python·OMP 동일 경계"가 공허 참이 되게(H3-1) | `test_hooks.py::test_omp_extension_contains_no_resolver_or_matcher_logic` |
| #200 | 유지(`agent-flow-kit <dir>` = 같은 바이너리 `install`; known subcommand 비가림) + 일반화: installer는 대상 안 실행 파일을 **후보에서도** 배제(G6) | `test_cli_lifecycle.py::test_known_subcommand_is_never_shadowed_by_a_directory`, `test_install.py::test_toolchain_probe_never_picks_an_executable_inside_the_target_or_managed_roots` |
| `test_cli.py:4810` | **유지**(K3) | `test_release.py::test_only_one_runtime_claims_the_agent_flow_name` |
| #345·#363 | 유지(되살아남: `Cargo.toml` ↔ `npm/package.json` ↔ 플랫폼 4, 릴리스 stamp) | `test_release.py::test_npm_wrapper_and_platform_packages_match_cargo_version` |
| #329 | **변경**(제품 인터프리터 없음; guard·harness `requires-python>=3.11`; (iii) python은 프로젝트 하한) | `test_dev_config.py::test_tests_requires_python_matches_ci_minimum_job` |
| #269·#279 | **변경**(venv·인터프리터 없음; 6단계 formula는 바이너리 설치) | `test_release.py::test_brew_formula_installs_the_release_binary_digest`(6) |

### 3.4 버전·릴리스 정책
r0 그대로(`Cargo.toml` 정본, `2.0.0-alpha.<n>` → `-beta` → `2.0.0`; ledger `schema`·binding 버전은 별개 정수). 릴리스 = 태그 → 빌드(1a: linux-x64-musl; 1b: +linux-arm64·darwin-arm64) → `cargo test`·pytest → tarball·`SHA256SUMS`·`install.sh`·attestation → Release → (1b) npm `publish --provenance`(플랫폼 → wrapper 순; 부분 publish 상태는 wrapper의 정확 pin 때문에 설치 실패로 드러남 — 그것이 의도). 산출물 커밋 금지.

---

## 4. 대상 프로젝트 설치 레이아웃

### 4.1 디렉터리 트리 (leader, git 저장소)
```
<leader>/
  .agent-flow/                         # .git/info/exclude "/.agent-flow/" (#270); tracked .gitignore 불변
    bin/af, bin/agent-flow             # symlink → <common>/agent-flow/kit/bin/af (SKILL.md PATH 규약·harness 이름). kit.json binary.links
    profiles/<id>.yaml                 # 프로젝트 scope 설치 profile. receipt 대상(보호 집합 (a))
    profiles/<id>.local.yaml           # 사용자 소유 override. receipt 밖
    skills/<name>/{SKILL.md,manifest.yaml}   # 내장 자산에서 추출. receipt 대상(사용자 편집 보존 #156)
    local-skills/, project.yaml        # 사용자 소유(#95·#362·#233). receipt 밖
    templates/_shared/review/*.md      # receipt 대상
    backups/                           # 백업(미러 트리 밖, #157)
    runs/<run_id>/{active,meta.json}   # v1 형식 claim — 런타임 기록 경로(보호 집합 제외)
    skills-read.jsonl, commands-run.jsonl(호환), tripwire stamp cache   # 런타임 기록 경로
  .claude/settings.local.json          # managed 항목 merge(#42), custom 보존, 기계 로컬·untracked(multi r1 U2 — adapter register; tracked·.claude symlink면 rc 2). 1a. `.claude/settings.json`은 `--registration shared` opt-in(portable, 1b)
  .claude/skills/agent-flow            # entry 링크(host root symlink면 건너뜀 #4). 1a
  .codex/hooks.json, .Codex/agents/code-reviewer.md, .agents/skills/agent-flow     # 1b (#17·#354·#44)
  .omp/extensions/agent-flow-hooks.ts, .omp/skills/agent-flow                       # 1b, (i) 생성 실행 자산(G11)
  .git/info/exclude                    # "/.agent-flow/" + install이 만든 host 항목(중복 기재 안 함 #270)
<git common dir>/agent-flow/           # runtime root(git-private, #27·#19) — git clean으로 소실되지 않음
  kit/                                 # 설치본 (P16 (B)). 보호 집합 (d): 설치 등급 쓰기만
    bin/af                             # 설치 바이너리 사본(0755, 사용자 소유, group/other write 없음)
    kit.json                           # MANAGED 설치 기록(§4.3). commit 지점
    kit-assets.json                    # receipt(§4.4)
    install.journal.json               # 트랜잭션 journal(§5.1)
  install.lock                         # install↔run lease(inode 결속; 생성 뒤 repo 수명 동안 unlink 금지 G8)
  gitconfig                            # 제어기 소유 GIT_CONFIG_GLOBAL(G21), kit.json digest
  runs/<run_id>/{ledger.jsonl, secret, checkouts/<seq>/, cache/}   # §5·G22
  worktrees/<ws>/…                     # v1 형식 checkout manifest·claim(#140·#323)
$AGENT_FLOW_STATE_ROOT | $XDG_STATE_HOME/agent-flow | ~/.local/state/agent-flow/   # 사용자 상태 루트(P5)
  worktrees/<repo-id>/{int-<run>, t-<run>-<task>-<gen>}   # 중앙 ws 루트(#6·#153·#161; 0700, symlink·shared-write 거부)
  provider-home/<run>/…                # reviewer·verify sandbox의 provider state home(G6)
  archive/<repo-id>/<run>.tar.zst      # run 종료 archive(§5; `.git/` 제외 백업·재clone에서 I3 보존, H4-1)
```
- 없는 것: `runtime/`·`scripts/hooks/`·`bin/agent-flow-hook`·`prompts/`·`workflows/`(#242). 전체 profile 카탈로그·compositions·`enabled.json`·`eval_status.json`·`pricing.json`은 바이너리 내장(`af kit assets --list`).
- **P16 (B) 채택 근거**(H2-5): (1) `git clean -fdx`가 실행 표면·설치 기록을 지우지 못한다 — G24 복구는 "편집 자산·claim 소실" 한 종류로 줄고 재다운로드가 필요 없다; (2) `find_install_root` = common dir 해석 하나로 #314(linked worktree 안 kit.json이 leader를 가리지 못함)·#330이 구조로 성립한다; (3) runtime root는 v1 사전 차단의 "runtime state" 리터럴 보호 아래라 설치본 경로 리터럴이 공짜로 보호된다; (4) #164(repo-local)는 그대로. 비용: `.git/` 안 실행 파일이라는 낯섦, 비git 설치 불가(P12 기각과 정합), symlink 2개가 작업 트리에 남음(링크 부재는 `doctor`·재설치 복구 대상이지 integrity 위반이 아님).
- linked worktree(int·task·adopted)에는 `.agent-flow/`를 만들지 않는다(#15·#27). 받는 것: `<common>/agent-flow/kit/bin/af`를 가리키는 host hook 등록 + entry 안내 + machine config carry(#142) + local skill 사본(3단계). **등록 파일의 digest는 `ws.allocated.host_registrations{file: digest}`에 기록하고 `start`·`continue`가 leader와 같은 규칙으로 검증한다(P17)**. verify·reviewer 임시 checkout은 아무것도 받지 않는다.

### 4.2 launcher — 무엇을 pin하고 무엇으로 판정하는가
- **launcher = 바이너리 자신.** pin 대상 = (1) 바이너리 바이트, (2) kit.json이 기록한 경로·링크, (3) 등록 명령 문자열.
- **설치본 호출 판정(root 규칙, G4·H2-4)**: `current_exe()`는 **단서**다. 실제 판정은 (a) cwd(또는 `--root`)의 `git rev-parse --git-common-dir`(§7.2 env) → (b) `<common>/agent-flow/kit/kit.json` 읽기(schema·필수 필드 검증) → (c) `binary.path`를 `O_NOFOLLOW`로 열어 `fstat`의 `(dev, ino)`가 `/proc/self/exe`의 것과 같고 digest가 `binary.sha256`과 같을 때 "설치본 실행 중". 다른 경로의 hardlink·사본으로 실행되면 (c)가 실패 → **설치본 밖 호출**로 취급(아래). hook(`af hook <name>`)은 host가 절대 경로로 부르므로 같은 규칙이 적용되고, `--root`·cwd 위조는 common dir 해석이 막는다(linked worktree는 leader의 common dir).
- **설치본 밖 호출(origin·전역 `agent-flow-kit`·`npx`)**: `install`·`uninstall`·`doctor`·`--version`·`help`는 자기 코드. 그 밖의 명령은 cwd/`--root`에서 설치본을 찾아 **검증 뒤 exec**(G3): 대상 파일을 `O_NOFOLLOW|O_CLOEXEC`로 열고 소유자(= 자기 uid)·mode(group/other write 없음)·digest(kit.json `binary.sha256`)·kit.json schema를 확인한 그 fd로 Linux `execve("/proc/self/fd/N")`(검증한 inode와 실행 inode 결속; darwin은 `fexecve` 부재로 경로 exec — TOCTOU 창 수용, 2순위 `[추정]`). argv·stdin 그대로(#137). 설치본 부재·kit.json 손상·digest 불일치면 exec하지 않고: **`status`·`abort`만 origin 자기 코드로 runtime root를 읽어 실행**(복구 경로 — §14.1 "abort → 재설치"가 설치본 없이도 성립), 나머지는 "installation could not be found/verified" rc 2. origin 버전 ≠ 설치본 버전은 stale 경고만.
- **`install` 위임(#368)**: 설치본으로 부른 `install`은 `kit_origin.path`의 바이너리에 위임(설치본이 자기 자신으로 재설치하면 업그레이드 불가). `kind=ephemeral`(`npx` 캐시)·부재·설치본보다 낮은 버전이면 "`agent-flow-kit install`을 origin에서 다시"로 진단, 쓰기 0. install.sh 경로(`versions/<ver>/af`)는 안정이라 primary에서 위임이 실제로 동작한다(H2-8).
- **bare 판정(#372·#371, H2-7)**: 명령 이름 낱말을 cwd 기준 **realpath**로 풀어 kit.json `binary.path`(또는 `binary.links[]`의 원래 경로)와 같고 stamp cache digest가 일치하면 bare `agent-flow`와 동치. v1 규칙 그대로 `~` 낱말·cwd 없는 상대 낱말은 불인정; symlink된 root 디렉터리를 거친 경로는 허용. **"바이트 단위 동일" 문구 삭제**. 명령 자리 밖의 설치 경로는 R1. `hook`·`install`·`uninstall`·`doctor` 서브커맨드는 lifecycle 4동사가 아니므로 면제 없음(worker가 `af hook …`를 직접 불러도 R1 판정).
- **hook 등록 명령**: `<common>/agent-flow/kit/bin/af hook <name> [--host claude|codex|omp]`, 경로는 **shell-quoted**(공백·따옴표·특수문자; v1 `shlex.quote` 동형). 비교는 인용 정규화 뒤 realpath 비교(위 규칙과 같음). 트레일링 셸 문법·다른 경로·다른 서브커맨드는 위반. `--host`는 recorder 2종에만.
- **권한**: 0755, group/other write 비트 있으면 위반. `O_NOFOLLOW`로 열어 digest.

| pin 대상 | 기록 위치 | 검증 시점 | 변화 시 | 1단계 한계(K6) |
|---|---|---|---|---|
| 바이너리 바이트 | `binary.sha256`·`size` | run gate(`start`), 매 `continue`·`status`(stamp cache #167), relay exec 전, hook 자신 | `blocked(hook_integrity)`, 복구 명령 통과 | **검증자 = 피검증자**(같은 uid의 교체는 검증 코드를 실행하지 않을 수 있음). 비순환 앵커는 `start` gate·§15 차단·3단계 sandbox |
| symlink `.agent-flow/bin/*` | `binary.links[]` | `doctor`·`install` | 부재·target 불일치 → 재설치 안내(위반 아님); 일반 파일로 교체 → bare 불인정 + tripwire | — |
| hook 등록(이름·placement·명령) | `managed_hooks` + `host_registrations{host→{file,digest}}` | 동일(#100·#103 전 사례) | 동일 | leader 등록 파일 + P17 registered checkout |
| OMP extension 바이트 | `host_registrations.omp{digest, generated_from}` | 동일; 생성 바이트 == 설치 바이트(G11) | 동일 | 1b |
| 제어기 gitconfig | `git_config_global_digest` | `start`·`continue` | `blocked(hook_integrity)` | — |
| kit origin | `kit_origin{kind,path,version,sha256}` | `install` 위임 시만 | 진단 | — |
| git·uv·python·node 경로 | `toolchain{…}` | `toolchain.observed` fact | 차단 없음(예외 없음) | — |
| provider CLI | `providers{…}` | provenance·`cost.call` | 차단 없음 | — |

### 4.3 kit.json (schema 2)
```json
{"schema": 2, "generation": 3,
 "kit": {"name": "agent-flow", "version": "2.0.0-alpha.1", "target": "x86_64-unknown-linux-musl",
         "artifact_digest": "<sha256 of origin binary>", "build": {"commit": "<sha>", "rustc": "1.97.0"}},
 "kit_origin": {"kind": "installer|npm|path|ephemeral", "path": "/home/u/.local/share/agent-flow/versions/2.0.0-alpha.1/af", "sha256": "<64hex>"},
 "root": {"leader": "/abs/leader", "common_dir": "/abs/leader/.git"},
 "installed_at": "…", "updated_at": "…",
 "profile": {"selected": "python", "selected_by": "auto|explicit", "installed": ["generic", "python"]},
 "hooks": {"enabled": true, "hosts": ["claude"]},
 "managed_hooks": {"guard-host-worktree": {"event": "PreToolUse", "hosts": ["claude"]}, "…": {}},
 "host_registrations": {"claude": {"file": ".claude/settings.json", "digest": "<64hex>"},
                        "omp": {"file": ".omp/extensions/agent-flow-hooks.ts", "digest": "<64hex>", "generated_from": "<artifact_digest>"}},
 "binary": {"path": "/abs/leader/.git/agent-flow/kit/bin/af", "sha256": "<64hex>", "size": 6543210,
            "links": ["/abs/leader/.agent-flow/bin/af", "/abs/leader/.agent-flow/bin/agent-flow"]},
 "git_config_global_digest": "<64hex>",
 "toolchain": {"git": {"path": "/usr/bin/git", "version": "2.43.0", "sha256": "…"}, "uv": {"…": "…"},
               "python": {"path": "…", "version": "3.12.3", "sha256": "…", "selected_by": "project|uv|path"}, "node": null},
 "providers": {"claude": {"path": "…", "version": "…", "sha256": "…"}, "codex": null, "omp": null},
 "root_context": "opt-in"}
```
- **필수 필드(schema 2)**: `schema`·`generation`·`kit.{version,target,artifact_digest}`·`root`·`binary.{path,sha256}`·`hooks`·`managed_hooks`·`host_registrations`. 부재·형식 오류는 **손상**(`blocked(hook_integrity)`, install은 멈춤·보고 #172·#64). `installed_at` 부재 같은 비필수 필드 부재는 "predates …" **진단 문구**이며 실행 허용 근거가 아니다(G20).
- `kit_source_digest` → **`kit.artifact_digest`**(= origin 바이너리 sha256; 내장 자산 포함). 소스 입력(`Cargo.lock`·toolchain·`assets/**`)과의 관계는 `kit.build` provenance + 저장소 guard(§6.4)의 몫이지 digest 하나가 설명하지 않는다(G22). stale 경고는 `artifact_digest` vs origin 현재 digest.
- `toolchain.python`: (iii) provisioning(`UV_PYTHON`)용 경로 pin. 선택 규칙: 프로젝트 `.python-version`/`requires-python` → uv-managed → PATH(§4.5 후보 규칙), **kit 하한 없음**(H3-2). 제품 런타임은 Python을 쓰지 않는다.
- 읽는 쪽·쓰는 쪽은 r0 그대로. v1 kit.json(`schema` 없음·`project_launcher_digest`)은 **거부 + 쓰기 0**(P8).
- 절대 경로는 kit.json에만; `policy.pinned`에는 digest만(G4).

### 4.4 receipt(`kit-assets.json`)·백업·실행 자산 규칙
- `{"version": 1, "generation": 3, "files": {"<relpath>": "<sha256>"}}`. 대상 = `profiles/`·`skills/`·`templates/`(편집 가능 자산). **실행 자산(`kit/bin/af`·OMP extension)은 receipt의 "편집 보존" 규칙 대상이 아니다**(G10): 기록과 다른 바이트 → **쓰기 전 중단 + 보고**(세탁·보존 둘 다 금지); 복구는 `--replace-managed-binary`로 byte-exact 백업 뒤 신뢰 origin 바이트로 교체만. 기록 없는 바이너리 존재(receipt 없음)도 같은 처분.
- 편집 자산 판정(r0 그대로): 기록 없음+존재 → `.agent-flow/` 안이면 백업 뒤 1회 갱신, 밖이면 미변경(#176); 같음 → 갱신; 다름 → 보존 + 1회 알림(#156·#157); 더는 배포하지 않는 자산 → byte-exact 백업 뒤 prune(**1b**; #181·#266·#43·#106). 손상 receipt → 중단·보고(#172).

### 4.5 skills·profiles·compositions·toolchain 후보·hook 집합
- profiles·skills·compositions·templates: r0 그대로(내장 카탈로그 비축소 #147, scope 추출, `.local.yaml`, #300 거부, `test_paths[]`). **배포 profile에서 `architecture-lint` gate를 제거**(P15): 1단계 `gates[]`는 언어별 `test`·`lint`·`type` 등 프로젝트 도구 gate만. 재도입 판정은 5단계(exec T1 노드 또는 Rust 포팅).
- **toolchain·provider 후보 규칙(G6)**: 탐색은 상속 PATH에서 하되, realpath가 대상 checkout·등록된 모든 worktree·runtime root·중앙 ws 루트·`node_modules/`(`npm exec`가 넣는 `.bin`) 아래인 후보는 **배제**하고, 명시 지정(`--toolchain git=<abs>`)도 같은 검사를 거친다. 탐색된 후보는 `--version`만 실행(대상 안 파일 실행 0, #200·#146). guard `test_toolchain_probe_never_picks_an_executable_inside_the_target_or_managed_roots`.
- **hook 집합(`af hook <name>`)**:

| name | 이벤트(Claude) | 역할 | 단계 |
|---|---|---|---|
| `guard-host-worktree` | PreToolUse(command tool alternation #195) | 사전 차단 2규칙·lifecycle 면제·own-abort; 판정기 예외 exit 0 | **1a** |
| `guard-protected-branch` | PreToolUse | 보호 브랜치·leader 복귀 형태 차단(#169) | **1a** |
| `bind-host-worktree` | PostToolUse + PostToolUseFailure(multi r1) | 세션↔checkout binding·continue 안내(#327·#328); take-over 줄(`binding_takeover:`) 소비; 실패는 exit 2 + stderr | **1a** |
| `worktree-tripwire` | PostToolUse + PostToolUseFailure(multi r1) | leader 사후 탐지(bound int ws); `.agent-flow/` 편집 자산 감시, 런타임 기록 경로 제외 | **1a** |
| `spool-command-run` | PostToolUse + PostToolUseFailure(multi r1) | `<ws>/.agent-flow-scratch/commands.jsonl` append, exit 0(#196; 실패 이벤트는 `exit_code: N, exit_source: failure_error`) | **1a** |
| `comment-checker` | PostToolUse(Write/Edit/MultiEdit/apply_patch) | #39 | 1b |
| `stop-gate` | Stop | projection만 읽어 안내, 시간 상한(#228) | 1b |
| `session-render` | SessionStart·PreCompact | `af render --task` → `additionalContext`; token 없으면 빈 출력 | 1b |
| `record-skill-read` | PostToolUse(Read) | #181 | 5 |

- placement(multi r1 U2 — adapter `register`가 정한 기계 로컬·untracked 위치만): Claude `.claude/settings.local.json`(1a; `.claude/settings.json`은 `--registration shared` opt-in 1b); Codex `.codex/hooks.json` + `info/exclude`(v1 `JSON_REGISTRATION_FILES` 집합 그대로 — `.Codex/hooks.json`·`.codex/hooks.json` 둘 다, 실측 `test_custom_skill_install.py:2803`)·OMP TS 생성(1b). OMP TS는 **spawn shim**(resolver·matcher 로직 0, 바이너리 상수에서 생성, 설치 바이트 digest 기록).

### 4.6 managed worktree 안 install (#15·#27·#29, G16 정정)
`install`의 대상 판정: (1) git main worktree → 설치; (2) linked worktree(중앙 루트·adopted·int ws·legacy 위치·외부 `git worktree add`) → **leader 설치본이 있으면 rc 0 + "worktree install skipped: <leader>", 쓰기 0; 없으면 rc 2 + "install from the leader checkout: <leader>", 쓰기 0**(v1 `test_cli.py:2895`·`:3733` 그대로 — 부트스트랩 스크립트가 rc로 죽지 않게); (3) `<marker>/worktrees` 컨테이너·HOME·파일시스템 루트·symlink root·비디렉터리·**비git 디렉터리** → rc 2(#158·#200·#155, P12 기각: "git init 후 다시"). (2)의 `run`/`status`/`continue`는 leader 설치본·leader 쪽 runtime root(#19·#27).

### 4.7 runtime root · 사용자 상태 루트 · HOME/XDG 판정표
- **runtime root** = `<git common dir>/agent-flow/`(ledger·kit·lock·gitconfig). common dir은 §7.2 env로 해석, 실패 시 접지 않고 정지(`test_state_root_refuses_to_fall_back_into_the_leader`의 의미). 비git은 install부터 거부(P12 기각 → 분기 0, H3-4·H4-2).
- **사용자 상태 루트(P5, 명시적 변경)** = `AGENT_FLOW_STATE_ROOT` → `$XDG_STATE_HOME/agent-flow` → `$HOME/.local/state/agent-flow`. `AGENT_FLOW_STATE_ROOT`는 **v2 신설**(v1에 없음 — 정본 §16 문장 정정). v1 위치(`$XDG_STATE_HOME/worktrees/`·`~/.agent-flow/worktrees/`·`<repo>.worktrees/`·`.agent-flow/worktrees/`)는 1단계에 **열거만**(adopt·정리는 6단계 migration, H4-1). 새·옛 루트에 같은 repo의 활성 상태가 동시에 있으면 **fail-closed**(`blocked`가 아니라 `start` 거부 + 목록; 자동 이동 없음, G18). 원장 #6·#161은 경로 값이 아니라 "중앙 루트·소유 증명·symlink/shared-write 거부"를 고정하므로 유지, 비고에 기본값 이동을 적는다.
- **HOME/XDG 판정표(G19·H2-10)** — install root 탐색은 HOME이 필요 없다(common dir). HOME은 사용자 상태 루트에만 쓰인다.

| 입력 | 처분 |
|---|---|
| `HOME` 미설정 ∨ `HOME=""` | passwd home으로 폴백(규칙 하나; OMP ext에 resolver가 없어 v1의 Python/Node 불일치 소멸) |
| passwd 조회 실패(위 폴백 시) | "home directory could not be determined" — `start`는 설치본 확인 전 정지(#315). `status`·`abort`는 runtime root만 읽으므로 통과(복구 명령 항상 통과) |
| `HOME` 상대 경로 | 정할 수 없음과 동일 |
| `HOME`이 symlink | 디렉터리 동일성(#330) |
| `XDG_STATE_HOME` 미설정 ∨ `""` ∨ 상대 경로 | 무시(XDG 규격) → `$HOME/.local/state` |
| `AGENT_FLOW_STATE_ROOT=""` | 미설정과 동일 |
| `AGENT_FLOW_STATE_ROOT` 상대 경로 | rc 2 진단(명시 설정의 오류를 조용히 접지 않음) |
| 상태 루트 부모가 symlink·group/other write | `unsafe parent` 거부(#161), 0700 |
| `~/.agent-flow/kit.json`(HOME-only 설치본) | 설치본 아님(common dir 기반이라 경로 자체가 없음, `test_run_gate_rejects_a_home_only_install` 공허 참) |
- linked worktree 안의 CLI·hook: leader 설치본만(common dir 유일성); submodule은 가장 바깥 superproject(#330).

### 4.8 git에 커밋되는 것 / ignore되는 것
r0 표 그대로(`.agent-flow/**` exclude·tracked `.gitignore` 불변·host 등록은 기계 로컬 절대 경로(P6)·`AGENTS.md`/`CLAUDE.md` 무변경·runtime root·상태 루트는 git 밖). **multi r1 정정(U2)**: exclude 관리 항목은 `/.agent-flow/*` + `!/.agent-flow/team.yaml` + `!/.agent-flow/spec.md` + `!/.agent-flow/compositions/` + `!/.agent-flow/node-types/`(기존 `/.agent-flow/` 항목 교체, 사용자 패턴 보존); host 등록 파일은 adapter가 정한 로컬 전용 파일 또는 `info/exclude` 보장(불가면 degraded); 팀이 커밋하는 것은 `.agent-flow/team.yaml` 하나. `<common>/agent-flow/kit/`는 `.git/` 안이라 커밋 대상이 아니다.

---

## 5. 수명주기

### 5.1 install 알고리즘 (순서가 계약)
1. **인자**: `af install [--root <dir>] [--profile <id>…] [--hosts claude(,codex,omp: 1b)] [--no-hooks] [--ci] [--toolchain <name>=<abs>…] [--replace-managed-binary] [--force-managed(1b)] [--migrate-root-context(1b)] [--remove-v1-registrations(1b)]`; 지름길 `agent-flow-kit <dir>`(known subcommand 우선 #200). `--help`는 무기록, 모르는 인자 거부(#187). `--root`는 그 경로 또는 실패(#155).
2. **대상 판정**(§4.6)·HOME 판정(§4.7; 상태 루트는 `start`에서만 필요하므로 install은 경고만).
3. **origin 검증 없음**(P3 기각). origin의 `artifact_digest`는 기록한다. `--ci`는 "사용자가 적은 checksum을 install.sh/CI가 이미 대조했다"는 전제이며 install이 다시 검증하지 않는다.
4. **lease·활성 run(G8·G9)**: `<common>/agent-flow/install.lock` inode 결속 lease(#140·#226; 상속 fd는 실제 잠긴 것만). lock 아래에서 **durable active-run 판정** = `.agent-flow/runs/*/active` claim **또는** `<common>/agent-flow/runs/*/ledger.jsonl`의 tail이 `run.done|run.aborted`가 아닌 run 존재 **또는** ledger 손상(`fsck` 실패). 어느 하나면 `rc 2 "active run … (claim missing → abort first)"`, **쓰기 0**(#216). run 생성과 상호배제. **multi r1 정정(D-M16)**: ledger tail이 종결된 run의 stale claim은 비활성(진단 + 제거 안내); ledger 손상은 종결 마커 `aborted.json`이 없을 때만 차단.
5. **기존 설치본**: v1 kit.json(작업 트리 `.agent-flow/kit.json`에 `schema` 없음) → rc 2 + 쓰기 0 + 안내(P8; 1단계 지원 cohort = 새 clone·v1 미설치 프로젝트); schema 2 손상·필수 필드 부재 → 멈춤·보고; 미완료 journal(세대 N 진행 중) → **재개**(같은 세대, 사용자 사후 편집 보존 #226); `installed_at` 보존(#107).
6. **계획(dry)**: receipt 대조로 파일별 처분(§4.4; 실행 자산 불일치면 여기서 중단); host 등록 파일은 일반 파일만(symlink/FIFO 거부 #226·#295); host skill root symlink 건너뜀(#4); profile 감지(#10)·`generic` 상시(#147); toolchain·provider 후보(§4.5); **v1 등록 잔재 감지**(1b, H2-3): 등록 파일에 `.agent-flow/bin/agent-flow-hook`·`.agent-flow/scripts/hooks/` 명령이 있으면 기본 **거부 + 안내**, `--remove-v1-registrations` 명시 시 그 항목만 byte-exact 백업 뒤 제거(#157 규칙 안; custom 항목은 보존 #42).
7. **쓰기(트랜잭션, G7)**: journal `{generation: N, started, steps: []}` 기록(fsync) → `kit/bin/af` 사본(임시 + rename + fsync, 0755) → `.agent-flow/bin/{af,agent-flow}` symlink → `profiles/` → `skills/`·`templates/` → host 등록 merge(managed 항목만) → (1b) OMP extension 생성 → entry 링크 → `.git/info/exclude` → `<common>/agent-flow/gitconfig` → **receipt(gen N)** → **kit.json(gen N) rename = commit** → journal `committed`. 모든 파일은 staging + rename + file·dir fsync, symlink 경유 금지, 소유자 증명(#226·#176). **commit 전 crash**: `start`·`run`은 "install recovery pending (generation N)" rc 2(복구 명령 통과), 이전 세대 kit.json·등록은 계속 읽힌다(단일 파일 원자성); 재개가 사용자 변경을 보존(`test_interrupted_publish_keeps_the_previous_config_readable`·`test_recovery_preserves_post_crash_user_changes`·`test_interrupted_install_blocks_start_until_resumed`의 의미).
8. **자기 검증**: `verify_managed_hooks(root)` 위반 0이어야 rc 0; 위반이면 되돌리지 않고 rc≠0 + 목록(자기참조 한계는 K6).
9. **출력**: 설치 root 배너(#158), 변경·보존·백업 목록, stale 여부(1b), root 문서 무변경(#228).
10. **실행하는 외부 프로그램**: §4.5 후보 규칙을 통과한 git·uv·python·node·provider CLI의 `--version`만. **대상·관리 루트 안의 파일은 후보도 되지 않고 실행도 하지 않는다**(G6, #200 일반화).

### 5.2 업그레이드
origin 교체(`install.sh <ver>` / 1b `npm i -g agent-flow-kit@<ver>`) → leader에서 `install`(설치본 `af install`은 origin 위임 #368) → §5.1 세대 N+1. 활성 run이면 쓰기 0 거부; 진행 중 run은 `bundle.pinned`·설치본 바이너리로 끝까지(§15). 재설치는 미편집 관리 파일만 갱신(#1·#156), 진행 run pin 교체 없음(#265).

### 5.3 롤백
구버전 origin으로 `install`(세대 N+2). receipt가 더는 배포하지 않는 자산을 백업 뒤 prune(1b). ledger `schema`가 설치본보다 높은 run은 `blocked(schema_ahead)`(§15). 백업 자동 복원 없음.

### 5.4 제거 (1b)
`af uninstall [--root <dir>] [--purge-state]`: 활성 run(§5.1 (4) 판정) → 거부. receipt 기록 파일만 삭제(사용자 편집본 보존+보고), `<common>/agent-flow/kit/` 전체(bin·kit.json·receipt·journal) 삭제, symlink 2개·managed 등록(custom 보존 #42)·OMP extension·entry 링크·exclude 자기 항목 제거, `<common>/agent-flow/gitconfig` 삭제. **`install.lock`은 지우지 않는다**(G8: repo identity 수명 동안 같은 inode). `*.local.yaml`·`project.yaml`·`local-skills/`·`backups/`·runtime root(`runs/`)·상태 루트 보존. **종료 조건 = "v1 재설치 가능 상태"**(H4-3): 작업 트리에 v2 기록(kit.json·bin)이 남지 않는다. `--purge-state`: 정본 §7.5의 **같은 cleanup 판정 함수**로 ws마다 소유·통합·미커밋 0·ignored 소유 증명·archive 봉인을 확인하고 하나라도 못 증명하면 그 ws·그 run 상태를 보존(G21); 증명된 것만 runtime root(`runs/`·`worktrees/`)와 중앙 ws에서 제거, archive는 상태 루트에 남긴다. `--force` 없음. 전역 origin 제거는 install.sh/npm 쪽.
- **1b 확정(정본 §32.x `feat/1b-uninstall-v1`)**: `--purge-state`는 `--apply` 없이는 전체 dry run이고, 이 릴리스는 ws를 지우지 않는다(§7.5 판정 함수는 3단계) — 기록된 ws가 이미 없는 종결 run만 ledger를 상태 루트 archive에 봉인한 뒤 runtime root에서 제거. 종결 run의 stale claim은 uninstall이 지운다(v1 install의 claim 활성 판정). "v1 재설치 가능" = 정본 V1–V8 판정(v1 미실행).

### 5.5 활성 run 중 차단 (§15·G24)
install·uninstall·root migration·provider 재pin은 설치 등급 쓰기이며 활성 run이면 쓰기 0 거부, 예외 없음(G9 판정 포함). 편집 자산·claim 소실(`git clean -fdx`) run: `blocked(hook_integrity|claim_missing)` → `abort` → `install`(바이너리·kit.json은 남아 있으므로 자산 재추출만) → `start --reuse-existing-worktree`(#116). 실행 표면 자체는 `.git/` 안이라 `git clean`으로 소실되지 않는다.

### 5.6 다중 프로젝트·버전 공존·v1 공존
- 프로젝트마다 `<common>/agent-flow/kit/bin/af` 사본 → 같은 머신에서 프로젝트별 다른 버전(I1). origin 버전은 설치 뒤 무관.
- 같은 프로젝트에 v1 kit과 v2 kit 공존 없음. §20 "v1 runner와 병행"은 **프로젝트 단위**이며 1단계 지원 cohort는 새 clone·v1 미설치 프로젝트(G20). v1 프로젝트 전환: v1 `.agent-flow/` 수동 제거 → v2 `install --remove-v1-registrations`(1b) → 되돌릴 때 v2 `uninstall` → v1 재설치(smoke 1회, 1b `install-smoke`에 "v2 install → uninstall → v1 install → v1 status rc 0").
- 같은 머신 전역 이름: v1 `agent-flow`(Python) / v2 `agent-flow-kit`(K3) — 충돌 없음.
- 중앙 ws 루트는 repo identity로 분리 + v2 상태 루트(P5)라 v1 run의 ws와 섞이지 않는다.

### 5.7 CI에서의 설치 — pin과 4등급
```yaml
- uses: actions/checkout@<40-hex sha>            # #332; fetch-depth: 0 (shallow는 start가 거부)
- run: |
    cd "$RUNNER_TEMP"                                   # 대상 checkout 안에 풀지 않는다(H2-9: #200·D13)
    curl -fsSLO "$AF_RELEASE/af-$AF_VER-x86_64-unknown-linux-musl.tar.gz"
    echo "$AF_SHA256  af-$AF_VER-x86_64-unknown-linux-musl.tar.gz" | sha256sum -c      # 사용자가 적은 digest = 외부 신뢰 경로(G2)
    tar xzf "af-$AF_VER-x86_64-unknown-linux-musl.tar.gz"
    "$RUNNER_TEMP/af" install --root "$GITHUB_WORKSPACE" --ci        # --ci = --hosts none(generic degraded, multi r1 D-H12)
- run: |
    cd "$GITHUB_WORKSPACE"
    .agent-flow/bin/af start --composition core-stage1 --no-approval --budget "$AF_RUN_BUDGET_USD" \
    && .agent-flow/bin/af run-tasks --until-idle && .agent-flow/bin/af verify-done   # 0=done 2=blocked 1=error
- run: .agent-flow/bin/af export --run "$RUN_ID"     # 1b
```
- `--ci`: TTY·host env 없는 principal 기록(`--no-approval` 허용 조건), host 등록 0(`--hosts none` 기본 — multi r1 D-H12; 1단계 `--budget`은 spawn 호출(reviewer)에만), root 문서 무변경, 기계 출력. `start` 뒤 checkout 무변경 전제(D13)이므로 install은 `start` 전.
- pin과 4등급: 받은 tarball이 (i) 바이너리의 원천이고 CI 입구의 사용자 digest가 유일한 **외부** 진정성 경로다. `kit_origin.sha256`·`binary.sha256`을 기록해 `af export`가 싣는다. attestation 검증(`gh attestation verify`)은 2단계 `--verify-attestation`(P7).

---

## 6. kit 소스 저장소 레이아웃 (1a scaffold)

### 6.1 루트
```
agentFlow/
  Cargo.toml                 # [workspace] members = crates/*, workspace.package.version = "2.0.0-alpha.0"
  Cargo.lock                 # 커밋
  rust-toolchain.toml        # channel = "stable" 고정 버전 (= MSRV)
  deny.toml                  # cargo deny: licenses·advisories·bans(네트워크·async·tls crate 전역 금지). crate별 의존 allow-list는 cargo deny가 표현 못 해 pytest 정책 guard가 담당
  crates/af-{core,git,boundary,sandbox,evidence,install,review,cli}/
  assets/                    # 바이너리 내장(include_dir): profiles/ skills/ templates/ compositions/{core-stage1/1.yaml,enabled.json,eval_status.json,registry.json} pricing.json host-templates/
  installer/install.sh       # Release 자산으로 배포(§3.2)
  npm/                       # 1b: package.json(optionalDependencies 4, scripts 없음), bin/agent-flow-kit.js, platform/<target>/package.json 템플릿
  tests/                     # pytest black-box guard. pyproject.toml(requires-python >=3.11), uv.lock, conftest.py(AF_BIN 또는 cargo build --release 산출물), fixtures/
  tools/ evals/ docs/ references/ maintainer/   # 비배포(#339·#230·#317)
  .github/workflows/{ci.yml, release.yml}       # action 참조는 40자리 sha pin(#332)
```

### 6.2 crate 책임과 경계 guard
- `af-core`: `next()`·ledger 레코드 타입(serde `deny_unknown_fields`)·hash chain·projection·render·그래프 해석기. **IO 금지**를 (1) `#![no_std]` + `extern crate alloc` + `#![forbid(unsafe_code)]`로 컴파일 단계에서 막고, (2) pytest 정책 guard `test_package.py::test_af_core_has_no_io_access`가 무조건 `#![no_std]`·`extern crate std` 부재·`include*!`/`env!`/`#[path]` 부재·build script 부재와, `[dependencies]` 및 모든 `target.*.dependencies` 테이블의 실제 패키지 이름이 allow-list(`serde·serde_json·sha2·hex·hmac`, `default-features = false`) 안인지 검사한다. (PR1 코드 리뷰에서 clippy `disallowed-*`·`deny.toml [bans]`·grep 안은 `Path::exists`·`UNIX_EPOCH.elapsed()`·`cfg(unix)` 의존으로 우회됨이 실측돼 대체.)
- `af-git`(§7.2 env·관측 fail-closed·worktrees·보안 digest), `af-boundary`(셸 낱말 파서 #203·#373·2규칙·면제 집합 `{status,continue,run,start}`·이름 `{agent-flow,af}`·realpath bare 판정·own-abort·tripwire·stamp cache; `af boundary --dump-constants`로 black-box 열람), `af-sandbox`(landlock allow-list 2 profile·ABI probe·seatbelt·`pre_exec`·pgid·start_time), `af-evidence`(verify·test_first·spec·review·tree·integrity·provisioning), `af-install`(§5.1·relay·journal), `af-review`(launcher·pool·provenance), `af-cli`(서브커맨드·`hook <name>`·known subcommand 집합).

### 6.3 배포 자산 / 배포 제외
r0 표 그대로 + `installer/install.sh`는 Release 자산(바이너리 내장 아님), `npm/`은 비내장.

### 6.4 `artifact_digest` / 내장 자산 열거 / receipt 트리
- `kit.artifact_digest = sha256(origin 바이너리)`. 소스 커버리지 guard: `test_package.py::test_embedded_asset_list_equals_assets_tree`(`af kit assets --list` ⊆⊇ `assets/**`), `test_package.py::test_harness_references_and_docs_are_not_embedded`, `test_package.py::test_build_provenance_names_commit_and_toolchain`(`kit.build`). `KIT_SOURCE_DIGEST_ROOTS`라는 이름은 쓰지 않는다(의미 변경, G22).
- `RECORDED_KIT_ASSET_TREES = ("profiles", "skills", "templates")` → receipt. 실행 자산은 kit.json `binary`·`host_registrations`.

### 6.5 CI 잡
| job | 내용 | required | 단계 |
|---|---|---|---|
| `rust` | `cargo fmt --check`·`clippy -D warnings`·`cargo deny check`·`cargo test`(unit·proptest) | 예 | 1a |
| `build-linux-x64` | `x86_64-unknown-linux-musl` release 빌드, strip, 크기·기동 기록, 아티팩트 업로드 | 예 | 1a |
| `python-minimum`(3.11)·`pytest-3.12`·`pytest-3.13` | pytest black-box guard 전체(`AF_BIN`=build 산출물), INV property 100 replay | 예(3.11) | 1a |
| `landlock` | ubuntu-24.04 ABI probe + fixture reviewer `done` 경로(§20) | 예 | 1a |
| `install-smoke` | `install.sh`로 tmp git repo에 설치 → `af status` rc 0, kit.json `binary.sha256` == 산출물, `verify_managed_hooks` 위반 0, managed worktree rc 0 skip | 예 | 1a |
| `build-linux-arm64`·`build-darwin-arm64` | 교차·macos runner 빌드 | 예 / macOS 비required | 1b |
| `install-smoke-npm`·`v1-roundtrip` | npm wrapper 설치 1회; v2 install → uninstall → v1 install → v1 status | 예 | 1b |
| `release`(태그) | §3.4 | 수동 승인 환경 | 1a(tarball) / 1b(npm) |

---

## 7. 1단계 범위 — 1a / 1b

### 7.1 분할 원칙
1a는 "Linux x86_64 컨테이너에서 Release tarball로 설치한 Claude host 프로젝트가 **Landlock 아래 fixture reviewer로 `done`에 닿는 수직 경로**"이며 정본 §20 1단계 종료 조건을 그대로 가진다. 1b는 그 경로가 쓰지 않는 표면(다른 host·다른 아키텍처·업그레이드/제거·보조 채널)이다. 둘 다 1단계이고 2단계 측정(§17 L1-min·L1-crit)은 1a 종료 뒤 시작할 수 있다. 대응표 1단계 행에 `1a`/`1b`를 적었다(`sub` 필드).

### 7.2 기능 분할
| 기능 | 1a | 1b | 비고 |
|---|---|---|---|
| Cargo workspace scaffold + pytest harness + CI(`rust`·`build-linux-x64`·pytest 3종·`landlock`·`install-smoke`) + release(tarball·`SHA256SUMS`·`install.sh`) | **포함** | | §6 |
| 빌드 타깃 | linux-x64-musl | linux-arm64-musl·darwin-arm64(미서명) | P4 |
| `install` 핵심(§5.1 1–8: 대상 판정·HOME·lease·durable active 판정·journal·바이너리 사본·symlink·kit.json·receipt 비교(보존·1회 갱신·세탁 금지)·Claude 등록·entry 링크·exclude·gitconfig·toolchain/provider pin·`--ci`·`--toolchain`) | **포함** | prune·backups 복구·`--force-managed`·`--migrate-root-context`·`--remove-v1-registrations`·stale 경고·`doctor` | |
| origin relay(검증 exec)·origin 복구 `status`/`abort`·`agent-flow-kit <dir>`·`--help` 무기록·`install` 위임(#368) | **포함** | | §4.2 |
| host 등록 | Claude(`.claude/settings.json`, entry 링크) | Codex(`.codex/hooks.json`·`.Codex/agents/code-reviewer.md`·`.agents/skills`)·OMP(TS 생성·`.omp/skills`) | Codex `run-command` bridge 인증은 3단계(G16) |
| hook | 5종(guard 2·bind·tripwire·spool) | comment-checker·stop-gate·session-render | §4.5 |
| hook integrity(부재·교체·권한·등록 문자열·realpath bare·P17 registered checkout) | **포함** | OMP 생성물 digest | |
| profiles 내장 카탈로그 + scope 추출 + `.local.yaml` + #300 거부 + `test_paths` (architecture-lint 제거, P15) | **포함** | | P14 결정 PR |
| skills: entry `agent-flow` + `core-stage1`이 참조하는 skill + manifest | **포함(최소)** | profile `skills.install` 전체(#98 android 등) | 5단계: 외부 라우팅·`skills sync` |
| compositions 내장 `core-stage1`·`enabled.json`·`eval_status.json` | **포함** | | 5단계: registry·로컬 그래프 |
| ledger·해석기·`start`/`status`/`continue`/`verify-done`/`next`/`render`/`plan submit`·INV 1–6·cost ledger | **포함** | `af export`·`fsck`·`metrics`·`gc` | 에픽 #2·#3 |
| int ws 생성·v1 claim·상태 루트(P5)·legacy 위치 열거·3축 drift·제어기 git env | **포함** | | G17·G2·G21 |
| verify(대상 sha provisioning·unavailable·bracket)·test_first·spec·integrity | **포함** | | G3·G4·G5 |
| reviewer launcher + Landlock reviewer/verify profile + fixture reviewer done | **포함** | | G6 |
| `uninstall`(상태 보존 기본·`--purge-state`·v1 재설치 가능) | | **포함** | §5.4 |
| npm wrapper + 플랫폼 패키지 4 + `publish --provenance` | | **포함** | §3.2 |
| v1 등록 잔재 감지·제거, `v1-roundtrip` smoke | | **포함** | H2-3·H4-3 |
| attestation 검증·PyPI wheel·brew·plugin·v1 migration(상태·worktree adopt) | | | 2·2·6·보류·6 |
| architecture-lint | **없음** | **없음** | P15(사용자 확정); 5단계 재도입 판정 |

### 7.3 에픽 이슈 대응
| 에픽 | 범위(본문) | 1a/1b 대응 | 본문 정정 필요 |
|---|---|---|---|
| agentFlow#2 ledger + `continue/status/verify-done` + reserve-then-spawn + INV property | **1a**(PR `feat/1-ledger-core`·`feat/1-start-ws`·`feat/1-graph-interpreter`) | `record`·`reconcile` 동사는 v2.1에서 삭제(§6; `continue` 하나). 완료 조건 문구를 "status/continue/abort가 모든 blocked에서 통과"로 |
| agentFlow#3 비용 ledger | **1a**(PR `feat/1-cost-export`의 cost 부분) | "모든 CLI 호출" → "제어기가 spawn한 모델 CLI 호출"(r2 G20) |
| agentFlow#4 L1-min gate | 2단계 harness 산출물(§17: v1 experiment branch의 gate 스크립트 교체). v2 쪽 전제 = **1a** `af verify`(clean checkout 재실행·선기록·0건 실패·bracket). Stop hook(`stop-gate`)·`claude -p` SessionStart smoke는 **1b** | (c)(d)(f) 항목은 §17에서 재정의됨(L1-min = (a)+(b)만) — 본문을 §17 문구로 |
| agentFlow#5 클라우드 환경·Landlock·export | **1a** CI·Landlock backend·`af start … && af verify-done` smoke; `af export`·transcript 제외는 **1b** | "Python 3.12·git ≥2.45" → "Rust stable + Python 3.11–3.13(guard)·git ≥2.43"(§16.1); "API 키는 worker에 비전달" → §13("전달된다") |

---

## 8. 대안 기각 사유 (r0에서 바뀐 것)
- **Python 런타임**: 기동 지배항 주장은 철회하고 L3(차단 가능한 (ii)·인터프리터 사고 계열·host 3.11 부재)·L4·단일 툴체인으로 기각.
- **Bun 단일 바이너리**: "strictly dominated" 철회(G14). 기각 사유: flock·Landlock·`proc_pidinfo` 전부 `bun:ffi`, 바이너리 수십 MB, 보안 경계 런타임 성숙도 `[추정]`.
- **Python 코어 + Rust 경계 모듈**: §2.3 (8)의 정정된 사유로 기각(parity 함정 인용 삭제).
- **npm primary**: 근거("host 머신에 Node 필수")가 사실이 아님(G13·H1-2) + `npx` 캐시 origin이 #368 위임을 공허하게 함(H2-8) + v1 `agent-flow`와 이름 충돌(H2-2). 보조 채널로 1b.
- **전역 `agent-flow`/`af` bin**: v1 병행 기간 충돌·면제 이름 확대. 기각(P1·P2).
- **origin 자기 digest(sidecar/trailer)**: 진정성 증명 불가(G2·H2-1). 기각(P3).
- **설치본을 leader 작업 트리 `.agent-flow/`에(r0 (A))**: `git clean`으로 실행 표면 소실, tripwire 범위 확대, #314가 탐색 규칙에 의존. P16 (B) 채택; symlink로 ergonomics 유지.
- **비git install 허용(P12)**: 아무것도 할 수 없는 설치본 + lease·root 분기 증가(H3-4·H4-2). 기각.
- **일괄 rc 2 managed worktree install(r0)**: 원문 guard 위반(G16). 기각.
- **`install.lock`을 uninstall이 삭제**: inode lease 분리(G8). 기각.
- **"trusted 외부 진입점이 바이너리를 검증"(G1 대안)**: 1단계(D15, OS 강제 없음)에서 같은 uid의 어떤 검증자도 자기참조를 벗어나지 못한다 — 정직한 서술 + P16 + 3단계 sandbox로 대체. 기각(부분).
- **architecture-lint Rust 포팅을 1단계에**: 사용자 확정으로 제외(P15).

---

## 9. 공격면 (1단계 정직 서술)

| 공격 | 1단계 방어 | 잔여·단계 |
|---|---|---|
| 설치 바이너리 교체(`<common>/agent-flow/kit/bin/af`) | R1 리터럴(runtime root 경로는 v1 "runtime state" 보호 리터럴); 동적 경로 쓰기는 `start`·`continue`·relay·hook의 digest 검증 — **검증자 = 피검증자(자기참조)**. 비순환 보장은 `start` gate(사용자 호출 시점 digest) + §15 install 차단 + D15 명시 무강제 | 1단계 worker는 OS 강제 없음(D15) — 교체 뒤 blocked를 **보장하지 않는다**. 3단계 worker sandbox가 `<common>/agent-flow/` 쓰기를 거부하면 비순환 |
| symlink `.agent-flow/bin/*` 교체 | realpath+기록 불일치 → bare 불인정(#372), tripwire(편집 자산 감시) | 교체된 파일을 worker가 직접 실행하는 것은 worker 자신의 권한 |
| hardlink·사본을 다른 경로에 두고 실행 | root 규칙 (c) 실패 → 설치본 밖 호출 → 검증 exec 또는 거부(G4) | — |
| PATH 하이재킹(`af`·`agent-flow`) | 등록 명령은 `<common>` 절대 경로; bare 이름 own-abort 특권 없음(#371); 전역 bin 없음(K3) | bare 4동사 면제는 §6 수용 위험 |
| 인터프리터 교체 | 해당 없음 | glibc 무관 |
| origin(tarball·npm) 변조 | Release `SHA256SUMS`를 install.sh/CI가 실행 전 대조(외부 pin); npm은 wrapper digest 목록 + script 0 | attestation 검증 2단계; npm provenance는 악성 부재 증명이 아님(G5) |
| npm 설치 중 코드 실행 | lifecycle script 0, 전이 의존 0(wrapper는 Node 내장 모듈만) `[추정]` | — |
| 대상 안 실행 파일(`node_modules/.bin/git`) | 후보 배제 규칙(G6) | — |
| cargo 공급망 | `Cargo.lock`·`cargo deny`·`cargo auditable`·네트워크 crate 금지 | `cargo vet` 2단계(P13) |
| worktree 안 `kit.json` 심기 | common dir 기반 해석(경로 탐색 없음) | — |
| registered checkout 등록 파일 변조(int ws) | P17 digest 검증 | 3단계 sandbox(#197) 전까지 탐지만 |
| host 등록 파일 변조(leader) | #100·#102·#103 전 사례 | — |
| OMP extension 변조 | 생성 바이트 digest(1b) | — |
| `install.lock` 교체·삭제 | uninstall도 지우지 않음; inode 결속 fail-closed(#140) | 사용자 `rm -rf .git`은 전체 소실 = 재clone |
| 상태 루트 탈취 | `unsafe parent` 거부·0700 | — |
| 중단된 install | journal 세대 + `start` 거부 | — |

---

## 10. 결정 항목 — 확정

| # | 항목 | 확정 | 확인 필요 / 잠정 |
|---|---|---|---|
| P0 | 구현 언어 | **Rust 단일 바이너리** | — |
| P1 | 전역 패키지·실행 파일 이름 | **`agent-flow-kit`**(install.sh launcher·npm bin), npm `agent-flow-kit@2`, 플랫폼 `agent-flow-kit-<target>` | npm 이름 가용성 `[추정]`(1b) |
| P2 | 전역 `af`·`agent-flow` bin | **두지 않음** | — |
| P3 | 바이너리 자기 digest 검증 | **기각 — 자기 검증 없음**; Release checksum + 기록만 | — |
| P4 | macOS | 1b darwin-arm64 **빌드만**(미서명, ad-hoc); seatbelt profile·공증·x86_64는 2단계 | 잠정: 공증 비용(Apple ID) 2단계 결정 — **사용자 확인** |
| P5 | 사용자 상태 루트 | **`AGENT_FLOW_STATE_ROOT`(신설) → `$XDG_STATE_HOME/agent-flow` → `~/.local/state/agent-flow`**; v1 위치 열거만; 복수 루트 활성 충돌 fail-closed | 잠정: 기본값 이동은 원장 변경이 아닌 설계 결정 — **사용자 확인**(대안: v1 경로 유지) |
| P6 | host 등록 | **기계 로컬 절대 경로, shell-quoted, untracked 파일**(multi r1 U2: 위치·scope는 adapter `register`가 선언) | `$CLAUDE_PROJECT_DIR` 이식형은 `portable_registration` host의 `--registration shared` opt-in(1b) |
| P7 | 공급망 검증 단계 | 1a checksum(외부 pin) + 기록; 2단계 `--verify-attestation`; PyPI 2단계 선택 | — |
| P8 | v1 설치본 | **거부 + 쓰기 0**; 1단계 cohort = 새 clone; 1b 잔재 감지·`--remove-v1-registrations`·v1 재설치 가능 uninstall; migration 6단계 | — |
| P9 | 바이너리 digest 대조 시점 | **`start` + 매 `continue`/`status`(stamp cache) + relay exec 전** | — |
| P10 | Homebrew | 6단계 바이너리 formula | — |
| P11 | Claude plugin | 보류(#228) | — |
| P12 | 비git install | **기각(install도 rc 2)** | — |
| P13 | `cargo vet` | 2단계 | — |
| P14 | YAML crate | **PR `feat/1-profile-yaml`에서 `yaml-rust2`/`saphyr` #300 fixture 7종 + #166 scalar fixture 실측 후 확정**(yaml-rust2는 loader 수준 중복 키 거부 실측; 위치 진단은 이벤트 수준 구현) | 잠정 기본값 `yaml-rust2` — 개발 PR에서 확정 |
| P15 | architecture-lint | **1단계 gate 집합에서 제외(사용자 확정)**; 배포 profile에서 gate 삭제; #158·#333 변경; 재도입은 5단계 판정 | — |
| P16 | 실행 파일·kit.json 위치 | **(B) `<common>/agent-flow/kit/`** + 작업 트리 symlink 2개 | 잠정: **사용자 확인**(대안 (A) leader `.agent-flow/`) |
| P17 | registered checkout 등록 파일 integrity | **1a 포함**(`ws.allocated.host_registrations`, `start`·`continue` 검증) | — |

---

## 11. 정본 반영 절(적용됨, v2.5)
§3 Repository 행(runtime root + 사용자 상태 루트) · §5(위치·archive 목적지) · §6(`af` 문단: launcher=바이너리·symlink·realpath bare·relay·복구 동사; 표에 `install`·`uninstall`·`doctor`·`hook` 행) · §7.2 보호 집합 (a)·(d) · §7.3 hook 지연 행 · §9 Landlock 구현 문장 · §10.4·§10.6·§11(자산 경로 `assets/`, 내장) · §13(4등급 재정의·자기참조 명시·OMP 생성 자산) · §14.1(설치본 소실 행) · §15(채널·업그레이드·롤백·제거) · §16(상태 루트) · §16.1(환경) · §18 집계(변경 12) · §18.2 G25 확정 + G26–G28 · §19(guard 언어) · §20 1단계 1a/1b · §21 `[추정]` · §25 반영 기록 · AGENTS.md 환경·4등급 줄.

---

## 12. 회귀 원장 처분표 (이 제안이 건드리는 항목; r0 표의 변경분)

| 원장 | 처분(r1) | 근거 |
|---|---|---|
| #15·#19·#27·#29 | 유지(rc 0 skip / rc 2 — G16 정정) | §4.6 |
| #137 | 유지(두 홉 투명 전달) | §3.3 |
| #151 | 유지(실행 코드가 env로 바뀌지 않음·내용 교체 탐지) / 인터프리터 항은 공허 참(비고) | §4.2 |
| #158 | **변경(1단계 gate 집합 축소 — P15; 이후 단계 재도입 판정)** / 유지(컨테이너 설치 금지·resolver 1) | §4.5 |
| #166·#195·#103 | 유지 + 행동 fixture 유지(G17) | §3.3 |
| #177 | 유지(hook은 PATH·하드코딩 경로가 아닌 설치 절대 경로) / portable launcher·pin 인터프리터 항 공허 | §4.2 |
| #200 | 유지 + 일반화(대상·관리 루트 안 실행 파일은 후보도 아님) | §4.5 |
| #216·#226·#140·#124 | 유지(durable active 판정·lock 비삭제·journal) | §5.1·§5.4 |
| #269·#279 | **변경(venv·인터프리터 없음; 6단계 바이너리 formula)** | §3.3 |
| #314·#315·#330 | 유지(common dir 기반; HOME 판정표; OMP shim 로직 0) | §4.7 |
| #329 | **변경(제품 런타임에 Python 없음; 하한은 guard·harness·(iii) 프로젝트 하한)** | §2.6 |
| #333 | **변경(1단계 gate 집합에서 architecture-lint 제외 — P15; 대체 guard `test_kit_gate_never_loads_code_from_the_checkout`는 일반 원칙으로 유지)** | §4.5 |
| #345·#363 | 유지(Cargo ↔ npm 5 패키지 버전 일치) | §3.4 |
| #368 | 유지(origin 위임·안정 경로·갱신은 run 종료 후) / Python pin 항 공허 | §4.2 |
| #6·#161·#153 | 유지(중앙 루트 기본값은 P5로 이동 — 비고) | §4.7 |
| #164 | 유지(`<common>/agent-flow/kit/`도 repo-local) | §4.1 |
| `test_cli.py:4810` | **유지**(K3) | §3.2 |
| G4·D7(r2) | 변경((ii) integrity 예외 삭제; python 경로 pin은 (iii)용으로 유지) | §2.6 |
| G10(r2) | 변경(범위 축소) | §2.6 |
| G6·D2(r2) | 유지(수단만 `landlock` crate) | §2.6 |
| 그 외 r0 §12 행 | r0 그대로 | — |

---

## 13. 리뷰 지적 처분표

G = `docs/reviews/packaging-install-r0-gpt61-sol.md`(GPT-6.1-sol), H = `docs/reviews/packaging-install-r0-fable51.md`(Fable 5.1). "검증"은 원문 줄·이 컨테이너 실측(§0.1).

| 리뷰 | # | sev | 대상 | 처분 | 검증·근거 한 줄 |
|---|---|---|---|---|---|
| G | 1 | critical | 자기 검증 순환 | **부분 수용** | 검증자=피검증자 성립(원문 guard `:490`은 테스트 프로세스가 검증 — 제품 경로 아님). 보장 문구 삭제·§9 정직 서술·P16·3단계 앵커. "신뢰된 외부 진입점" 대안은 1단계 D15 아래 불성립이라 기각 |
| G | 2 | high | P3 origin 자기 digest | **수용** | 주입은 바이트를 바꾸고 sidecar는 함께 바뀜. P3 기각, 외부 pin(Release checksum·CI 사용자 digest)만, 2단계 attestation |
| G | 3 | high | relay 검증 없음·설치본 없는 abort | **수용** | r0 L236 확인. 검증 inode exec(`/proc/self/fd`), origin 복구 `status`/`abort`. P16으로 설치본 소실 자체가 드묾 |
| G | 4 | high | `current_exe` 신뢰 | **수용** | 실측: hardlink → 실행 경로. root 규칙을 기록·inode 대조로 |
| G | 5 | high | npm lifecycle script·optional deps | **수용** | script 0·동봉·정확 pin·fail-closed·guard 3종; npm은 1b 보조 |
| G | 6 | high | `npx` PATH의 대상 안 실행 파일 | **수용** | 후보 배제 규칙(대상·관리 루트·`node_modules`), #200 일반화 guard |
| G | 7 | high | 파일별 rename ≠ 전체 원자성 | **수용** | `test_installer_atomic_writes.py:703` 확인(중단 → run 차단 → 재개). journal 세대·commit 지점·receipt→kit.json 순서 정정 |
| G | 8 | high | uninstall lock 삭제 | **수용** | #226 inode 결속 논리 성립. lock 비삭제 |
| G | 9 | high | claim만으로 active 판정 | **수용** | §14.1 L509 확인. durable ledger tail + 손상 = 복구 필요 |
| G | 10 | high | 실행 자산 vs 편집 자산 충돌 | **수용** | 실행 자산은 중단·보고, 복구는 명시 플래그 + 신뢰 바이트 교체만 |
| G | 11 | high | OMP TS는 실행 코드 | **수용** | (i) 생성 실행 자산으로 분류·digest 기록·설치 바이트 검증(1b) |
| G | 12 | high | 최소 기동 측정으로 확정 | **부분 수용** | 재측정(hook 모양·병렬): Rust 7.6/13.7ms, Python 70/136ms. 지배항 주장 철회·예산 유지; 비교 결론은 유지 |
| G | 13 | medium | "host → Node 필수" | **수용** | Claude 문서 확인(native 권장, npm도 native 바이너리). npm 보조 |
| G | 14 | high | Rust 우위 과장·하이브리드 정의 | **부분 수용** | `pre_exec` unsafe·"strictly dominated" 철회, 하이브리드 사유 정정(H1-3). 하이브리드를 일정 대안으로 재비교하는 것은 사용자 Rust 확정 범위에서 기각 |
| G | 15 | high | 1단계 비용 과소평가 | **수용(1a/1b)** / 재판정 조건은 기각 | 1a = 단일 아키·Release·Claude·수직 경로. Rust 재판정은 사용자 확정과 충돌 — 1a L7 실측은 기록 |
| G | 16 | medium | managed worktree rc 2 일괄 | **수용** | `test_cli.py:2895`·`:3733` 확인. rc 0 skip / rc 2 |
| G | 17 | high | parity → 구조 검사 축소 | **수용** | `test_installer_single_source.py:1897`·`:2013` 확인. 행동 fixture 유지(#166·#195·#103) |
| G | 18 | medium | P5 namespace 변경 | **수용** | 원문 guard는 `$XDG_STATE_HOME/worktrees`·`~/.agent-flow/worktrees`. 명시 변경·열거만·충돌 fail-closed; 원장 번호는 경로 값을 고정하지 않아 비고 처리 |
| G | 19 | medium | HOME/XDG 모호 | **수용** | 판정표(§4.7). 복구 명령은 runtime root만 읽어 통과 |
| G | 20 | medium | v1→v2 운영 전환 | **수용** | 새 clone cohort·쓰기 0·필수 필드·"predates"는 진단 |
| G | 21 | high | `--purge-state` 조건 약함 | **수용** | §7.5 같은 판정 함수, 미증명 보존 |
| G | 22 | medium | `kit_source_digest` 의미 | **수용** | `artifact_digest` + `build` provenance + 내장 자산 열거 guard |
| G | P14 | — | YAML fixture 조건 | **수용** | 실측: yaml-rust2 loader 중복 키 거부, saphyr는 없음 → PR에서 fixture로 확정 |
| H | 1-1 | medium | 병렬 hook 모델 | **수용** | 문서 "run in parallel" + 실측 k=2·3. L1 보조, §7.3 문구 |
| H | 1-2 | medium | Node 전제 | **수용** | install.sh primary, npm 1b |
| H | 1-3 | medium | 하이브리드 사유 오류 | **수용** | 사유 정정, 기각 유지 |
| H | 1-4 | high | architecture-lint 필수 gate | **수용(P15, 사용자 확정)** | 배포 profile 13개 전부 required 확인. gate 집합에서 제외, #158·#333 변경 |
| H | 1-5 | high | 1단계 너무 넓음 | **수용(1a/1b)** | 경계 §7.2, 대응표 `sub` |
| H | 1-6 | low | 크기 기준점 | **수용** | 실측 strip 398KB / musl 505KB |
| H | 1-7 | low | af-core grep guard 우회 | **수용** | clippy disallowed + deny bans |
| H | 2-1 | high | 자기참조 검증 | **수용** | = G1·G2 |
| H | 2-2 | high | 전역 `agent-flow` 충돌 | **수용** | K3 `agent-flow-kit`, `test_cli.py:4810` 유지 |
| H | 2-3 | high | v1 등록 잔재 | **수용** | 감지·거부·`--remove-v1-registrations`(1b) |
| H | 2-4 | medium | `current_exe` vs #314 | **수용** | = G4; common dir 기반 |
| H | 2-5 | medium | P16 위치 | **수용((B) + symlink)** | §4.1 근거; 사용자 확인 항목 |
| H | 2-6 | medium | P17 registered checkout | **수용(1a)** | `ws.allocated.host_registrations` |
| H | 2-7 | medium | 바이트 비교 > #372 | **수용** | `test_host_write_boundary.py:2690-2698` 확인. realpath 규칙 |
| H | 2-8 | low | npx 캐시 origin | **수용** | install.sh 안정 경로; `kind=ephemeral` |
| H | 2-9 | low | CI 예제 checkout 안 해제 | **수용** | `$RUNNER_TEMP` |
| H | 2-10 | low | `AGENT_FLOW_STATE_ROOT` 신설·XDG "" | **수용** | grep 0건 확인; 판정표 |
| H | 2-11 | low | macOS 서명 | **수용** | P4: 1b 빌드만·미서명, 공증 2단계 결정 |
| H | 3-1 | medium | parity 예외 3건 | **수용** | 4810 유지, OMP shim guard, #137 두 홉 |
| H | 3-2 | medium | (ii) python 누락 | **수용** | `toolchain.python`, 프로젝트 하한 |
| H | 3-3 | low | D7 삭제 정당 | 확인 | 비고 처리 |
| H | 3-4 | low | 비git lease 분기 | **수용** | P12 기각 |
| H | 3-5 | low | stop-gate·session-render 충돌 없음 | 확인 | — |
| H | 4-1 | medium | archive 목적지·legacy 경계 | **수용** | 상태 루트 `archive/`, 열거만 |
| H | 4-2 | medium | P12 | **수용(기각)** | — |
| H | 4-3 | medium | v1 롤백 경로 | **수용** | uninstall 종료 조건·roundtrip smoke(1b) |
| H | §5 | medium | macOS 1단계 빌드 | **부분 수용** | darwin-arm64 빌드는 1b(1a는 단일 아키) |
| H | §5 | medium | Windows 거부 메시지 | **수용** | install.sh·wrapper 메시지 |
| H | §5 | low | hook 명령 인용 | **수용** | shell-quoted + 정규화 비교 |
| H | §5 | low | `hook` 면제 밖 명시 | **수용** | §4.2 |
| H | §5 | low | clap 축약 | **수용** | 실측 opt-in; guard 이름 `test_cli_rejects_abbreviated_long_options` |
| H | §5 | low | P14 fixture 조건 | **수용** | = G P14 |
