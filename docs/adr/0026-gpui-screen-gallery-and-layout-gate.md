# ADR-0026: GPUI 화면 갤러리와 레이아웃 게이트

- **상태**: 채택 (Accepted)
- **날짜**: 2026-12-05
- **적용 범위**: `experiments/desk-gpui/crates/desk-gpui`(cargo feature `gallery`, `src/gallery/`), `tools/gallery-gate.sh`, `tools/gallery/`
- **관련 ADR**: [`ADR-0001`](0001-coding-and-design-principles.md), [`ADR-0002`](0002-deletable-harness-working-bots-and-rust-core.md), [`ADR-0008`](0008-design-system-ssot-and-shared-components.md), [`ADR-0023`](0023-large-codebase-context-scoping-and-harness-boundaries.md)
- **설계 근거**: `design/SPEC/notes/gpui-screen-gallery-and-layout-gate.md` §2(갤러리), §6(게이트 위치), §7(단계·분류·Unship), §10(S0 결과), §11(결정 기록)

**결정 한 줄:** 데스크톱 화면을 "화면 × 상태" 표 하나(등록부)에 올리고, 등록된 모든 조합을 창 크기 5종 × 다크·라이트로 화면 밖 숨긴 창에서 그린다. 이 장치는 삭제 가능한 하네스(Class B)이며 제품 빌드에는 한 줄도 들어가지 않는다.

---

## 1. 배경

레이아웃 시험 16개는 화면마다 손으로 쓴 측정과 assert로 돈다. 새 화면이나 상태를 더하면서 측정을 빠뜨리면 그 화면은 아무도 재지 않는다. 최근 14일 `experiments/desk-gpui` 커밋 265건 중 95건이 `fix`였고, 제목에 레이아웃 낱말이 든 것만 22건이다(설계 §0.1 M1).

## 2. 결정

### 2.1 위치와 경계

- 갤러리는 크레이트 안의 cargo feature `gallery`로 둔다. 코드는 `src/gallery/`에만 있다. 제품 코드에 닿는 곳은 `main.rs`의 `#[cfg(feature = "gallery")]` 모듈 선언 한 줄과 CLI 분기 한 곳뿐이다. 분기는 첫 인자가 `--gallery`일 때만 갤러리로 넘어가고, 나머지 경우에는 제품 인자 해석을 그대로 탄다.
- 크레이트 안에 두므로 `main.rs`의 비공개 열거형(`CenterMode`, `ProjectTab`)과 `SettingsTab`을 와일드카드 없는 `match`로 받는다. 새 모드나 탭을 더하고 등록부를 고치지 않으면 `--features gallery` 빌드가 깨진다.
- 갤러리는 코어 상태 기계와 원장 경로를 읽지도 쓰지도 않는다. 픽스처는 서버·파일·프로세스 없이 패널 상태를 직접 채운다. 게이트의 판정은 증거일 뿐이고 완료(`run.done`)를 정하지 않는다.

### 2.2 등록부와 실행

- 항목 키는 `<screen>/<state>@<w>x<h>/<theme>`이다. 예: `thread.composer/send-failed@900x640/dark`.
- 상태 분류 `StateClass`는 `Empty`, `Typical`, `Dense`, `LongText`, `Blocked`, `Busy`의 닫힌 집합이다. 모든 화면은 `Typical` 항목이 있어야 하고, 그 밖에 화면마다 `required_classes`가 돌려주는 분류도 있어야 한다. 빠진 분류나 같은 `<screen>/<state>`를 두 번 등록한 항목이 있으면 게이트가 실패한다.
- 화면 목록(`ScreenId::ALL`)과 내비게이션 목록(`CENTER_MODES` 등)은 손으로 적지 않는다. 화면별 `match`와 같은 매크로 표에서 만든다. 그래서 `match`에 변형을 더하면 목록에도 들어간다.
- 창 크기 기본값은 `900×640`, `1024×700`, `1120×720`, `1280×800`, `1440×900`(`docs/qa/regression-scenarios.md`), 테마 기본값은 다크·라이트 둘이다. 기본값보다 줄인 항목 수는 출력의 `reduced`로 센다.
- 실행은 패널 단계다. 패널을 만들어 상태를 넣고 정해진 크기(본문 영역은 창 너비에서 사이드바 260px을 뺀 폭, 모달은 창 전체에 덮개를 깐 자리) 안에 `prepaint_as_root`로 두 번 배치한다. 창은 원점 `(-20000,-20000)`에 `show: false`, `focus: false`로 연다. 커서가 닿지 않아 호버가 생기지 않고 포커스를 빼앗지 않는다(설계 §10.1 P3, §10.9).
- 창은 크기마다 하나씩 그 크기로 새로 연다. gpui 0.2.2 macOS의 `Window::resize`는 크기 변경을 나중에 처리하므로(`platform/mac/window.rs`의 `resize`), 한 창에서 크기를 바꿔 가며 재면 앞 크기로 잰다. 항목마다 창의 실제 크기가 요청한 크기와 0.5px 안에서 같은지 보고, 다르면 `viewport-mismatch`로 실패한다.
- G1에서 항목마다 보는 것은 배치가 끝난 측정 대상(본문 패널, 모달은 카드 자체)의 크기가 0이 아닌지다. 패닉, 측정 대상 없음, 0 크기, 선택된 항목 0개는 모두 실패다. 요소 트리 규칙(L01~L14)은 G2부터 붙인다.

