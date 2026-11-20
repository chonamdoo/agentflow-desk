# CodeDen Upstream 이슈(`#561`–`#570`) 예방 가드 및 회귀 시험 명세

- **작성일**: 2026-11-21
- **대상 저장소**: `agentflow-desk` (설계 7판 최종본 기준), `agentFlow` (`feat/afdesk-m0-integrated`), CodeDen 포크(`app/`, M1–M5)
- **upstream 기준선**: `leonvanzyl/codeden` `main` @ `911551159b30ae44367c1cea5f2ba3fa9f755346` (`2026-11-17T13:15:41Z`, *`Auto: Invoke-WebRequest … -OutFile <outside> and PowerShell's ${C:\path} file syntax read and write files outside the worktree without asking (#548)`*)
- **표기 원칙**: `[이슈 확인]`은 `gh api repos/leonvanzyl/codeden/issues/<n>` 출력에서 직접 확인한 사실, `[코드 확인]`은 `agentFlow` (`git show feat/afdesk-m0-integrated:...`)에서 직접 확인한 사실, `[문서 확인]`은 `design/DESIGN.md` 및 `design/SPEC/`에서 직접 확인한 사실이다. `~/.claude*`, `~/.codex*`, `auth.json` 등 자격 증명 파일은 일절 읽거나 접근하지 않았다.

---

## 0. 핵심 결론 (Executive Summary)

1. **Upstream 기준선 유지**: `leonvanzyl/codeden` `main`은 여전히 `911551159b30ae44367c1cea5f2ba3fa9f755346`이며, 그 이후 병합된 PR이 없다(`DESIGN.md` §3.7, `IMPLEMENTER-GUIDE.md` §2.2 그대로 유효).
2. **추적 PR 현황**:
   - **`#559`** (macOS 로그인 셸 `PATH`·`knownLocations` 확장·Cursor background `authenticate` 금지, `#556`/`#557` 수정): **M1 `C1`/`C3`/`C6`/`E-6`**에서 유입 대상.
   - **`#560`** (macOS `electronDist` 경로 수정, `#558` 수정): **M5 `C24`/`S33`** 착수 전 유입 대상.
   - **`#563`** (Windows Auto 위험 분류기 `popd`/`cmd start`/`Start-Process` 파이프 보완, `#550` 수정): 미병합 PR **`#553`을 대체(supersede)** 하는 후속 PR. `IMPLEMENTER-GUIDE.md` §2.2 및 `DESIGN.md` §3.7의 추종 규칙에 따라 **upstream `main` 병합본을 기다린 뒤** 반영한다(미병합 상태에서 선반영하지 않음).
3. **고위험 회귀 대상(`#561`, `#570`, `#569`, `#568`, `#565`)**:
   - `#561`은 M1 `C1`/`C3`의 CodeDen 프로바이더 탐지(`locate.ts`)뿐 아니라 **`af tools resolve` (`crates/af-cli/src/tools.rs`)의 `resolve_one`/`run_resolve`가 버전을 보지 않고 첫 `PATH` 실행 파일을 `tools.lock.json`에 고정하는 구조**와 맞물려 있어, M1 `C3`/`K12`/`K26`에서 반드시 명시적 방어(`--claude`/`--codex` 우선 전달, `--version` 전용 진단, `< *_MIN_VERSION` 인증 프로브 차단)를 구현해야 한다.
   - `#567`(Claude in Chrome)은 자격 증명 분리 원칙(`DESIGN.md` §9.3, `IMPLEMENTER-GUIDE.md` §3.5) 위반이므로 **기본 거부(REJECT by default)** 로 못 박는다.

---

## 1. Upstream 기준선 및 열린 PR 추적 표

