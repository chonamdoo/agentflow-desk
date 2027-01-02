<div align="center">
  <img src="./design/ui/agentflow/assets/agentflow.svg" width="88" height="88" alt="Nara 앱 아이콘" />
  <h1>Nara</h1>
  <p>AI와 나눈 대화, 바뀐 파일, 실행 화면, 확인할 요청을 한 창에서 다루는 macOS 네이티브 앱</p>
  <p>
    <a href="https://github.com/chonamdoo/agentflow/releases/download/v0.7.14/AgentFlow-0.7.14-apple-silicon.dmg">
      <img src="./docs/assets/download-macos-button.svg" width="264" height="52" alt="Download for macOS" />
    </a>
  </p>
  <p>
    <b><a href="https://github.com/chonamdoo/agentflow/releases/download/v0.7.14/AgentFlow-0.7.14-apple-silicon.dmg">Nara 다운로드 (v0.7.14)</a></b> ·
    <b><a href="https://github.com/chonamdoo/agentflow/releases/tag/v0.7.14">릴리스 노트 →</a></b>
    <br />
    <sub>Apple Developer ID 공증·이중 스테이플링 완료 · macOS 14+ Apple Silicon · 모바일 동반 앱: <a href="#화면-미리보기">iOS · Android</a></sub>
  </p>
  <p>
    <a href="https://github.com/chonamdoo/agentflow/releases/tag/v0.7.14"><img src="https://img.shields.io/badge/Release-v0.7.14-3B82F6" alt="Release v0.7.14" /></a>
    <img src="https://img.shields.io/badge/macOS-14%2B%20Apple%20Silicon-0B0D12?logo=apple&logoColor=white" alt="macOS 14+ Apple Silicon" />
    <img src="https://img.shields.io/badge/UI-Rust%20GPUI%20(Metal%20%2B%20CoreText)-F5A93C" alt="Rust GPUI" />
    <img src="https://img.shields.io/badge/Server-Standalone%20Rust-1F2937" alt="Standalone Rust Server" />
    <a href="./THIRD_PARTY_NOTICES.md"><img src="https://img.shields.io/badge/License-MIT%20%2F%20Apache--2.0-16A34A" alt="MIT or Apache-2.0" /></a>
  </p>
  <p>
    <a href="#화면-미리보기">화면 미리보기</a> |
    <a href="#빠른-시작">빠른 시작</a> |
    <a href="#주요-기능">주요 기능</a> |
    <a href="#저장소-구성과-기술-스택">기술 스택</a> |
    <a href="#브랜치와-기여-규칙">기여 규칙</a> |
    <a href="#다운로드와-무결성-확인">다운로드</a>
  </p>
</div>

---

**Nara**는 프로젝트 대화, 봇과 그룹 대화, 변경 파일 검토, Android·iOS·브라우저 실행 화면, 확인할 요청을 한 화면에 모은 macOS 데스크톱 앱입니다. 같은 서버를 웹, Android, iOS 앱에서도 씁니다.

홈 화면은 없습니다. 앱을 열면 마지막에 보던 대화가 열리고, 대화가 없으면 새 대화가 열립니다.

## 화면 미리보기

