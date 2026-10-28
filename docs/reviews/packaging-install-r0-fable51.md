# 구현 언어·배포·설치 제안 r0 적대적 리뷰 — Fable 5.1 (effort xhigh)

대상: `docs/design/proposals/packaging-install.md` r0. 처분은 r1 끝 처분표.

# `packaging-install.md` r0 적대적 리뷰 (Fable 5.1, 독립)

대상: `docs/design/proposals/packaging-install.md` r0 (커밋 4bb446d). 근거: 정본 v2.4, r2, composition-graph r1, `docs/regression-ledger/v2-mapping.md`, `references/v1@b421c977/`(원장·guard·hooks·profiles, 읽기 전용). 저장소 파일은 수정하지 않았다. 실측은 `/tmp/afreview/`에서만(아래 §0).

## 0. 이 리뷰에서 실측한 것

같은 컨테이너(4 vCPU Xeon 2.8GHz, kernel 6.18, rustc 1.97, bun 1.4.4, node 22.22, python 3.11/3.12/3.13). stdin에 PreToolUse 모양 JSON 전달, N=50, 5회 warm-up, `subprocess.run` 호출 단위 벽시계.

| 케이스 | mean / median (ms) | 제안서 수치 |
|---|---|---|
| `/bin/true` | 1.8 / 1.7 | 2.2 |
| Rust stub (`rustc -O`, stdin 읽기 + `current_exe`) | 2.4 / 2.3 | 2.7 |
| **Rust hook 모양**(stdin + kit.json 읽기 + `git rev-parse --git-common-dir` + `git worktree list --porcelain`, std만) | **7.7 / 7.6** | (미측정) |
| `python3.12 -I -P -B -c 'json.load'` | 28.8 / 27.7 | 26.6 |
| python3.12 guard 모듈 10종 import | 57.5 / 54.3 | 41–60 |
| python3.11 / 3.13 같은 import | 54.6 / 58.1 | 56 |
| python3.12 guard 모듈 + git 2회 + kit.json | 73.9 / 72.4 | (미측정) |
| `sh` → `python3 -I -` heredoc(v1 `guard-host-worktree.sh` 모양) | 67.9 / 63.2 | (미측정) |
| `node -e ''` | 31.9 / 31.4 | 40–48 |
| `bun -e ''` | 2.9 / 2.8 | 3.9 |
| git rev-parse / worktree list / status(400 tracked) | 2.4 / 2.5 / 4.2 | 3.1 / 2.9 / 6.6 |

**동시 기동(실제 host 동작 모델, 아래 §1-2)**: k개 hook을 동시에 띄우고 전부 끝날 때까지 벽시계 — Python guard 모듈: k=1 56ms, k=2 64ms, k=3 63ms, k=4 76ms, k=6 116ms. Rust hook 모양: k=1 7.5ms, k=2 7.8ms, k=3 8.9ms, k=4 9.6ms, k=6 15.0ms.

기타: `std::env::current_exe()`는 hardlink로 실행하면 **실행에 쓴 경로**를 돌려주고(`/tmp/afreview/other/.agent-flow/bin/af`로 hardlink해 실행 → `other/...`), symlink는 target을 돌려준다(실측). sha256 10MB: Python hashlib 35ms, coreutils 33ms. `rustc -O` hello 4.3MB → `strip` 후 **350KB**(제안서의 "hello 4.3MB unstripped" 기준은 strip 전 수치). musl 타깃·crates.io는 이 컨테이너에 없어 `landlock`·`saphyr`·static 크기는 `[추정]` 그대로 남는다.

외부 문서 확인(2026-10-27 fetch): Claude Code 공식 설치 문서는 **Native Install(`curl … | bash`)을 권장**, Homebrew cask·WinGet·apt/dnf/apk·npm을 병기하며 npm 경로조차 "The installed `claude` binary does not itself invoke Node". Claude Code hooks 문서: "When an event fires, its matching hooks run **in parallel**". Codex CLI README: shell installer(`chatgpt.com/codex/install.sh`)·PowerShell·npm·Homebrew cask·GitHub Release 바이너리 5경로.

---

## 1. 언어 결정(Rust)의 근거

### 1-1. medium / 제안 §2.1 L1행·§2.2·§2.3(1)·§2.4 "동의 1" / 정본 §7.3
**주장**: "도구 호출당 hook 6개의 기동 합 ≈250–360ms(Python)" 는 **합산 모델이 틀렸다**. Claude Code는 같은 이벤트의 hook을 병렬로 띄우므로 도구 호출당 지연은 Pre 단계 max + Post 단계 max이지 합이 아니다. 실측(§0 동시 기동)으로 Python 도구 호출당 ≈ 64 + 63 ≈ **130ms**(Rust ≈ 16ms), 제안서 수치의 절반 이하. 또 Bash 호출에 붙는 hook은 Pre 2 + Post 3(bind·tripwire·spool)이고 `comment-checker`는 Write/Edit에만 붙으므로 "6"도 과대다(제안 §4.5 표 자체가 그렇게 적혀 있다).
**근거**: Claude Code hooks 문서 원문(§0); 제안 §4.5 hook 표(이벤트 열); 실측 k=2·3 벽시계.
**영향**: L1을 "결정 요인"(§2.4 동의 1)으로 삼은 가중치가 과하다. 130ms vs 16ms는 둘 다 §7.3 예산(p95<2s)의 1/15·1/125이고, 모델 턴 지연(초 단위) 뒤에 숨는다. Rust 선택의 실질 근거는 L3(인터프리터 간접 소멸·런타임 하한 0)·L4(crate 경계로 INV-1 강제)·단일 툴체인이다. **대안**: §2.4를 "L1은 보조, L3·L4가 결정 요인"으로 고치고 §7.3 개정 문구를 "도구 호출당 hook 지연 Rust ≈16ms / Python ≈130ms 실측(병렬)"로 바꾼다. 결정 자체(K1)는 유지 가능.

### 1-2. medium / 제안 §2.1 L6행·§2.3(6)·§2.4 정정 1·§3.1·§8 "npm 없이 release tarball만" / 정본 §16
**주장**: "세 host 모두 npm으로 배포되므로 host가 설치된 머신에는 Node가 반드시 있다"는 **사실이 아니다**. Claude Code의 권장 설치는 native 스크립트(Node 불요)이고 Homebrew·apt/dnf/apk·WinGet 경로가 있으며, npm 경로마저 바이너리를 받아 "does not itself invoke Node"다. Codex도 shell installer·brew·Release 바이너리로 설치된다. 따라서 npm을 "primary wrapper"로 고른 유일한 근거(E5 "모든 host 머신에 있는 런타임")가 무너진다.
**근거**: §0 외부 문서 인용. 제안 §2.1 L6 "host가 있는 모든 머신에 Node가 있다", §3.1 E5 행, §8 "host 머신의 Node를 쓰지 않는 이유가 없다".
**대안**: host 둘이 실제로 택한 패턴을 따른다 — canonical = GitHub Release(유지) + **설치 스크립트 `install.sh`(checksum 검증 내장, 버전 인자, `~/.local/bin` 또는 지정 prefix)** 를 1단계 primary로, npm wrapper는 보조(2단계)로 내린다. CI 예제(§5.7)는 이미 tarball+checksum이라 변화 없음. 이렇게 하면 §1-3(이름 충돌)·§2-4(npx 캐시 origin)도 같이 사라진다.