| 번호 | 구분 / 상태 | 제목 요약 | AgentFlow Desk 영향 & 처리 방침 |
|---|---|---|---|
| `main` | 커밋 `911551159b` | `#548` 병합 후 변화 없음 | `[이슈 확인]` 기준 커밋 변경 없음(`DESIGN.md` §3.7 기준선 유지). |
| `#559` | 열린 PR (`pr/macos-cli-detection`) | 로그인 셸 `PATH` 병합, `knownLocations` 확장, `runTool` 보완, Cursor 배경 `authenticate` 차단(`#556`, `#557`) | **M1 `C1`/`C3`/`C6`/`E-6` 유입** (`app/UPSTREAM`에 `upstream-unmerged: #559 @<sha>` 기록, 워커 `PATH`는 `path_env`로 고정). |
| `#560` | 열린 PR (`pr/desktop-build-electron-dist`) | macOS `electronDist` 경로 수정(`#558`) | **M5 `C24` (`S33`) 착수 전 유입** (`apps/desktop/scripts/package.mjs` 충돌 예방). |
| `#563` | 열린 PR (`#550` 수정) | Auto 분류기: `popd`/`Pop-Location`, `cmd start` 타이틀·`/d`, `Start-Process` 셸 파이프(`curl … \| cmd`) | **`#553`을 대체(supersede)** 한 Windows Auto 분류기 PR. **upstream `main` 병합을 기다린다**(`IMPLEMENTER-GUIDE.md` §2.2, `DESIGN.md` §3.7). |
| `#561` | 열린 이슈 | `/usr/local/bin` 구버전(`claude 2.0.8`, `codex 0.42.0`)이 `~/.local/bin` 신버전을 가려 유료 13초 timeout·오탐 발생 + Dock `gh` 경로 누락 | **M1 `C1`/`C3`/`K12`/`K26` 필수 예방 가드** (§2.1, §2.2). |
| `#565` | 열린 이슈 | 에이전트 종료 후에도 >2.8 GB RAM · ~47% CPU 점유 지속 | **M0(cgroup v2) + M1 `C4`/`C6`/`C11` + M1/M6 QA 검증** (§2.6). |
| `#568` | 열린 이슈 | 프로젝트 자율 수준 변경이 실행 중 세션에 미적용 + 숨겨진 `autonomyMode` 충돌 | **M1 `C13`/`C14` + M2 `K27`/`C17` 단일 진실 원천 및 UI 명시** (§2.5). |
| `#569` | 열린 이슈 | PM `start_session` `provider` 매개변수에 허용 ID `enum`/설치 상태 부재 | **M2 `C16` 스키마 `enum` 제약 + 사전 검증 + 테스트** (§2.4). |
| `#570` | 열린 이슈 | 모델 연결 오류 상태에서 PM·Orchestrator 모델 변경 불가 | **M2 `C16`/`C20` + M3 `C21`/`C22` 오류 상태 역할 모델 변경·복구** (§2.3). |
| `#562`, `#564`, `#566`, `#567` | 기능/요청 이슈 | Pi.dev(`#562`), UI i18n(`#564`), Antigravity `agy`(`#566`), Claude in Chrome(`#567`) | **`#567`은 보안 원칙상 기본 거부**, 나머지는 M1–M6 범위 외 백로그 기록 (§3). |

---

## 2. 패키지별 버그 예방 체크리스트 및 필수 회귀 시험

### 2.1 `#561` — 구버전 CLI 가림(Shadowing)·유료 13초 인증 타임아웃·Dock `PATH` (`M1 C1 / C3`)

- **근본 원인** `[이슈 확인]`:
  1. macOS 등에서 `/usr/local/bin/claude` (`2.0.8`), `/usr/local/bin/codex` (`0.42.0`)처럼 과거 npm 전역 설치본이 남아 있을 때, `~/.local/bin/claude` (`2.1.327`), `~/.local/bin/codex` (`0.170.0`)이 공존해도 `packages/providers/src/util/locate.ts`의 `findExecutable`이 `PATH` 순서상 **첫 `--version` 성공 바이너리만 선택**하고 중단한다.
  2. `claude 2.0.8`은 `auth status` 서브커맨드가 없어 `claude auth status`를 **채팅 프롬프트로 실행**하며 약 13초간 유료 모델 호출 후 타임아웃(`detect_failed`)에 걸린다.
  3. `codex 0.42.0`은 URL(streamable HTTP) MCP 설정이 들어 있는 현재 `config.toml`을 파싱하지 못해(`missing field 'command'`) `codex login status`가 exit 1을 내고 UI가 `"Not signed in"`으로 오진한다.
  4. `detectClaude`/`detectCodex`가 `CLAUDE_MIN_VERSION` (`2.1.250`)·`CODEX_MIN_VERSION` (`0.160.0`) 미만임을 알면서도 UI가 `version_unsupported`보다 인증 오류를 먼저 노출해 사용자가 "Sign in"으로 헛걸음한다.
  5. Dock/Finder로 띄운 GUI 앱은 `launchd` 최소 `PATH`(`/usr/bin:/bin:/usr/sbin:/sbin`)만 받아 `/opt/homebrew/bin/gh`나 `~/.local/bin/*`를 놓친다(`#556`, `#561` 댓글 `launchctl setenv PATH` 우회).

