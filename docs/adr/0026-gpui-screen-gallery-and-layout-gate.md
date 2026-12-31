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
- G2부터는 두 번째 배치에서 요소 트리를 모으고 L01~L03을 건다. 트리가 비면 `tree-empty`, 노드가 항목의 하한(`min_nodes`, 없으면 `Typical` 20개·그 밖 1개)보다 적으면 `tree-sparse`로 실패한다. `min_nodes`는 `Typical` 10개·그 밖 1개 미만으로 내릴 수 없으며, 하한 미만 값은 등록부 검사(`class-gap`)로 실패하고 실행기 하한(`node_floor`)도 그 아래로 내려가지 않는다. 항목이 `expect`로 적은 글자가 트리의 어떤 글자 노드에도 없으면 `fixture-expect`로 실패한다. L01~L03은 관측 모드라 위반 수만 세고 게이트를 실패시키지 않는다.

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
- 게이트는 `rsync`로 `target/`을 뺀 사본을 `$CARGO_TARGET_DIR/gallery-copy`에 만들고, 사본을 `--config 'patch.crates-io.gpui.path=…'`와 feature `gallery-observe`로 빌드한다. 빌드 뒤 사본의 잠금 파일이 제품 잠금 파일과 `gpui` 0.2.2 항목의 `source`, `checksum` 두 줄만 다른지(지워진 줄이 그 항목 안에 있는지까지) 보고, 그 밖의 차이가 있거나 제품 `Cargo.lock`의 sha256이 바뀌면 실패한다.
- 관측 코드는 feature `gallery-observe`(`gallery`를 켠다) 뒤의 `src/gallery/tree.rs` 한 곳에서만 패치 API를 부른다. 패치 없는 빌드(`--features gallery`)도 컴파일되고 규칙의 단위 시험이 돌지만, `--gallery check`와 `--gallery selftest`는 트리를 못 모으므로 `unavailable`로 코드 3을 낸다. 제품 매니페스트에서 `gallery-observe`를 켜면 패치가 없어 컴파일되지 않는다.
- 패치는 S0의 트리 관측에 다섯 가지를 더했다: 요소가 직접 건 클립(`Window::with_content_mask`의 마스크), 클릭·마우스 리스너 유무(`interactive`), 단색 배경색, 글자색, 모양을 잡은 글자 줄의 너비·높이(`WrappedLine::size`). 배치 계산을 바꾸는 줄은 없다.
- 노드 모델은 설계 §3.2를 따른다. 여기에 요소가 직접 건 클립 `mask`를 더했다. L01이 창 경계에서 잘린 부분을 "보이지 않음"으로 잘못 세지 않도록, 조상 클립을 창 마스크 없이 다시 계산하는 데 쓴다. gpui의 `List`는 스타일 없이 세로로 스크롤하므로 세로 스크롤 컨테이너로 본다.
- 같은 커밋을 두 번 돌린 트리 JSON이 바이트 단위로 같아야 한다. 게이트는 앞선 실행의 JSON과 로그를 지운 뒤 검사를 두 번 돌려 두 JSON의 sha256을 출력하고, 다르거나 한쪽이 없으면 `tree-nondeterministic`으로 실패한다. 두 번째 실행도 첫 번째와 같이 결과 줄, 코드 3, `FAIL` 줄을 본다.

#### 규칙 L01~L03 (관측 모드)

| # | 판정 | 예외·세는 법 |
|---|---|---|
| L01 `window-overflow` | 크기 있는 노드의 보이는 부분(조상 클립과의 교집합)이 본문 자리(창 너비 − 사이드바 × 창 높이)를 0.5px 넘게 벗어난다. 모달 카드는 그 자리에서 `space::S6U`만큼 들인 상자를 벗어나면 위반이다 | 부모가 이미 벗어났으면 자식은 세지 않는다 |
| L02 `text-crush` | 공백을 뺀 2자 이상의 글자 노드가 너비 28px 미만이면서 높이 44px 초과 | 없음 |
| L03 `text-clipped` | 글자가 그려지는 범위(배치 상자와, 상자 원점에서 잰 모양 잡은 줄 크기 중 큰 쪽)가 조상 클립과 본문 자리의 교집합을 0.5px 넘게 벗어난다. 배치 상자가 부모 폭에 눌려 줄어도 실제 글자 폭으로 잰다 | 그 축으로 스크롤하는 조상이 있으면 그 조상과 그 위의 클립은 보지 않는다(위반 JSON의 그 축 `allowed`는 `null`). 말줄임으로 줄어든 글자. 가운데·오른쪽 정렬로 원점이 옮겨지는 경우는 아직 계산하지 않는다 |