### 1-3. medium / 제안 §2.1 E4행·§8 "Python 코어 + Rust hot-path" / 원장 #88·#103·#166·#195
**주장**: 하이브리드 기각 사유 "hot path가 셸 낱말 파서·binding 조회·`launcher_as_bare`를 CLI(`_foreign_checkout_target`·own-abort)와 공유하므로 두 언어 구현 = parity 함정"은 부정확하다. v1에서 `_launcher_as_bare`·`_is_bound_own_abort`·셸 파서는 **hook 쪽**(`host_write_boundary`) 함수이고 `_foreign_checkout_target`은 **CLI 쪽** 함수다(제안 §1.2·정본 §6 인용 그대로). 인용한 원장 #166은 SKILL.md frontmatter 파서(installer↔CLI), #195는 matcher 목록(installer가 쓰는 데이터), #103은 Python/Node provenance — hybrid에서 installer·CLI가 Python에 남으면 이들은 **재현되지 않는다**. 실제 공유면은 binding 파일 스키마·lifecycle 동사 집합·이름 집합 같은 **데이터 상수**뿐이고, 그건 생성 상수 파일 하나로 닫힌다.
**근거**: 제안 §1.2 L58("경계(#372·#371): … 설치 launcher는 …"), 정본 §6 L194(`_launcher_as_bare`·`_foreign_checkout_target` 위치), 원장 #166·#195 원문.
**대안**: 기각은 유지하되 사유를 "툴체인 둘·(i) 등급 파일 둘·pin/placement 증가·`-I` Python 런타임 하한(L3) 잔존"으로 바꾼다. parity 함정 인용은 삭제. (하이브리드를 되살리자는 뜻이 아니다 — 사유가 틀리면 다음 리뷰에서 결정이 흔들린다.)