- **예방 가드 체크리스트 (`M1 C1 / C3`, PR `#559` + `locate.ts`)**:
  - [ ] **전체 후보 수집**: `applyLoginShellPath()`(PR `#559`) 적용 후 로그인 셸 `PATH`의 **모든** 디렉터리와 `knownLocations`(`~/.local/bin`, `/opt/homebrew/bin`, Bun/pnpm/Volta/npm prefix 등)를 끝까지 훑어 실행 가능한 후보를 모두 모은다(첫 히트에서 조기 반환 금지).
  - [ ] **버전 우선 선택**: 수집한 후보마다 cheap `--version`만 먼저 실행해 `*_MIN_VERSION` 이상인 후보 중 **가장 최신 버전**(동률이면 `PATH` 우선)을 선택한다. 지원 최소 버전 이상 후보가 하나도 없을 때만 구버전을 fallback 보고용으로 남긴다.
  - [ ] **미지원 구버전 인증 프로브 차단 (절대 규칙)**: `version < *_MIN_VERSION`인 바이너리에 대해서는 **`auth status` / `login status` 등 인증 프로브를 절대 호출하지 않는다.** (`claude 2.0.8` 유료 13초 모델 호출 및 `IMPLEMENTER-GUIDE.md` §3.10 유료 호출 금지 원칙 위반 원천 봉쇄.)
  - [ ] **오류 우선순위 및 다중 경로 표시**: 선택(또는 유일하게 발견)된 바이너리가 `version < *_MIN_VERSION`이면 인증 실패(`Not signed in`, `detect_failed`)보다 **`version_unsupported`를 우선 표시**하고, 발견된 구버전 경로(`/usr/local/bin/...`)와 더 새 후보 경로(있는 경우)를 함께 안내한다.
  - [ ] **`gh` 및 `runTool` 정합성 (`#559`)**: Dock 기동 앱에서도 `applyLoginShellPath()` 이후 `runTool`이 `/opt/homebrew/bin/gh` 등 `knownLocations`를 일관되게 찾는지 확인한다.

- **필수 회귀 시험 (`M1 C1 / C3`, 가짜 바이너리 사용)**:
  1. `locate prefers newer binary meeting min version over stale PATH copy`: 가짜 `PATH` 앞단에 `claude 2.0.8`(실행 시 `auth status` 인자를 받으면 오류/지연 기록) 및 `codex 0.42.0`을 두고, 뒤쪽 또는 `~/.local/bin`에 `claude 2.1.327`·`codex 0.170.0`을 둔 상태에서 `~/.local/bin` 신버전이 선택되고 `2.0.8`/`0.42.0`의 auth 명령은 0회 호출됨을 단언한다.
  2. `locate skips auth probe and surfaces version_unsupported first when only stale copy exists`: `2.0.8`만 존재할 때 `auth status` 호출 로그가 **0건**이고 결과 상태가 `version_unsupported`(경로 포함)이며 `"Not signed in"`/`detect_failed`로 덮이지 않음을 단언한다.
  3. `dock minimal env finds homebrew gh and local claude/codex`: `env -i HOME=... USER=... SHELL=... PATH=/usr/bin:/bin:/usr/sbin:/sbin` 조건(`E-6`)에서 `applyLoginShellPath()` 이후 `gh`, `claude`, `codex` 모두 탐지됨을 확인한다.

---

### 2.2 `#561` 관련 `crates/af-cli/src/tools.rs` 읽기 전용 감사 결과 (`M0` vs `M1 C3 / K12 / K26`)

`git -C /Users/namdoo/Developer/Aiproject/agentFlow show feat/afdesk-m0-integrated:crates/af-cli/src/tools.rs`를 읽기 전용으로 전수 점검한 결과는 다음과 같다 `[코드 확인]`.

1. **현재 `tools.rs`의 구현 상태**:
   - `find_in_path(name)` (L162–174): `std::env::split_paths(&path_var)`를 순회하며 `is_executable_file(&cand)`(`meta.is_file() && (mode & 0o111 != 0)`)가 참인 **첫 번째 파일만 즉시 반환**한다.
   - `find_in_login_shell(name)` (L176–241): `find_in_path(name)`이 `None`일 때만 fallback으로 호출되며, `$SHELL -lc "command -v {name}"`을 실행해 단일 경로만 읽는다.
   - `resolve_one(explicit, name)` (L243–259): `explicit` (`--af`/`--claude`/`--codex`) → `find_in_path` → `find_in_login_shell` 순서이며, **후보들의 `--version`을 조회하거나 여러 후보 중 버전을 비교하는 로직이 없다.**
   - `run_resolve(opts)` (L453–501): `af`만 `probe_af_version(p)`(L261–280)로 `--version`을 검사하고, `claude`와 `codex`는 **`tool_entry(p, None)`으로 버전 검사 없이 즉시 SHA-256을 계산해 `tools.lock.json`에 기록**한다. (`path_env` 기록은 `CONTRACTS.md` §14 예고대로 M1 범위라 M0 파일에는 아직 없다.)
   - `resolve_work_provider_fd` (L526–669) 및 `af work` (`scope.rs:2191`): 실행 시 `PATH`를 다시 보지 않고 `<state_root>/tools.lock.json`에 기록된 경로의 fd와 SHA-256만 검증해 실행한다.