### 2.3 등록 누락을 막는 층

| 층 | 방법 | 명령 |
|---|---|---|
| 타입 | `CenterMode`, `ProjectTab`, `SettingsTab`, `ScreenId`를 와일드카드 없는 `match`로 받는다. 아직 등록하지 않은 모드는 빈 목록으로 명시하고 실행 때 `pending`으로 센다 | `cargo build --features gallery` |
| 정적(게이트) | 그리는 코드(`fn render`, `Render for`, `RenderOnce for`, `div()`. 줄바꿈은 무시하고 찾는다)가 있는 `src/` 파일은 어떤 항목의 `sources`에 오르거나 `src/gallery/unregistered-sources.txt`(대기 목록)에 있어야 한다. 등록된 파일이 대기 목록에 남아 있거나, 대기 목록의 파일에 그리는 코드가 없거나, 한 파일이 두 번 적혀 있어도 실패한다 | `desk-gpui --gallery static`(`tools/gallery-gate.sh`가 부른다) |
| 정적(모든 PR) | `af-adr-lint`의 `gallery-pending-shrink-only`가 대기 목록에 더한 줄을 막는다. 줄을 지우는 것만 된다. 목록을 지우거나, 이름을 바꾸거나, 바이너리 diff로 바꾸는 것도 막는다. 새로 만드는 것은 같은 diff가 `src/gallery/registry.rs`를 새로 만들 때, 곧 기준 커밋에 갤러리가 없을 때만 49줄까지 받는다. 그래서 갤러리가 main에 들어간 뒤에는 지웠다가 다시 만드는 길이 없다 | `sh tools/lint-diff.sh --staged`, CI 2단계(`--base origin/main`) |
| 실행 | 그린 트리의 요소 id와 소스의 `.id(...)` 집합 대조 | G4 |

- 지금 강제되는 것은 두 가지다. 대기 목록은 커지지 않는다(모든 PR). 그리는 파일을 새로 만들고 등록하지 않으면 게이트에서 걸린다(macOS 수동 실행).
- 새 그리는 파일의 미등록 검사는 아직 ubuntu CI에서 돌지 않는다. 그 검사는 등록부(`sources`)를 읽으려고 desk-gpui를 gpui와 함께 빌드해야 하기 때문이다. ubuntu CI 배선은 G6으로 넘긴다. `af-adr-lint` 안에서 등록부를 읽게 하려면 저장소 경로를 규칙에 넘기도록 `lib.rs`를 고쳐야 하는데, 같은 파일을 T0-b가 고치고 있어 이번에는 하지 않았다.

### 2.4 요소 트리 수집 (G2)

- 트리는 gpui 관측 패치(`tools/gallery/gpui-observe.patch`)로 모은다(설계 §11 결정 1, 안 D).
- 패치는 제품 매니페스트에 걸지 않는다. 같은 판 번호의 경로 패치를 제품 매니페스트에 걸면 `Cargo.lock`의 `gpui` 항목이 바뀌고 `--locked`가 거부한다(설계 §10.3). G2는 게이트가 `experiments/desk-gpui`를 빌드 디렉터리 아래로 복사해 그 사본에만 패치를 거는 방식(D1-b)으로 간다. 별도 매니페스트(D1-a)는 비공개 열거형에 닿지 못해 §2.3의 타입 층이 약해지므로 고르지 않는다.
- G1의 게이트는 패치 없이 제품 매니페스트에 feature만 켜서 빌드한다. feature에 선택 의존성이 없어 잠금 파일이 바뀌지 않고, 게이트는 실행 전후 `Cargo.lock`의 sha256이 같은지 확인한다.

### 2.5 게이트