- `--gallery selftest`는 규칙마다 나쁜 픽스처와 좋은 픽스처 한 쌍(`src/gallery/selftest.rs`의 `PLANTED`)을 900×640 다크로 그린다. 나쁜 쪽에서 그 규칙만 걸리고 좋은 쪽에서 0건이어야 통과다. 규칙 목록(`RULES`)과 픽스처가 1:1이 아니면 실패한다. 게이트가 매번 돌린다.
- 규칙을 강제로 바꾸는 시점은 G4다(설계 §7.1).

### 2.5 게이트

- 로컬 명령: `sh tools/gallery-gate.sh [--base <ref>] [--only '<pattern>'] [--viewport <W>x<H>] [--theme dark|light]`. 정적 층, selftest, 검사 두 번, 기준 커밋 좌표 비교와 시트 v1 생성을 차례로 돌리고 항목 수, L01~L03 위반 수, 두 트리 JSON의 sha256, 기준 캐시 적중 여부, 판정(`pass`/`needs-approval`/`fail`)과 `sheet_digest`, 빌드·실행 시간, 잠금 파일 변화 여부를 낸다.
- macOS가 아니거나, 숨긴 창이 열리지 않거나, 검사가 결과 줄(`gallery check: items=…`) 없이 끝나면 `unavailable`로 코드 3을 낸다. macOS에서는 앱이 끝나면 프로세스가 코드 0으로 바로 끝나므로, 결과 줄이 없는 것을 게이트가 따로 본다. 실행하지 않은 것은 통과가 아니다.
- G1 실측(2026-12-05, macOS 27.2.1, 배율 2, 디버그 빌드): 화면 5개, 항목 13개, 조합 130개를 그리는 데 약 1.1초, 프로세스 전체 약 1.2초. 설계 §0.1 M6의 목표(전체 규칙 3분)보다 짧다. 규칙이 붙는 G2 이후 다시 잰다.
- G2 실측(같은 기계): 화면 6개, 항목 15개, 조합 150개, 노드 18,900개. 트리 수집과 L01~L03을 합쳐 그리는 데 약 1.7초, 프로세스 전체 약 1.9초. 트리 JSON은 약 6.7MB다. 사본의 첫 빌드는 62초 걸렸다.
- G2에서 센 위반은 L01 0건, L02 0건, L03 10건이다. L03은 전부 `project.header/long-branch`의 브랜치 배지(`project_header_bar.rs:218`, `max_w`·`overflow_hidden`·`whitespace_nowrap`, 말줄임 없음)에서 나왔고, 긴 브랜치 이름이 배지 안에서 240px 잘린다. `settings.general`은 실제 앱(`main.rs`의 `render_settings_body`)과 같은 `render_block_scroll_viewport("settings-body-scroll", …)` 틀 안에 그린다.
- 렌더가 필요한 게이트는 커밋 훅에 넣지 않는다. CI 배선(macOS 작업)은 G6에서 정한다.

### 2.6 G1에 오른 화면

| 화면 | 상태 | `sources` |
|---|---|---|
| `bots.chat` | `typical`, `empty`, `dense`(30건), `long-text-ko` | `bots_pane.rs` |
| `thread.composer` | `typical`, `send-failed`(복구 패널), `earlier-draft`(이전 초안 칩) | `thread_pane.rs`, `send_recovery.rs` |
| `thread.working-card`(G2) | `done`, `sending`(`Busy`) | `working_card.rs`, `thread_pane.rs` |
| `project.header` | `chat`, `long-branch`, `no-project` | `project_header_bar.rs` |
| `settings.general` | `typical` | `settings_pane.rs` |
| `modal.add-bot` | `picker`, `picker-dense`(24개) | `add_bot_modal/mod.rs`, `ui_components.rs` |