> 아래 그림은 네 앱이 따르는 [Nara 시안](./docs/design/nara/README.md)을 찍은 것이며, 이름과 숫자는 예시입니다. 실제 앱과 다른 점은 [시안 점검표](./docs/design/nara/SETTINGS-REVIEW.md)에 있습니다. 배포본 `v0.7.14`(2026-12-04)는 이 시안을 적용하기 전에 만들어 화면이 다릅니다. 새 화면은 [소스에서 빌드](#2-소스에서-빌드-및-실행)해 확인합니다.

<table>
  <tr>
    <td align="center" colspan="2">
      <img src="./docs/assets/nara-desktop-thread.jpg" alt="왼쪽 목록, 가운데 대화, 오른쪽 스레드로 나뉜 Nara 데스크톱 화면" />
      <br /><sub><b>1. 대화와 스레드</b><br />왼쪽에서 봇과 프로젝트 대화를 고르고, 가운데에서 일을 맡깁니다. 오른쪽 <code>스레드</code>에서 진행 단계, 결과, 할 일, 변경 파일, 이슈 · PR을 봅니다.</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/nara-desktop-live-screen.jpg" alt="대화 옆에 열린 Android 에뮬레이터 실행 화면" />
      <br /><sub><b>2. 실행 화면</b><br />Android 에뮬레이터, iOS 시뮬레이터, Chrome을 대화 옆에서 보고 다룹니다.</sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/nara-desktop-review.jpg" alt="작업 패널에서 변경 파일을 검토하는 화면" />
      <br /><sub><b>3. 작업 패널</b><br />변경 파일 검토, 파일, 터미널, 브라우저, 별도 질문을 대화 옆에 엽니다.</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/assets/nara-desktop-usage.jpg" alt="계정별 남은 한도를 보여 주는 사용량 창" />
      <br /><sub><b>4. 사용량</b><br />한도, 토큰, 비용을 프로바이더별이나 계정별로 비교합니다.</sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/assets/nara-desktop-accounts.jpg" alt="설정의 프로바이더와 계정 화면" />
      <br /><sub><b>5. 프로바이더와 계정</b><br />설정에서 프로바이더마다 여러 계정을 등록하고 모델과 실행 설정을 바꿉니다.</sub>
    </td>
  </tr>
</table>

<table align="center">
  <tr>
    <td align="center" width="25%">
      <img src="./docs/assets/nara-mobile-chat.jpg" width="200" alt="모바일 대화 탭" />
      <br /><sub><b>6. 대화</b></sub>
    </td>
    <td align="center" width="25%">
      <img src="./docs/assets/nara-mobile-confirm.jpg" width="200" alt="모바일 확인 탭" />
      <br /><sub><b>7. 확인</b></sub>
    </td>
    <td align="center" width="25%">
      <img src="./docs/assets/nara-mobile-thread.jpg" width="200" alt="모바일 스레드 화면" />
      <br /><sub><b>8. 스레드</b></sub>
    </td>
    <td align="center" width="25%">
      <img src="./docs/assets/nara-mobile-usage.jpg" width="200" alt="모바일 사용량 화면" />
      <br /><sub><b>9. 사용량</b></sub>
    </td>
  </tr>
</table>

## 핵심 설계 원칙

- **단독 Rust 서버와 네이티브 GPUI**: 데스크톱 UI(`desk-gpui`)와 로컬 서버(`af-desk-server`)를 Rust로 통합했습니다. 로컬 작업 기록과 설정은 `~/.agentflow-desk`에 저장되며, 앱에 들어가거나 제품이 실행 중에 부르는 Python은 두지 않습니다. 예외는 VM 배포 스크립트(`deploy/vm/`)에 남은 인라인 `python3`이며, Rust로 옮길 예정입니다([ADR-0019 §2.2](./docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md)). 개발·시험용 스크립트만 [ADR-0019](./docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md)의 목록에 있습니다.
- **실행과 승인의 분리**: 파일 변경, 스펙 확정, 메일·메신저 발송처럼 되돌리기 어려운 작업은 `확인` 화면에 승인 카드로 모입니다. QA 자동 테스트가 통과해도 사용자의 승인 없이는 병합이나 완료 처리로 넘어가지 않습니다.
- **`딥 드릴` 2단계 실행과 그룹 호출 상한**: Pass 1(`NoTools`)에서 질문을 정제한 뒤 Pass 2를 실행하며, 그룹 대화는 체인당 2-pass를 최대 1회로 제한해 호출 폭증과 이중 재작성을 막습니다.
- **데스크톱과 네이티브 모바일 연동**: macOS에서 실행 중인 작업을 Android(Kotlin + Jetpack Compose)와 iOS(Swift + SwiftUI) 동반 앱에서 Tailscale HTTPS(`https://*.ts.net`)로 조회하고 승인합니다.
- **화면 기준 하나**: 웹, Mac, Android, iOS는 [`docs/design/nara/`](./docs/design/nara/README.md)의 시안과 공통 부품 21개를 따릅니다. 화면을 바꾸는 절차는 [ADR-0008 §3.5](./docs/adr/0008-design-system-ssot-and-shared-components.md#35-ui-변경-운영-절차)에 있습니다.

## 빠른 시작

### 1. macOS 프리뷰 앱으로 실행

> **지원 환경**: macOS 14.0 (Sonoma) 이상, Apple Silicon Mac (M1 이상). Intel Mac은 지원하지 않습니다.

1. [Releases (`v0.7.14`)](https://github.com/chonamdoo/agentflow/releases/tag/v0.7.14)에서 `AgentFlow-0.7.14-apple-silicon.dmg`를 내려받아 `AgentFlow.app`을 `응용 프로그램(Applications)` 폴더로 옮깁니다.
2. Apple Developer ID 서명·공증(Notarization)과 `.app`/`.dmg` 이중 스테이플링을 완료한 빌드이므로 별도 우회 명령 없이 바로 실행할 수 있습니다.
3. 앱을 열고 AI 제공자 계정을 연결한 뒤, 프로젝트를 추가해 첫 작업을 시작합니다.

### 2. 소스에서 빌드 및 실행

개발 환경에서 Rust 서버와 GPUI 데스크톱 앱을 함께 빌드하고 실행합니다.

```sh
# 1. Rust 서버 및 GPUI 데스크톱 빌드·실행 (로컬 서버 자동 탐색·기동)
sh experiments/desk-gpui/scripts/launch-real-desk.sh

# 2. 독립 실행 가능한 macOS .app 번들 생성
sh experiments/desk-gpui/scripts/bundle-macos-app.sh
open experiments/desk-gpui/dist/AgentFlow.app
```

웹 개발 서버(`pnpm -C app dev`)를 쓸 때는 따로 띄우는 `af-desk-server`에 `--allowed-origin http://localhost:5173`을 더해야 실시간 연결(`/ws`)이 됩니다. 두 서버의 install-token도 같아야 하므로 서버의 `--home`에 `app/apps/web/vite.config.ts`의 `devHome` 폴더를 지정합니다. 토큰 파일이 없으면 서버가 만들고, 토큰이 다르면 요청이 `401`로 거절되어 "Open Nara from the terminal link" 화면이 뜹니다.

주요 테스트와 린트 명령은 다음과 같습니다.

```sh
# GPUI 워크스페이스 단위 테스트
python3 tools/dev-check.py gpui

# 변경분 ADR·아키텍처 린트 (커밋 전 스테이징 기준)
sh tools/lint-diff.sh --staged
```

<a id="local-dev-check"></a>

#### 개발 빌드와 선별 시험

로컬 macOS에서 Python 3.11 이상을 사용합니다(`tools/dev-check.py`가 `tomllib`를 씁니다). 데스크톱 실행·번들 스크립트는 Cargo 빌드 단계에서 자동으로 잠금을 잡고 앱 실행 전에 놓습니다. 각 빌드는 최대 120초 동안 입장을 기다립니다. 직접 실행한 Cargo·Gradle·Swift·웹 명령과 기존 외부 스크립트에는 자동으로 적용되지 않습니다.

- **병렬 Rust 편집 검증 기준(다른 대화·작업 트리 공통 정본)**
  - `dev-check.py` 툴체인은 `RUSTUP_TOOLCHAIN=1.101.0 python3 tools/dev-check.py --parallel --wait 60 <작업> ...`처럼 환경 변수로 고정합니다. `+stable`은 `cargo`를 직접 부를 때만 쓰며 `dev-check.py` 인자로 넘기지 않습니다(`run()`이 인자를 `cargo test --locked` 뒤에 붙여 `server-check`는 실패하고 `--lib +stable`은 시험 필터로 해석됩니다). `stable`은 새 릴리스로 이동하므로 `1.101.0`으로 고정합니다.
  - `server`(`server`·`server-check`)와 `gpui` 검증 계층을 분리해 유지하고, 중복 게이트를 다시 돌리지 않습니다.
  - 현재 기준 장비(CPU 18개·메모리 48GB)에서 `dev-check` Rust 슬롯은 최대 4건이며(`rust_slots()` 계산 기준), 더 큰 장비에서도 독립 Rust 작업은 운영상 최대 4건 이하로 유지합니다. 작업 트리마다 기본 `target` 경로가 이미 분리되어 자동 정리(sweep)도 적용되므로 이를 그대로 재사용해 서버 실행 파일 출처를 보존합니다(별도 `CARGO_TARGET_DIR`을 지정하면 자동 정리 대상에서 빠집니다).
  - 일반 호출은 `RUSTUP_TOOLCHAIN=1.101.0 python3 tools/dev-check.py --parallel --wait 60 <작업> ...`을 씁니다. 입장이 만료(`exit 75`)되면 결과를 버리거나 통과로 치지 말고, `waiting_for`와 원인을 기록·진단한 뒤 다시 예약합니다.
  - 같은 작업 트리·같은 `target`에서 `af-desk-server --test all`을 1줄씩 반복 수정할 때는 아래 `AF_LEAF_INCREMENTAL=1` 운영 팁을 따릅니다(기존 4슬롯·단독 실행·경로 분리 규칙 유지).
  - 목표 수치는 서로 구분합니다: 입장 대기 상한 `wait_s <= 60s`(`--wait 60`), 편집 검증 종단 간 목표 `wait_s + run_s <= 60s`(`changed`·호출 1건 합산 기준), 서버 전체 단독 검증(`bash tools/server-tests.sh`) 목표 `< 60s`(기존 `SERVER_TESTS_TARGET_SECONDS` 기본 경고 기준 `298`초와 별도). `bash tools/server-tests.sh`는 `dev-check.py`를 거치지 않아 이 기록에 들어가지 않으며 `server-rs/target/nextest/default/timings.json`·`timings.tsv`에 따로 남습니다. `dev-check.py`의 `full` 범위는 `server --workspace`·`changed-full` 같은 전체 실행만 뜻합니다. CI·GitHub Actions 설정은 바꾸지 않습니다.
  - `report()`는 허용 목록 지표(`timestamp`, `task`, `lane`, `scope`(`targeted`/`full`), `cached`, `shared`, `pressure`, `exit`, `wait_s`, `run_s`, `cpu_s`, `max_rss_bytes`, `sccache`, 허용된 `waiting_for` 레이블)만 저장소 밖 개인 상태 폴더(`$AGENT_FLOW_STATE_ROOT`·`$XDG_STATE_HOME/agent-flow`·`~/.local/state/agent-flow` 아래 `dev-check-metrics/<프로젝트 해시>/YYYY-MM-DD.jsonl`, `0700`/`0600`)에 작업 트리 공통으로 기록합니다. `changed`·`changed-full`은 호출 1건당 계층별 합산 1줄로 기록하며, `O_NONBLOCK`·`O_APPEND` 단일 쓰기로 비차단 기록합니다. `AF_DEV_CHECK_METRICS_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`이면 기록을 끕니다. 명령 인수·경로·프롬프트·비밀값은 저장하지 않으며 쓰기 오류는 실행을 실패시키지 않습니다.
  - 다른 대화에서 추가 빌드 없이 최근 7일 기록(`server`/`gpui`·`targeted`/`full` 분리, 성공 비캐시 측정 건 기준 `ok`·`le60`·`over60`·`wait_med`·`run_med`·`elapsed_med`, `pressure_high`, 별도 `failed`·`failed_over60`·`timeout`·`cached`·`missing`)을 조회할 때는 저장소 루트에서 아래 명령을 실행합니다.

  ```sh
  python3 -c 'import runpy; runpy.run_path("tools/dev-check.py")["print_metrics_summary"](days=7)'
  ```

저장소 루트에서 아래 명령을 사용합니다. 기기가 필요 없는 독립 선별 검사(범위 지정 Rust, 웹, Android 단위 시험, iOS 패키지 시험)를 함께 실행할 때는 양쪽에 `--parallel --wait 60`을 붙입니다.

```sh
python3 tools/dev-check.py --parallel --wait 60 server -p af-protocol --test a2ui_express_contract
python3 tools/dev-check.py --parallel --wait 60 web test/af-workflow-codec.test.ts
python3 tools/dev-check.py --parallel --wait 60 android :core:model:test
python3 tools/dev-check.py --parallel --wait 60 ios
python3 tools/dev-check.py --parallel --wait 60 core -p af-git --lib
python3 tools/dev-check.py --parallel --wait 60 build --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server
python3 tools/dev-check.py --parallel --wait 60 check --locked --manifest-path server-rs/Cargo.toml -p af-policy --lib
python3 tools/dev-check.py core-build
python3 tools/dev-check.py server --workspace
python3 tools/dev-check.py changed
python3 tools/dev-check.py changed main
python3 tools/dev-check.py changed-full
python3 tools/dev-check.py changed-full main
```

- 기기 없는 Android·iOS 선별 검사에 `--parallel`을 빼면 단독 실행으로 입장합니다. 실측(Rust `1.101.0`)에서 이 경우 병렬 GPUI·서버 선별이 120초 이상 대기했고, 단독 전체 시험 입장도 60초에 `admission` 만료됐습니다.
- `--parallel --wait 60`은 기기·공유 자원을 쓰지 않는 독립 선별 검사에만 붙입니다(`server`/`gpui`의 `--lib`·글로브 없는 `--test`, `server-check`의 명시적 `-p`/`--package`, `web`/`web-shared`, 기기·설치·`cAT` 인수가 없는 `android`, `swift test` 패키지 시험인 `ios`, 아래 조건의 `build`·`check`).
- `build`는 글로브 없는 `-p`/`--package`와 `--bin <이름>` 또는 `--lib`를 모두 적은 개발 프로필 빌드만 `--parallel`을 받습니다. 병렬 시험과 같은 Rust 슬롯 1개를 씁니다. `--workspace`·`--all`·`--all-targets`·`--bins`·`--release`·`dev`가 아닌 `--profile`·`--config`·`-j`처럼 허용 목록(`BUILD_SWITCHES`·`BUILD_VALUE_FLAGS`)에 없는 인수가 있으면 거절하므로 `--parallel` 없이 단독으로 실행합니다. `build`의 `target` 잠금은 `--manifest-path`(없으면 현재 폴더)가 속한 작업 공간을 따르므로, 같은 `target`을 쓰는 시험과 차례로 실행합니다. GPUI 실제 서버 시험은 `server-rs/target`의 서버 실행 파일을 읽지만 그 `target`을 잠그지 않으므로, 같은 작업 트리에서 서버 빌드와 함께 실행하지 않습니다.
- 일반 빌드를 검사할 때는 `check`를 씁니다. `test-support`를 자동 추가하지 않고 `cargo check`를 실행합니다. `--parallel` 조건은 `build`와 같습니다. 중간 산출물은 `target/.af-dev-check`에서 재사용합니다.
  - `--manifest-path`를 생략하면 현재 폴더부터 작업 트리 루트까지 가장 가까운 `Cargo.toml`을 찾습니다. 빈 값은 거절합니다. 매니페스트, 작업 공간, `target`, `.af-dev-check`의 원래 경로와 실제 경로는 현재 작업 트리 안에 있어야 합니다. 중첩된 Git 작업 트리와 외부로 이어지는 심볼릭 링크는 거절합니다. `--target-dir`, `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR`에도 같은 규칙을 적용합니다.
  - `check`는 호출자의 `RUSTC_BOOTSTRAP`과 `RUSTFLAGS`·`CARGO_ENCODED_RUSTFLAGS` 안의 `-Zthreads`·`-Z threads`를 제거합니다. `--release`·`-r`·`--profile release`·`--profile dist`에서는 호출자의 `SCCACHE_BASEDIRS`도 제거합니다.
- 기존 슬롯(Rust 최대 4건·별도 `client` 최대 2건), 메모리 압력(`pressure() == 1`일 때만 공유 입장), 경로 경합(`CARGO_TARGET_DIR`·작업 폴더별 플랫폼 잠금, `ios`는 작업 폴더가 달라도 전체 1건 직렬화) 규칙은 그대로 유지합니다.
- 기기·에뮬레이터(`connected`·`deviceCheck`·`allDevicesCheck`·`install`·`uninstall`·`cAT`), 외부 포트·서버·공유 캐시, 전체 서버 시험(`server --workspace`, `changed-full`, `bash tools/server-tests.sh`)은 단독 실행합니다.

- `changed`는 작업 중에 씁니다. 기준 브랜치(기본 `origin/main`)와 작업 트리 사이에서 바뀐 파일을 보고, 관련 클라이언트 시험과 바뀐 기능의 서버 시험만 순서대로 실행합니다. 첫 실패에서 멈춥니다. 전체 시험은 병합 직전에 묶음당 한 번 돌립니다. 다른 기능이 깨진 것은 병합 직전에야 드러납니다.
  - `server-rs/`가 바뀌지 않으면 서버 명령을 돌리지 않습니다.
  - `server-rs/`가 바뀌면 바뀐 크레이트와 그 크레이트를 쓰는 크레이트를 `cargo check --locked --tests`로 먼저 확인합니다. 이어서 바뀐 시험 파일(`tests/*.rs`, `tests/<이름>/main.rs`와 하위 파일 포함)은 그 파일의 시험을, 바뀐 `src/` 파일은 실제 모듈 경로(`#[path = "..."]` 포함)의 lib 시험(`#[test]`가 있을 때)과 이름이 같은 접두사의 통합 시험을 고릅니다. `tests/suite/all.rs`에 합쳐진 시험은 `--test all -- <모듈>::` 필터로 돌립니다. 고른 서버 시험의 통과 수가 0이면 실패로 끝냅니다.
  - 고를 시험이 없으면 `cargo check`만 실행하고 `af-dev-check-plan` JSON의 `check_only`와 `unmatched_server_files`에 남깁니다. `Cargo.toml`·`Cargo.lock`·`build.rs`·`migrations/`·`src/lib.rs`·`src/main.rs`·`tests/suite/all.rs`와 `design/`·`skills/`·`tests/`·분류 밖 경로(`tools/`·`.agent-flow/`·`.github/`·`deploy/`·`native/` 등) 변경은 `full_test_needed`와 `full_test_reasons`에 남깁니다. `tools/` 파일은 짝이 되는 `tools/test-<이름>` 파일을 `tool_tests`에 적습니다. 문서만 바뀐 경우를 빼고 실행할 명령이 0개이면 표준 오류에 알리고 실패합니다.
  - 표준 오류의 `af-dev-check-plan` JSON에는 `scope: "targeted"`, 고른 시험(`steps`), `skipped_full_server: true`, `tool_tests`, `merge_command: "python3 tools/dev-check.py changed-full"`이 들어갑니다.
- `changed-full`은 병합 직전용입니다. 예전 `changed`처럼 영향받는 시험과 서버 전체 시험을 실행합니다. `core/`가 바뀌면 `core` 전체 시험을 맨 마지막에 실행합니다. `core/`의 Python 파일이나 `core/pytest.ini`·`core/tests/pyproject.toml`·`core/tests/uv.lock`이 바뀌면 `af-dev-check-plan` JSON의 `core_pytest_command`에 따로 돌릴 코어 pytest 명령을 적습니다.
- `core`·`core-build`는 `core/rust-toolchain.toml`의 1.97.0을 씁니다. `RUSTUP_TOOLCHAIN`을 지정해도 이 두 작업에서는 무시합니다. core 전체 로컬 검사는 `sh core/tools/local-ci.sh`입니다.
- Android는 `testDebugUnitTest :core:agui:test :core:model:test :domain:test`로, 나머지는 각 명령의 기본 시험으로 실행합니다. `--wait`는 선택한 시험 전체의 대기 시간 합계에 적용합니다. `--force` 같은 옵션은 `changed`·`changed-full` 앞에 넣으세요. 기준이 `-`로 시작하면 거절합니다. 두 명령 모두 `--parallel`과 함께 쓸 수 없습니다. 시험마다 `changed`가 읽는 경로는 아래와 같습니다(`changed-full`은 `ios`·`android`·`gpui`에서 `server-rs/` 전체를, `server`에서 저장소 전체를 읽습니다).

  | 시험 | `changed`에서 읽는 경로 |
  |---|---|
  | `web` / `web-shared` | `app/`, `design/`, `docs/` |
  | `ios` | `mobile/ios/`, `design/`, `server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json` |
  | `android` | `mobile/android/`, `design/`, `docs/` |
  | `gpui` | `experiments/desk-gpui/`, `design/`, `tests/`, `skills/` |
  | `server-check` / `server` | `server-rs/` (바뀐 크레이트·의존 크레이트 확인, 고친 기능의 시험만 실행) |

  웹만 바꾸면 `web`과 `web-shared`만 실행합니다. 서버 라우트 하나만 바꾸면 `server-check`와 해당 lib·통합 시험만 실행합니다. 서버 변경이 Mac 앱(`gpui`)을 깨뜨리는지는 병합 직전에 확인합니다.
- 같은 입력은 다시 빌드하지 않습니다. 아래 입력이 모두 같고 24시간 안에 통과한 기록이 있으면 실행하지 않고 `cached: true`로 0을 반환합니다.
  - 시험 이름과 인수
  - HEAD 커밋과 index 상태
  - 시험이 읽는 경로의 작업 트리 파일 내용과 모드
  - 툴체인 버전 출력(`rustc -vV`·`cargo -V`, `node`·`pnpm`, `java -version`, `swift`·`xcodebuild`)
  - 환경 변수 전체. 매번 바뀌는 이름(`PWD`·`OLDPWD`·`SHLVL`·`_`·`COLUMNS`·`LINES`·`WINDOWID`·`AF_DESK_CHECK_ACTIVE`·`AF_DEV_CHECK_METRICS_OFF`·`CARGO_INCREMENTAL`·`CARGO_BUILD_JOBS`·`CARGO_TARGET_DIR`·`CARGO_PROFILE_DEV_CODEGEN_UNITS`·`CARGO_PROFILE_TEST_CODEGEN_UNITS`·`CARGO_PROFILE_DEV_INCREMENTAL`·`CARGO_PROFILE_TEST_INCREMENTAL`·`CLAUDE_CODE_SESSION_ID`·`CLAUDE_PID`·`CLAUDE_CODE_MESSAGING_SOCKET`·`CODEX_THREAD_ID`·`CODEX_TOOL_CALL_ID`·`ANTIGRAVITY_CONVERSATION_ID`·`ANTIGRAVITY_SESSION_ID`·`SCCACHE_DIR`·`SCCACHE_CACHE_SIZE`·`SCCACHE_IDLE_TIMEOUT`·`SCCACHE_LOG`·`SCCACHE_ERROR_LOG`·`SCCACHE_SERVER_PORT`·`SCCACHE_BASEDIRS`·`SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS`, `TERM`·`SSH_`·`TMUX`·`T3_`·`T3CODE_`·`OTEL_`·`VSCODE_`·`ITERM_`·`XPC_`로 시작하는 이름)만 뺍니다. 모르는 변수가 바뀌면 다시 실행합니다.
  - `_BIN`으로 끝나는 환경 변수가 가리키는 파일의 크기와 수정 시각
  - 저장소 루트부터 시험 폴더까지 각 폴더의 `.env*` 파일(웹은 `app/.env*` 포함), Android의 `mobile/android/local.properties`
  - 서버·GPUI: agent-flow 상태 폴더(`AGENT_FLOW_STATE_ROOT`, 없으면 `$XDG_STATE_HOME/agent-flow`, `~/.local/state/agent-flow`)의 `tools.lock.json` 내용과, 그 파일이 가리키는 `af` 실행 파일의 크기·수정 시각

  같은 입력의 시험이 이미 실행 중이면 끝날 때까지 기다리고, 기다린 뒤 입력을 다시 계산해서 같을 때만 결과를 재사용합니다. 실패 결과와 실행 전후로 입력이 바뀐 결과는 기록하지 않습니다. `--force`는 기록을 먼저 지우고 다시 실행합니다. 그래서 강제 실행이 실패하면 이전 통과 기록도 남지 않습니다. 시험이 아닌 명령(`build`, Android의 시험이 아닌 Gradle 작업, `--no-run`)은 재사용하지 않습니다. 다음 경우에는 재사용하지 않고 실행합니다.
  - Git 저장소 밖
  - `--skip-worktree`·`--assume-unchanged` 표시가 있는 파일
  - 디렉터리·FIFO로 바뀐 추적 파일
  - 안전하지 않은 기록 폴더(링크, 다른 사용자 소유, 그룹·기타 권한)

  통과 기록은 `/tmp/af-desk-<uid>-passed/`에 남고 48시간이 지나면 지웁니다. 다른 실행이 잠근 기록은 지우지 않습니다. 실행 중 파일을 바꿨다가 원래대로 되돌린 경우는 알아차리지 못합니다. `.gitignore`가 제외한 파일(설치된 의존성 등)은 비교하지 않으므로, 의존성을 다시 설치했으면 `--force`를 쓰세요.

- 같은 작업 폴더에서 입력과 명령이 같은 검사는 성공 기록을 다시 씁니다. 매 호출마다 바뀌는 `CODEX_TOOL_CALL_ID`는 비교에서 뺍니다. 위 제외 목록 밖의 설정과 소스, DB 변경 파일은 비교합니다. `AFDESK_MIGRATIONS_DIR`에 현재 저장소의 기본 폴더를 가리키는 절대 경로를 사용하세요. 다른 경로나 상대 경로를 지정해도 서버 검사는 실행하지만 성공 기록을 공유하지 않습니다. 서버와 GPUI의 시험 결과가 모두 0건이면 실패합니다. 통과 수를 확인할 수 없거나 목록만 조회한 결과는 재사용하지 않습니다. `changed`는 각 필터의 통과 여부도 확인합니다.
- 작업 폴더를 바꾸면 그 폴더에서 `python3 tools/dev-check.py --parallel --wait 60 server -p af-desk-server --features test-support --test s8_bundle_5 -- pm_swarm_mcp_e2e`를 실행하세요. 작업 폴더마다 자체 `target`을 사용하세요. 빌드 폴더의 `.af-dev-check-worktree`에 저장소 작업 폴더의 해시를 기록합니다. 한 작업 폴더 안의 서버와 GPUI는 같은 외부 빌드 폴더를 순서대로 쓸 수 있습니다. 다른 작업 폴더가 이미 사용한 대상과 출처를 모르는 비어 있지 않은 외부 폴더는 거부합니다. 작업 폴더를 옮겼거나 표식이 다르면 기존 폴더를 보존하고 하드 링크를 지원하는 디스크에 빈 폴더를 지정하세요. `server`와 `gpui`는 `--target-dir`을, `changed`와 `changed-full`은 `CARGO_TARGET_DIR` 환경 변수를 사용하세요. 서버와 GPUI는 중간 산출물을 `target/.af-dev-check`에 분리해 이전 도구의 실행 파일과 섞이지 않게 합니다. 처음 한 번은 의존성을 다시 준비합니다. `--config`로 출력 경로를 바꾸는 대신 `--target-dir`을 사용하세요. 다른 빌드에서 복사한 서버와 과거 `AFDESK_MIGRATIONS_DIR`을 섞으면 포트가 열려도 허용 목록 초기화가 실패할 수 있습니다. 해당 폴더의 서버와 DB 변경 파일을 함께 확인하세요.

- 기본값은 단독 실행입니다. 병렬 실행은 메모리 압력이 정상일 때 Rust 그룹(서버·GPUI) 여러 건과 클라이언트 그룹(Android·iOS·웹) 두 건까지 허용합니다. 클라이언트 그룹에서는 같은 작업 폴더의 같은 플랫폼(`web`·`web-shared`는 `web`으로 묶음)을 한 번에 한 건만 실행합니다. `ios`는 작업 폴더가 달라도 한 건만 실행합니다. macOS의 `swift test`가 사용자 계정에 하나뿐인 `UserDefaults.standard`를 함께 쓰기 때문입니다. 병렬 Rust 실행은 `--target-dir`, `CARGO_TARGET_DIR`, `CARGO_BUILD_TARGET_DIR`, 기본 `<워크스페이스>/target` 순서로 확인한 실제 경로별 잠금을 잡아 같은 빌드 폴더의 동시 실행을 직렬화합니다. `changed`는 단계별로 병렬 가능 여부를 판단해 클라이언트 그룹(`connected`·`deviceCheck`·`allDevicesCheck`·`install`·`uninstall`·`cAT` 제외), `-p`/`--package`로 범위를 지정한 `server-check`, `--lib`로 범위를 지정한 `server`는 병렬 실행하고, 통합 시험(`--test`)·전체 `server`·`gpui`·`changed-full`은 단독 실행합니다. Rust 동시 실행 수는 CPU 4개와 메모리 10GB당 하나이며 시스템 몫 8GB를 먼저 빼고, 최소 2건입니다(CPU 18개·메모리 48GB 장비에서 4건). 압력이 높으면 실행 중인 다른 작업이 모두 끝난 뒤에 들어갑니다. 들어간 뒤에는 자리를 나누므로, 압력이 정상으로 돌아오면 다음 실행이 바로 함께 돕니다. 근거: `af-desk-server`를 처음부터 빌드할 때 프로세스 하나의 최대 RSS는 9.2GB였고, 작업자 13개가 시험하는 동안 10초마다 잰 컴파일러 전체 RSS 합계는 최대 14.6GB였으며, 두 건만 허용했을 때 29회 실행의 평균 CPU 사용은 18개 중 1.6개였습니다. 작업 트리마다 `CARGO_TARGET_DIR`을 따로 두세요. 같은 폴더를 쓰면 Cargo 잠금에서 다시 기다립니다. 압력을 조회할 수 없으면 끝날 때까지 단독 실행합니다. 단독 실행이 공용 잠금을 기다리는 동안 다른 그룹의 새 시험도 기다립니다.
- macOS에서 `gpui`가 관찰 패치를 적용할 때는 임시 폴더 대신 `experiments/desk-gpui/target/dev-check-gpui-observe` 고정 경로를 써서 두 번째 실행부터 바뀐 것만 다시 빌드합니다. 매번 같은 부모 폴더의 임시 자리에 패치 결과를 만든 뒤 기존 고정 폴더와 이름·종류·내용·심볼릭 링크 대상이 완전히 같으면 고정 폴더를 그대로 두고(파일 시각 유지) 임시 자리를 지우며, 다르거나 없으면 교체합니다. 고정 경로나 `experiments/desk-gpui/target`이 심볼릭 링크이면 거절하고, 같은 작업 폴더에서는 `dev-check-gpui-observe.lock`으로 동시 사용을 막습니다. `tools/gallery-gate.sh`의 `target/gallery/gpui-observe`와는 분리되어 있습니다.
- Rust 실행에서는 `CARGO_INCREMENTAL` 값을 지우고 `sccache`가 켜질 때 `CARGO_PROFILE_DEV_INCREMENTAL=false`·`CARGO_PROFILE_TEST_INCREMENTAL=false`·`CARGO_PROFILE_DEV_CODEGEN_UNITS=256`·`CARGO_PROFILE_TEST_CODEGEN_UNITS=256`을 기본값으로 적용해 외부 크레이트를 비증분 캐시합니다. 단일 크레이트 편집 루프에서 `AF_LEAF_INCREMENTAL=1`을 켜면 명시적 `-p`/`--package` 대상에만 `--config profile.{dev,test}.package."<pkg>".incremental=true`를 적용해 의존성은 `sccache`에 남긴 채 리프만 증분 빌드합니다(`af-desk-server --lib` 단일 편집 재빌드 실측 `17.36s -> 1.66s`). 같은 폴더라도 작업 트리 경로가 바뀌면 증분 캐시를 쓰지 못하므로 다른 작업 트리의 `target`을 복사하거나 나눠 쓰지 마세요.
  - **운영 팁 (`#4453`, `#4608`)**
    같은 작업 트리에서 `af-desk-server`의 통합 시험을 반복해서 수정할 때는 첫 실행부터 `AF_LEAF_INCREMENTAL=1`을 유지합니다.
    Rust `1.101.0`의 같은 `target`에서 단일 필터(`no_comment_policy_e2e::http_diff_`)와 1줄 수정을 측정했습니다.
    첫 채움을 제외한 2회씩의 `wait+run` 평균은 `70.446s -> 22.584s`(67.9% 단축)입니다.
    기본 실행 뒤 증분 첫 채움은 `wait+run 109.431s`였고 추가 디스크는 약 `2.70 GiB`입니다.
    두 첫 실행은 조건이 달랐습니다(기본은 빈 `target`, 증분은 기본 실행 뒤 `target` 재사용).
    이 수치는 전체 검증이나 모든 환경으로 일반화하지 않습니다.

    ```sh
    RUSTUP_TOOLCHAIN=1.101.0 AF_LEAF_INCREMENTAL=1 AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 python3 tools/dev-check.py --parallel --wait 60 server -p af-desk-server --features test-support --test all no_comment_policy_e2e::http_diff_
    ```
- GPUI `desk-gpui` 증분 예외: `experiments/desk-gpui/Cargo.toml`은 워크스페이스 기본 프로파일(`debug = "line-tables-only"`, `codegen-units = 256`)과 별도로 `[profile.dev.package.desk-gpui]`·`[profile.test.package.desk-gpui]`에 `incremental = true`·`debug = 0`을 고정합니다(`#4469`). `desk-gpui`는 `AF_LEAF_INCREMENTAL=1` 없이도 증분 빌드되어 `sccache` 대신 작업 트리별 `target`을 재사용하며, 트레이드오프로 `desk-gpui` 프레임의 디버그 줄번호·심볼이 생략됩니다(줄번호가 필요한 진단에서는 해당 패키지 프로파일의 `debug`를 잠시 `"line-tables-only"`로 올려 확인합니다).
- Rust 작업(`server`·`server-check`·`gpui`·`build`·`check`·`core`)에서 `PATH`에 `sccache`가 있고 호출자가 `RUSTC_WRAPPER`를 지정하지 않았으면 `CARGO_BUILD_INCREMENTAL`을 비우고 `RUSTC_WRAPPER=<sccache 경로>`, `SCCACHE_IGNORE_SERVER_IO_ERROR=1`, `CARGO_PROFILE_DEV_INCREMENTAL=false`, `CARGO_PROFILE_TEST_INCREMENTAL=false`, `CARGO_PROFILE_DEV_CODEGEN_UNITS=256`, `CARGO_PROFILE_TEST_CODEGEN_UNITS=256`(호출자 값이 있으면 유지)을 설정합니다. `AF_SCCACHE_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`이면 `sccache`를 끄고, 호출자가 `RUSTC_WRAPPER`를 지정하지 않았을 때만 `RUSTC_WRAPPER=""`로 덮어 `~/.cargo/config.toml` 우회를 막습니다(명시적 래퍼는 보존). `AF_RUST_NIGHTLY=1`(선택 `AF_RUST_NIGHTLY_TOOLCHAIN`, 기본 `nightly`, 기본 꺼짐)은 `server`·`server-check`·`gpui`의 비릴리스 편집 루프에서 host 일치 nightly 툴체인을 확인해(미설치·충돌 시 fail-closed) `+<tc>`와 `-Zthreads=<min(jobs, 8)>`를 붙입니다.
- 새 작업 폴더의 첫 빌드를 줄이려고 `server`·`server-check`·`gpui`의 비릴리스 실행은 `sccache`가 켜졌을 때 아래를 함께 적용합니다. `AF_RUSTC_THREADS_OFF=1`이면 모두 끕니다. CI와 릴리스 빌드는 바뀌지 않습니다.
  1. `RUSTC_WRAPPER`를 `tools/rustc-wrapper/sccache`로 바꿉니다. 이 저장소의 크레이트 중 `OUT_DIR`이 없는 경우에만 `RUSTC_BOOTSTRAP=1`과 `-Zthreads=8`을 붙입니다. 증분 빌드하는 크레이트는 직접 컴파일하고, 나머지는 `sccache`로 보냅니다. 파일 이름이 `sccache`여야 `cc` 크레이트가 C 컴파일도 캐시합니다. 안정판 툴체인에서 실행할 때는 `check`로 불안정 기능에 의존하는지 확인할 수 있습니다.
  2. 빌드 스크립트가 있는 외부 절차적 매크로는 `OUT_DIR` 경로를 가려 컴파일합니다. 경로가 남으면 `rustversion`을 거치는 `oxc_*`가 폴더마다 다시 컴파일됩니다.
  3. `server`·`server-check`는 `af-adr-lint`·`af-arch-lint`를 `opt-level=0`으로 빌드합니다. `g1_wiring_gate` 실행은 약 5.2초에서 8.0초로 늘어납니다.
  4. `SCCACHE_BASEDIRS`를 작업 폴더 루트로 지정해(`target`이 밖에 있으면 그 폴더도 추가) 외부 크레이트와 이 저장소의 크레이트를 작업 폴더끼리 나눕니다. 빌드 스크립트가 있는 이 저장소의 크레이트(`af-skill-bundle`)는 작업 폴더마다 직접 컴파일하되 작업 폴더 경로와 `OUT_DIR`을 가립니다. 경로가 남으면 이 크레이트를 쓰는 다른 크레이트들이 폴더마다 다시 컴파일됩니다.
  - 비릴리스 `check`는 기본 `sccache`를 쓰고 위의 `SCCACHE_BASEDIRS` 기본값만 적용합니다. `AF_RUSTC_THREADS_OFF=1`이면 기본값을 넣지 않습니다. 린트 크레이트의 `opt-level`도 바꾸지 않습니다.
  - 서버와 GPUI를 함께 처음 빌드하고 시험한 실측은 빈 `target`에서 변경 전 `134.1초`(1회), 변경 후 `59.2초`(작업 칸 12+12)와 `68.6초`·`74.8초`(최종 설정 12+9, 다른 빌드가 CPU를 200~600% 쓰던 때)입니다(CPU 18개, 2027-01-01).
- macOS의 `server`·`server-check`·`build`·`check`(`gpui` 제외)는 `CARGO_PROFILE_DEV_STRIP=false`·`CARGO_PROFILE_TEST_STRIP=false`를 적용해 링크 뒤의 `rust-objcopy --strip-debug`를 건너뜁니다. 이 항목은 `sccache`·`AF_RUSTC_THREADS_OFF`와 무관하게 적용하고 `AF_LINKER_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`로 끕니다.
- 서버의 직렬 의존 체인(`af-desk-db` → `core` → `providers` → `sessions` → `factory` → `bots` → `routes` → `server`) 및 그에 의존하는 `af-desk-direct-api`·`af-desk-qa-browser`는 `server-rs/Cargo.toml`에서, `af-protocol`·`desk-protocol`·`desk-ui-kit`는 `experiments/desk-gpui/Cargo.toml`에서 `[profile.dev.package.*]`의 `incremental = true`로 고정합니다. `AF_LEAF_INCREMENTAL=1` 없이도, Cargo를 직접 불러도 적용됩니다. `af-desk-db`는 `CARGO_MANIFEST_DIR`로 자기 작업 폴더의 `migrations` 경로를 결과에 넣으므로, 이 크레이트와 그에 의존하는 위 크레이트들은 작업 폴더끼리 나눌 수 없습니다. 그래서 `sccache`에 저장하지 않고 작업 트리별 `target`에서 증분 빌드합니다. 서버의 `af-protocol`과 `af-desk-db-*`는 라이브러리 빌드에서 작업 폴더 경로를 넣지 않으므로(`af-protocol`은 `#[cfg(test)]`·통합 시험에서만 사용) 고정하지 않고 `sccache`로 나눕니다. `af-protocol`을 1줄 수정한 실측에서는 직렬 의존 체인 밖의 크레이트 14개가 다시 컴파일됐습니다. CI는 `CARGO_INCREMENTAL=0`이라 바뀌지 않습니다.
- `gpui`가 `desk-gpui`를 고르면 실행기가 `--features desk-gpui/test-support`를 붙입니다. Cargo를 직접 부를 때는 `-p desk-gpui --features test-support`로 부르세요. 빠뜨리면 `desk-test-support-guard`가 컴파일을 멈춥니다. 편집기의 rust-analyzer에는 `rust-analyzer.cargo.features`를 `["desk-gpui/test-support"]`로 설정하세요. `desk-gpui`를 자기 dev-dependency로 되돌리지 마세요. `--lib` 시험마다 같은 크레이트를 두 번 컴파일합니다.
- `server` 또는 `server-check`가 `af-desk-server`를 고르면 실행기가 `--features af-desk-server/test-support`를 붙입니다. Cargo를 직접 부를 때는 `-p af-desk-server --features test-support`로 부르세요. 빠뜨리면 `af-test-support-guard`가 컴파일을 멈춥니다. 편집기의 rust-analyzer에는 `rust-analyzer.cargo.features`를 `["af-desk-server/test-support"]`로 설정하세요. 라이브러리를 두 번 컴파일하지 않으면서, 시험이 운영용 프로바이더 경로로 빌드되는 것을 막는 장치입니다.
- 작업 트리는 `~/.agentflow-worktrees/<이름>`처럼 재부팅해도 남는 곳에 만드세요. macOS는 재부팅할 때 `/tmp`를 비우므로 커밋하지 않은 변경도 사라집니다.
- Rust 명령을 실제로 실행한 뒤에는 최대 30분에 한 번, 분리된 프로세스가 연결된 작업 트리의 Cargo 캐시를 정리합니다. 대상은 `server-rs/target`, `experiments/desk-gpui/target`, 화면 갤러리 빌드의 `debug`·`release`·`dist` 안에 있는 `deps`와 `incremental`입니다. `.af-dev-check` 아래와, `.cargo-build-lock`이 있는 새 Cargo 배치에서는 컴파일 결과가 들어 있는 `build`도 함께 세고 정리합니다. 다시 필요하면 Cargo가 처음부터 빌드합니다. `CARGO_TARGET_DIR`로 지정한 다른 폴더는 정리하지 않습니다.
  - 12시간 동안 쓰지 않은 캐시를 지웁니다. 합계가 60GiB를 넘으면 오래 쓰지 않은 것부터 지우되, 최근 1시간 안에 쓴 것은 남기므로 60GiB를 넘을 수 있습니다.
  - 기본 체크아웃과 `git worktree lock`한 작업 트리는 정리하지 않습니다. 실행 중인 프로세스의 현재 폴더, 실행 파일, 명령줄 가운데 하나라도 작업 트리를 가리키면 그 트리도 남깁니다. 에이전트나 셸이 열려 있는 트리가 여기에 해당합니다. 프로세스를 확인하지 못하면 아무것도 지우지 않습니다.
  - 해당 폴더에 있는 Cargo 잠금(`.cargo-lock`, `.cargo-build-lock`, `.cargo-artifact-lock`)을 모두 잡고 지웁니다. 그 사이 시작한 Cargo는 정리가 끝날 때까지 기다립니다.
  - `python3 tools/dev-check.py sweep`은 간격과 관계없이 바로 정리합니다. 마지막 결과는 저장소의 `.git/af-dev-check-sweep.log`에 JSON으로 남습니다.
- Rust 시험과 데스크톱 빌드의 `CARGO_BUILD_JOBS` 기본값은 단독 실행에서 6, 병렬 실행에서 `min(6, max(2, CPU 수 // Rust 슬롯 수))`입니다(CPU 18개·4슬롯 장비에서는 4). 병렬 실행이 입장할 때 메모리 압력이 정상이면 `min(12, CPU 수 // 사용 중인 Rust 슬롯 수)`까지 늘립니다(CPU 18개에서 1개 실행 12, 2개 9, 3개 6, 4개 4). 값은 시작할 때 정하므로 차례로 시작한 4개의 합은 최대 31입니다. 기존 환경값이 있으면 유지합니다. Android·iOS·웹 시험은 작업자 수를 4로 지정합니다.
- 병렬 Rust 실행은 단독 실행이 쓰는 첫 자리를 마지막에 잡습니다. 단독 실행은 첫 자리를 잡은 뒤부터 새 병렬 실행에 밀리지 않습니다. 모든 자리가 찬 동안에는 첫 자리가 날 때까지 기다립니다.
- 공용 잠금과 입장 잠금은 막힌 상태로 기다리다가 마감 시각에 끝납니다. 짧게 다시 확인하는 방식은 `lockf -k` 대기자에게 계속 밀려서 쓰지 않습니다.
- 기존 `lockf -k /tmp/af-heavy.lock`과 상호 배제합니다. 기존 접두사를 제거한 뒤 호출하세요. 실행기 안에서 다시 실행기를 호출하지 마세요. 파일이 남아 있어도 잠금이 풀릴 수 있으므로 잠금 파일을 지우지 마세요.
- 외부 포트·서버·기기·공유 캐시를 쓰거나 전체 인수 시험을 돌릴 때는 병렬 옵션을 쓰지 마세요. 서버·GPUI의 병렬 시험은 `--test` 또는 `--lib`로 범위를 지정하세요. `--workspace`, `--all`, `--all-targets`는 단독으로 실행하세요. 선별 시험으로 전체 인수 검사를 대체하지 마세요. 전용 작업 트리를 사용하세요.
- 잠금은 실행기만 보유합니다. 중단할 때는 Ctrl+C를 사용하세요. 실행기를 강제 종료(`SIGKILL`)하면 빌드가 남을 수 있으므로 재실행 전에 확인하세요.
- 명령 앞에 `--wait 60`을 넣으면 최대 대기 시간을 60초로 지정합니다. 기본은 1,800초입니다. 대기가 만료되면 `waiting_for`를 기록하고 75로 종료합니다. 실행을 시작한 명령에는 시간 제한을 걸지 않습니다.
- 표준 오류의 `af-dev-check` JSON에 대기·실행 시간(초), 종료 코드, 재사용 여부(`cached`), `wait4`가 보고한 CPU 시간(`cpu_s`, 사용자+시스템 초)과 최대 RSS(바이트)를 남깁니다. RSS는 별도 데몬을 포함한 전체 시스템 메모리 합계와 다릅니다. 실행기는 명령 인수나 환경값을 기록하지 않습니다. 잠금 시험은 `python3 tools/test-dev-check.py`로 실행합니다.

서버 Rust 시험은 `cargo nextest`로 여러 시험 실행 파일을 동시에 돌릴 수 있습니다. `cargo install --locked cargo-nextest`로 설치하고 `jq`가 있어야 합니다. 시험 목록은 `tools/check-adr-ci.sh --print-ssot`에서만 읽으며, CI 게이트는 계속 `cargo test`를 씁니다. 실행기는 자동으로 잠금을 잡지 않으므로 다른 빌드·시험 없이 단독으로 실행하세요.

```sh
bash tools/server-tests.sh
bash tools/server-tests.sh list
bash tools/server-tests.sh verify
```

- 인수가 없으면(`run`) `server`(`af-desk-server`), `other`(나머지 패키지), `nested` 세 묶음을 겹쳐 실행합니다. 결과는 `server-rs/target/nextest/default/`의 `junit-<묶음>.xml`에 남고, 단계별 시간·통과·실패·무시 건수 요약은 같은 폴더의 `timings.tsv`·`timings.json`과 표준 출력 표에 남습니다. 가장 긴 시험 상위 10개(`slowestTests`)는 `timings.json`과 표준 출력에 남습니다. 묶음마다 같은 이름의 nextest profile을 씁니다. 전체 시간이 목표(`SERVER_TESTS_TARGET_SECONDS`, 기본 `298`초, CPU 18개 기준)를 넘으면 경고만 출력하고 실패시키지 않습니다(`0`이면 경고 끔).
  - 서버 시험 시간 회귀 가드(`#3152`, Class B): `af-adr-lint`(`sh tools/lint-diff.sh --staged`, `--base`, `--check-repo-guards`)는 빌드 없이 몇 초 안에 `af-desk-server/tests/*.rs`·`tests/<dir>/main.rs`·`Cargo.toml`의 `[[test]] path` 새 단독 시험 파일(`tools/server-standalone-tests-pending.txt`)과 `server-rs/crates/*/tests/**/*.rs`의 새 `cargo` 호출 시험(`tools/server-nested-cargo-tests-pending.txt`), 낡은 항목, 기준 브랜치 대비 목록 증가를 실패로 막습니다. 끄는 방법과 삭제 조건은 [`ADR-0002` §2.3](docs/adr/0002-deletable-harness-working-bots-and-rust-core.md)을 봅니다(`AF_TEST_TIME_GUARD_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`).
  - 첫 빌드 전에 `target`, `target/plain`, `target/nested`의 `debug/deps`에서 파일 상태가 바뀐 지(ctime) 60분이 넘은 `*.rcgu.o`를 지우고 지운 개수를 출력합니다. `target/nested`에서는 ctime 60분이 넘은 pid 기반 픽스처 산출물(`af-journey-fixture-*`, `journey_*`, `sample-crate-*`, `sample_e2e_*`)도 함께 정리합니다. 수정 시각이 옛것인 파일도 hard link로 새로 가져오면 ctime이 새로 바뀌어 남습니다. macOS는 새 실행 파일을 처음 실행할 때 그 폴더의 파일 목록을 읽어, 파일이 많으면 느립니다. 지우지 못하면 경고만 합니다. `list`와 `verify`는 지우지 않습니다.
  - 처음에 `server` 시험 실행 파일과 기능 없는 `af-desk-server`를 함께 빌드합니다. 뒤의 것은 `target/plain`에 만듭니다.
  - macOS의 `run`은 메모리 크기의 1/4(최대 6GB)인 메모리 디스크를 만들어 `/var/tmp/afm-<uid>/<pid>`에 붙이고(서버가 `TMPDIR` 아래에 여는 유닉스 소켓 경로가 macOS 한도 103바이트를 넘지 않게 짧은 자리를 쓰고, 윗폴더가 내 소유의 700 폴더가 아니면 보통 디스크를 씁니다), 그 폴더를 시험의 `TMPDIR`로 쓰며 DB 틀도 거기에 둡니다. 끝나면 뗍니다. 디스크 비우기(fsync)가 많은 저장소 시험이 함께 돌면 다른 시험이 몇 배 느려지거나 실패하기 때문입니다. 강제 종료로 남은 디스크는 다음 `run`이 뗍니다. 만들 크기가 5GB보다 작거나(메모리 20GB 미만이거나) 만들지 못하면 보통 디스크를 씁니다. `SERVER_TESTS_MEMORY_DISK_GB=0`이면 끄고, 다른 정수는 최대 크기(GB)입니다. 시험이 임시 폴더에 남긴 파일을 봐야 할 때는 끄세요.
  - `PATH`의 git이 `/usr/bin/git`(macOS 대리 실행 파일)이면 `run`은 `xcrun -f git`이 알려 주는 git을 직접 씁니다. 그 git을 링크로 불렀을 때 `--exec-path`가 달라지거나 실패하면 원래 git을 씁니다.
  - `server` 빌드가 끝나면 `other` 빌드를 시작합니다. 새 실행 파일은 시험 전에 한 번씩 미리 실행합니다(`server_warm`, `other_warm` 단계). 시험 실행 파일은 `binaries.json`의 고유 경로를 `--list --format terse`로 한 번씩 병렬 실행하고, `target/plain`과 `server` 빌드의 서버는 `--help`로 실행합니다. 기능 줄은 `CARGO_TARGET_DIR`을 `target/nested`로 분리하고 `CARGO_BUILD_BUILD_DIR`을 기본 `target`으로 공유해 `cargo test -- --list`로 빌드하고 실행합니다. `sccache`가 설치돼 있고 `AF_SCCACHE_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`과 `RUSTC_WRAPPER`·`CARGO_BUILD_RUSTC_WRAPPER`가 모두 없으면 `CARGO_INCREMENTAL`·`CARGO_BUILD_INCREMENTAL`을 해제하고 `CARGO_PROFILE_{DEV,TEST}_INCREMENTAL=false`, `CARGO_PROFILE_{DEV,TEST}_CODEGEN_UNITS=256`, `SCCACHE_IGNORE_SERVER_IO_ERROR=1`로 `sccache`를 켜되 `test_group` 시험에는 넘기지 않습니다(실행 서브셸에서 자동 설정한 `RUSTC_WRAPPER` 해제; `run_feature_line`에는 유지). 끄기 플래그(`AF_SCCACHE_OFF=1`·`AFDESK_B_OFF=1`·`AF_B_OFF=1`)가 켜지면 호출자가 `RUSTC_WRAPPER`를 지정하지 않았을 때만 `RUSTC_WRAPPER=""`를 내보내 `~/.cargo/config.toml` 우회를 막습니다.
  - `server` 시험은 `server` 빌드와 `server_warm`이 끝나면 시작합니다. `other`, `nested` 시험은 `other` 빌드, `target/plain` 빌드, `server_warm`, `other_warm`이 모두 끝나면 시작합니다. 빌드가 실패한 묶음만 건너뜁니다.
  - 미리 실행하는 까닭: macOS는 처음 실행하는 파일을 검사합니다. 새 시험 실행 파일 여러 개를 검사하는 동안에는 시험이 새로 만든 가짜 스크립트도 10초 넘게 기다릴 수 있고, 그러면 시험이 시간 초과로 실패합니다.
  - 각 단계의 로그는 그 단계가 끝날 때 한 번에 출력합니다. 한 단계가 실패해도 나머지는 끝까지 실행하고 종료값은 0이 아닙니다. 중단하면 하위 프로세스를 모두 멈춥니다.
- 시험 스레드 수는 CPU 16개 이상에서 `server`가 CPU 수의 8/9, `other`가 CPU 수의 4/9(그 미만은 각각 2/3, 1/3, 내림, 최소 1·최대 CPU 수)이고, `nested`는 CPU 12개 이상에서 2(그 미만은 1)입니다. CPU 18개면 `server=16`, `other=8`, `nested=2`입니다. CPU 수는 `getconf _NPROCESSORS_ONLN`으로 얻고, 얻지 못하면 4로 계산하고 까닭을 출력합니다. `AF_SERVER_TESTS_NESTED_JOBS`로 `nested` 동시 실행 수를 지정할 수 있고, `SERVER_TEST_THREADS_SERVER`, `SERVER_TEST_THREADS_OTHER`, `SERVER_TEST_THREADS_NESTED`에 1 이상의 정수를 넣으면 그 값을 우선 씁니다. 묶음이 동시에 돌므로 부하는 세 값의 합에 따라 커집니다. `run`은 시작할 때 쓰는 값을 출력합니다.
- `nested`에는 이미 만든 시험 실행 파일 목록(`server.binaries.json`, `other.binaries.json`)을 `AFDESK_TEST_BINARIES`에 `:`로 이어 넘깁니다. `server` 빌드가 실패하면 `other.binaries.json`만 넘깁니다.
- `run`은 첫 빌드 전에 작업 폴더의 git tree 해시를 계산해 `nested`에만 `AFDESK_TEST_BINARIES_TREE`로 넘깁니다. 무시 규칙에 걸리지 않는 새 파일은 `git add`하지 않아도 해시에 들어갑니다. index 복사본과 임시 객체 폴더를 써서 진짜 index와 작업 폴더는 바꾸지 않습니다. 계산에 실패하면 빌드 전에 실패합니다.
- `nested` 시험이 부르는 `cargo`는 `target/nested`를 씁니다. 처음 한 번은 의존성까지 새로 빌드합니다. `target/plain`도 같습니다.
- `run`은 시험 전에 `desk-skills`, `af-journey-runner`, `qa-node`, `af-skill-eval-loop`를 만들어 임시 폴더에 복사하고 `AFDESK_DESK_SKILLS_BIN`, `AFDESK_JOURNEY_RUNNER_BIN`, `AFDESK_QA_NODE_BIN`, `AF_SKILL_EVAL_LOOP_BIN`으로 시험에 넘깁니다. 이미 값이 있으면 그 파일을 씁니다.
- 시험 중에 `cargo`를 부르는 `settings_effect_gate`, `release_audit_gate`, `prebuilt_test_binaries`는 `nested`에서 실행하고, 결과는 `junit-nested.xml`에 남깁니다. 시험이 쓰는 실행 파일이 새로 필요하면 `tools/server-tests.sh`의 `TEST_BINS`에 추가하고 시험은 환경 변수로 받으세요.
- `af-desk-server`에 `test-support` 말고 다른 기능을 켜는 시험 줄(다른 패키지는 `--features`가 있는 줄)은 다른 시험과 기능이 섞이지 않게 `nested` 뒤에서 `cargo test`로 한 줄씩 따로 돌립니다. 실행한 시험이 0건이면 실패하고, `list`와 `verify`에도 `[features: …]`로 나옵니다.
- `af-desk-server`와 `af-desk-db`의 통합 시험 파일은 각 크레이트의 `tests/suite/all.rs`에 적은 대로 실행 파일 하나(`all`)에 합쳐 빌드합니다. `af-desk-server`는 목록에 없는 파일을 따로 빌드하고 `cargo test --test <파일>`을 그대로 씁니다. `af-desk-db`는 `autotests = false`로 `all` 단일 바이너리만 빌드하므로 `cargo test -p af-desk-db --test all -- <모듈>::`으로 돌리고, 새 `--exact` 시험 파일을 추가하려면 `server-rs/crates/af-desk-db/Cargo.toml`의 `[[test]]` 항목과 `tools/check-adr-ci.sh`의 `--test <이름>`을 함께 추가해야 합니다.
- 자기 실행 파일을 `--exact`로 다시 부르는 시험은 목록에 넣지 않습니다. 합치면 시험 이름 앞에 파일 이름이 붙어 0건을 실행하고 통과합니다. 목록에 있으면 실행기가 멈춥니다. 하위 파일이 `crate::`로 그 시험 파일의 항목을 부르는 시험도 넣지 않습니다. 합치면 컴파일되지 않습니다. `af-desk-server`의 `cargo test`는 `all`을 직접 고르지 않지만 `af-desk-db`는 기본으로 `all`을 실행합니다. 그리고 `settings-effect-gate`와 `release-audit-gate`는 `suite/all.rs`가 있으면 환경 변수와 상관없이 `--test all`을 빌드합니다. CI의 게이트 단계도 그렇습니다. 그래서 합친 파일 하나에 컴파일 오류가 있으면, 합친 파일을 대상으로 하는 두 게이트의 설정 시험이 함께 실패합니다.
- `list`는 고른 시험을 `패키지 실행파일 시험이름` 형식으로 출력합니다. 합친 시험은 실행파일 자리에 원래 파일 이름을 씁니다.
- `verify`는 `cargo test -- --list`와 nextest가 고른 시험 집합이 다르거나, 한 시험을 두 묶음이 고르면 실패합니다. 문서 시험(doctest)은 nextest가 실행하지 않으므로 생기면 여기서 차이로 잡힙니다.
- `verify`는 `tools/server-tests.sh`의 `NEXTEST_EXTRA_TESTS`에 전체 이름을 적은 시험만 nextest에 더 있어도 통과시키고 출력합니다. `af-desk-tools`가 `ts-gen` 기능을 켜고 nextest는 나머지 패키지를 함께 빌드해 기능이 합쳐지므로, `cargo test -p af-protocol`에는 없는 `ts-gen` 시험 1건이 더 실행됩니다. 목록의 시험이 더는 추가 시험이 아니면 실패합니다.
- 실행기를 고치면 `bash tools/test-server-tests.sh`로 확인합니다. 가짜 `cargo`를 써서 빌드하지 않습니다.

<a id="reclaim-merged"></a>

#### 병합 뒤 산출물 보존과 작업 공간 회수

병합이 끝나면 근거를 먼저 남기고, 그 작업이 소유한 작업 트리와 `/tmp/af-*`만 휴지통으로 옮깁니다. 영구 삭제는 하지 않습니다. 휴지통 비우기는 소유자가 직접 합니다.

```sh
python3 tools/reclaim-merged.py
python3 tools/reclaim-merged.py --pr 1716 --apply
```

- 기본은 계획만 출력합니다. `--apply`를 붙여야 옮깁니다. `--pr`은 여러 번 쓸 수 있고, 없으면 끝난 PR 전체를 봅니다.
- 기본은 `MERGED` PR만 회수합니다. 병합 없이 닫힌 PR은 `--include-closed`를 붙일 때만 회수합니다. 포크 PR은 로컬 브랜치의 주인으로 보지 않습니다.
- PR 목록이 조회 상한(5,000건)에 닿으면 잘린 목록으로 판단하지 않고 종료 코드 2로 멈춥니다.
- 작업 트리는 아래 조건을 모두 만족할 때만 옮깁니다. 하나라도 어기면 `keep`과 이유를 남깁니다.

  | 조건 | 어길 때 이유 |
  |---|---|
  | 기본 체크아웃, `--repo` 작업 트리, 현재 폴더를 품은 작업 트리가 아님(`realpath` 기준) | `current-repo-or-cwd` |
  | `git worktree lock`이 없음 | `locked` |
  | `.codex-attachments` 또는 `server-rs/target` 아래가 아님(`realpath` 기준) | `protected-path` |
  | 안에 다른 등록 작업 트리가 없음 | `contains-worktree` |
  | 브랜치에 같은 저장소 PR이 있음 | `no-pr`, `detached-no-pr` |
  | 같은 브랜치에 열린 PR이 없고 최신 PR이 회수 상태 | `open-pr`, `state-*` |
  | 추적하지 않는 파일까지 변경 0건 | `dirty-<건수>` |
  | 로컬 HEAD가 PR head와 같거나 그 조상(`refs/pull/<n>/head`로 복구 가능) | `local-commits-not-in-pr` |
  | 어느 프로세스도 경로 안의 파일을 열거나 작업 폴더로 쓰거나 명령 인수(`-C <경로>`, `--root=<경로>` 포함)로 받지 않음 | `in-use` |
  | `lsof`·`ps` 조사가 성공함 | `probe-failed` |

- 사용 중 판정은 경로 경계로 비교합니다. `/tmp`와 `/private/tmp`, `/var`와 `/private/var`는 같은 경로로 봅니다.
- `/tmp/af-<번호>*`는 아래 조건을 모두 만족할 때만 옮깁니다. 번호가 없거나 주인이 없는 폴더는 표에 넣지 않습니다.
  - 번호가 병합된 PR 번호이거나, 그 PR이 `Closes`로 닫은 이슈이고 그 이슈가 `CLOSED`임. 제목에만 나온 번호는 주인으로 보지 않습니다(`issue-not-closed`).
  - 등록 작업 트리가 아니고 그 안이나 밖에 작업 트리가 없음(`registered-worktree`).
  - `.lock` 파일이 아님(`lock-file`), 보호 경로가 아님, 열린 PR이 같은 번호를 언급하지 않음(`issue-has-open-pr`), 사용 중이 아님.
- 옮기기 직전에 작업 트리 목록·PR 상태·프로세스를 다시 조사해 같은 판정이 나올 때만 옮깁니다. 바뀌었으면 `changed-before-move:<이유>`로 남깁니다.
- 옮기기 전에 무시된 파일 중 `*.log`, `*.jsonl`, `*receipt*`, `*evidence*`를 기록 폴더의 `evidence/<순번>-<폴더 이름>/`로 복사합니다. `/tmp/af-*` 항목도 같습니다. 파일 이름은 `git status -z`로 읽어 한글·공백을 지킵니다. 경로 밖을 가리키는 링크는 복사하지 않습니다. `target`·`node_modules`·`build`·`.build`·`.gradle`·`dist` 안은 보지 않습니다. 합계가 200 MiB를 넘으면 옮기지 않고 `evidence-over-cap-<바이트>`로 남깁니다.
- 무시된 비밀 파일(`.env*`, `local.properties`, `*.pem`, `*.key`, `*.p12`, `*.keystore`)은 계획 표의 마지막 열에 개수로 보이고, `record.json`에 경로가 남습니다. 내용은 복사하지 않습니다.
- 기록은 `~/.agentflow-evidence/reclaim/<시각>/`에 남습니다. `record.jsonl`은 항목마다 옮기기 전(`before-move`)과 후(`moved`), 건너뜀(`skipped`)을 바로 씁니다. `record.json`·`record.md`는 끝에 PR, 상태, 병합 SHA, PR head, 로컬 HEAD, 크기(`du -sk`), 결정, 이유와 실행 전후 여유 공간(KiB)을 씁니다. `AF_RECLAIM_LEDGER`나 `--ledger`로 위치를 바꿉니다. `record.md` 표를 병합 기록 댓글에 붙입니다.
- 옮긴 항목은 `~/.Trash/af-reclaim-<시각>/`에 있습니다. 옮긴 작업 트리만 `git worktree remove --force`로 등록을 지웁니다. 로컬 브랜치와 공용 캐시는 지우지 않습니다. 휴지통을 비우기 전에는 여유 공간이 늘지 않습니다.
- 시험은 `python3 tools/test-reclaim-merged.py`로 실행합니다.


<a id="local-dictation"></a>

### 이 컴퓨터에서 음성을 글로 바꾸기

음성 입력의 `로컬 (Whisper)` 엔진은 `whisper-cli`를 직접 설치하고 위치와 SHA-256을 알려 줘야 켜집니다. Nara는 `whisper-cli`를 내려받거나 설치하지 않습니다. 준비하지 않아도 브라우저 엔진과 클라우드 엔진은 쓸 수 있습니다.

1. `whisper-cli`를 준비합니다. Homebrew에서는 `brew install whisper-cpp`로 설치합니다. 직접 빌드하려면 다음 명령을 씁니다.

   ```sh
   git clone --depth 1 --branch v1.7.4 https://github.com/ggml-org/whisper.cpp
   cmake -S whisper.cpp -B whisper.cpp/build -DBUILD_SHARED_LIBS=OFF
   cmake --build whisper.cpp/build --target whisper-cli
   ```

2. 두 환경 변수를 함께 정합니다. 직접 빌드했다면 `BIN`에 `$PWD/whisper.cpp/build/bin/whisper-cli`를 넣습니다.

   ```sh
   export AFDESK_WHISPER_CLI_BIN="$(command -v whisper-cli)"
   export AFDESK_WHISPER_CLI_SHA256="$(shasum -a 256 "$AFDESK_WHISPER_CLI_BIN" | cut -d ' ' -f 1)"
   ```

3. 실행 중인 Nara를 완전히 끄고 **같은 터미널에서** 다시 켭니다. 응용 프로그램 폴더에서 열면 이 값이 전달되지 않습니다.

   ```sh
   /Applications/AgentFlow.app/Contents/MacOS/desk-gpui
   ```

4. 설정의 `알림 · 음성`에서 음성 입력 엔진을 `로컬 (Whisper)`로 바꿉니다. 모델을 고르고 `Download`를 누릅니다. 모델은 Hugging Face에서 한 번만 받으며 크기는 32~190MB입니다. 받은 뒤 `Test`로 확인합니다.

켜지지 않으면 다음을 확인합니다.

- 두 값 중 하나만 있으면 켜지지 않습니다. SHA-256은 16진수 64자여야 합니다.
- `whisper-cli`를 업데이트하면 SHA-256이 달라집니다. 2번부터 다시 합니다.

## 주요 기능

`main` 소스 기준입니다. 배포본 `v0.7.14`에는 없는 기능이 있습니다.

### 화면별 기능

| 화면 | 할 수 있는 일 |
|---|---|
| **왼쪽 목록** | `새 대화`, `검색`, `확인`, 봇, 프로젝트별 대화를 오갑니다. `사용량`과 `설정`은 목록 아래에 있습니다. |
| **대화** | 답변에 붙은 HTML 결과를 `미리 보기`와 `원문`으로 봅니다. `바로가기`로 지난 질문을 찾고, 표시해 둔 질문만 거릅니다. AI의 질문에는 입력창 위 카드에서 답합니다. |
| **스레드** | 실행 컴퓨터와 진행 단계를 맨 위에 보여 줍니다. 실행 중인 서버, 결과, 할 일, 변경 파일, 이슈 · PR, 실행 화면, 백그라운드 작업을 엽니다. 대화를 고정하거나 다른 기기에서 이어 봅니다. |
| **작업 패널** | `검토`, `파일`, `터미널`, `브라우저`, `별도 질문`, `백그라운드 작업`을 대화 옆에 엽니다. |
| **실행 화면** | Android 에뮬레이터, iOS 시뮬레이터, Chrome을 앱 안에서 보고 다룹니다. 화면을 닫아도 기기 전원, 대화, 쓰던 글은 그대로 남습니다. 읽기 전용이면 조작 버튼을 숨깁니다. |
| **확인** | 기기 연결 승인, 변경 파일 검토, 외부 발송처럼 사람이 정할 일을 모읍니다. |
| **사용량** | `한도`, `토큰`, `비용`을 프로바이더별이나 계정별로 보여 줍니다. 한도는 남은 양과 초기화 시각으로 적습니다. |
| **설정** | 계정, 모델, 권한, 작업 흐름, 예약, 코드 리뷰, 연결, 봇, 기기를 한 창에서 바꿉니다. |
| **모바일** | 아래 탭은 `대화`, `확인`, `프로젝트` 세 개입니다. 봇, 사용량, 설정은 왼쪽 메뉴에서 엽니다. |

### 세부 기능

| 영역 | 동작과 범위 |
|---|---|
| **설치형 구독 CLI 4종** | Claude, Codex, Antigravity, Grok Build를 계정별로 연결합니다. |
| **미지원 모델 자동 폴백 · `@봇`/`다시 하기` 맥락 보존** | 구버전·미지원 모델(예: Codex 미지원 모델)을 사전 검증해 자동 폴백하고 `unsupported_model` 응답 시 1회 무부작용 복구를 실행합니다. `@봇 멘션`·`다시 하기` 실행 시 입력창 선택 모델과 PNG/파일 첨부 원형을 그대로 보존하며, 실패·`@봇` 턴 이후 모델을 전환해도 직전 대화·첨부 맥락을 이어받습니다. |
| **응답 말투와 공통 지침** | 응답 말투는 `쉬운 설명 · 간결체`(기본값), `실용 · 핵심형`, `친근 · 협업형`, `직접 입력`, `사용 안 함` 가운데 고릅니다. `INSTRUCTIONS.md`는 비어 있는 상태로 시작합니다. 여기에 적은 지침은 응답 말투와 함께 Claude, Codex, Antigravity에 적용됩니다. |
| **프로젝트 규칙과 번들 스킬** | 프로젝트의 `.agent-flow/INSTRUCTIONS.md`에 실패 조건과 기대 동작을 짧게 적습니다. 예를 들어 “전송 함수가 실패를 반환하거나 예외를 던지면 완료 기록을 남기지 않는다”라고 적습니다. Nara 세션에서 일반 원칙 8개와 점검 10개가 필요하면 메시지 맨 앞에 `/skill:coding-and-review-principles`를 쓰거나 `startMeta.pinnedSkills`에 `coding-and-review-principles`를 지정합니다. 서버는 요청 문장으로 선택형 스킬을 자동 주입하지 않으며(`ADR-0031` §5), 직접 지정한 스킬만 전달합니다. `database-design` 같은 선택형 스킬은 허용된 목록이 연결된 세션에서 작업자가 필요할 때 0개 이상을 골라 본문을 요청합니다. 로컬과 나라에서 개발할 때 같은 안내를 선택하면 같은 기준을 따릅니다. |
| **`운영 점검` (봇·스킬 관리)** | `봇·스킬 상태`, `문제 재현`, `스킬 자동 개선` 3개 탭으로 봇 실행 상태, 장애 재현 절차, 스킬 개선 이력을 한 화면에서 점검합니다. macOS GPUI, Android, iOS에 동일한 한국어 용어를 적용했습니다. |
| **대화 압축과 할 일** | `할 일`은 대화마다 SQLite(`session_work_items`)에 저장합니다. 대화를 압축한 뒤에도 끝나지 않은 일과 원래 조건을 되살립니다. Claude, Codex, Antigravity 대화에는 전용 MCP(`afdesk_work_items`)를 연결합니다. 완료 확정(`verified_done`)은 검증 근거(`evidence_ref`)와 사용자 경로에서만 허용합니다. |
| **봇과 그룹 대화** | 봇은 `템플릿`, `직접 작성`, `내 봇 복제`, `가져오기`로 만듭니다. 봇마다 역할, 지시문, 기본 모델, 승인 수준을 정합니다. 그룹 대화는 `이어달리기`(순서대로 이어받기), `현황 모으기`(차례대로 보고), `조정`(조정자가 나누기) 가운데 고릅니다. |
| **글쓰기** | 봇 갤러리에서 글쓰기를 찾아 추가하세요. 메모를 보내 생각을 정리하거나 원고를 붙여 넣고 “처음 읽고 막히는 곳만 짚어 줘”라고 요청할 수 있습니다. 퇴고할 때는 말투를 살린 수정안과 원문을 비교합니다. |
| **빠른 봇 프리셋 20종과 지시문 동기화** | `딥 드릴`, `코딩`, `UI 디자인`, `QA 검증`, `시장조사`, `회귀 테스트 수호`, `코드 단순화 감사`, `기획·의사결정 검증` 등 20종 빠른 프리셋을 제공하며, 기존 봇 지시문을 최신 템플릿에 맞춰 동기화할 수 있습니다. |
| **`딥 드릴`** | Mac과 휴대폰 앱의 봇·그룹 대화 입력창에서 켜고 끕니다. 질문을 먼저 다듬고 그다음에 실행하므로 모델을 두 번 씁니다. 스케줄·감시 전용 봇은 그룹 대화에 초대할 수 없습니다. |
| **작업 흐름(DAG) 편집기** | `기본 개발 흐름`, `버그 수정`, `리팩터링`, `조사 보고서`, `문서 작성`, `병렬 작업`, `복합 오케스트레이션` 등 내장 흐름을 단계 그래프와 YAML 원문으로 편집하고, 단계마다 다른 AI 제공자와 모델을 지정합니다. |
| **예약** | 문장으로 일정을 적으면 칸을 채웁니다. 새 일정은 일시정지 상태로 등록되고, 다음 3회 실행 시각을 미리 보여 줍니다. |
| **로컬·모바일 QA와 기기 제어** | PR을 만들기 전에도 로컬 웹 브라우저, Android 에뮬레이터, iOS 시뮬레이터에서 기기 상태 확인, 부팅·종료 보호, 화면 캡처를 실행합니다. iOS 시뮬레이터의 터치와 글 입력은 Mac에 `idb` 또는 `axe`가 있을 때 됩니다. |
| **다중 계정과 자동 전환** | 프로바이더마다 여러 계정을 등록하고 남은 한도를 비교합니다. 한도에 닿았을 때의 자동 전환은 처음에 꺼져 있습니다. 켜면 같은 프로바이더의 내 계정끼리만 바꿉니다. 휴대폰에서 시작한 작업은 자동으로 전환하지 않습니다. 인증이 만료된 계정은 설정에서 다시 로그인합니다. |
| **외부 채널과 Tailscale 모바일 연결** | Slack, Telegram, Discord, WhatsApp, Gmail, IMAP/SMTP를 외부 포트 개방 없이 연결하고 읽기·초안과 실제 발송 승인을 분리합니다. 모바일 동반 앱은 Tailscale Serve(`https://*.ts.net`)와 1회용 QR 코드로 페어링합니다. |

### 그룹 대화 시작 틀 9종

Mac 앱에서 그룹 대화를 만들 때 고릅니다. 참여 봇이 정해진 틀은 없는 봇을 함께 만듭니다.

| 시작 틀 | 진행 방식 | 참여 봇 |
|---|---|---|
| **신사업·기능 검증 파이프라인** | 이어달리기 | 시장조사 봇 → 레드팀 검증 봇 → UI 디자인 봇 |
| **아이디어 → PRD → 구현 리뷰 파이프라인** | 이어달리기 | 스펙 초안 봇 → 아키텍처·보안 비평 봇 → 구현·태스크 분해 봇 |
| **UI/UX 시안 교차 고도화 루프** | 이어달리기 | UI 디자인 봇 ↔ 사용성·접근성 비평 봇 |
| **아이템 발굴 → PRD → 심플 앱/웹 빌드** | 이어달리기 | 아이템 발굴 봇 → 심플 MVP 기획 봇 → 심플 앱/웹 빌더 봇 → QA·출시 검증 봇 |
| **버그 조사 → 코딩 → 릴리스** | 이어달리기 | 직접 고름 |
| **모바일 QA · 수정 연계** | 이어달리기 | 직접 고름 |
| **고객 피드백 → 우선순위 → 릴리스 기획 회의** | 현황 모으기 | 피드백 요약 봇, 지원·버그 분류 봇, 제품 전략(PM) 봇 |
| **런칭 전 최종 점검실 (Go / No-Go)** | 현황 모으기 | QA 검증 봇, 보안·운영 리스크 봇, 출시 판정(PM) 봇 |
| **주간 리뷰** | 현황 모으기 | 직접 고름 |

## 저장소 구성과 기술 스택

| 경로 | 역할 | 공식 스택 |
|---|---|---|
| `server-rs/` | 로컬 백엔드(`af-desk-server`), SQLite 저장소(`af-desk-db`), 린트·평가 도구(`af-desk-tools`, `af-adr-lint`, `af-arch-lint`) | Rust (edition 2024) |
| `experiments/desk-gpui/` | macOS 네이티브 데스크톱 클라이언트(`desk-gpui`)와 `.app`/DMG 번들 스크립트 | Rust GPUI (Metal + CoreText) |
| `app/apps/web/` | 로컬 웹 클라이언트 UI | TypeScript, React, TanStack Query, Zod |
| `mobile/android/` | Android 네이티브 동반 앱 | Kotlin, Jetpack Compose |
| `mobile/ios/` | iOS 네이티브 동반 앱 | Swift, SwiftUI |
| `native/computer-use-macos/` | macOS 컴퓨터 사용 도구(`AgentFlowComputerUse`). GPUI `.app` 번들에 들어간다 | Swift |
| `docs/design/nara/` | 네 앱이 따르는 화면 시안, 공통 부품 규칙, 시안 검사 | HTML, JavaScript |
| `docs/adr/` | 아키텍처 결정 기록 (`ADR-0001`~`ADR-0044`, 색인 `docs/adr/README.md`) | Markdown |
| `skills/` | 번들 스킬 패키지와 버전 잠금 파일(`skills.lock.json`) | Markdown, JSON |

## 브랜치와 기여 규칙

작업 브랜치는 목적에 따라 다음 형식으로 만듭니다.

| 접두사 | 용도 | 예시 |
|---|---|---|
| `feat/<topic>` | 기능 추가 | `feat/room-deep-drill-toggle` |
| `fix/<topic>` | 버그·회귀 수정 | `fix/qa-device-shutdown-guard` |
| `docs/<topic>` | 문서·가이드 정리 | `docs/v0.7.14-korean-readme` |
| `release/v<x.y.z>` | 버전 올림과 릴리스 패키징 | `release/v0.7.14` |

- 커밋 전에 변경분을 스테이징하고 `sh tools/lint-diff.sh --staged`를 실행해 ADR·아키텍처 규칙과 주석 린트를 통과시킵니다.
- 작업 범위, 금지 규칙, 리뷰 라운드 상한(최대 3라운드)은 [`AGENTS.md`](./AGENTS.md)와 [`REVIEW.md`](./REVIEW.md)를 따릅니다.

## 다운로드와 무결성 확인

최신 macOS Apple Silicon DMG와 체크섬 파일은 공개 배포 저장소에서 내려받습니다.

- 배포 페이지: [chonamdoo/agentflow (`v0.7.14`)](https://github.com/chonamdoo/agentflow/releases/tag/v0.7.14)

내려받은 파일의 SHA-256 해시를 검증하려면 아래 명령을 실행합니다.

```sh
shasum -a 256 -c AgentFlow-0.7.14-apple-silicon.dmg.sha256
```

`.sha256` 파일 없이 해시값을 직접 비교할 때는 다음 명령을 사용합니다.

```sh
shasum -a 256 AgentFlow-0.7.14-apple-silicon.dmg
# e674da993c0bca46c1feb5137612c98d9304711a978d16f7e4a2e42c12340615  AgentFlow-0.7.14-apple-silicon.dmg
```

업데이트할 때는 새 DMG의 `AgentFlow.app`으로 `응용 프로그램` 폴더의 앱을 덮어쓰면 됩니다. 로컬 데이터와 설정(`~/.agentflow-desk`)은 그대로 유지됩니다.

## 문서와 라이선스

- 개발·기여 규칙: [`AGENTS.md`](./AGENTS.md), [`REVIEW.md`](./REVIEW.md)
- 화면 시안: [`docs/design/nara/README.md`](./docs/design/nara/README.md), [`PARTS.md`](./docs/design/nara/PARTS.md)
- 핵심 정책 문서: [`docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md`](./docs/adr/0019-platform-stack-rust-gpui-web-native-mobile-zero-python.md), [`docs/adr/0021-bot-and-room-deep-drill-policy.md`](./docs/adr/0021-bot-and-room-deep-drill-policy.md), [`docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md`](./docs/adr/0022-context-compaction-multisession-and-efficiency-gates.md), [`docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md`](./docs/adr/0023-large-codebase-context-scoping-and-harness-boundaries.md)
- 서드파티 고지: [`THIRD_PARTY_NOTICES.md`](./THIRD_PARTY_NOTICES.md)
- 라이선스: **MIT** 또는 **Apache-2.0** 듀얼 라이선스