- 로컬 명령: `sh tools/gallery-gate.sh [--only '<pattern>'] [--viewport <W>x<H>] [--theme dark|light]`. 정적 층과 실행을 차례로 돌리고 항목 수, 빌드·실행 시간, 잠금 파일 변화 여부를 한 줄로 낸다.
- macOS가 아니거나, 숨긴 창이 열리지 않거나, 검사가 결과 줄(`gallery check: items=…`) 없이 끝나면 `unavailable`로 코드 3을 낸다. macOS에서는 앱이 끝나면 프로세스가 코드 0으로 바로 끝나므로, 결과 줄이 없는 것을 게이트가 따로 본다. 실행하지 않은 것은 통과가 아니다.
- G1 실측(2026-12-05, macOS 27.2.1, 배율 2, 디버그 빌드): 화면 5개, 항목 13개, 조합 130개를 그리는 데 약 1.1초, 프로세스 전체 약 1.2초. 설계 §0.1 M6의 목표(전체 규칙 3분)보다 짧다. 규칙이 붙는 G2 이후 다시 잰다.
- 렌더가 필요한 게이트는 커밋 훅에 넣지 않는다. CI 배선(macOS 작업)은 G6에서 정한다.

### 2.6 G1에 오른 화면

| 화면 | 상태 | `sources` |
|---|---|---|
| `bots.chat` | `typical`, `empty`, `dense`(30건), `long-text-ko` | `bots_pane.rs` |
| `thread.composer` | `typical`, `send-failed`(복구 패널), `earlier-draft`(이전 초안 칩) | `thread_pane.rs`, `send_recovery.rs` |
| `project.header` | `chat`, `long-branch`, `no-project` | `project_header_bar.rs` |
| `settings.general` | `typical` | `settings_pane.rs` |
| `modal.add-bot` | `picker`, `picker-dense`(24개) | `add_bot_modal/mod.rs`, `ui_components.rs` |

- `Busy` 분류의 항목은 G1에 없다. 스레드 컴포저의 `sending` 상태는 전송 중 타이머가 지금 시각을 찍고 1초마다 다시 그려 결과가 실행마다 달라질 수 있어 뺐고, 시계를 고정하는 G2에서 다시 올린다.

## 3. 부류 (ADR-0002 §2.3)

| 대상 | 부류 | 삭제 조건 (Unship Trigger) |
|---|---|---|
| `src/gallery/`(등록부, 픽스처, 실행기, 정적 층), feature `gallery`, `main.rs`의 모듈 선언과 CLI 분기, `tools/gallery-gate.sh`, `tools/gallery/`의 관측 패치·적용 스크립트·스파이크, `af-adr-lint`의 `rules/gallery_pending.rs` | B (삭제 가능) | 아래 §4. 갤러리를 지우면 `gallery_pending.rs`와 `rules.rs`의 호출 한 줄도 함께 지운다 |
| `src/gallery/unregistered-sources.txt` | 임시 | 모든 그리는 파일이 등록되면 비우고 지운다(G4) |

삭제 시험: `src/gallery/`, feature 줄, `main.rs`의 `cfg(feature = "gallery")` 두 곳, `tools/gallery/`의 패치 파일을 지운 사본에서 `cargo build --locked`가 통과해야 한다. G1 PR에서 실행했다.

## 4. 삭제 조건

- gpui가 실제 글자 측정이 되는 트리 조회와 이미지 렌더를 공개 API로 내면 관측 패치를 지운다. 등록부와 규칙은 남긴다.
- 프로바이더 CLI나 모델이 렌더 결과를 스스로 확인해 갤러리의 변이 픽스처를 게이트 없이 같은 비율로 잡는 것이 측정되면 픽셀 비교와 승인 시트부터 걷어 낸다.
- 8주 연속으로 게이트가 잡은 위반이 0건이고 main에서 발견된 레이아웃 결함도 0건이면 창 크기·테마 조합을 줄이는 것을 검토한다.
- `ADR-0023`의 정기 점검(메이저 모델·CLI 출시 때, 또는 3~6개월마다)에 이 항목을 넣는다.

## 5. 남은 일

- G2: 관측 패치로 트리 수집(D1-b), 노드 모델, L01~L03과 selftest.
- G3~G7: 기준 커밋 대조, 나머지 화면 등록과 창 단계, 픽셀 비교, macOS CI, 겹치는 손 assert 삭제(설계 §7.1).
- G6: 새 그리는 파일의 미등록 검사(`--gallery static`)를 ubuntu CI에 붙인다(§2.3).