### 1-4. high / 제안 §2.1 L7행·§2.3(7)·§7 표 / 정본 §20 1단계·§10.1 `verify`·v1 `profiles/*.yaml`
**주장**: 1단계 범위가 **숨은 의존을 하나 빠뜨렸고**, 그것만으로 일정 추정(`[추정]` 1.3–1.5×)이 무의미해진다. 배포 profile **전부**(`generic`·`python`·`node`·`nextjs`·`android`·`ios`·`flutter`·`ktor`…)의 `gates[]` 첫 항목이 `agent-flow architecture-lint --profile <id>` **`required: true`** 이고, 정본 §10.1 `verify`는 "항상 profile `gates[]` 전부를 대상 sha에서 돌린다". 제안 §2.5는 `architecture-lint`를 "v1 Python 도구의 Rust 재작성"으로 한 줄 언급하지만 §7 범위표·§12 처분(#333 "공허")·§11 반영 목록 어디에도 1단계 작업으로 없다. v1 `test_architecture_lint.py`는 1,101줄(언어별 주석·문자열·보간 마스킹, Gradle 의존 파싱, role 매핑, git 변경 파일 fail-closed) — 셸 낱말 파서와 같은 급의 재작성이다. 이것 없이는 1단계 `core-stage1`이 `generic` profile에서조차 `verify.green`에 닿지 못하거나(= §20 종료 조건 "done 도달" 불가), profile 계약(#158 유지·1단계, #333 유지·1단계 — 대응표)을 바꿔야 한다.
**근거**: `references/v1@b421c977/profiles/python.yaml:12-16`, `generic.yaml:13-14`(전 profile grep 결과 §0), 정본 L343, 대응표 #158·#333 행(유지·1), `test_architecture_lint.py` 1,101줄.
**대안**: 결정 항목 **P15** 신설 — (a) 1단계는 `architecture-lint`를 profile `gates[]`에서 빼고 `required: false`·5단계 exec 노드로 미룬다(#158·#333 처분을 "변경(1단계 gate 집합 축소)"로 적고 대응표 수정), 또는 (b) Rust 포팅을 1단계 산출물로 명시하고 L7 추정을 다시 적는다. (a)를 추천 — 1단계 종료 조건(Landlock 아래 fixture reviewer done)은 `test` gate만으로 증명된다.

### 1-5. high / 제안 §7 표 전체·§6.5 / 정본 §20 1단계
**주장**: 1단계가 비현실적으로 넓다. 정본 §20 1단계(ledger·그래프 해석기·verify provisioning·Landlock 2 profile·review launcher·3축 drift)에 이 제안이 더하는 것: 설치기 전체(대응표 `test_install.py` guard **73건**, 1단계 install 관련 행 77건 — v1 installer 테스트만 `test_installer_atomic_writes` 34·`kit_asset_prune` 40·`single_source` 47·`custom_skill_install` 190건), host 3종 등록 + OMP TS 생성, hook 8종, 셸 낱말 파서(v1 `host_write_boundary` 테스트 81건·2,818줄 의미), 이벤트 YAML 파서(#300), npm wrapper·플랫폼 패키지 4·release 워크플로·attestation, 그리고 §1-4의 architecture-lint. 전부 Rust로 처음 쓰면서 pytest black-box guard도 194건을 먼저 RED로 쓴다. 제안 §2.3(7)은 "비용은 1단계에 국한되고 2단계 측정을 막지 않는다"고 하지만 4단계 L2 arm·제품 dogfooding이 전부 1단계 뒤에 직렬로 걸린다.
**근거**: `v2-mapping.jsonl` grep(§0 하단 집계), v1 테스트 줄 수(`wc -l`), 제안 §7 표의 "포함" 12행.
**대안**: 1단계를 **1a/1b**로 가른다. 1a(제품 실행 표면 최소): tarball + `install`(Claude host만, `--hosts claude` 기본; Codex·OMP 등록은 1b) + hook 5종(guard 2·bind·tripwire·spool; `comment-checker`·`stop-gate`·`session-render`는 1b) + kit.json + integrity + ledger/해석기 + verify(`test` gate만) + Landlock 2 profile. 1b: receipt prune·backups·root migration·uninstall·npm wrapper·release 자동화·Codex/OMP. "install 알고리즘 = v1 계약 집합 그대로"(K7)는 유지하되 **어느 계약이 1a인지** 대응표 단계 열에 1a/1b를 적는다.

### 1-6. low / 제안 §2.1 Rust 열 "바이너리 6–12MB stripped"·§2.5 / —
**주장**: 크기 추정의 기준점이 strip 전 수치다. 실측 hello `rustc -O` 4.3MB → strip 350KB. 제품 6–12MB `[추정]`은 내장 자산(v1 skills 2.1MB + templates/profiles 0.25MB)·serde·clap 포함이면 3–8MB가 더 그럴듯하다. 결정에는 무영향이나 §21 `[추정]` 문구의 근거를 바꿔야 한다.
**근거**: §0 실측, `du -sh references/v1@b421c977/skills` 2.1M.

### 1-7. low / 제안 §2.1 L8·§6.2 `test_af_core_has_no_io_imports` / 정본 INV-1
**주장**: "소스에 `std::fs`·`std::env`… 문자열 없음" grep guard는 `use std::*`·`std::io::Read`로 파일 열기(`File`은 `std::fs`지만 trait 경유)·외부 crate 재export(`fs_err`, `tempfile`)·`include!`로 우회된다. **대안**: `af-core`에 `clippy.toml`의 `disallowed-types`/`disallowed-methods`(`std::fs::*`, `std::env::*`, `std::time::SystemTime`, `std::process::*`)를 걸고 CI `clippy -D warnings`로 고정 + `[dependencies]`를 serde·sha2·hex로만 제한하는 `cargo deny` `[bans]`. grep guard는 보조로만.

---

## 2. 배포·설치 모델의 보안

### 2-1. high / 제안 §5.1 (3)·§4.2 표·§9 "launcher 위조" 행·P3 / 원장 #100·#103·#151·#371
**주장**: "origin 자기 검증"(바이너리가 자기 바이트의 sha256을 자기 안에 박힌 목록·sidecar `af.sha256`과 비교)은 **진정성(authenticity)을 전혀 주지 않는다**. 바이너리를 바꾼 자는 sidecar/trailer도 같이 바꾼다. 이것은 전송 오류 탐지(integrity)일 뿐이며 `--ci`에서 "거부" 조건으로 쓰면 이미 `sha256sum -c`로 검증된 tarball에 아무것도 더하지 않는다(§5.7). 더 넓게, §4.2 표·§9의 "매 `continue`·`status` 관측(binary.sha256)"·"hook 자신(`_is_bound_own_abort`)" 방어는 **검증자 = 피검증자**다. 바꿔치기된 `bin/af`가 자기 digest를 kit.json과 대조하는 코드를 돌릴 이유가 없다. v1도 같은 구조였으나(runtime이 자기 launcher를 검증) 제안서는 이것을 "1단계 방어"로 표에 세 번 적어 실제보다 강하게 읽힌다. 1단계(D15, OS 강제 없음)에서 실행 표면 무결성의 **비순환 앵커**는 (a) `start` 시점 사용자 호출의 gate(그 뒤 install 차단 §15)와 (b) 사용자가 직접 보는 tripwire 보고뿐이며, 동적 경로 쓰기(`ln "$L/.agent-flow/bin/af" x && …x` — 같은 uid라 hardlink 뒤 inode 직접 쓰기 가능, leader 경로 리터럴 없음)는 **같은 Bash 호출 안에서** 다음 PostToolUse 전에 끝난다. 그 PostToolUse tripwire가 곧 바뀐 바이너리다.
**근거**: 제안 §5.1 (3) "`cargo auditable`식 trailer 또는 별도 `af.sha256` sidecar 비교 `[추정]`"; §4.2 표 1행; §9 1·2행; v1 `test_hook_integrity.py:440-610`(launcher·interpreter digest는 runtime이 검증); §0 hardlink 실측.
**대안**: (1) **P3는 대안("자기 검증 없음")을 채택**하고 `kit_origin.sha256` 기록 + wrapper/설치 스크립트의 digest 목록 + Release `SHA256SUMS`로만 진정성을 말한다. (2) §9 표의 launcher 위조 행을 "1단계: 탐지는 자기참조(검증자=바이너리), 보장은 `start` gate + §15 install 차단 + D15 명시 무강제; 비순환 보장은 3단계 sandbox의 `<checkout>/.agent-flow` 거부(#314)부터"로 정직하게 적는다. (3) 선택적으로 **P16**(§2-5)으로 바이너리를 worker 쓰기 범위 밖으로 옮겨 자기참조 창을 좁힌다.

### 2-2. high / 제안 §3.2 P1·P2·§3.3 `test_cli.py:4810` 행·§12 / 원장 #200 계보·v1 `tests/test_cli.py:4805-4810`·정본 §20 "제품에서는 v1 runner와 병행"
**주장**: `test_cli.py:4810`("npm `bin`에 `agent-flow` 금지 — Python CLI 단독 소유, npm이 가로채면 status/run이 죽는다")을 "런타임이 하나라 변경"으로 처분한 것은 **병행 기간의 사실과 맞지 않는다**. 정본 §20은 1~4단계 제품을 "v1 runner와 병행"이라 하고 P8은 그것을 "프로젝트 단위"로 정했다 — 즉 **같은 머신**에 v1(Python `agent-flow` console script / brew)과 v2가 공존한다. 이때 `npm i -g agent-flow`(K3·§5.2가 origin 교체 경로로 명시)는 PATH에 두 번째 `agent-flow`를 올리고, PATH 순서에 따라 v1 프로젝트의 bare `agent-flow status`가 v2 wrapper → origin → "v1 kit.json 거부/installation could not be found"로 죽는다. 이것이 guard가 막던 바로 그 사고다. 반대 순서면 v2 origin이 가려진다. harness(`arm_compare.py:2617`·`:278`)도 이름 `agent-flow`에 걸린다 — B/C/D(v1) arm과 L2(v2) arm을 같은 머신에서 돌리는 #409 기간 내내 노출된다.
**근거**: v1 `tests/test_cli.py:4805-4810` 주석 원문; 제안 §5.2 "origin 교체(`npm i -g agent-flow@<ver>` …)"; 정본 §20 L644 "제품에서는 v1 runner와 병행"; 제안 P8.
**대안**: **P1·P2 기각 → 전역 실행 파일 이름을 `agent-flow`가 아닌 것으로**. 가장 자연스러운 것은 v1 npm 계보를 잇는 `agent-flow-kit@2`(bin `agent-flow-kit`, v1과 같은 이름이지만 v1 npm은 설치기였고 v2도 설치기·origin — 역할 동일, 메이저만 상승). 또는 scoped `@agentflow/cli` + bin `af-kit`. 설치본 launcher `.agent-flow/bin/{af,agent-flow}`는 그대로(#372·#371·harness 접두어는 설치 launcher 경로/이름 `agent-flow`를 본다). 이러면 `test_cli.py:4810`은 **유지**로 돌아간다. §1-2를 채택하면 전역 wrapper 자체가 보조가 되어 충돌 면적이 더 준다.

### 2-3. high / 제안 §4.3 "v1 kit.json은 거부(P8; 6단계 migration)"·§5.1 (5)·§5.4·§4.1 host 등록 / 원장 #42·#100·#103·#228
**주장**: P8의 운영 결과가 빠졌다. v1 설치 프로젝트에 v2 `install`은 kit.json(schema 없음)을 보고 거부한다. 사용자가 할 수 있는 유일한 일은 `.agent-flow/`를 지우는 것(v1에 uninstall 동사 없음 — 원장 installer 35건에 없음). 그러면 **v1의 host 등록**(`.claude/settings.json`의 `<abs>/.agent-flow/bin/agent-flow-hook <abs>/.agent-flow/scripts/hooks/*.py` 명령 8건, `.codex/hooks.json`, `.omp/extensions/agent-flow-hooks.ts`, entry 링크)은 남는다. v2 install은 "managed 항목만 merge, custom 보존"(#42)이므로 이 v1 항목을 **custom으로 영구 보존**하고, 이후 모든 도구 호출마다 host가 존재하지 않는 hook 명령을 실행해 실패 출력을 낸다(Claude Code는 command hook의 non-zero를 사용자에게 보여준다). v2 hook integrity는 "미등록 명령 추가 = 위반"(#100 `test_registered_unapproved_managed_path_hook_is_detected`)을 v1 경로에 적용하면 **run 거부**, 적용하지 않으면 **v1 잔재 묵인** 둘 중 하나다. 어느 쪽인지 제안서에 없다.
**근거**: 제안 §4.3 L268, §4.1 L216-218, 원장 #42·#100(인용 guard 이름); v1 `test_hook_integrity.py:120-180`(kit.json 모양: `managed_hook_digests`·`project_launcher_digest`).
**대안**: 1단계 install에 **v1 잔재 감지**를 넣는다: 등록 파일 안에 `.agent-flow/bin/agent-flow-hook` 또는 `.agent-flow/scripts/hooks/` 명령이 있으면 (a) 기본 거부 + 안내, (b) `--remove-v1-registrations` 명시 시 해당 항목만 byte-exact 백업 뒤 제거(#157 세탁 금지 규칙 안). migration 전체(상태·worktree 인식)는 6단계 그대로. P8을 "거부 + v1 등록 잔재 처리 규칙"으로 수정.

### 2-4. medium / 제안 §4.2 "root 규칙"·§4.7 "linked worktree 안의 CLI·hook" / 원장 #314·#330·#372
**주장**: 두 절이 모순된다. §4.2: "`current_exe()` realpath가 `<root>/.agent-flow/bin/{af,agent-flow}`이면 설치본 호출 — root는 `parents[2]`". §4.7: "linked worktree 안의 CLI·hook: leader 설치본만(worktree 안 `kit.json`이 가리지 못함 #314·#330)". 실측(§0)대로 hardlink/사본을 `<int ws>/.agent-flow/bin/af`에 두고 실행하면 `current_exe()`는 그 경로를 돌려주고 §4.2 규칙은 root = int ws로 판정한다 → `<int ws>/.agent-flow/kit.json`을 읽는다. 바이트가 같은 바이너리라도 kit.json·profiles·claim 디렉터리는 공격자 소유가 된다(#314 `test_worktree_local_kit_json_does_not_shadow_the_leader_install`의 반례 그대로). 1단계 worker(int ws bound 세션)는 자기 ws 안에 이것을 만들 수 있다. 제안 §9 "worktree 안 kit.json 심기" 행은 `find_install_root` 기준으로만 답하고 `current_exe` 규칙과의 우선순위를 말하지 않는다.
**근거**: §0 `current_exe` 실측; 제안 L235·L304·L465; v1 `test_hook_integrity.py:806-820`.
**대안**: root 규칙을 "`current_exe` realpath의 `parents[2]`가 **git main worktree(common dir의 부모)와 같을 때만** 설치본; 아니면 설치본 밖 호출로 취급해 `find_install_root(cwd)`→leader 바이너리로 exec(이미 K8 경로)". 그리고 §9 행에 "`current_exe` 위조 경로는 main-worktree 조건으로 거부, 명령 텍스트는 설치 기록 경로와만 일치"를 적는다. 이건 설계 문장 하나지만 빠지면 구현이 §4.2대로 간다.

### 2-5. medium / 제안 §4.1 트리·§8 "kit.json을 runtime root에" 기각 행·§5.5 / 정본 §5·§14.1 G24·원장 #27·#164
**주장**: 설치본(바이너리·kit.json)을 leader **작업 트리** `.agent-flow/`에 두는 선택의 비용이 과소평가됐고, 기각 사유가 약하다. 비용: (1) `git clean -fdx` 한 번으로 실행 표면 소실 → G24 절차(abort → 재설치 → 새 run)로 run id를 버린다; (2) 1단계 worker의 동적 경로 쓰기 범위 안이라 §2-1의 자기참조 창이 넓다; (3) 10MB 바이너리 사본이 leader 트리 안에 있어 tripwire 범위·stamp cache 대상이다. §8의 기각 사유 "hook이 `current_exe`에서 설치본을 찾는 규약·#314 경계·G24 복구가 전부 leader `.agent-flow/` 전제"는 **결론을 전제로 쓴 것**이다 — `<common>/agent-flow/bin/af`에 두면 `current_exe` 규칙은 `parents[2]`가 common dir이 되고, #314 경계(linked worktree는 leader 설치본만)는 common dir 유일성으로 **더 쉽게** 성립하며, G24는 바이너리·kit.json에 대해서는 **필요 없어진다**(런타임 root는 이미 거기 있다, #27). #164("사용자 전역 공유 runtime 재중앙화 금지")는 repo-local이라 위반이 아니다. 단점: 비git 설치 불가(§4-P12와 정합), `.git/` 안 실행 파일이라는 낯섦, `git worktree`의 `.git` 파일(linked) 해석이 host hook 등록 절대 경로에는 무관하지만 `find_install_root`에 필요(이미 하고 있음).
**근거**: 제안 L446, 정본 L176·L509, 원장 #27·#164 원문(§0에서 읽음), `docs/reviews/design-v2-workspace-opus55.md` L7(활성 state를 `<common>/agent-flow/`에 두라는 1라운드 지적이 §5에 반영된 선례).
**대안**: **P16** 신설 — "설치본 실행 파일·kit.json·receipt의 위치: (A) leader `.agent-flow/`(r0) / (B) `<common>/agent-flow/kit/{bin,kit.json,kit-assets.json}`; profiles·skills·templates·project.yaml·local-skills는 사용자 편집 대상이라 (A) 유지". (B)를 추천하되 1단계 결정으로 둔다. 채택 시 §7.2 보호 집합 (a)에서 `bin/`·`kit.json`을 빼고 (b)에 `<common>/agent-flow/kit/`을 넣는다.

### 2-6. medium / 제안 §4.1 "linked worktree … host hook 등록 받음"·§4.5·§9 / 원장 #100·#103·#151·#197·정본 §7.1 1단계 worker
**주장**: 1단계 worker는 **int ws에 bound된 host 세션**이고 그 세션의 hook은 int ws의 `.claude/settings.json`(#151 provision)에서 온다. 이 파일은 worker의 자기 ws 안이라 쓰기 범위다. hook 등록을 지우면 guard·tripwire·spool이 다음 도구 호출부터 사라진다. v1 `verify_managed_hooks(root)`는 **leader 등록 파일만** 검증한다(v1 `test_hook_integrity.py`의 모든 사례가 leader `CLAUDE_SETTINGS`; linked checkout 등록은 `test_worktree_post_create_setup.py:662`의 provision 테스트만 있고 integrity 테스트 없음). 제안 §4.2 표·§9 어디에도 "registered checkout의 등록 파일"은 integrity 대상으로 없다. v1에도 같은 틈이 있었지만(D15 무강제의 일부), 제안이 linked worktree 등록을 §4.1에 명시한 이상 integrity 범위도 명시해야 한다.
**근거**: 제안 L231, v1 `test_hook_integrity.py` 전수(grep `checkout|worktree` → 설치 root 탐색 사례뿐), `test_worktree_post_create_setup.py:662-690`.
**대안**: kit.json `managed_hooks`에 `registered_checkouts[]`(int ws 경로 + 등록 파일 digest)를 두고 `start`·`continue`가 leader와 **같은 규칙**으로 검증(삭제·치환·미등록 추가 = `blocked(hook_integrity)`, 자동 복구 없음). 3단계 sandbox(#197 host 설정 디렉터리 거부)가 오기 전의 탐지 축으로 1단계에 둔다. **P17**.

### 2-7. medium / 제안 §4.2 "판정 기준이 … 명령 텍스트가 설치 기록의 경로와 바이트 단위로 같은가" / 원장 #372·v1 `test_host_write_boundary.py:2660-2700`
**주장**: "바이트 단위 동일"은 v1보다 **엄격**해서 #372("설치 launcher는 bare보다 엄격히 판정되지 않음")를 깬다. v1 guard `test_lifecycle_exemption_requires_the_launcher_to_pick_the_leader_runtime`는 symlink된 **루트 디렉터리**를 거친 경로(`<linked_root>/.agent-flow/bin/agent-flow status`)를 **허용**하고, 자기 checkout 안 symlink·`~` 낱말·cwd 없는 상대 낱말만 거부한다. 바이트 비교는 전자를 거부한다.
**근거**: v1 `tests/test_host_write_boundary.py:2690-2698`(허용 2건), 제안 L235.
**대안**: v1 규칙 그대로 — 명령 이름 낱말을 cwd 기준 realpath로 풀어 설치 기록의 realpath와 비교, `~`·cwd 없는 상대 낱말은 불인정. "바이트 단위" 문구 삭제.

### 2-8. low / 제안 §3.2 npm·§4.2 "`install` 위임(#368)"·§5.6 / 원장 #368
**주장**: 1단계 primary로 광고한 `npx agent-flow@<ver> install .`의 `kit_origin.path`는 npx 캐시(`~/.npm/_npx/<hash>/…`)다. 캐시는 임의로 비워지고 hash는 spec 문자열에 따라 달라 **primary 경로로 설치한 모든 프로젝트에서 #368 위임이 기본적으로 실패**한다("진단"으로 처리). #368 계약을 "유지"로 적었지만 primary 경로에서는 공허하다. §1-2 대안(설치 스크립트가 `~/.local/share/agent-flow/versions/<ver>/af`처럼 **안정 경로**에 둠 — Claude Code native installer와 같은 배치)을 택하면 위임이 실제로 동작한다. 또 `optionalDependencies`는 **정확 버전(`=x.y.z`)** 으로 pin해야 wrapper digest 목록과 1:1이 되는데 명시가 없다; `--omit=optional`·`--ignore-scripts` 환경의 실패 메시지도 결정이 없다.
**근거**: 제안 L237·L345·L158.

### 2-9. low / 제안 §5.7 CI 예제·§5.1 (10) / 원장 #200·#146
**주장**: 예제가 checkout 디렉터리 안에 `tar xzf`하고 `./af install --root .`를 실행한다. "대상 디렉터리 안의 파일은 어떤 것도 실행하지 않는다"(#200 일반화)의 문자와 어긋나고, 압축 해제한 `af`·tarball이 `start` 전 checkout에 남아 "`start` 뒤 checkout 무변경"(D13)의 untracked 잡음이 된다. **대안**: `$RUNNER_TEMP`에 풀고 절대 경로로 install.

### 2-10. low / 제안 §4.7 HOME·XDG·P5 / 원장 #314·#315·#330·정본 §16
**주장**: (1) 정본 §16의 "v1 경로 해석기(XDG·`AGENT_FLOW_STATE_ROOT`·HOME 판정)"에서 `AGENT_FLOW_STATE_ROOT`는 **v1에 없다**(`references/` 전수 grep 0건; v1 테스트는 `XDG_STATE_HOME`만). 제안은 이를 신설하면서 "v1 그대로"처럼 적지 않았지만 정본 문장을 고칠 때 신설임을 명시해야 한다. (2) `XDG_STATE_HOME=""`(XDG 규격상 부재와 동일)의 처리가 없다 — v1 `test_cli.py:9534`가 빈 문자열 사례를 다룬다. (3) HOME 판정은 유지·보강으로 타당.
**근거**: grep 결과(§0), v1 `test_worktree_layout.py:78-96`(기본 `~/.agent-flow/worktrees`, XDG면 `$XDG_STATE_HOME/worktrees`).

### 2-11. low / 제안 §2.5 빌드 타깃·§21 / —
**주장**: macOS 바이너리 배포에 code signing·notarization 결정이 없다. Claude Code·Codex는 둘 다 서명·공증한다(§0 문서: "macOS: signed by Anthropic PBC and notarized"). curl로 받은 미서명 바이너리는 Gatekeeper 경고 없이 돌지만(quarantine xattr는 브라우저만), Rust 링커의 ad-hoc 서명은 `cp`로 보존된다 — 그러나 기업 MDM 환경은 ad-hoc을 거부할 수 있다. §21 `[추정]`에 추가하고 P4에 "서명 없음 = 1단계 Linux만"을 분명히.

---

## 3. 원장 계약·정본 INV·§13·§15와의 충돌

### 3-1. medium / 제안 §3.3·§12 parity 처분 전반 / 원장 #4·#38·#62·#88·#103·#137·#138·#158·#166·#195·#200·#382
**주장**: "구현이 하나 → 변경, 의도는 '구현이 하나뿐임' guard로 대체" 처분은 **대체로 정당**하다. 예외 셋: (1) `test_cli.py:4810` — §2-2대로 병행 기간엔 런타임이 둘이라 변경 근거가 성립하지 않는다 → 유지. (2) #314 "install root 탐색은 Python·OMP 동일 경계" — OMP TS extension을 "Rust 상수에서 생성"하면 OMP 쪽 `resolveInstallRoot`가 사라져 이 parity는 **공허 참**이 되는데 §12는 "유지 + 빈틈 해소"로만 적었다. 생성 TS에 판정 로직이 0임(spawn shim)을 guard로 고정해야 공허 참이 참이다(`test_omp_extension_contains_no_resolver_or_matcher_logic`). (3) #137 "래퍼가 모르는 명령은 stdin과 함께 CLI로" 변경 사유 "래퍼 없음"은 틀리다 — npm wrapper JS는 남고(`spawnSync`), `npx agent-flow status`는 wrapper → origin → exec 두 단계다. 의도(투명 전달)는 유지하고 guard 대상이 wrapper+origin 두 홉임을 적는다.
**근거**: 제안 L176·L189·L533, §4.5 placement(OMP 생성).

### 3-2. medium / 제안 §2.6 §13(ii) 개정·§4.3 kit.json `toolchain` / 정본 §13 (ii)·§9 G4(iii)·r2 G4
**주장**: (ii) 목록에서 `python`이 빠졌다(kit.json 예시 `toolchain{git, uv, node}`). 정본 §9·r2 G4(iii)는 Python 프로젝트 verify provisioning에 `UV_PYTHON=<(ii) pin된 python>`·toolchain digest ⊕ python digest를 요구한다. 제품 런타임에서 Python이 사라져도 **(iii)를 위한 (ii) python 경로 pin은 남는다**. K9의 "(ii) = git·uv(+node)"와 §16.1 개정 문구 "인터프리터 선택 로직 없음"이 이것을 지운다 — #329의 "3.11 미만 후보 건너뜀"은 G10이 guard·harness로 좁혀도 **(iii) python 선택**에는 하한 정책이 필요하다(프로젝트 `requires-python`을 따르는 게 맞고 kit 하한이 아님 — 그 결정이 없다).
**근거**: 정본 L305 `UV_PYTHON=<pin된 python>`, r2 G4 (iii) 원문, 제안 L262·L28.
**대안**: kit.json `toolchain.python{path,version,sha256}|null` 추가, 선택 규칙 "프로젝트 `.python-version`/`requires-python` → uv-managed → PATH, kit 하한 없음"을 §9에 적고 #329 처분을 "변경(제품 런타임 하한 소멸; (iii) python은 프로젝트 하한)"으로.

### 3-3. low / 제안 §2.6 §13(ii) "차단 0(예외 없음)"·K9 / r2 D7·원장 #151·`test_replaced_launcher_interpreter_is_detected`
**주장**: D7 예외("launcher가 exec하는 Python만 integrity") 삭제는 **정당**하다 — 예외의 대상이 소멸한다. 단 #151의 후반("내용·인터프리터 교체는 무결성 gate가 탐지")은 바이너리 digest 하나로 접히므로 guard 이름 `test_launcher_ignores_env_interpreter_and_detects_replacement`의 전반("env로 인터프리터 교체 불가")은 공허 참이다. 대응표 비고를 그렇게 적으면 된다. 충돌 없음.

### 3-4. low / 제안 K7·§5.1 (4) 비git lease 경로 / 원장 #124·#226
**주장**: "비git은 `<root>/.agent-flow/install.lock`"은 lock 위치 규칙을 둘로 만든다. #124 "cross-process lock은 어디서 잡든 같은 파일, common dir 해석 실패는 다른 경로로 접지 않음"의 정신과 어긋난다(install.lock은 run lease와 상호배제해야 하는데 run은 비git에서 시작조차 못 한다 — P12). §4-2와 함께 P12 기각이 깔끔하다.

### 3-5. low / 제안 §4.5 hook 표 `stop-gate`·`session-render` / 원장 #103 "관측 hook은 PostToolUse만"·#228
**주장**: 충돌 없음을 확인했다 — `stop-gate`는 projection만 읽고(관측 기록 없음) `session-render`는 주입이지 관측이 아니다. 단 `session-render`가 PreCompact에도 붙는 것은 정본 §8.3 그대로. 기록용.

---

## 4. 상태 루트·runtime root(P5)·kit.json schema 2·v1 거부(P8)

### 4-1. medium / 제안 §4.7·P5 / 정본 §3 "상태 루트 `~/.agent-flow/state/<repo_id>/`"·§5·§16
**주장**: 제안이 정본 §3·§5·§16의 세 문장이 서로 다르다는 것을 **정확히 짚었고**, 처방(runtime root = `<common>/agent-flow/`, 사용자 상태 루트 = XDG state)도 1라운드 리뷰 L7의 결론과 같다. 남은 문제: (1) §2-10의 `AGENT_FLOW_STATE_ROOT` 신설 명시·XDG 빈 문자열; (2) `<common>/agent-flow/runs/*/ledger.jsonl`은 사용자의 `rm -rf .git`·재clone·백업 정책(`.git/` 제외가 흔함)으로 소실된다 — I3 감사 추적 요구와 충돌하므로 `af gc`/archive가 **사용자 상태 루트로 archive 복사**하는 규칙(정본 §5 "run 종료 시 archive")의 목적지를 명시해야 한다(제안 §4.1 트리에 archive 위치가 없다); (3) 중앙 ws 루트 새 기본값(`~/.local/state/agent-flow/worktrees`)은 v1 `~/.agent-flow/worktrees`와 다르므로 v1 run이 남아 있는 머신에서 "인식·adopt·정리만"의 **정리 대상 판정이 v1 manifest 형식을 읽어야** 한다 — 6단계 migration과 1단계 "legacy 위치 인식" 사이 경계가 §7 표에 없다.
**대안**: §4.1 트리에 `<state root>/archive/<repo-id>/<run>.tar.zst` 추가; "legacy 위치 **열거만**, adopt·정리는 6단계"로 1단계 범위를 좁힌다.

### 4-2. medium / 제안 §4.7 "비git 디렉터리 install은 허용(경고), `start`는 거부"·P12 / 원장 #124·#315
**주장**: 허용해도 아무것도 할 수 없는 설치본(run 불가)이 생기고, lease·runtime root·`current_exe` root 규칙 전부에 "비git이면" 분기가 하나씩 는다(§3-4). hook 등록은 되므로 host 세션은 매 호출 hook을 돌리지만 binding도 claim도 없어 항상 exit 0 — 사용자는 "설치됐다"고 믿는다. **대안**: P12 기각 → 비git은 install도 rc 2 + "git init 후 다시".

### 4-3. medium / 제안 §4.3·P8·§5.6 "같은 프로젝트에 v1·v2 공존 없음" / 정본 §20·§10.7
**주장**: §2-3(등록 잔재)·§2-2(이름 충돌)에 더해, "병행 = 프로젝트 단위"는 **같은 프로젝트에서 v1 arm과 v2 arm을 비교**하는 #409 L2 측정(정본 §17: harness checkout은 일회용)과는 무관하지만, 사용자가 자기 프로젝트에서 v2를 시험해보고 v1로 되돌리는 경로(롤백)가 없다: v2 `uninstall`은 v1을 복원하지 않고, v1 재설치는 v2 kit.json(schema 2)을 모른다 — v1 integrity는 `project_launcher_digest` 부재를 "predates the managed launcher" **위반**으로 보고하므로(v1 `test_kit_json_without_launcher_digest_reads_as_an_old_install`: 위반 목록에 포함, "does not match"와만 구분) run은 거부되지만 진단은 "구버전 v1 설치본이니 v1을 재설치하라"는 **오진**이고, v1 재설치는 v2 `bin/af`·receipt를 모른 채 자기 파일을 덧쓴다(v2 바이너리 사본 10MB가 고아로 남는다).
**근거**: v1 `test_hook_integrity.py:500-515`(위반 목록에 "predates" 포함).
**대안**: P8에 "v2 `uninstall`은 kit.json·bin·receipt를 **전부** 지우고 v1 등록 잔재와 같은 규칙으로 v2 등록을 지운다(상태 보존)"를 명시(§5.4는 이미 비슷하나 "v1 재설치 가능 상태"를 종료 조건으로). 1단계 `install-smoke`에 "v2 install → uninstall → v1 install → v1 status rc 0" 1회 추가.

---

## 5. 1단계 최소 범위·빠진 결정

- **high — §1-4·§1-5**(위). 빠진 결정 P15(architecture-lint), 1a/1b 분할.
- **medium / 제안 §7 "npm wrapper + GitHub Release 워크플로(linux musl ×2) 포함", P4** — macOS를 2단계로 미루면 1단계 산출물을 쓸 수 있는 사람은 Linux 컨테이너뿐이다(개발자 로컬 2순위 = 사실상 제품 dogfooding 0). darwin-arm64 **빌드**만 1단계에 넣고(macos runner 1 job) seatbelt profile·서명은 2단계로 — 비용은 CI job 하나다.
- **medium / 빠진 결정 — Windows 거부 메시지**: Claude Code는 native Windows를 지원한다(§0 문서). E7 "비범위"면 install이 어떻게 거부하는지(wrapper의 `optionalDependencies` 미해결 시 메시지, 설치 스크립트의 OS 판정) 한 줄이 필요하다.
- **medium / 빠진 결정 — P16·P17**(§2-5·§2-6).
- **low / 빠진 결정 — hook 명령의 인용**: 프로젝트 경로에 공백·따옴표가 있으면 등록 명령 문자열은 `shlex.quote` 형태여야 하고(v1 `_hook_command`), "명령 문자열 비교"는 인용 정규화를 거쳐야 한다(§2-7과 같은 규칙).
- **low / 빠진 결정 — `af` 서브커맨드 `install`·`uninstall`·`doctor`·`hook`이 lifecycle 면제 밖**임은 §11에 있으나, `hook`은 host가 실행하므로 호출 텍스트가 사용자 명령에 나타나지 않는다. worker가 `.agent-flow/bin/af hook guard-host-worktree`를 **직접** 부르면(설치 경로 그대로) #372 규칙상 bare와 동치 → `hook`은 lifecycle 4동사가 아니라 면제 없음·R1 판정. 문제 없지만 명시 권장.
- **low / 빠진 결정 — `clap` 축약**: clap 4는 기본 `infer_long_args=false`라 #371 "argparse 축약 거절"이 자연 충족된다. guard 이름만 적으면 된다.
- **low / 빠진 결정 — YAML(P14)**: `serde_yaml` 비유지는 사실(2024 archive). `saphyr`/`yaml-rust2` 중 어느 것이든 #300 규칙(중복 키·비문자열 키·merge 키·파일·줄·키 진단)을 이벤트 수준에서 구현해야 하므로 "1단계 착수 전 두 crate로 #300 fixture 7종 실측 후 결정"을 P14에 조건으로.

---

## 6. 결정 항목별 판정

| 항목 | 판정 | 조건·사유(리뷰 §) |
|---|---|---|
| K1 Rust 단일 바이너리 | **수정 후 채택** | L1 가중 하향·병렬 실측으로 §2.2·§7.3 문구 정정(§1-1), Node 전제 삭제(§1-2), 하이브리드 기각 사유 정정(§1-3), 1a/1b 분할(§1-5) |
| K2 채널 | **수정 후 채택** | canonical=Release 유지; primary = 설치 스크립트(checksum 내장), npm은 보조·2단계(§1-2·§2-8) |
| K3 origin ≠ 실행 표면, 프로젝트 사본 | **채택** | 위치는 P16으로 재검토(§2-5) |
| K4 launcher = 바이너리 | **수정 후 채택** | root 규칙에 main-worktree 조건(§2-4), 명령 텍스트 비교는 v1 realpath 규칙(§2-7) |
| K5 kit.json schema 2 | **수정 후 채택** | `toolchain.python` 추가(§3-2), `registered_checkouts`(§2-6), v1 등록 잔재 규칙(§2-3) |
| K6 설치 레이아웃 | **채택** | archive 위치 추가(§4-1); P16 채택 시 `bin/`·kit.json 이동 |
| K7 install 알고리즘 = v1 계약 | **수정 후 채택** | (3) 자기 digest 삭제(§2-1), 비git lease 분기 삭제(§3-4), CI 예제 정합(§2-9) |
| K8 업그레이드·exec relay | **수정 후 채택** | npx 캐시 origin은 primary에서 공허(§2-8); relay는 면제 대상 아님 명시 |
| K9 4등급 재정의 | **수정 후 채택** | (ii)에 python 유지(for (iii))(§3-2); architecture-lint (i) 처분 P15(§1-4) |
| K10 소스 저장소 | **채택** | af-core IO guard를 clippy disallowed로(§1-7) |
| K11 parity 처분 | **수정 후 채택** | `test_cli.py:4810` 유지로 복귀(§2-2), #314 OMP 공허 참 guard(§3-1), #137 두 홉 |
| P0 언어 | **수정 후 채택** | = K1 |
| P1 npm 이름 `agent-flow` | **기각** | `agent-flow-kit@2`(bin ≠ `agent-flow`) 또는 scoped + bin `af-kit`(§2-2) |
| P2 전역 `af` 없음 | **채택** | — |
| P3 sidecar 자기 digest | **기각** | 대안 "자기 검증 없음 + Release checksum + `kit_origin.sha256`" 채택(§2-1) |
| P4 macOS 2단계 | **수정 후 채택** | darwin-arm64 빌드 1단계, seatbelt·서명 2단계(§5·§2-11) |
| P5 상태 루트 | **수정 후 채택** | `AGENT_FLOW_STATE_ROOT` 신설 명시, XDG 빈 문자열, archive 목적지, legacy는 열거만(§2-10·§4-1) |
| P6 host 등록 기계 로컬 | **채택** | — |
| P7 공급망 단계 | **수정 후 채택** | 1단계 checksum·digest 기록; attestation 검증은 `--ci`에 2단계(6단계는 늦다) |
| P8 v1 kit.json 거부 | **수정 후 채택** | v1 등록 잔재 감지·`--remove-v1-registrations`(§2-3), v1 재설치 가능 uninstall(§4-3) |
| P9 digest 매 continue(stamp cache) | **채택** | 35ms/10MB 실측, cache로 생략 |
| P10 brew 6단계 | **채택** | — |
| P11 plugin 보류 | **채택** | — |
| P12 비git install 허용 | **기각** | install도 거부(§4-2·§3-4) |
| P13 cargo vet 2단계 | **채택** | — |
| P14 YAML crate | **수정 후 채택** | #300 fixture로 두 crate 실측 후 확정(§5) |
| **P15(신설)** architecture-lint 1단계 처분 | — | 추천 (a) 1단계 gate 집합에서 제외·`required:false`, #158·#333 "변경"(§1-4) |
| **P16(신설)** 실행 파일·kit.json 위치 | — | 추천 `<common>/agent-flow/kit/`(§2-5) |
| **P17(신설)** registered checkout 등록 파일 integrity | — | 추천 1단계 포함(§2-6) |

## 7. critical / high 한 줄 요약

- critical: 없음(결정을 뒤집어야 하는 결함은 없고, 아래 high 4건은 전부 r1에서 고칠 수 있다).
- high §1-4: 배포 profile 전부의 `required` gate `architecture-lint`가 1단계 범위에 없다 — Rust 포팅 또는 gate 집합 축소(P15) 결정 없이는 1단계 `done` 불가.
- high §1-5: 1단계 범위(설치기 73 guard·host 3종·hook 8·셸 파서·YAML·npm·release + 정본 1단계)가 직렬로 너무 넓다 — 1a/1b 분할.
- high §2-1: 바이너리 자기 digest 검증(P3)·"매 continue integrity"는 검증자=피검증자라 1단계 방어가 아니다 — P3 대안 채택, §9 문구 정직화.
- high §2-2: 병행 기간 같은 머신에 v1 `agent-flow`와 v2 npm `agent-flow`가 공존해 `test_cli.py:4810`이 막던 사고가 재현된다 — 전역 이름 분리(P1·P2 기각).
- high §2-3: v1 설치 프로젝트의 host 등록 잔재를 v2가 custom으로 영구 보존해 매 도구 호출 실패 hook을 남긴다 — v1 잔재 감지·제거 규칙(P8 수정).


## 프롬프트

```text
너는 적대적 리뷰어다. 저장소 /home/user/agentFlow 에서 파일을 읽기만 하고 아무것도 수정하지 마라. (측정이 필요하면 scratchpad 밖에 쓰지 말고 /tmp 아래 임시 디렉터리에서만.)

대상: docs/design/proposals/packaging-install.md (r0 — 구현 언어 Rust 단일 바이너리, 배포 채널 GitHub Release + npm wrapper, 대상 프로젝트 설치 레이아웃, kit 소스 저장소 레이아웃, 1단계 최소 범위).
근거: docs/design/agent-flow-v2-design.md(정본 v2.4), docs/design/proposals/stage1-gaps-recommendation.md(r2), docs/design/proposals/composition-graph.md(r1), docs/regression-ledger/v2-mapping.md(installer·hooks-host 행), /home/user/agentFlow/AGENTS.md, references/v1@b421c977/(원장·guard·hooks; 읽기 전용, 실행·import 금지).
사용자 전제: 프로덕트 수준. v1 코드 재사용 없이 새로 만든다. 원칙 7("arm과 제품은 같은 코드")은 harness가 같은 빌드를 구동한다는 뜻(언어 요구 아님).

공격할 것:
1. 언어 결정(Rust)의 근거가 사실인가: 기동 지연 측정 방법의 타당성(직접 재현 가능하면 재현), 비교 기각 사유(TS·Bun·Python 코어+Rust hot-path)의 정확성, 1단계 일정·범위 위험(Rust로 ledger·해석기·CLI·설치기·Landlock·리뷰어 launcher를 1단계에)의 과소평가 여부. 더 나은 대안이 있으면 구체적으로.
2. 배포·설치 모델의 보안: npm wrapper·postinstall·optionalDependencies 공급망, 바이너리 자기 digest 검증의 순환성(자기가 자기를 검증), launcher=바이너리 위조·PATH 하이재킹·hardlink, 설치본 밖 호출의 exec relay 경로, HOME/XDG 판정, managed worktree 안 install skip(#15·#27·#29).
3. 원장 계약(installer 35·hooks-host·#100·#103·#164·#166·#216·#226·#368 등)과 정본 INV·§13 실행 파일 4등급·§15 install 차단과의 충돌. parity 계약 "변경" 처분이 정당한가.
4. 상태 루트·runtime root 위치(P5) 정본 불일치, kit.json schema 2·v1 거부(P8)의 운영 영향.
5. 1단계 최소 범위가 현실적인가, 빠진 결정.

출력(한국어, 마크다운): 항목마다 `severity(critical|high|medium|low) / 위치(제안 §·정본 §) / 주장 / 근거(파일:줄·실측) / 대안`. 추정은 `[추정]`. 마지막에 결정 항목(K1–K10, P0–P14)별 판정 표(채택/수정 후 채택/기각). 근거 없는 일반론 금지.
```