- G2의 `Busy`는 `thread.working-card/sending`이다. 제품 코드를 고치지 않고, 픽스처가 `build_thread_working_card_data`에 시작 시각과 그로부터 12,000ms 뒤의 `now`를 넘겨 카드 자료를 만든 뒤 `render_working_card`로 카드만 그린다. 항목의 `expect`가 `format_elapsed_ko(12_000, false)`(`12초`)를 요구하므로, `now`를 실제 시각으로 바꾸면 `fixture-expect`로 실패한다.
- 패널 안의 `Busy`(컴포저 위 카드 배치)는 뒤의 `thread_pane.rs` 포맷 커밋과 함께 다시 올린다.

### 2.7 좌표 비교, 기준 캐시, 시트 v1 (G3)

- 기준 커밋 대조: 기본 기준은 `origin/main`과의 `merge-base`(`origin/main`이 없으면 `main`, 그것도 없으면 `HEAD`)이며 `--base <ref>`로 바꿀 수 있다. 기준 커밋에 `experiments/desk-gpui` 트리나 `tools/gallery/gpui-observe.patch`가 없으면 실패한다.
- 캐시: 기준 커밋도 현재 화면과 같은 `--only`, `--viewport`, `--theme`로 검사한다. 필터 없는 전체 검사와 선별 검사는 캐시를 공유하지 않는다. 새 화면만 고른 경우 기준 검사에서 `FAIL no-items`가 발생하고 같은 필터의 기준 목록도 0건일 때만 `--empty-base-list`로 추가 항목을 비교한다. 이 목록은 캐시에 넣지 않는다. 빈 트리 파일, 현재 화면 0건, 렌더링 오류는 계속 실패로 처리한다. 트리 JSON은 세 필터, 스키마 식별자, `experiments/desk-gpui`·`server-rs/crates/af-protocol`·`server-rs/crates/af-policy` 트리 해시, macOS 판, 배율, `gpui-observe.patch`와 `apply-gpui-observe.sh` 블롭 해시를 묶어 `${CACHE_SCHEMA_SALT}-<sha256>` 고정 길이 파일 이름으로 `$GALLERY_CACHE_DIR`, `$CARGO_TARGET_DIR/gallery-cache/`, 사용자 캐시 폴더 순으로 찾는다. 기준 입력이 작업 폴더와 같고 정적 검사, 자가 검사, 사본 잠금 파일 검증과 두 번의 화면 검사가 모두 통과해 같은 트리가 나오면 그 JSON을 재사용한다. 서로 다르고 캐시가 비면 기준 커밋을 `git archive`로 임시 디렉터리에 풀어 빌드·실행한 뒤 원자적으로 저장하며 제품 작업 트리와 `Cargo.lock`을 건드리지 않는다. 작업 트리에 미커밋 변경이 있으면 기준과 같은 커밋이라도 작업 트리의 결과를 기준 캐시로 재사용하지 않고 깨끗한 기준 커밋을 꺼내 비교한다.
- 좌표 비교(`src/gallery/coords.rs`, `--gallery diff`): 노드는 정규화한 `id` 경로(gpui 실행 순번 `view-<숫자>`는 `view`로 통일), 소스 위치, 노드 종류, 형제 순번 경로로 짝짓는다. 정확한 `파일:줄:열` 일치를 먼저 짝짓고, 줄 번호만 밀린 나머지 노드는 같은 파일 경로 기준으로 다시 짝지어 좌표 변화가 없는 리팩터링·치환이 오탐으로 잡히지 않게 한다. 짝지은 노드의 네 변(`left`, `top`, `right`, `bottom`) 중 어느 하나라도 0.5px 넘게 움직이거나 노드가 생기거나 사라지면 그 항목과 화면을 `"바뀜"`으로 표시한다.
- 묶기: 같은 `<screen>/<state>` 항목의 여러 창 크기·테마에서 바뀐 노드 집합이 같으면 한 묶음으로 접는다(예: `"10장에서 같은 변화"`).
- 시트 v1(`src/gallery/sheet.rs`): `experiments/desk-gpui/target/gallery/<head-sha>/sheet/`(또는 `$CARGO_TARGET_DIR/<head-sha>/sheet/`)에 외부 자원 없는 정적 와이어프레임 HTML(`index.html`)과 `sheet.json`을 쓴다. `index.html`은 판정·수치, 규칙 위반, 바뀐 묶음별 3칸 와이어프레임(`기준` | `현재` | `차이 겹침`)과 움직인 노드의 `id`·`파일:줄`·전후 좌표, 바뀌지 않은 항목 수만 차례로 싣는다. 바뀐 묶음이 40개를 넘으면 맨 위에 `"한 번에 승인하기에 크다. PR을 나눈다"` 경고를 띄운다.
- 판정과 다이제스트: `sheet_digest`는 `requested_at`을 뺀 정규화 시트 내용의 SHA-256이라 같은 변경을 다시 돌려도 값이 같고 좌표가 바뀌면 달라진다. G3에서는 L01~L03이 관측 모드이고 승인 기록은 G5에서 붙이므로 `pass`와 `needs-approval`은 코드 0으로 판정과 `sheet_digest`를 출력하고, 강제 위반이나 검사 실패(`fail`)는 코드 1로 끝낸다.