2. **`#561`이 `af tools resolve` 및 `M1 C3 / K26`에 미치는 직접 영향**:
   - 사용자의 `/usr/local/bin`에 구버전 `claude 2.0.8` / `codex 0.42.0`이 남아 있고 `PATH`에서 `~/.local/bin`보다 앞에 오면(macOS `/etc/paths` 기본 순서에서 흔함), 또는 GUI 환경에서 `/usr/local/bin`만 `PATH`에 들어오면, **인자 없는 `af tools resolve`는 구버전 `/usr/local/bin/{claude,codex}`를 `tools.lock.json`에 고정해 버린다.**
   - `M1 C3` (`apps/server/src/af/tools.ts`)와 `af work`는 `tools.lock.json`만 신뢰하고 `PATH`를 타지 않으므로(`[문서 확인]` `CONTRACTS.md` §14, `M1.md` C3), CodeDen의 `locate.ts`만 고쳐도 `tools.lock.json`이 이미 구버전을 가리키고 있으면 실제 워커 실행과 온보딩/설정이 어긋나거나 구버전 바이너리가 실행된다.

3. **M0 긴급 후속 수정 필요 여부 vs M1 `C3 / K12 / K26` 대응 판정**:
   - **M0 긴급 후속 패치 불필요 (보류 적합)**:
     - M0 `tools.rs`는 `CONTRACTS.md` §14의 명시 규칙(*"찾는 순서: 인자 → 지금 `PATH` → `getpwuid`의 로그인 셸로 `-lc 'command -v <이름>'`"*)을 충실히 구현하고 있으며, M0 primary target은 Linux Colima 환경이고, 이미 `--claude <경로> --codex <경로>` 명시 인자 우회 경로를 제공한다.
     - `CONTRACTS.md` §14의 탐색 순서 문구 자체를 바꾸는 작업은 7판 계약과 맞물리므로(`IMPLEMENTER-GUIDE.md` §3.11, §8), M0 마감(`K5`) 직전에 임의로 변경할 사안이 아니다.
   - **M1 `C3 / K12 / K26` 필수 예방 조치**:
     - [ ] **M1 `C3` (`apps/server/src/af/tools.ts`)**: `applyLoginShellPath()` 완료 후 버전 인지 `locate.ts`로 검증된 `claude`·`codex` 경로를 얻고, `tools.lock.json`을 생성/갱신할 때 **명시적 `--claude <verified_path> --codex <verified_path>` 인자를 `af tools resolve`에 전달**한다. 기존 `tools.lock.json`에 기록된 경로의 `--version`이 `*_MIN_VERSION` 미만이면 `version_unsupported`로 표기하고 재고정 명령(`af tools resolve --claude … --codex …`)을 안내/호출한다.
     - [ ] **M1 `K12` (`path_env` in `tools.lock.json`)**: `CONTRACTS.md` §14에 따라 M1에서 `tools.lock.json`에 `path_env`(로그인 셸 `PATH`)를 저장할 때, 최소 `launchd PATH`가 아닌 로그인 셸 `PATH`를 채집하고 `E-6`에서 워커 `PATH` 일치를 검증한다.
     - [ ] **M1 `K26` / `af doctor` (읽기 전용 진단 보강, 계약 변경 없음)**: `crates/af-cli/src/doctor.rs`에서 `tools.lock.json`의 `claude`/`codex` 경로에 대해 **오직 `--version`만**(절대 `auth status` 금지) 확인해 최소 지원 버전 미만 또는 `PATH`/알려진 경로(`~/.local/bin`)의 더 새 버전 가림이 감지되면 `Warning`과 함께 `af tools resolve --claude <newer> --codex <newer>` 수정 안내를 출력한다. (향후 `af tools resolve` 자체를 다중 후보 버전 비교로 바꾸고 싶다면 `IMPLEMENTER-GUIDE.md` §8 `design-change` 절차를 먼저 밟는다.)

---

### 2.3 `#570` — 모델 연결 오류 시 PM / Orchestrator 모델 변경 불가 (`M2 C16 / C20`, `M3 C21 / C22`)