## 3. 부류 (ADR-0002 §2.3)

| 대상 | 부류 | 삭제 조건 (Unship Trigger) |
|---|---|---|
| `src/gallery/`(등록부, 픽스처, 실행기, 정적 층, 트리 모델, 규칙, selftest, 좌표 비교 `coords.rs`, 시트 v1 `sheet.rs`), feature `gallery`와 `gallery-observe`, `main.rs`의 모듈 선언과 CLI 분기, `tools/gallery-gate.sh`, `tools/gallery/`의 관측 패치·적용 스크립트·스파이크, `af-adr-lint`의 `rules/gallery_pending.rs`, `af-desk-tools`의 `tests/gallery_gate.rs` | B (삭제 가능) | 아래 §4. 갤러리를 지우면 `gallery_pending.rs`·`rules.rs`의 호출 한 줄·`tests/gallery_gate.rs`도 함께 지운다 |
| `src/gallery/unregistered-sources.txt` | 임시 | 모든 그리는 파일이 등록되면 비우고 지운다(G4) |

삭제 시험: `src/gallery/`, feature 줄, `main.rs`의 `cfg(feature = "gallery")` 두 곳, `tools/gallery/`의 패치 파일을 지운 사본에서 `cargo build --locked`가 통과해야 한다. G1 PR과 G2 PR에서 실행했다.

## 4. 삭제 조건

- gpui가 실제 글자 측정이 되는 트리 조회와 이미지 렌더를 공개 API로 내면 관측 패치를 지운다. 등록부와 규칙은 남긴다.
- 프로바이더 CLI나 모델이 렌더 결과를 스스로 확인해 갤러리의 변이 픽스처를 게이트 없이 같은 비율로 잡는 것이 측정되면 픽셀 비교와 승인 시트부터 걷어 낸다.
- 8주 연속으로 게이트가 잡은 위반이 0건이고 main에서 발견된 레이아웃 결함도 0건이면 창 크기·테마 조합을 줄이는 것을 검토한다.
- `ADR-0023`의 정기 점검(메이저 모델·CLI 출시 때, 또는 3~6개월마다)에 이 항목을 넣는다.

## 5. 남은 일

- G4~G7: 나머지 화면 등록과 창 단계, 픽셀 비교와 승인 기록, macOS CI, 겹치는 손 assert 삭제(설계 §7.1).
- G6: 새 그리는 파일의 미등록 검사(`--gallery static`)를 ubuntu CI에 붙인다(§2.3).