- **원인 및 계약 접점**:
  - `[이슈 확인]` `#570`은 모델 연결 오류(잘못된 모델 ID, 인증/네트워크 실패, 엔드포인트 불통) 상태에서 PM 또는 Orchestrator의 모델 선택 UI/설정이 잠기거나 실행 중 세션 복구에 막혀 모델을 바꿀 수 없는 문제다.
  - `[문서 확인]` `DESIGN.md` §6.5·§9.4는 역할 모델 설정을 `settings.providers.<role>`에 두고, `CONTRACTS.md` §18.1 및 `M2.md` `X32` / `M3.md` `X35`는 **역할 세션에는 run 원장이 없으며**, 중단은 `af scope end --role <pm|orchestrator> --project <id|global>`로 범위만 비우면 워커/run은 손상 없이 유지된다고 규정한다. (워커 run과 달리 역할 세션은 genesis에 모델이 영구 고정되지 않는다.)

- **예방 가드 체크리스트 (`M2 C16`, `M3 C21`)**:
  - [ ] **오류·단절 상태 편집 허용**: PM/Orchestrator 세션이 연결 오류, startup 실패, crashed, 또는 disconnected 상태여도 모델/프로바이더 선택기(`settings.providers.<role>` / 프로젝트 역할 설정)는 항상 편집 가능하고 즉시 저장(`persist`)되어야 한다. (살아 있는 역할 세션 RPC 응답에 설정 저장을 의존하지 않는다.)
  - [ ] **안전한 스코프 정리 후 재기동**: 모델/프로바이더 변경 시 기존 오류 상태의 `role-pm-<project>` 또는 `role-orchestrator-global` 범위를 `af scope end` / reconcile로 깨끗이 종료·정리한 뒤 새 모델 설정으로 새 역할 세션을 띄운다.
  - [ ] **워커 run 불간섭**: 역할 모델 변경과 스코프 재기동이 해당 프로젝트/전체에서 실행 중인 워커 cgroup(`run-*/worker-*`) 및 run 원장에 일절 영향을 주지 않아야 한다.

- **필수 회귀 시험 (`M2 C20`, `M3 C22`)**:
  1. **M2 `C16` / `C20` (`pm-model-switch-on-connectivity-error`)**: PM 역할 세션을 모델 연결 오류 상태로 만든 뒤(가짜 프로바이더가 연결 오류 반환 후 종료/대기) UI/설정 라우트로 PM 모델을 정상 모델로 변경한다 → (a) 설정이 영속 저장되고 (b) 오류 상태의 `role-pm-<project>` 범위가 정리되며 (c) 새 PM 세션이 새 모델로 정상 기동하고 (d) 기존 워커 run은 중단 없이 계속됨을 확인한다(`X32` 정합).
  2. **M3 `C21` / `C22` (`orchestrator-model-switch-on-connectivity-error`)**: Orchestrator 역할 세션을 연결 오류 상태로 만든 뒤 모델을 변경한다 → `role-orchestrator-global` 정리 후 새 모델로 재기동되며 프로젝트 PM·워커 run에 영향이 없음을 확인한다(`X35` 정합).

---

### 2.4 `#569` — PM `start_session` `provider` 매개변수 허용 목록·설치 상태 누락 (`M2 C16`)

- **원인 및 계약 접점**:
  - `[이슈 확인]` PM `start_session` 도구의 `provider`가 자유 문자열(`string`)이라 PM이 `antigravity`, `gemini`, `acp` 등 미지원·미설치 프로바이더로 헛세션을 띄워 보고서야 실패(`Provider ... is not available`)를 알 수 있다.
  - `[문서 확인]` `DESIGN.md` §6.5는 워커 프로바이더가 `af` 호스트 어댑터(`claude`, `codex`)로 제한됨을 명시하고, `M2.md` `C16`/`C17`은 `start_session`이 프리셋 또는 지원 프로바이더로 `af start`를 부른다고 정의한다. `tools.lock.json`과 `af doctor`가 실제 설치·고정된 프로바이더 진실 원천이다.

- **예방 가드 체크리스트 (`M2 C16`, `apps/server/src/mcp/tools/pm/sessions.ts`)**:
  - [ ] **JSON Schema `enum` 및 상태 설명**: `start_session`의 `provider` 파라미터를 허용 프로바이더 ID(`claude`, `codex`, 그리고 프리셋 사용 시 허용된 프리셋 ID)의 **명시적 `enum`**(Zod `z.enum(...)` 또는 동적/정적 허용 목록)으로 제한하고, 도구 설명 또는 읽기 전용 `list_providers` 보조 도구로 `tools.lock.json` / `af doctor` 기준 설치·준비 상태(`installed`, `ready`, `version_unsupported`)를 노출한다.
  - [ ] **제어 원장 오염 차단(Pre-invocation validation)**: `start_session` 핸들러가 `af start`를 호출하기 **전에** 프로바이더 허용 여부와 `tools.lock.json` 준비 상태를 검증해 거절한다. 미지원/미설치 프로바이더로 인해 `control.jsonl`에 버려지는 `start.requested`·`start.cancelled{refused}` 묘비가 쌓이지 않게 막는다.
  - [ ] **기존 C16 불변식 유지**: 스키마 거절이 `provenance === "user"` 검사, 턴 상한 3, 취소 origin 재시작 금지(`needs_human`), 안정 필드 전용 요약 규약을 우회하지 않는다.

- **필수 회귀 시험 (`M2 C16`, `apps/server/test/pm/`)**:
  1. `pm-start-schema-exposes-allowed-providers`: PM에게 노출된 `start_session` JSON 스키마의 `provider` 필드에 명시적 `enum`이 존재하고, `antigravity`/`gemini`/`acp` 등 미지원 값이 스키마 검증에서 거부됨을 확인한다(선택 `list_providers` 포함 시 `tools.lock.json` 기반 설치 상태 반환 확인).
  2. `pm-start-rejects-uninstalled-provider-before-af-start`: `tools.lock.json`에 `codex`가 `null`인 상태에서 `start_session({ provider: "codex", … })` 또는 미지원 `provider: "gemini"` 호출 시 즉시 구조화된 거절을 반환하고 **`af-calls.jsonl`에 `af start` 호출이 0건, 제어 원장에 `start.requested`가 0건**임을 단언한다.

---

### 2.5 `#568` — 프로젝트 자율 수준 변경 미적용 및 `autonomyMode` 이중 설정 충돌 (`M1 C13 / C14`, `M2 K27 / C17`)

- **원인 및 계약 접점**:
  - `[이슈 확인]` 실행 중 세션이 프로젝트 자율 수준 변경(`supervised` → `auto`)을 반영하지 못했고, 심지어 새로 시작한 세션도 `auto`에서 `sed -n` 같은 읽기 명령에 계속 승인을 요구했으며 `full`로 올린 뒤에야 멈췄다. 이슈 제기자는 별도의 프로젝트 `autonomyMode`(`assisted`) 필드가 숨어 충돌한 점을 지목했다.
  - `[문서 확인]` `M1.md` `C14`는 af 카드 워커 기본 자율 수준을 `supervised`로 고정하며(`DESIGN.md` §9.2 `G2`: `auto`/`full`은 자체 샌드박스가 있는 Codex 또는 M7 격리 러너에서만 허용), `M2.md` `K27` 및 `CONTRACTS.md` §15.2는 워커 실행 인자(`exec_args`)를 **`af start` 시점에 제어 원장에 고정**해 `af work`, 러너 재부착, 리뷰어가 같은 설정을 쓰게 한다(`DESIGN.md` §10.2 `T17`).

- **예방 가드 체크리스트 (`M1 C13 / C14`, `M2 K27 / C17`)**:
  - [ ] **단일 진실 원천 (이중 필드 제거)**: 프로젝트 설정에서 서로 충돌하는 이중 필드(`autonomy` vs 숨은 `autonomyMode`)를 없앤다. 프로젝트 기본 자율 수준(또는 `presets.json`의 단일 프리셋 튜플) 하나만 읽어 `af start` 시 `exec_args`(`K27`)로 확정한다.
  - [ ] **고정 설정 vs 프로젝트 기본값 명시 (`C13`/`C20`)**: 실행 중인 카드 UI에는 **그 run의 `requests[].exec_args`에 고정된 자율 수준**을 프로젝트 기본값과 구분해 배지로 표시하고, 프로젝트 설정을 바꿀 때 **"변경 사항은 새 run부터 적용됩니다(실행 중인 run은 시작 시 설정 유지)"** 안내와 함께 변경 적용이 필요하면 일시정지/취소 후 새 시작 안내를 명확히 제공한다(실행 중 워커 플래그를 몰래 바꾸거나 바뀐 것처럼 착각하게 두지 않음).
  - [ ] **C14 보안 경계 준수**: `supervised` 기본값과 `G2` 경계(비-샌드박스 프로바이더 임의 승격 제한)가 숨겨진 보조 필드로 우회되거나 차단되지 않도록 해석 함수 단일화(`DESIGN.md` §6.5).

- **필수 회귀 시험 (`M1 C14`, `M2 K27 / C17`)**:
  1. `autonomy-single-source-no-hidden-mode-conflict`: 프로젝트 자율 수준을 `supervised` → `auto` 등으로 변경해 새 run을 시작할 때 제어 원장 `start.requested.exec_args`에 정확히 해당 모드의 인자만 기록되며, 과거 CodeDen `autonomyMode` 잔여 값이 존재하더라도 새 run의 인자를 뒤집거나 덮지 않음을 단언한다.
  2. `running-card-keeps-pinned-autonomy-and-ui-discloses`: `WORKING` 상태의 카드가 있을 때 프로젝트 기본 자율 수준을 변경해도 실행 중 카드의 `exec_args`와 화면 표시 고정 배지는 변하지 않고, 이후 시작한 새 카드만 새 `exec_args`를 받으며, UI가 "새 run부터 적용" 안내를 렌더링함을 확인한다.

---

### 2.6 `#565` — 작업 완료 후 2.8 GB+ RAM 및 ~47% CPU 점유 지속 (`M0`, `M1 C4 / C6 / C11`, `M1 / M6 QA`)

- **현황 및 위험 분석**:
  - `[이슈 확인]` 에이전트 작업 완료 후에도 메모리 >2.8 GB, CPU ~47%가 유지되는 현상 보고(서버/러너 Node 프로세스, 워커 CLI 잔존, 또는 내장 Chromium/Electron 누수 가능성).
  - `[문서 확인]` **워커 프로세스 누수**는 이미 M0에서 cgroup v2 `cgroup.kill = 1` + 감독자(`supervise.rs`) + `reconcile`로 구조적으로 차단(`P1a`: 완료·취소 후 워커/손자 프로세스 0)하며, `M1 C6` 표가 세션 후처리·Codex `archiveAfterExit`·`ChecksLoop`·브라우저 런처(`apps/runner/src/browser/launcher.ts:103`)·체크포인트를 끈다.
  - 그러나 **호스트(포크 서버/러너/Electron) 자체의 루프·버퍼·PTY 누수**는 cgroup 밖에서 발생할 수 있으므로 M1 `C4`/`C6`/`C11`에서 반드시 감사해야 한다.

- **예방 가드 체크리스트 (`M1 C4 / C6 / C11`)**:
  - [ ] **`C4` 투영기 감시 루프 (`apps/server/src/af/projector.ts`)**: `af status --all --watch --events`가 종료 코드 1(정상 상한)이 아닌 오류로 연속 종료될 때 즉시 무한 재기동(CPU 47% 스핀)하지 않도록 지수 백오프/서킷 브레이커(`DESIGN.md` §7.1: 1회 재시도 후 재실패 시 INBOX 보고)를 강제하고, 10초 주기 refresh/reconcile 타이머가 이전 호출 종료 전에 중첩 실행되지 않게 직렬화(single-flight)한다.
  - [ ] **`C11` 붙이기 루프 & `M2 C17`/`C19` 루프**: `fast exit backs off`(10초 내 3회 연속 조기 종료 시 5분 대기)를 누락 없이 유지하고, `READY_TO_MERGE` / `PAUSED` / `ABORTED` / `CANCELLED` 카드에 대해 유휴 폴링·PTY 생성이 반복되지 않음을 보장한다.
  - [ ] **`C6` 러너 PTY/스트림·메모리 해제 (`apps/runner/src/session-host.ts`)**: `af_run` 세션 종료(`stopped`/`CANCELLED`/`READY_TO_MERGE`) 시 stdout/stderr 리스너, 이벤트 버퍼, 타이머, 미사용 브라우저 뷰/자식 핸들을 즉시 해제해 수 GB 메모리 잔류를 막는다.
  - [ ] **`C1`/`C6` 보조 브라우저·Factory 비활성 검증**: `afdesk-flags.ts`에서 Factory와 `runner/browser/launcher.ts`가 기본적으로 비활성 상태를 유지해 유휴 Chromium/브라우저 프로세스가 백그라운드에 남지 않게 한다.

- **필수 회귀 시험 및 QA 베이스라인 (`M1 C4 / C6 / C11`, `M1 / M6 QA`)**:
  1. `watch error exit backs off without cpu spin` (`C4`): 가짜 `af status --watch`가 즉시 non-1 exit로 실패할 때 5초 창 내 재기동 횟수가 상한(예: ≤ 2회)을 넘지 않고 INBOX 경고를 올리며 busy-loop에 빠지지 않음을 검증한다.
  2. `finished session releases buffers and timers` (`C6`): 대량 stdout/이벤트를 낸 가짜 세션 종료 후 스트림/타이머가 모두 닫히고 잔류 자식 PID가 0개(`spawn-log.jsonl`)임을 확인한다.
  3. **M1/M6 실측 QA 베이스라인**: 실제 run 1건 완료(`run.done` / `CANCELLED`) 후 10–30초 뒤 호스트(`server` + `runner` + `Electron`)의 RSS와 유휴 CPU%를 측정해 다중 GB 누적이나 지속적 고CPU 스핀이 없음을 QA 체크리스트에 기록한다.

---

## 3. 범위 외 / 보안 차단 요청 (`#562`, `#564`, `#566`, `#567`)

| 이슈 | 내용 | 판정 | 설계 근거 및 기록 사항 |
|---|---|---|---|
| **`#567`** | Claude in Chrome (`mcp__claude-in-chrome__*`) 노출 요청 | **기본 거부 (REJECT by default)** | `[문서 확인]` `IMPLEMENTER-GUIDE.md` §3.5 및 `DESIGN.md` §9.3(자격 증명 분리 `K1`–`K5`): 사용자의 로그인된 일상 Chrome 세션·쿠키·인증 세션을 자율 워커/PM에게 노출하는 것은 보안 경계 위반이다. M1 `C6`에서 러너 브라우저(`launcher.ts`)도 끄고 `DESIGN.md` §10.1에서도 브라우저 MCP 도구를 기본 축소한다. 웹 검증은 M6 E2E의 격리된 합성 세션/읽기 전용 브라우저 캐시(`PLAYWRIGHT_BROWSERS_PATH`)로만 수행한다. |
| **`#566`** | Google Antigravity CLI (`agy`) 내장 프로바이더 (`agy acp --process-per-session`) | **향후 백로그 (M1–M4 범위 외)** | `[문서 확인]` `DESIGN.md` §6.5는 M0–M4 워커 호스트 어댑터를 `claude`, `codex`로 고정한다. 향후 추가 시 유의점: (1) `initialize` 시 `mcpCapabilities` 활성화를 위해 `--process-per-session` 필수, Gemini CLI 전용 플래그(`--acp`, `--admin-policy`) 전달 금지 (2) 자체 read-only 모드가 없어 호스트 정책 + OS 샌드박스(Landlock/Seatbelt) 강제가 필수 (3) **`#566` 본문은 스킬 경로를 `~/.gemini/config/skills/<name>/`로 적었으나 로컬 Antigravity CLI 실설치 경로는 `~/.gemini/antigravity-cli/skills/<name>/`이므로 구현 시 실측 재확인 필요.** |
| **`#562`** | Pi.dev (Pi Coding Agent) 지원 | **향후 백로그 (M1–M6 범위 외)** | M0–M5 안정화 이후 추가 프로바이더 어댑터 및 `af` 호스트 어댑터 수요 검토 시 `tools.lock.json` + `af scope exec` 계약에 맞춰 별도 검토. |
| **`#564`** | 웹 UI 다국어 지원(`react-i18next`, `pt-BR` 우선) | **향후 백로그 (M1–M6 핵심 안정화 후)** | 도입 시에도 `entry-chunk` 크기 제한 시험 유지, **`af` CLI 출력·원장·제어 원장·서버 오류 코드는 결정성·바이트 동일성(`E-1`–`E-12`)을 위해 영문/고정 코드로 유지**하고 번역은 순수 웹 프레젠테이션 레이어에만 국한한다. |

---

## 4. 참고 자료 및 1차 출처

- **CodeDen upstream (`gh api repos/leonvanzyl/codeden`)**:
  - `commits/main`: `911551159b30ae44367c1cea5f2ba3fa9f755346` (`2026-11-17T13:15:41Z`)
  - Issues & PRs: `#553`, `#556`, `#559`, `#560`, `#561`, `#562`, `#563`, `#564`, `#565`, `#566`, `#567`, `#568`, `#569`, `#570`
- **로컬 `agentFlow` 코드 확인 (읽기 전용 `git show`)**:
  - `feat/afdesk-m0-integrated:crates/af-cli/src/tools.rs` (`is_executable_file`, `find_in_path`, `find_in_login_shell`, `resolve_one`, `probe_af_version`, `run_resolve`, `resolve_work_provider_fd`, `VerifiedExecutable::reverify`)
  - `feat/afdesk-m0-integrated:crates/af-cli/src/scope.rs:2191`, `:3055`
- **로컬 설계 문서 (`agentflow-desk`)**:
  - `design/DESIGN.md` (§3.7 포크 기준 커밋과 upstream 추적, §6.5 프로바이더 선택, §7.1 상태 갱신, §9.2–§9.4 보안·자격 증명 분리·역할 세션, §10.1–§10.2)
  - `design/SPEC/IMPLEMENTER-GUIDE.md` (§2.2 CodeDen 포크, §3 금지 규칙, §8 설계 변경 절차)
  - `design/SPEC/CONTRACTS.md` (§5.4, §7.5, §14, §15.2, §18.1, §18.4, §19, §25)
  - `design/SPEC/M1.md` (`C1`, `C3`, `C4`, `C6`, `C11`, `C13`, `C14`, `K12`, `K26`, `E-6`)
  - `design/SPEC/M2.md` (`K27`, `C16`, `C17`, `C20`, `X32`)
  - `design/SPEC/M3.md` (`C21`, `C22`, `X35`)
