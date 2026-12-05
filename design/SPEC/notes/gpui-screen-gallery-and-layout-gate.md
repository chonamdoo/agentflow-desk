<!--
date: 2026-12-05
author: claude-fable-5-2 (설계 전용. 코드, 빌드, git 상태를 바꾸지 않았다. 모델·네트워크 호출 없음)
baseline: agentflow-desk@bf7a25fde (main) + 작업 트리. `theme.rs`, `send_recovery.rs` 등에 다른 세션의 커밋되지 않은 변경이 있어 줄 번호는 작업 트리 기준이다
gpui: crates.io gpui 0.2.2 로컬 소스(`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-0.2.2`, 아래에서 `gpui:`로 줄여 쓴다. `gpui-macros:`는 같은 자리의 `gpui-macros-0.2.2`)
method: 파일 읽기, grep 집계, `git log`/`git diff` 읽기. `cargo` 빌드와 시험은 돌리지 않았다
-->

# GPUI 화면 갤러리, 레이아웃 게이트, 디자인 값 단일 출처

- 표기: 표시가 없는 사실은 이 문서를 쓰며 파일이나 명령 출력으로 직접 확인한 것이다. `[전달]`은 조정자가 측정해 넘겨준 내용으로 내가 다시 확인하지 않은 것, `[추정]`은 간접 근거로 추론한 것, `[미확인]`은 확인하지 못한 것, `[제안]`은 이 문서가 새로 정하는 값이나 이름, `[결정 필요]`는 사용자가 골라야 하는 것이다.
- 범위: Mac 데스크톱 클라이언트 `experiments/desk-gpui/crates/desk-gpui`(아래 "크레이트"). 가짜 프로바이더·무작위 사용자 조작 시험, `docs/qa/desk-feature-map.md` 기반 조합 시나리오 생성, 자기 개선 평가는 다루지 않고 §9에 맞물릴 인터페이스만 적는다.

## 0. 결론

1. **화면 × 상태를 한 표에 등록하고(갤러리), 등록된 모든 조합을 5개 창 크기 × 다크/라이트로 그려서, 요소 트리 전체에 같은 규칙 14개를 한 번에 건다.** 화면마다 손으로 쓰는 프로브와 assert는 없앤다.
2. **요소 트리는 gpui에 관측 전용 패치를 얹어 모은다.** 패치는 갤러리 빌드에만 적용하고 제품 빌드는 crates.io 원본을 그대로 쓴다. 0단계 스파이크가 실패하면 크레이트 안의 프로브 래퍼로 물러선다(§3.1).
3. **디자인 값(여백, 크기, 글자, 모서리, 색)은 `theme.rs`와 새 `design_tokens.rs` 두 파일에만 둔다.** 컴포넌트에 숫자·색 리터럴과 gpui 숫자 헬퍼를 쓰면 `af-adr-lint`가 막는다. 새 줄은 첫 슬라이스부터 0건이고, 기존 5,370개는 파일별로 전부 옮긴 뒤 마지막 슬라이스(T3)에서 기준선 파일을 지워 전체 0건을 강제한다(§4).
4. **기준 이미지는 저장소에 두지 않는다.** 같은 기계에서 기준 커밋(main과의 merge-base)과 현재 커밋을 둘 다 그려 견준다. 먼저 좌표 비교(트리 JSON)를 내고, 픽셀 비교는 캡처 스파이크를 통과한 뒤 붙인다(§5).
5. **사람은 "바뀐 화면" 시트 하나만 본다.** 게이트의 판정은 증거일 뿐이고 완료 판정(`run.done`)이나 원장을 건드리지 않는다.

### 0.1 성공 기준

| # | 지표 | 지금 | 목표 `[제안]` | 재는 법 |
|---|---|---|---|---|
| M1 | 최근 14일 `experiments/desk-gpui`를 건드린 커밋 중 `fix` 비율 | 265건 중 95건(36%). 제목에 레이아웃 낱말이 있는 것만 22건(하한) | G4 뒤 14일 창에서 레이아웃 `fix` 5건 이하 | `git log --since="14 days ago" --pretty=%s -- experiments/desk-gpui` |
| M2 | main에 들어간 뒤 발견된 레이아웃 결함(게이트가 놓친 것) | 기록 없음 `[미확인]` | 14일에 2건 이하. 놓친 것은 전부 §3.4의 변이 픽스처로 추가 | 놓친 결함마다 `gallery/selftest`에 사례 1건 |
| M3 | 사람이 시트를 승인하는 데 걸리는 시간 | 시트 없음 | 바뀐 묶음 20개 이하일 때 중앙값 2분 이하 | `sheet.json`의 `requested_at`과 승인 기록의 시각(`REVIEW.md` §3의 시각 필드와 같은 방식) |
| M4 | 심어 둔 결함을 잡는 비율 | 없음 | 규칙마다 변이 픽스처 100% 검출 | `--gallery selftest` |
| M5 | 컴포넌트의 디자인 값 리터럴 | `px(숫자)` 5,370, 여백·간격 숫자 헬퍼 790, 원시 색 11 | 0 (T3 병합 시점부터 CI가 강제) | `af-adr-lint --check-design-tokens` |
| M6 | 실행 시간 | 미측정 `[미확인]` | 바뀐 화면만 60초, 전체 규칙 3분, CI 15분 이내 | G1에서 실측해 이 표를 고친다 |
| M7 | 화면별 손 시험 분량 | `tests/` 20,671줄 | G7 뒤 60% 이상 감소 | `wc -l` |

## 1. 지금 상태

- 시험 16개가 `harness = false`로 등록돼 있고(크레이트 `Cargo.toml`의 `[[test]]` 16개), 전부 실제 `Application`과 숨긴 창(`show: false`, 900×640)을 띄운 뒤 루트 `canvas`에서 검사하고 `std::process::exit`로 끝낸다(`tests/ui_layout_audit.rs:1640-1691`). 요소는 `prepaint_as_root`로 배치만 하고 그리지는 않는다(`tests/ui_layout_audit.rs:346-350`).
- 크레이트에 `lib.rs`가 없어 시험은 `#[path]`로 src 모듈을 끌어오고 `backend` 같은 모듈은 시험 안에 대역을 따로 만든다(`tests/pane_layout_audit.rs:86-104`). 화면이 늘면 대역도 같이 손봐야 한다.
- 검사는 화면별 손 코드다: 스크림 맞춤, 세로 찌그러짐(`tests/ui_layout_audit.rs:267-323`), 다크·라이트 반복(`:1628-1638`). 좌표는 `LayoutProbe`(`src/bots_pane.rs:2423`)에 `on_children_prepainted`로 채우며, 제품 코드 19개 파일에 `layout_probe`가, src에 `on_children_prepainted` 118곳이 박혀 있다.
- 실제 `Application`을 쓰는 이유: gpui 시험 플랫폼의 글자 측정이 `NoopTextSystem`이다(`gpui:src/platform/test/platform.rs:105`).
- 디자인 값: `theme.rs`를 뺀 src에 `px(숫자)` 5,370개, 원시 `rgb(0x..)`/`rgba(0x..)` 11개. 여백·간격 숫자 헬퍼(`.p_2()`, `.gap_1()` 등, `_0` 제외) 790개, `text_xs()` 249개, `rounded_md()` 53개. `text_size(px(숫자))` 1,094개 중 11.5가 260, 10.5가 182로 `type_scale`(`theme.rs:274-298`)에 없는 값이다 `[전달]`.
- 이미 있는 강제: `af-adr-lint`가 GPUI 컴포넌트의 색 리터럴을 추가된 줄에서 막는다(`server-rs/crates/af-adr-lint/src/rules.rs:1264-1275`, 대상 판정 `:2045-2056`). 숫자 여백·글자 크기를 막는 규칙은 없다. `ADR-0008`은 글로만 요구한다.
- CI: 워크플로 3개(`.github/workflows/`)가 전부 `ubuntu-latest`이고 크레이트의 시험을 돌리는 것은 없다 `[전달]`(`feature-map-selectors-ci.yml`만 직접 읽었다). `docs/qa/regression-scenarios.md:38-45`가 5개 시험을 손으로 돌리라고 적어 둔 것이 전부다.

## 2. 갤러리

### 2.1 위치와 모양

갤러리는 크레이트 안에 cargo feature `gallery`로 둔다 `[제안]`: `src/gallery/{registry,fixtures/*,runner,invariants,snapshot,sheet,selftest/*}.rs`와 CLI의 숨은 인자 `--gallery <check|list|selftest|tokens>`. feature를 켜지 않으면 제품 바이너리에 갤러리 코드가 한 줄도 들어가지 않는다.

`tests/`가 아니라 크레이트 안에 두는 이유는 둘이다. `CenterMode`(`src/main.rs:222-238`)처럼 비공개 타입에 닿아야 등록 누락을 컴파일러가 잡을 수 있고, `main.rs`가 직접 그리는 화면(`ADR-0008` §3.1의 `render_workspace_empty_body` 등)을 대역 없이 그릴 수 있다.

```rust
pub struct GalleryEntry {
    pub screen: ScreenId,
    pub state: &'static str,
    pub class: StateClass,
    pub build: fn(&mut FixtureCx) -> AnyElement,
    pub viewports: ViewportSet,
    pub themes: ThemeSet,
    pub sources: &'static [&'static str],
}
```

- 항목 키: `<screen>/<state>@<w>x<h>/<theme>`. 예: `bots.chat/streaming-long-ko@900x640/dark`. 실패 메시지, 시트, 뒤 단계의 시나리오가 모두 이 키를 쓴다.
- `ViewportSet` 기본값은 `docs/qa/regression-scenarios.md:122`의 5종(`900×640`, `1024×700`, `1120×720`, `1280×800`, `1440×900`), `ThemeSet` 기본값은 다크·라이트 둘 다다. 기본값보다 줄인 항목의 수는 게이트 출력에 따로 센다.
- `StateClass`는 `ADR-0001`의 경계 조건(`docs/adr/0001-coding-and-design-principles.md:63-65`)을 닫힌 집합으로 옮긴 것이다: `Empty`(0건), `Typical`, `Dense`(24건 이상), `LongText`(한국어 2줄 이상 줄바꿈, 끊기지 않는 긴 토큰), `Blocked`(오류·배너·중단 흐름), `Busy`(전송 중·스트리밍). 화면마다 `Typical`은 필수이고, 나머지는 `required_classes(screen)`이 `match`로 돌려준다. 해당 없음도 그 `match` 안에 명시한다.
- 추정 규모: 화면 40개 안팎(`CenterMode` 15, `ProjectTab` 3, 모달·팝오버·배너) × 상태 평균 4 × 10 = 1,600장 안팎 `[추정]`.

### 2.2 서버 없이 상태 만들기

- 픽스처는 순수 함수다. 입력 없이 상태 구조체를 돌려준다: `desk_protocol`의 스냅숏 타입, `src/surface_state.rs`의 `SurfaceState`·`RequestBanner`·`CardDisplayState`·`ConnectionHealth`·`HostModeState`, 각 패널의 상태 필드. 콜백은 아무 일도 하지 않는 것으로 채운다. 네트워크, 파일, 프로세스 실행이 없다.
- 두 단계로 나눈다. **패널 단계**는 지금 시험이 하는 방식(패널 엔티티를 만들고 상태를 넣어 정해진 크기 안에 배치)이라 바로 된다. **창 단계**(루트 뷰 전체에 스냅숏을 넣어 사이드바+헤더+본문을 함께 그림)는 루트 뷰를 서버 없이 만들 수 있는지 확인하지 못했다 `[미확인]`. G1은 패널 단계로 시작하고 창 단계는 G4에서 붙인다.
- 픽스처 문자열에는 실제 홈 경로나 계정 이름을 쓰지 않는다. 고정된 가짜 값(`/Users/demo/project`)만 쓴다.

### 2.3 "모든 화면이 등록됐다"를 강제하는 법

| 층 | 방법 | 어디서 도나 | 잡는 것 |
|---|---|---|---|
| 타입 | `ScreenId`를 내비게이션 열거형에서 만든다. `CenterMode`, `ProjectTab`(`src/main.rs:241-245`)을 와일드카드 없는 `match`로 받는다 | 컴파일 | 새 모드·탭을 추가하고 등록하지 않으면 `--features gallery` 빌드가 깨진다 |
| 정적 | `fn render`나 `impl Render`가 있는 src 파일은 어떤 항목의 `sources`에든 올라 있어야 한다. `af-feature-map-check`가 이미 `.id(...)`를 훑으므로(`docs/qa/desk-feature-map.md:6-8`) 같은 도구에 검사를 더한다 | ubuntu CI, 로컬 | 새 패널 파일을 만들고 갤러리에 올리지 않은 것 |
| 실행 | 그린 트리에서 관측된 요소 id 집합과 src의 `.id("리터럴")` 집합을 견준다. 관측되지 않은 id는 `gallery/unreached-ids.txt`에 있어야 하고 이 파일은 줄 수만 줄어든다. G4에서 0줄로 만들고 지운다. `desk-feature-map.md`의 `gpui-id:`는 처음부터 예외 없이 전부 관측돼야 한다 | macOS 게이트 | 모달·팝오버·조건부 영역처럼 열거형이 없는 화면, 등록은 했지만 실제로는 그려지지 않는 상태 |

모달과 오버레이를 묶는 닫힌 열거형이 `main.rs`에 있는지는 찾지 못했다 `[미확인]`. 없으면 실행 층이 그 구멍을 막는다.

### 2.4 결정적 렌더링 요건

| 항목 | 요건 | 근거·상태 |
|---|---|---|
| 글꼴 | 시스템 글꼴(`.AppleSystemUIFont`, `Menlo`, `theme.rs:12,292`)을 그대로 쓴다. 번들 글꼴로 바꾸지 않는다. 대신 기준과 현재를 같은 기계에서 그려 견주고(§5.1), 결과에 `sw_vers`와 배율을 적는다 | macOS 판마다 글꼴 치수가 달라지는지 `[미확인]` |
| 시계 | `Utc::now`/`Local::now`/`Instant::now`/`SystemTime::now`가 src에 75곳 있다. 갤러리 모드에서는 고정 시각을 돌려주는 한 군데(`gallery::clock`)로 모은다. 상대 시각 문구("3분 전")가 대상이다 | 75곳 중 화면에 드러나는 곳 수는 `[미확인]` |
| 애니메이션 | `with_animation` 계열 4곳과 `motion::DUR_*`. 갤러리 모드에서는 끝 상태(진행률 1)로 그린다. 스피너·커서 깜박임은 고정 프레임 | |
| 식별자 | 픽스처가 id를 직접 준다. 크레이트 의존성에 난수·uuid 크레이트는 없다(`Cargo.toml` `[dependencies]`) | |
| 입력 상태 | 호버·포커스·선택·IME 없음이 기본. 필요한 상태는 픽스처가 명시한다 | 숨긴 창에서도 실제 커서 위치로 호버가 생긴다(S0 실측, §10.9). 갤러리 창은 커서가 닿지 않는 화면 밖 원점에 연다 |
| 비동기 자원 | 아바타·이미지는 픽스처에 든 바이트를 동기 로드. 네트워크 이미지는 자리표시 | |
| 창 | 배율을 결과에 적는다. 스크롤 위치는 맨 위와 맨 아래 두 번 잰다(§3.3 L10) | |

같은 커밋을 두 번 그려 트리 JSON이 바이트 단위로 같아야 한다. 이것이 G2의 수락 조건이다.

## 3. 공용 불변식

### 3.1 요소 트리를 모으는 방법

| 안 | 내용 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|---|
| A. `debug_selector` + `test-support` | 요소에 선택자를 달고 `debug_bounds`로 읽는다 | 호출부마다 선택자, gpui feature 추가 | gpui에 이미 있다 | 맵이 `pub(crate)`이고 읽는 길이 `VisualTestContext`뿐이다(`gpui:src/window.rs:682`, `gpui:src/app/test_context.rs:809`). 그 문맥은 `NoopTextSystem`이라 글자 실측이 안 된다. 기록도 paint 때만 한다(`gpui:src/elements/div.rs:1799-1805`). 선택자를 단 요소만 보인다. 탈락 |
| B. `inspector` feature | 검사기 상태·히트박스를 쓴다 | gpui feature 추가 | 요소마다 소스 위치가 붙는다(`gpui:src/inspector.rs:30-36`) | 히트박스 맵은 `pub(crate)`이고 집기 모드에서만 채워진다(`gpui:src/window.rs:4516-4532`). 상태는 선택된 요소 하나만 준다. 트리를 통째로 꺼낼 공개 API가 없다. 탈락 |
| C. 크레이트 안 프로브 래퍼 | `Element`를 감싸 prepaint 때 자기 bounds·클립·소스 위치를 전역 수집기에 적는 래퍼 하나와 `.probe()` | 제품 코드 호출부(id 달린 곳 약 484 `[전달]`) | 포크가 없다. `LayoutProbe` 19개 파일을 한 층으로 줄인다 | 단 곳만 보인다. 다는 것을 잊으면 지금과 같은 구멍이 난다. 글자 요소(`div().child("문자열")`)는 감쌀 수 없어 찌그러짐·잘림을 글자 단위로 못 본다 |
| D. gpui 관측 패치 | `Interactivity::prepaint`와 글자 요소에서 전 요소의 bounds·클립·스타일·소스 위치를 프레임에 적고 `Window`에 꺼내는 함수를 더한다. 패치 파일만 저장소에 둔다 | gpui 소스 2~3개 파일, 150줄 안팎 `[추정]`. 제품 코드 호출부 0 | 다는 일이 없으니 잊을 수도 없다. 이름 없는 `div`도 `파일:줄`로 짚는다. 글자 요소를 정확히 본다. 계산된 패딩·간격을 읽어 §4의 토큰 표와 바로 견준다 | gpui 판을 올리면 패치를 다시 맞춰야 한다. 빌드 격리가 필요하다 |

**D를 고른다.** 이번 문제의 뿌리가 "측정하라고 해도 빠뜨린다"이므로, 달아야 보이는 방식(A, C)은 같은 실패를 되풀이한다. 다만 D에는 확인하지 못한 것이 있어 0단계 스파이크로 가른다.

- D를 제품에서 떼어 두는 법 두 가지. **D1**: 갤러리 빌드에만 `cargo --config 'patch.crates-io.gpui.path=…'`와 별도 `--target-dir`로 패치를 건다. 제품은 crates.io 원본 그대로다. 같은 판 번호의 경로 패치는 제품 매니페스트에 걸면 잠금 파일의 `gpui` 항목 두 줄을 바꾸고 `--locked`가 거부한다. 그래서 패치 빌드는 제품 매니페스트 밖에서 한다(S0 실측, §10.3). **D2**: 워크스페이스 전체를 패치본으로 돌리고 기록 코드는 gpui feature 뒤에 둔다. 빌드는 단순하지만 제품이 포크에 묶여 `ADR-0002`의 Class B 격리에 어긋난다. D1을 먼저 시도한다.
- 패치는 관측만 한다. 배치 계산을 바꾸는 줄이 있으면 안 된다. 제품 `Cargo.lock`의 gpui 판과 패치 대상 판이 다르면 게이트가 실패한다.
- 스파이크 통과 조건: ① 실제 `Application`의 숨긴 창에서 `prepaint_as_root`만으로 트리가 나온다 ② 지금 시험이 재는 좌표 10개와 0.01px 안에서 같다 ③ 같은 화면을 두 번 돌려 JSON이 같다 ④ D1로 `cargo build --locked`(제품)의 `Cargo.lock`이 바뀌지 않는다. ①~③이 실패하면 C로 간다. ④만 실패하면 D2와 C를 놓고 사용자에게 다시 묻는다.
- gpui 최신판: crates.io에는 0.2.2 뒤로 새 판이 없다. 미배포인 Zed `main`과 포크 `gpui-ce` 0.3.0에 실제 글자 측정 시험 문맥과 `render_to_image`가 있지만 전체 요소 트리는 주지 않는다. 판 올림은 D를 대신하지 못한다(S0 확인, §10.2).

### 3.2 노드 모델

```rust
pub struct LayoutNode {
    pub parent: Option<u32>,
    pub kind: NodeKind,
    pub id: Option<String>,
    pub source: &'static str,
    pub bounds: Rect,
    pub clip: Rect,
    pub border: Edges,
    pub padding: Edges,
    pub gap: Option<(f32, f32)>,
    pub flow: Flow,
    pub scroll: Option<ScrollInfo>,
    pub interactive: bool,
    pub text: Option<TextInfo>,
    pub colors: Option<(u32, u32)>,
}
```

`NodeKind`는 `Div | Text | Image | Svg | Canvas | Other`, `Flow`는 `InFlow | Absolute | Overlay`(`deferred`/`anchored`), `TextInfo`는 글자 수·줄 수·글자 크기·줄 높이·말줄임 여부다. 소스 위치는 디버그 빌드에서 gpui가 요소마다 넘겨주는 값이다(`gpui:src/inspector.rs:30-36`, `cfg(any(feature = "inspector", debug_assertions))`). 그래서 갤러리는 디버그 프로필로 돈다.

### 3.3 규칙

허용 오차 기본값은 0.5px. 전부 `[제안]`이며 G2~G4에서 관측 모드로 먼저 돌려 오탐을 본 뒤 굳힌다.

| # | 이름 | 실패 조건 | 예외 | 출처 |
|---|---|---|---|---|
| L01 | `window-overflow` | 보이는 노드가 창 밖으로 나간다. 모달은 창 가장자리에서 24px 안쪽 상자를 벗어난다 | 스크롤 컨테이너의 내용 | `tests/ui_layout_audit.rs:124,267-306` |
| L02 | `text-crush` | `Text` 노드(2자 이상)가 `width < 28px && height > 44px` | 없음 | `ADR-0001:72`, `skills/desk/control-desk/1.0.3/SKILL.md:40` |
| L03 | `text-clipped` | `Text`의 bounds와 shaped 줄 크기(`WrappedLine::size`) 가운데 큰 쪽이 조상 클립의 교집합을 0.5px 넘게 벗어난다. 가운데·오른쪽 정렬로 옮겨진 글자 시작점은 아직 계산하지 않는다(ADR-0026 §2.4) | 그 축의 스크롤 컨테이너 안, 말줄임이 켜진 글자 | `regression-scenarios.md` UI-3("프로젝트 제" 잘림) |
| L04 | `sibling-overlap` | 같은 부모의 `InFlow` 형제 둘이 가로·세로 모두 0.5px 넘게 겹친다 | `Absolute`, `Overlay` | 사용자 보고(겹침) |
| L05 | `child-overflow` | `InFlow` 자식이 스크롤이 아닌 부모의 bounds를 0.5px 넘게 벗어난다 | 없음 | `ADR-0001:65`(배경이 마지막 카드보다 짧음) |
| L06 | `overlay-fit` | `Overlay` 노드가 창을 벗어나거나, 붙은 대상과 떨어진다(틈 > `space::S2U`) | 없음 | `tests/ui_layout_audit.rs`의 모델 피커 검사 |
| L07 | `symmetric-padding` | 위·아래 패딩 값이 같은 컨테이너에서 실측 `|위 여백 − 아래 여백| > 1.5px` | 스크롤 중인 뷰포트 | `ADR-0001:65`, `ADR-0008` §3 |
| L08 | `token-value` | 노드의 패딩·간격·모서리·글자 크기·줄 높이 값이 §4.6의 토큰 표에 없다(오차 0.01) | 0 | §4.6 |
| L09 | `shared-inset` | 같은 컨테이너의 `InFlow` 자식들에서, 컨테이너 안쪽 테두리 선부터 각 자식의 첫 내용(가장 왼쪽·가장 위 `Text`나 `interactive` 노드)까지 거리가 서로 다르다(Δ > 0.5px) | 가운데·오른쪽 정렬 자식, 들여쓰기 토큰(`indent::*`)만큼 차이 나는 자식 | §4.1의 사례 |
| L10 | `scroll-reach` | 스크롤 컨테이너를 끝까지 내렸을 때 마지막 자식의 아래가 뷰포트 아래 − 아래 패딩보다 밑에 있다. 또는 내용이 뷰포트보다 큰데 스크롤이 없다 | 없음 | `tests/chat_scroll_reachability.rs`, `ADR-0001:66` |
| L11 | `row-baseline` | `items_center` 행에서 글자 크기가 같은 `Text` 형제의 세로 중심 차이 > 1.0px | 여러 줄 글자 | 사용자 보고(글자 위치) |
| L12 | `hit-target` | `interactive` 노드의 너비나 높이가 20px 미만 | 글자 안 링크 | 데스크톱 포인터 기준. 관측 모드로 시작 |
| L13 | `empty-box` | 배경이나 테두리가 있는 노드의 너비나 높이가 0.5px 미만 | `Absolute` 구분선 | 0으로 눌린 영역 |
| L14 | `contrast` | 글자색과 가장 가까운 조상 배경색의 대비가 4.5:1 미만(작은 글자), 3:1 미만(큰 글자) | 비활성 표시 | 팔레트가 불투명 `u32`라 계산은 된다(`theme.rs:344`). 반투명 겹침은 `[미확인]`이라 관측 모드로만 둔다 |

L11은 세로 중심으로 정의했다. S0에서 관측 패치가 글자 노드마다 `ascent`·`descent`를 기록하고 gpui의 기준선 식(`gpui:src/text_system/line.rs:207-208`)을 확인했으므로 G2에서 기준선 비교로 바꿀 수 있다(§10.5).

### 3.4 끄면 실패

- 규칙마다 `src/gallery/selftest/`에 나쁜 픽스처와 좋은 픽스처를 한 쌍씩 둔다. `--gallery selftest`는 나쁜 쪽에서 그 규칙이 정확히 걸리고 좋은 쪽에서 0건임을 본다. 규칙을 목록에서 빼면 selftest가 실패한다.
- 트리가 비면 통과가 아니라 실패다. 항목마다 노드 수 하한(`Typical`은 20개 `[제안]`)을 두고, 수집기가 죽어 0개가 나오면 `tree-empty`로 실패한다.
- 유료 모델 호출이 없다. 규칙을 약하게 하거나 건너뛰는 표시는 두지 않는다. 오탐은 규칙의 예외 열을 고쳐서 푼다. 예외는 코드에 닫힌 목록으로 있고 항목별 끄기는 없다.

### 3.5 지금 시험 16개의 처리

| 묶음 | 예 | 처리 |
|---|---|---|
| 공용 규칙과 겹치는 손 assert | 스크림 맞춤, 세로 찌그러짐, 뷰포트 경계 | 그 화면이 갤러리에 올라 같은 결함을 변이 픽스처로 잡는 것을 본 뒤 삭제(G7) |
| 화면 고유 치수 계약 | 사이드바 260/340px, 열 전환 폭(`tests/pane_layout_audit.rs:2484-2486,2706`) | 갤러리 항목의 `expect`(id와 기대 치수의 표)로 옮긴다. 손 코드가 아니라 자료가 된다 |
| 동작 시험 | 스크롤 도달, 전송 복구 흐름 | L10으로 옮길 수 있는 것은 옮기고, 상태 전이가 섞인 것은 남긴다 |

- 옮기는 동안은 둘 다 돈다. 삭제는 "같은 결함을 갤러리가 잡는다"를 본 PR에서만 한다(시험 약화 금지).
- 끝 상태: `LayoutProbe` 타입과 제품 코드의 `layout_probe` 필드 19개 파일, 측정용 `on_children_prepainted`를 지운다. `tests/support/send_recovery_layout.rs` 같은 기능별 프로브 시험은 L09와 갤러리 항목으로 대체한다.

## 4. 디자인 값 단일 출처

### 4.1 이 설계가 막으려는 결함: "이전 초안 열기" 여백

`src/send_recovery.rs`의 미커밋 수정이 사례다. 복구 패널의 왼쪽 여백이 1.0px, 위 여백이 2.5px였고, 손으로 `.px_3p5().pt(px(space::S3U))`를 붙여 15.0px, 13.0px로 맞췄다(`git diff -- experiments/desk-gpui/crates/desk-gpui/src/send_recovery.rs`의 `thread-unsent` 줄). 아래 버튼·입력란과 Δ=0.0px이 됐고 확인용 프로브 시험이 183줄 늘었다 `[전달]`.

- 결함의 종류: **같은 컨테이너 안의 형제 표면이 여백을 따로따로 고른다.** 입력란, 버튼 줄, 복구 패널이 각자 숫자를 가졌다.
- 고친 코드도 두 체계를 섞는다: `.px_3p5()`는 rem 기반 14px(`gpui-macros:src/styles.rs:1009-1011`), `space::S3U`는 px 12.0이다. 실측 15.0/13.0과의 차이 1.0px은 카드 테두리 1px로 보인다 `[추정]`.
- 그래서 필요한 것이 둘이다. 형제들이 **같은 이름의 토큰 하나**를 참조해 같음이 구조로 보장되는 것(§4.2), 그리고 기능마다 프로브를 쓰지 않아도 **L09가 일반 규칙으로** 잡는 것.

### 4.2 토큰 모델

숫자와 색은 두 파일에만 있다.

| 층 | 파일 | 내용 | 숫자 리터럴 |
|---|---|---|---|
| 원시 눈금 | `src/theme.rs` | `space`, `radius`, `type_scale`, `ThemePalette`, `motion`, 새 `border::HAIRLINE`(1.0) | 허용 |
| 의미 토큰 | `src/design_tokens.rs` `[제안]` | 컴포넌트·표면 단위의 묶음. 여백·모서리·글자·색은 원시 눈금을 참조만 한다 | `dim` 모듈(컴포넌트 고유 너비·높이·상한)에서만 허용 |
| 컴포넌트 | 그 밖의 src 전부(`ui_components.rs` 포함) | 토큰만 참조 | 금지 |

```rust
pub struct Inset { pub x: f32, pub top: f32, pub bottom: f32 }
pub struct TextRole { pub size: f32, pub line_height: f32 }
pub struct ControlSpec { pub height: f32, pub pad_x: f32, pub gap: f32, pub radius: f32, pub text: TextRole }

pub mod surface {
    pub const COMPOSER: Inset = Inset { x: space::S3_5U, top: space::S3U, bottom: space::S3U };
}
pub mod dim {
    pub const UNSENT_PANEL_MAX_H: f32 = 180.0;
}
```

- 묶음은 `surface::*`(컨테이너 안쪽 여백: 컴포저, 모달 본문, 카드, 패널, 팝오버, 목록 행), `control::*`(버튼·칩·입력·필의 높이, 좌우 패딩, 간격, 모서리, 글자 역할), `text_role::*`, `stack::*`(형제 간격), `indent::*`, `dim::*`로 나눈다.
- 적용은 확장 트레이트 한 곳으로 한다: `.surface_inset(surface::COMPOSER)`, `.text_role(text_role::UI)`, `.control(control::BUTTON_SM)`. 이름이 `.inset()`이 아닌 것은 gpui `Styled::inset`과 겹치기 때문이다. `ADR-0008` §3의 드롭인 컴포넌트도 이 토큰을 쓴다.
- **여백의 기준선.** `Inset`은 컨테이너의 **안쪽 테두리 선**(padding box 가장자리)부터 자식 상자 가장자리까지의 거리다. 테두리는 `border::HAIRLINE`으로 따로 센다. 위 사례에서 토큰은 14/12이고 바깥에서 잰 값은 1 + 14 = 15.0, 1 + 12 = 13.0이다. L09와 L08은 실측값에서 노드의 `border`를 뺀 뒤 토큰과 견준다.
- **같음을 구조로 보장하는 순서.** 먼저 부모가 여백을 한 번만 주고 자식은 0으로 둔다. 자식이 자기 스크롤 영역이나 호버 배경을 가져서 안쪽에서 여백을 줘야 하면(복구 패널이 그 경우다) 자식 모두가 같은 `surface::*` 토큰을 `.surface_inset()`으로 건다.
- 숫자를 지역 상수로 옮겨 놓고 쓰는 우회(`const PAD: f32 = 13.0; … px(PAD)`)도 금지다(§4.5 P2).

### 4.3 눈금에 없는 값

많이 쓰는 값: `px(8.0)` 569, `px(10.0)` 550, `px(6.0)` 496, `px(12.0)` 476, `px(11.0)` 307, `px(4.0)` 297, `px(11.5)` 264, `px(2.0)` 200, `px(10.5)` 184, `px(5.0)` 179, `px(14.0)` 155, `px(7.0)` 134 `[전달]`.

| 값 | 결정 | 이유 |
|---|---|---|
| 2, 6, 10, 14 (여백) | **눈금을 넓힌다**: `space::S0_5U`=2, `S1_5U`=6, `S2_5U`=10, `S3_5U`=14 | 1,400곳 넘게 쓰이고 gpui 자체 눈금에도 있는 반 칸이다. 4px 격자로 당기면 화면 전체가 한꺼번에 움직인다 |
| 5, 7, 9 (모서리로 쓰인 곳) | 기존 `radius::XS/SM/MD`로 1:1 대응 | 값이 같다(`theme.rs:220-228`). 쓰임새가 모서리인지는 codemod 보고서로 가른다 `[추정]` |
| 11, 10, 14, 12.5, 15.5 (글자) | 기존 `type_scale`로 1:1 대응 | 값이 같다 |
| 11.5, 10.5, 12, 13, 13.5, 9.5 (글자) | **눈금으로 당긴다. 눈금을 넓히지 않는다.** 옮기는 동안만 `type_scale::legacy::{T11_5, …}`에 이름을 주고, T2에서 하나씩 없앤다 | 글자 크기가 14종이면 눈금이 아니다. 다만 11.5가 260곳으로 정식 단계 `UI`(12.5, 49곳)보다 많이 쓰인다. 어느 쪽이 맞는 눈금인지는 디자인 결정이다 `[결정 필요]` |
| 그 밖의 홀수 여백(1, 3, 5, 7, 9, 11, 13) | 옮기는 동안만 `space::legacy::*`, T2에서 가까운 눈금으로 | 같음 |
| 1px 선 | `border::HAIRLINE` | |

`legacy` 모듈은 "값은 그대로, 이름만 준다"는 임시 장치다. 리터럴 0을 먼저 달성해 CI를 일찍 엄격하게 만들고, 남은 빚을 상수 개수로 셀 수 있게 한다. T2가 끝나면 모듈을 지우고 린트가 `legacy::`를 금지한다.

### 4.4 gpui 숫자 헬퍼

**직접 값으로 본다. 끝 상태에서 금지한다.** 이유는 셋이다.

- 헬퍼는 rem 기반이다. `.p_2()`는 `rems(0.5)`(`gpui-macros:src/styles.rs:994-996`)이고 기본 rem이 16px(`gpui:src/window.rs:1215`)이라 8px이 되지만, `set_rem_size`(`gpui:src/window.rs:1830`)가 불리면 따라 움직인다. `px(space::S2U)`는 움직이지 않는다. 한 컨테이너에 두 체계가 섞이면 §4.1의 사례가 된다.
- 토큰 표를 거치지 않는다. `text_xs()`는 12px(`gpui:src/styled.rs:433-437`)이고 `type_scale`에 12가 없다. `rounded_*` 헬퍼는 4/6/8/12px 계열(`gpui-macros:src/styles.rs:1287-1303`)로 `radius`의 5/7/9/12와 다르다(이름별 대응은 `[미확인]`).
- 사용자의 요구가 "컴포넌트에 값을 직접 넣지 못하게"다. 헬퍼의 접미 숫자가 곧 값이다.

허용하는 것은 값이 아닌 헬퍼뿐이다: 접미가 `_0`, `_full`, `_auto`, 분수(`w_1_2` 등)인 것, `flex_1`, `size_full`, 그리고 `border_1` 계열(§4.5 E3).

### 4.5 정적 강제

규칙은 `af-adr-lint`에 더한다. 이미 GPUI 디자인 시스템 대상 판정과 색 리터럴 규칙이 거기 있고(`rules.rs:1264-1275,2045-2056`), 커밋 전 `tools/lint-diff.sh`와 CI 2단계(`tools/check-adr-ci.sh:52-57`)가 그 바이너리를 부른다.

- 규칙 id `gpui-direct-design-value`(#224 `f3ddb7826`에서 구현, `server-rs/crates/af-adr-lint/src/design_values.rs:8`). 대상: `experiments/desk-gpui/crates/desk-gpui/src/**`에서 `theme.rs`, `design_tokens.rs`의 `dim` 모듈, `src/gallery/**`, 시험 코드를 뺀 전부. 지금 색 규칙이 빼 주는 `ui_components.rs`와 `ui_components/`는 T3부터 대상에 넣는다.
- 잡는 것(렉서 기준이라 문자열 안은 보지 않는다):
  - **P1** 디자인 인자 자리의 숫자 리터럴: `px(…)`, `rems(…)`, `text_size(…)`, `line_height(…)`, `opacity(…)`, `size(…)`, `point(…)` 인자 안의 0이 아닌 수. `px(space::S2U * 2.0)`도 걸린다.
  - **P2** 같은 파일의 `const`/`static`이 숫자 리터럴로 초기화되고 그 이름이 P1의 인자 자리에 쓰인 것.
  - **P3** 원시 색: `rgb(0x…)`, `rgba(0x…)`, `hsla(…)` 리터럴, `Rgba { … }`(기존 규칙을 전체 파일 검사로 넓힌다).
  - **P4** 숫자 접미 헬퍼: `p*/m*/gap*/w/h/size/min_*/max_*/top/left/right/bottom/inset*`의 `_<숫자>`, `text_xs`~`text_3xl`, `rounded_sm`~`rounded_3xl`, `border*_<2 이상>`.
- 예외는 규칙 코드 안의 닫힌 목록이다. 자리마다 끄는 표시는 없다(새 주석 금지, 억제 지시어 금지: `ADR-0001:52`).
  - **E1** `px(0.0)`, `px(0.)`, 접미 `_0`.
  - **E2** 비율·채움: `_full`, `_auto`, 분수 접미, `relative(…)`, `flex_1`.
  - **E3** `border_1`, `border_{t,b,l,r,x,y}_1`. 1px 선 하나뿐인 닫힌 집합이라 `border::HAIRLINE`과 같은 뜻으로 본다. 지금 1,106곳이다. 이것까지 토큰 호출로 바꿀지는 `[결정 필요]`(바꾸면 예외가 E1·E2만 남는다).
  - **E4** 변수에서 온 값(`px(width)`): 리터럴이 아니므로 대상이 아니다. 창 크기, 드래그 위치, 측정값이 여기 든다.
- 두 가지 실행:
  - **추가된 줄**(지금의 diff 범위 검사): T0-a부터 위반 0건. 빚이 남은 파일에서도 새 줄에는 못 쓴다. 줄을 옮기거나 다시 쓰면 그 줄도 토큰으로 바꿔야 한다.
  - **파일 전체**(`--check-design-tokens` `[제안]`, 지금의 `--check-manifests`와 같은 자리): 파일별·패턴별 건수가 `experiments/desk-gpui/design-token-baseline.json`의 수를 넘으면 실패. 기준 커밋과 견줘 이 파일의 어떤 수든 늘면 실패. 기준선에 없는 파일은 0건이어야 한다.
  - **이름 바꾸기와 나누기.** 기준선의 수는 실제 건수와 같아야 한다. 건수가 줄면 기준선도 그 수로 내리고, 없는 경로를 가리키는 항목은 실패다. 항목을 새 경로로 옮길 수 있는 경우는 git이 그 경로를 이름 바꾸기로 보고하고(`-M`, `--base`는 merge-base와 작업 트리 사이, `--staged`는 인덱스) 수가 늘지 않을 때뿐이다. 파일을 나누면 이름 바꾸기로 잡히지 않은 쪽이 기준선에 없는 파일이 되어 0건이어야 하므로, 옮길 부분의 직접 값을 먼저 토큰으로 바꾼 뒤에 나눈다.
- **엄격 전환(T3).** 기준선 파일을 지운다. 그 뒤로는 파일이 없으면 전부 0으로 본다. `af-adr-lint` 자체 시험에 "기준선 파일이 있으면 실패"를 넣어 되살리지 못하게 한다. 같은 PR에서 `legacy::` 금지와 `ui_components` 예외 삭제를 함께 넣는다. 기준선은 옮기는 동안만 쓰는 장치이고 목표는 0이다.

### 4.6 실행 쪽과 같은 표

- `theme.rs`가 눈금을 배열로도 내놓는다: `SPACE_SCALE`, `RADIUS_SCALE`, `TYPE_SCALE`(크기와 줄 높이 쌍), 팔레트 색 집합. 개별 상수와 배열이 어긋나지 않는지는 `theme.rs` 단위 시험이 본다(지금도 `theme.rs:1150` 근처에 눈금 값 시험이 있다).
- 갤러리 L08은 이 배열을 그대로 읽어 **실제로 계산된** 패딩·간격·모서리·글자 크기를 견준다. 린트는 소스에 숫자가 없음을, L08은 화면에 눈금 밖 값이 없음을 본다. 변수 계산으로 눈금을 벗어난 값(E4의 뒷문)은 L08이 잡는다.
- `--gallery tokens`가 같은 표를 JSON으로 낸다. Web 쪽 값과 견줄 때 쓴다(§4.8).

### 4.7 ADR

- **토큰 규칙은 `ADR-0008`의 개정으로 넣는다.** 새 ADR을 만들지 않는다. `AGENTS.md` 1항이 착수 때 `ADR-0008`을 읽게 하므로 읽을 문서가 늘지 않고, SSOT 규칙이 한 곳에 모인다. §3.2로 더하고 §5 검토 기준을 고친다.
- 넣을 문장 `[제안]`:
  1. GPUI 컴포넌트(`experiments/desk-gpui/crates/desk-gpui/src/` 가운데 `theme.rs`와 `design_tokens.rs`를 뺀 전부)는 여백·크기·글자 크기·줄 높이·모서리·불투명도·색의 값을 직접 쓰지 않는다. 숫자 리터럴, 숫자를 담은 지역 상수, 원시 색 리터럴, 값이 이름에 든 gpui 헬퍼가 모두 해당한다.
  2. 값은 `theme.rs`의 원시 눈금과 `design_tokens.rs`의 의미 토큰에만 둔다. 같은 컨테이너의 형제 표면은 같은 `surface::*` 토큰을 참조한다.
  3. 여백 토큰은 컨테이너의 안쪽 테두리 선을 기준으로 정의하고, 실측 검증도 같은 기준으로 한다.
  4. 이 규칙은 `af-adr-lint`의 `gpui-direct-design-value`가 강제한다. 예외는 그 규칙의 닫힌 목록뿐이고 자리별 예외는 없다. 옮기는 동안의 기준선 파일은 T3에서 삭제하며 다시 만들지 않는다.
- CI 배선: `tools/check-adr-ci.sh` 2단계의 `LINT_ARGS`에 `--check-design-tokens`를 더한다(한 줄). 1단계(`cargo test -p af-adr-lint`)가 새 규칙의 자체 시험을 돈다. 커밋 전 `sh tools/lint-diff.sh --staged`는 손대지 않아도 추가된 줄을 잡는다. `.github/workflows/adr-dev-guide-ci.yml`이 이 스크립트를 부른다 `[전달]`. 그 워크플로의 경로 필터에 `experiments/desk-gpui/**`가 있는지는 `[미확인]`이고, 없으면 T0-b에서 더한다.
- **갤러리와 레이아웃 게이트는 새 `ADR-0026`으로 쓴다**(`docs/adr/`의 마지막 번호가 0025다). Class B 분류와 Unship 조건(§7.2)을 거기 적고, `ADR-0001`의 실측 절(`:57-67`)에는 "갤러리에 오른 화면은 갤러리 출력으로 실측 보고를 갈음한다"는 한 줄을 더한다. `ADR-0008` §3.2 개정은 T0-a의 PR에, `ADR-0026`과 `ADR-0001` 한 줄은 G1의 PR에 넣는다.

### 4.8 Web

같은 원칙을 적용하되 이 문서의 슬라이스에는 넣지 않는다. Web은 토큰이 CSS 변수(`app/apps/web/src/index.css`)로 있고 색 리터럴 규칙도 이미 걸려 있다(`rules.rs:2058-2068`). 임의 값 클래스와 인라인 px이 얼마나 있는지는 세지 않았다 `[미확인]`. GPUI의 T3이 끝난 뒤 같은 규칙 틀로 Web 규칙을 더하는 별도 이슈로 둔다 `[결정 필요]`.

## 5. 기준 대조와 승인 시트

### 5.1 기준을 어디에 두나

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| 저장소에 PNG (git) | 저장소 크기. 항목 160 × 4장 × 150KB ≈ 100MB 안팎에 갱신마다 누적 `[추정]` | 단순 | 저장소가 계속 커진다. 하루 100건 넘는 커밋(14일 1,740건)에서 같은 화면을 건드린 병렬 PR이 이진 충돌을 낸다 |
| git LFS | LFS 설정·요금·CI 받기 | 저장소는 가볍다 | 충돌은 같다. 기준을 만든 기계와 견주는 기계의 글꼴·GPU 차이가 오탐이 된다 |
| **기준 커밋 대조** | 게이트 실행 시간(기준 쪽 렌더 1회 추가, 캐시 가능) | 저장 0. 충돌 0. 같은 기계에서 둘 다 그리므로 기계 차이가 상쇄된다. "기준을 누가 고치나"가 사라진다(병합된 main이 기준) | 기준 커밋을 빌드해야 한다. 캐시가 없으면 느리다 |

**기준 커밋 대조를 고른다.** 기준 쪽 결과는 `experiments/desk-gpui` 트리 해시 + macOS 판 + 배율을 키로 `experiments/desk-gpui/target/gallery-cache/`에 둔다. CI는 main 푸시 때 결과를 캐시에 넣고 PR 작업이 꺼내 쓴다. 사용자가 "기준 이미지"를 저장된 파일로 뜻했다면 LFS 안으로 바꾼다 `[결정 필요]`.

### 5.2 무엇을 견주나: 좌표 먼저, 픽셀은 스파이크 뒤

- **좌표 비교(G3).** 트리 JSON을 견준다. 노드는 `id 경로 + 소스 위치 + 형제 순번`으로 짝짓고, 어느 변이든 0.5px 넘게 움직였거나 노드가 생기거나 사라지면 "바뀜"이다. 사용자가 든 결함(여백, 글자 위치, 찌그러짐, 겹침)은 전부 좌표에 드러난다. 색·아이콘·그리는 순서는 못 본다.
- **픽셀 비교(G5).** gpui 0.2.2에는 이미지로 렌더하거나 프레임 버퍼를 읽는 API가 없다(`render_to_image`, `read_pixels`, `CGWindowListCreateImage` 등을 소스에서 찾지 못했다). 방법은 열린 결정이다.

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| P-a. 창을 띄우고 `screencapture -l <창 id>` | 창 id를 얻는 도우미(크레이트는 `unsafe_code = "forbid"`라 크레이트 밖 도구), 화면 기록 권한 | gpui를 더 건드리지 않는다 | 숨긴 창(`show: false`)은 찍히지 않는다(S0 실측, §10.6). 화면 밖 `show: true` 창은 `[미확인]`. 권한 창이 뜬다. 에이전트가 돌릴 때 사용자 화면에 창이 깜박인다 |
| P-b. 관측 패치에 Metal 읽기 추가 | 패치가 렌더러까지 넓어진다(unsafe 포함) | 권한 불필요, 숨긴 창, 배율 고정 | 패치가 커지고 gpui 판 올림에 약해진다. S0 구현은 약 100줄(빈 줄 포함), `unsafe` 블록 없음(§10.4) |
| P-c. `screen-capture` feature(`gpui:src/platform/mac/platform.rs:609` `[전달]`) | 의존성 `scap` 추가, 권한 | gpui 공개 API | 화면 공유용 스트림이라 창 하나를 정확히 한 장 찍는 데 맞는지 `[미확인]` |
| P-d. 픽셀 없이 좌표 비교로 끝낸다 | 없음 | 지금 바로 된다 | 칠하기 단계 결함을 못 본다 |

스파이크는 P-b, P-a 순으로 한다. 통과 조건: ① 같은 커밋을 두 번 찍어 다른 픽셀 0인 항목이 99% 이상이고 나머지는 원인을 설명할 수 있다 ② 항목 10개 × 2테마 × 2크기를 30초 안에 찍는다 ③ 사용자 화면에 창이 나타나지 않고 포커스를 빼앗지 않는다 ④ CI 후보 러너에서 돈다. 둘 다 실패하면 P-d로 굳히고 G5를 닫는다.

픽셀 비교의 범위는 항목마다 `900×640`과 `1440×900` × 2테마 4장으로 줄인다(나머지 크기는 좌표 비교가 본다) `[제안]`.

### 5.3 차이 판정 `[제안]`

- 픽셀: 채널 차이 최댓값 8/255 초과를 "다른 픽셀"로 센다. 다른 픽셀이 전체의 0.01%를 넘거나 8×8 칸 하나에 16개 이상 몰리면 그 장이 "바뀜"이다. 같은 기계에서 둘 다 그리므로 안티에일리어싱 잡음은 0에 가까워야 한다. 스파이크 ①에서 잰 잡음의 두 배가 이 값보다 크면 그 값으로 올린다.
- 묶기: 같은 항목의 여러 크기·테마에서 바뀐 노드 집합이 같으면 한 묶음으로 접는다("8장에서 같은 변화").

### 5.4 "바뀐 화면" 시트

- 만드는 곳: 게이트 실행의 마지막 단계. `experiments/desk-gpui/target/gallery/<head-sha>/sheet/index.html`(외부 자원 없는 정적 HTML 한 장)과 `sheet.json`.
- 내용 순서: ① 판정 한 줄과 수치(항목 수, 규칙 위반 수, 바뀐 묶음 수) ② 규칙 위반(있으면 승인 대상이 아니라 실패) ③ 바뀐 묶음마다 기준 | 현재 | 차이 겹침 3칸, 움직인 노드의 `id`·`파일:줄`·전후 좌표 ④ 바뀌지 않은 항목은 수만 적는다.
- `sheet.json`: `base_sha`, `head_sha`, 환경(`sw_vers`, 배율, gpui 판), 묶음 목록(항목 키, 기준·현재 해시), `requested_at`, 그리고 이 전부의 `sheet_digest`(SHA-256).
- 묶음이 40개를 넘으면 시트 맨 위에 "한 번에 승인하기에 크다. PR을 나눈다"를 띄운다(`REVIEW.md` §7).

### 5.5 승인의 기록

- 게이트의 판정은 셋이다: `pass`(위반 0, 바뀐 화면 0), `fail`(위반 있음), `needs-approval`(위반 0, 바뀐 화면 있음, `sheet_digest` 첨부).
- 승인은 "이 `sheet_digest`를 사람이 봤다"는 기록이다. 같은 digest가 다시 나오면 승인이 유지되고, 한 픽셀이라도 달라지면 무효다.
- 게이트는 원장을 쓰지 않고 완료를 판정하지 않는다. 판정과 시트는 PR의 수락 출력과 CI 증거로만 붙는다. 저장소 안의 승인 파일은 두지 않는다. 에이전트가 쓸 수 있는 파일은 자기 신고가 된다.
- 기록 위치는 두 안이다 `[결정 필요]`.

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| PR 본문에 `gallery-sheet: <digest>`를 붙이고 사람이 GitHub에서 승인. CI가 digest를 다시 계산해 견준다 | PR 틀, macOS CI 작업 | 계약 변경 없음 | 에이전트가 사용자와 같은 GitHub 계정으로 움직이면 사람 승인과 구별되지 않는다 `[미확인]` |
| `af`의 사람 승인 경로(`waiting_on: human_approval`, `design/SPEC/CONTRACTS.md:253`)에 digest를 싣는다 | 계약에 이 용도가 있는지 확인 필요 `[미확인]` | 주체가 `human`으로 원장에 남는다 | 계약을 바꿔야 하면 멈추고 묻는 사안이다(`AGENTS.md` 3항) |

## 6. 게이트 위치

- **로컬 명령** `[제안]`: `sh tools/gallery-gate.sh [--base <ref>] [--changed] [--only '<screen 패턴>'] [--viewport WxH] [--theme dark|light]`. 안에서 관측 패치를 준비하고 `cargo run --features gallery -- --gallery check`를 부른다. `--changed`는 바뀐 파일이 `sources`에 걸리는 항목만 돌린다(에이전트의 반복 작업용). PR 전에는 전체를 돌린다.
- **커밋 전**: `sh tools/lint-diff.sh --staged`는 정적 검사만 한다(§4.5의 추가된 줄, §2.3의 정적 층). 렌더가 필요한 게이트는 커밋 훅에 넣지 않는다. 느리고 Mac 화면 세션이 필요하다.
- **CI**:
  - ubuntu(지금의 `adr-dev-guide-ci`, `feature-map-selectors-ci`): 토큰 린트, 갤러리 정적 층. 모든 PR. G1에서는 대기 목록이 커지는 것만 `af-adr-lint`가 막고, 새 그리는 파일의 미등록 검사는 desk-gpui를 gpui와 함께 빌드해야 해서 G6에서 붙인다(`ADR-0026` §2.3).
  - macOS(새 `gpui-gallery-gate.yml`): 규칙, 좌표 비교, 픽셀 비교, 시트 업로드. 글자 실측에 CoreText가 필요해 macOS여야 한다.

| 러너 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| GitHub 제공 macOS | 사용 시간 요금 `[미확인]` | 관리할 것이 없다. 환경이 고정된다 | 가상 머신에서 gpui 창(Metal)이 열리는지 `[미확인]`. 로컬과 글꼴 판이 다를 수 있다(기준 커밋 대조라 판정에는 영향 없음) |
| 사용자 Mac을 자체 러너로 | 러너 상주, 보안 설정 | 무료. 로컬과 같은 환경. GPU가 확실하다 | 기계가 꺼져 있으면 게이트가 멈춘다. 외부 PR을 받으면 위험하다 |

- **실패 메시지.** 추측 없이 고칠 수 있게 규칙, 항목 키, 노드, 실측 수치, 한계값, 부모, 같은 실패가 난 다른 조합, 재현 명령을 항상 싣는다. 같은 내용을 `violations.json`으로도 낸다. 아래 수치와 줄 번호는 모양을 보이기 위한 가상의 값이다.

```
FAIL L03 text-clipped  project.header/long-branch@900x640/dark
  node    Text "프로젝트 제거" in #project-remove-btn   src/project_header_bar.rs:<줄>
  measured right=873.5  clip.right=861.0  over=12.5px (limit 0.5)
  parent  #project-header-actions (640.0,8.0 221.0x28.0) clip=x
  also    3 variants: @1024x700/dark, @900x640/light, @1024x700/light
  repro   sh tools/gallery-gate.sh --only 'project.header/long-branch' --viewport 900x640 --theme dark
FAIL L09 shared-inset  thread.composer/unsent-drafts@900x640/dark
  node    #thread-unsent   src/send_recovery.rs:<줄>
  measured inset.left=1.0 inset.top=2.5   siblings: #thread-composer-input 14.0/12.0, #thread-composer-actions 14.0/12.0
  expected surface::COMPOSER x=14.0 top=12.0
```

- **미실행은 통과가 아니다.** macOS가 아니거나 창이 열리지 않으면 게이트는 `unavailable`을 내고 0이 아닌 코드로 끝난다. CI에서는 실패다.

## 7. 단계

슬라이스 하나가 이슈 하나, 브랜치 하나, PR 하나다. 이름과 명령은 `[제안]`이다. 각 PR은 수락 명령의 출력을 붙인다.

### 7.0 지금 돌고 있는 다른 작업과의 순서

조정자가 알려 준 것 `[전달]`: 다른 스웜이 `bots_pane.rs`, `thread_pane.rs`, `send_recovery.rs`(+ `tests/support/send_recovery_layout.rs`)와 마크다운 인라인 코드 배경을 고치는 중이고 리뷰·QA 뒤 main에 올린다. 또 다른 스웜이 `server-rs/crates/af-review-gate`의 5~8단계를 바꾸는 중이다. 작업 트리에서 내가 본 것: 크레이트 src의 미커밋 변경 파일은 `add_bot_modal/mod.rs`, `bots_pane.rs`, `diff_pane.rs`, `main.rs`, `media_preview.rs`, `send_recovery.rs`, `theme.rs`, `thread_pane.rs` 8개다(`git status --short experiments/desk-gpui`).

- **지금 바로 시작해도 되는 것**: S0(제품 코드 변경 없음), T0-a(`af-adr-lint` 크레이트 안의 규칙과 자체 시험, `ADR-0008` 개정). T0-a는 의존성을 더하지 않아 `server-rs/Cargo.lock`을 건드리지 않고, `af-review-gate`와 파일이 겹치지 않는다. 추가된 줄 검사는 지금의 `lint-diff.sh` 경로로 바로 살아난다. 단, T0-a가 병합되는 순간부터 위 스웜의 새 줄에도 규칙이 걸린다. 스웜이 숫자 리터럴을 새로 쓰고 있으면 그쪽 커밋이 막히므로, T0-a의 병합은 GPUI 스웜이 main에 올린 뒤로 잡는다.
- **스웜이 올린 뒤에 시작하는 것**: T0-b(기준선 파일 생성과 `check-adr-ci.sh` 2단계 배선). 기준선의 건수는 그 시점의 main으로 만든다. `af-review-gate` 작업이 `tools/check-adr-ci.sh`나 워크플로를 고치는지는 `[미확인]`이다. 고친다면 같은 파일의 충돌이므로 그 작업이 끝난 뒤에 넣거나, 한 줄 추가임을 알리고 순서를 맞춘다. T1-a(`theme.rs`에 반 칸과 `border`, `legacy` 추가)도 `theme.rs`의 미커밋 변경(+47줄)이 올라간 뒤다. G1은 `main.rs`와 `cli.rs`에 모듈 선언과 CLI 분기를 더하므로 같다.
- **치환(T1-b)의 파일 순서**: 스웜이 건드리지 않는 파일부터 한다. `af_workflow_modal.rs`(291), `agent_config_pane.rs`(250), `settings_pane.rs`(176), `reports_pane.rs`(167), `features/qa/pane.rs`(158), `factory_incidents_pane.rs`(154) `[전달]`. 위 8개 파일은 스웜이 올린 뒤 마지막 묶음으로 돌린다. 리터럴이 가장 많은 `bots_pane.rs`(927)와 `main.rs`(329)가 여기 든다.

### 7.1 슬라이스

| 순서 | id | 내용 | 수락 명령 | 앞 단계 |
|---|---|---|---|---|
| 1 | S0 | 스파이크(§3.1 ①~④, §5.2 ①~④, gpui 최신판 확인). 제품 코드 변경 없음. 결과를 이 문서의 `[미확인]`에 반영 | `sh tools/gallery-spike.sh`가 조건 8개를 PASS/FAIL로 출력 | 없음 |
| 2 | T0-a | `ADR-0008` §3.2 개정, `gpui-direct-design-value`(추가된 줄 검사)와 자체 시험 | `cargo test --manifest-path server-rs/Cargo.toml -p af-adr-lint`. 패널에 `px(13.0)` 한 줄을 더한 변이에서 `sh tools/lint-diff.sh --staged`가 실패하는 출력 | GPUI 스웜의 main 반영 |
| 3 | T0-b | 기준선 파일, `--check-design-tokens`, `check-adr-ci.sh` 2단계 배선 | `sh tools/lint-diff.sh --base origin/main --check-design-tokens` 통과. 기준선 수를 1 올린 변이에서 실패 | T0-a, `af-review-gate` 작업과 순서 확인 |
| 4 | T1-a | `space`의 반 칸, `border::HAIRLINE`, `legacy` 모듈, codemod 도구(`af-desk-tools`의 새 bin, `--report`로 값 × 쓰임새 분류). 도구만 넣고 적용은 다음부터 | `cargo run --manifest-path server-rs/Cargo.toml -p af-desk-tools --bin af-token-codemod -- --report` | T0-b |
| 5 | T1-b… | 파일별 이전(순서는 §7.0). `design_tokens.rs`는 첫 T1-b PR에서 그것을 처음 쓰는 파일과 함께 넣는다. 쓰는 곳 없이 먼저 넣지 않는다. **값을 바꾸지 않는 치환만** 한다. 상수 대입이라 배치가 같다. 파일 하나나 작은 묶음에 PR 하나 | 그 파일의 기준선 수가 0이 된 diff, 기존 레이아웃 시험 16개 통과, G3가 있으면 "바뀐 화면 0" | T1-a |
| 6 | G1 | `gallery` feature, 등록부, 러너(패널 단계), 5크기 × 2테마, 정적 층, `ADR-0026`. 정적 층은 게이트에서 돌고, ubuntu CI에는 대기 목록 증가 금지 규칙만 들어간다(전체 정적 검사의 CI 배선은 G6). 결함이 잦았던 화면 5개부터: 봇 대화, 스레드 컴포저(복구 패널 포함), 프로젝트 헤더, 설정 일반, 봇 추가 모달 | `sh tools/gallery-gate.sh --only '*'`가 항목 수와 실행 시간을 출력(M6 실측). 갤러리를 지운 사본에서 제품 빌드 통과 | S0, GPUI 스웜의 main 반영 |
| 7 | G2 | 트리 수집(D 또는 C), 노드 모델, L01~L03과 selftest. 관측 모드로 건수만 보고. G1에서 타이머 때문에 뺀 Busy 상태를 고정 시계와 함께 `thread.working-card/sending`으로 다시 올린다. 패널 안의 카드 배치는 뒤의 `thread_pane.rs` 포맷 커밋과 함께 올린다(ADR-0026 §2.6) | `--gallery selftest` 전부 검출. 같은 커밋 두 번의 JSON 동일 | G1 |
| 8 | G3 | 좌표 비교(기준 커밋 대조, 캐시), 시트 v1(와이어프레임) | 여백 하나를 바꾼 변이 커밋에서 그 화면만 "바뀜" | G2 |
| 9 | G4 | 전 화면 등록(`unreached-ids.txt` 0줄 후 삭제), 창 단계, L04~L13 강제, L14 관측 | 게이트 `pass`, selftest 전부 검출 | G3 |
| 10 | G5 | 픽셀 캡처, 시트 v2, 승인 기록(§5.5에서 고른 안) | 색 하나를 바꾼 변이에서 `needs-approval`과 digest | S0의 캡처 결과, G3 |
| 11 | G6 | macOS CI 작업. `docs/qa/regression-scenarios.md` §5를 게이트 명령으로 교체 | PR에서 작업이 돌고 시트가 올라온다 | G4 |
| 12 | T2 | `legacy` 값 정리: 글자 크기 6종과 홀수 여백을 눈금으로 당긴다. 값 하나에 PR 하나. 화면이 바뀌므로 시트 승인을 받는다 | 시트 승인 기록, `legacy` 상수 수 감소 | T1 전부, G3(가능하면 G5) |
| 13 | T3 | **엄격 전환**: 기준선 파일 삭제, `legacy` 모듈 삭제와 금지, `ui_components` 예외 삭제. 이 PR이 병합된 시점부터 컴포넌트의 직접 값은 CI에서 0건 | `sh tools/lint-diff.sh --base origin/main --check-design-tokens`가 기준선 없이 통과. 기준선 파일 부재 자체 시험 통과 | T2 |
| 14 | G7 | 겹치는 손 assert와 `LayoutProbe`·`layout_probe` 삭제(§3.5) | `grep -rn layout_probe src`가 0건, 게이트 `pass` | G4 |

- 값이 일찍 오는 순서다. T0-a는 새 리터럴의 유입을 바로 막는다. T1은 갤러리를 기다리지 않는다(값이 같은 치환이므로). G1~G3이 생기면 T2의 "화면이 실제로 얼마나 바뀌나"를 시트로 본다.
- 병렬 작업과의 충돌: 큰 파일의 치환 PR은 다른 기능 PR과 부딪힌다. codemod를 다시 돌릴 수 있게(같은 입력에 같은 출력) 만들고, 충돌이 나면 리베이스하지 않고 최신 main에 다시 돌린다. 파일 하나의 PR은 연 날 병합한다.
- 리뷰는 `REVIEW.md`의 3라운드 상한을 따른다. 치환 PR은 기계 변환이므로 리뷰 대상은 codemod 도구와 표본이다.

### 7.2 분류

| 것 | 분류 | 이유 |
|---|---|---|
| `theme.rs`의 눈금, `design_tokens.rs`, 토큰 적용 트레이트 | 제품 코드(영구) | 디자인 시스템 SSOT(`ADR-0008`) |
| `gpui-direct-design-value` 규칙과 CI 배선 | 영구 규칙 | 결정적 규칙은 프롬프트가 아니라 코드·CI로 강제한다(`ADR-0023`). 모델이 좋아져도 값의 출처는 하나여야 한다 |
| 기준선 파일, `legacy` 모듈, `unreached-ids.txt` | 임시 | 각각 T3, T3, G4에서 삭제 |
| 갤러리 러너, 픽스처, 규칙, 시트, gpui 관측 패치, `tools/gallery-*` | Class B(삭제 가능한 하네스) | 에이전트가 화면을 스스로 확인하지 못하는 것을 메우는 보완이다. `src/gallery/`, cargo feature 하나, CLI 분기 하나, 패치 파일로만 닿고 코어 상태 기계와 원장 경로는 읽지도 쓰지도 않는다 |

삭제 시험: `src/gallery/`와 feature, 패치 파일을 지운 사본에서 제품 빌드와 남은 시험이 통과해야 한다. G1의 수락에 넣었다.

### 7.3 Unship 조건

- gpui가 실제 글자 측정이 되는 트리 조회와 이미지 렌더를 공개 API로 내면 관측 패치를 지운다(등록부와 규칙은 남긴다).
- 프로바이더 CLI나 모델이 렌더 결과를 스스로 확인해 §3.4의 변이 픽스처를 게이트 없이 같은 비율로 잡는 것이 측정되면, 픽셀 비교와 시트부터 걷어 낸다. 측정은 뒤 단계의 평가(§9)가 맡는다.
- 8주 연속으로 게이트가 잡은 위반이 0건이고 M2의 놓친 결함도 0건이면 창 크기·테마 조합을 줄이는 것을 검토한다.
- `ADR-0023`의 정기 점검(메이저 모델·CLI 출시 때, 또는 3~6개월)에 이 항목을 넣는다.

## 8. 위험과 열린 질문

| # | 내용 | 상태 | 대안과 영향 |
|---|---|---|---|
| R1 | 관측 패치가 gpui 판 올림 때 깨진다 | 예상되는 비용 | 패치가 안 붙으면 게이트가 `unavailable`로 실패해 바로 드러난다. 150줄 안팎을 다시 맞춘다. 견디기 어려우면 C(프로브 래퍼)로 물러선다: 포크는 없지만 다는 것을 잊을 수 있고 글자 단위 검사를 잃는다 |
| R2 | D1의 `--config` 패치와 `Cargo.lock` | S0에서 해소(§10.3) | 제품 매니페스트에 직접 걸면 `--locked`가 거부한다. 별도 매니페스트나 워크스페이스 사본에서 걸면 제품 잠금 파일이 그대로다. 둘 중 하나를 G1에서 고른다 |
| R3 | 루트 뷰를 서버 없이 만들 수 있는가 | `[미확인]` | 안 되면 창 단계는 스냅숏 주입 지점을 하나 더하는 제품 코드 변경이 필요하다. 패널 단계만으로도 L01~L13은 돈다 |
| R4 | 숨긴 창의 픽셀 캡처 | S0에서 해소(§10.1 P1~P3, §10.9) | P-b로 숨긴 창을 찍는다. 창을 커서가 닿지 않는 곳에 열지 않으면 호버 때문에 같은 커밋도 픽셀이 달라진다 |
| R5 | GitHub macOS 러너에서 gpui 창이 열리는가, 요금 | `[미확인]` | 자체 러너. 그것도 안 되면 CI는 정적 층만 돌고 렌더 게이트는 로컬 수락 출력으로 남는다(강제력이 약해진다) |
| R6 | 규칙 오탐으로 에이전트가 게이트를 우회하려 든다 | 위험 | 관측 모드 기간을 두고 예외는 규칙의 닫힌 목록에만 둔다. 항목별 끄기는 만들지 않는다. L09·L11·L12·L14가 오탐 후보다 |
| R7 | 치환 PR·새 린트 규칙과 진행 중인 스웜의 충돌 | 위험 | §7.0의 순서. 그래도 잦으면 파일 단위로 짧게 동결한다 |
| R8 | 눈금으로 당기는 T2가 줄바꿈을 바꿔 새 결함을 만든다 | 위험 | T2를 G3 뒤에 두고 값 하나씩 시트로 본다 |
| R9 | 실행 시간이 M6을 넘는다 | `[미확인]` | 픽셀 조합을 먼저 줄인다. 규칙 검사 범위는 줄이지 않는다 |
| R10 | `px(숫자)` 5,370개 중 여백·크기·글자·모서리의 비율 | T1-a에서 확인(`88af0aa8e` 기준) | `af-token-codemod --report`로 셌다. 범위는 `gpui-direct-design-value` 대상 파일 70개(`theme.rs`, `ui_components*`, `gallery/`, 시험 경로 제외)이고, 파일 안의 시험 항목(`#[cfg(test)]`, `#[test]`가 붙은 것)과 `px(0.0)`은 세지 않았다. `design_tokens.rs`는 린트 대상(`dim` 모듈만 제외)이지만 토큰을 정의하는 파일이라 codemod는 보지 않는다. 처음 적은 5,370은 센 범위를 확인하지 못해 이 수와 견주지 않는다. 숫자 하나만 받는 `px(…)`는 5,074개로, 여백 2,988(58.9%), 글자 1,072(21.1%), 크기 479(9.4%), 메서드 인자가 아닌 자리 등 400(7.9%), 모서리 78(1.5%), 줄 높이 57(1.1%)이다. 값이 같은 토큰이 이미 있는 곳은 정식 눈금 2,722곳, `legacy` 1,181곳으로 모두 3,903곳(77%)이고, T1-b가 값을 바꾸지 않고 바로 치환할 수 있는 양이다. 나머지 1,171곳은 크기 473곳, 메서드 인자가 아닌 자리 등 400곳, 눈금에 없는 값 296곳, 줄 높이 22px처럼 같은 값의 토큰이 둘이라 고르지 않은 2곳이다. 크기 473곳은 서로 다른 값이 90가지라 `dim`을 컴포넌트별 하위 모듈로 나누는 안이 맞는지 T1-b 착수 때 정한다. 식 안에 숫자가 든 `px(…)` 28곳과 숫자 헬퍼 1,232곳은 따로 셌다. 헬퍼는 1rem = 16px로 환산했고(src에 `set_rem_size` 호출 없음), 이 환산은 rem 크기에 기대므로 도구는 보고만 하고 치환하지 않는다 |
| R11 | 승인 주체를 기술적으로 가를 수 있는가 | `[미확인]` | §5.5 |

사용자가 정할 것:

1. 요소 트리 수집을 gpui 관측 패치(D)로 가고, 스파이크 실패 시 C로 물러서는 것(§3.1).
2. 기준을 저장하지 않고 기준 커밋과 견주는 것. 저장된 기준 이미지를 원하면 LFS(§5.1).
3. 승인 기록의 위치: PR 본문 + GitHub 승인, 또는 `af`의 사람 승인 경로(§5.5).
4. macOS CI 러너: GitHub 제공 또는 자체 러너(§6).
5. 글자 눈금: 지금의 8단계로 당길지, 11.5를 정식 단계로 올릴지(§4.3).
6. `border_1` 계열을 예외로 둘지, 토큰 호출로 바꿀지(§4.5 E3).
7. Web에 같은 규칙을 거는 시점(§4.8).
8. T0-a를 GPUI 스웜이 main에 올린 뒤로 미루는 것. 지금 넣으면 유입은 하루라도 빨리 막지만 스웜의 커밋이 막힐 수 있다(§7.0).

## 9. 뒤 단계와 맞출 인터페이스

- **가짜 프로바이더·무작위 조작 시험**: 픽스처가 쓰는 상태 타입(`desk_protocol` 스냅숏, `SurfaceState`)이 그 시험이 내보내는 프레임과 같아야 한다. 무작위 조작 뒤의 화면 상태를 덤프해 갤러리 픽스처로 바로 올릴 수 있도록 픽스처는 직렬화되는 순수 자료로 둔다.
- **조합 시나리오 생성**: `docs/qa/desk-feature-map.md`의 `gpui-id:`는 갤러리에서 전부 관측돼야 하고(§2.3), 시나리오는 항목 키의 `<screen>/<state>` 부분을 가리킨다. `StateClass`가 조합의 한 축이 된다.
- **자기 개선 평가**: `--gallery selftest`의 변이 픽스처 묶음과 `violations.json` 형식이 "심은 결함을 잡는가"의 채점 자료가 된다. Unship 판단(§7.3)도 같은 묶음으로 잰다.

## 10. S0 결과

- 실행: 2026-12-05, macOS 27.2.1(26B131), 배율 2.0, cargo 1.94.1. 작업 트리 HEAD `1c2b7368e` 위의 스파이크 커밋. 명령은 `sh tools/gallery-spike.sh`(빌드 캐시가 있을 때 한 번에 23초 안팎). 아래 수치는 1라운드 리뷰 수정 뒤 연속 6회 전체 실행의 결과다(6회 모두 exit 0, 판정 같음). 산출물은 `target/gallery-spike/run/`에 남고 저장소에는 넣지 않는다.
- 저장소에 넣은 것: 관측 패치 `tools/gallery/gpui-observe.patch`, 적용 스크립트 `tools/gallery/apply-gpui-observe.sh`, 스파이크 바이너리 `tools/gallery/spike/`(별도 `[workspace]`, 제품 `src/`의 `icons.rs`·`project_header_bar.rs`·`theme.rs`를 `#[path]`로 읽기만 한다), 창 목록 도우미 `tools/gallery/window-id.swift`, 판정 스크립트 `tools/gallery-spike.sh`. 크레이트 `src/`와 `Cargo.lock`은 바뀌지 않았다.

### 10.1 조건 8개

| # | 조건 | 판정 | 근거 |
|---|---|---|---|
| D1 | 숨긴 창에서 `prepaint_as_root`만으로 트리가 나온다 | PASS | 화면 밖 원점 `(-20000,-20000)`의 `show: false`, `focus: false` 창(`tools/gallery/spike/src/main.rs:24,527-536`)에서 프로젝트 헤더 10조합(5크기 × 2테마) 모두 노드 26개, 그중 글자 노드 10개, 스타일이 붙은 노드 16개 |
| D2 | 지금 시험이 재는 좌표와 0.01px 안에서 같다 | PASS | 같은 실행 안에서 `ProjectHeaderLayoutProbe`의 사각형 110개(묶음 2, 왼쪽 탭 4, 오른쪽 항목 4, id로 찾은 삭제 버튼 1, × 10조합)를 트리 노드와 견줘 좌표 440개의 최대 차이 0.000000(`main.rs:199-209`). 패치하지 않은 gpui로 돈 `tests/project_header_layout.rs`가 찍는 `delete_btn=(x,y,w,h,r)` 10줄이 트리에서 만든 10줄과 바이트 단위로 같다 |
| D3 | 두 번 돌려 JSON이 같다 | PASS | 별개 프로세스 두 번, 254,369바이트 JSON의 sha256 `dabadbd7556d9ae4…`가 같다. 연속 6회 실행에서도 같은 값 |
| D4 | D1 방식이 제품 `Cargo.lock`을 바꾸지 않는다 | PASS(조건부, 아래 10.3) | 별도 매니페스트 + `--config 'patch.crates-io.gpui.path=…'` + 별도 `--target-dir`로 빌드한 뒤에도 제품 `Cargo.lock` sha256 `57965f06c06e72c3…`가 그대로이고 제품 `cargo build --locked`가 통과한다. 같은 패치를 제품 매니페스트에 직접 걸면 `--locked`가 rc=101(`cannot update the lock file`)로 거부하고, 스크립트는 이 rc와 문구를 확인한다. 스파이크의 잠금 파일은 제품 잠금 파일의 sha가 바뀌면 다시 복사한다 |
| P1 | 같은 커밋을 두 번 찍어 99% 이상이 픽셀 0 차이 | PASS(창을 화면 밖 원점에 열 때. §10.9) | P-b(Metal 읽기). 연속 6회 실행 모두 두 프로세스의 40장이 키 집합·줄 수까지 같고 FNV-64 해시가 40/40 같다. 80장 모두 커서가 창 밖에 있었다. 40장의 해시는 서로 모두 다르고 가장 적게 칠한 장도 바탕과 다른 픽셀이 38,790개라 빈 화면이 아니다. 첫 커밋(창 원점 `(0,0)`)에서는 리뷰어 재실행이 33/40으로 실패했다 |
| P2 | 항목 10 × 2테마 × 2크기를 30초 안에 | PASS | 40장(900×640, 1440×900, 배율 2라 1800×1280, 2880×1800)을 디버그 빌드에서 6.2~6.4초(연속 6회) |
| P3 | 창이 나타나지 않고 포커스를 빼앗지 않는다 | PASS | 캡처 창을 붙잡아 둔 동안 스파이크 프로세스의 `CGWindowList` 항목 1개, `onscreen=false`, 크기 0×0. 실행 전체에 걸쳐 0.1초마다 앞쪽 앱의 pid를 78~80번 표본으로 떴고 스파이크 pid가 앞쪽이었던 표본은 0개다(`lsappinfo`). 표본이 비거나, `swift` 도우미가 실패하거나, 창 항목이 0개거나, 붙잡기 신호가 안 오면 FAIL이다. Dock 아이콘이 잠깐 생기는지는 재지 않았다 `[미확인]` |
| P4 | CI 후보 러너에서 돈다 | UNVERIFIED | 이 기계 밖에서 돌리지 않았다. R5와 같다 |

### 10.2 gpui 최신판 확인 (§3.1 마지막 항목)

| 출처 | 판·시점 | 글자 실측 시험 문맥 | 이미지 렌더 | 트리 조회 |
|---|---|---|---|---|
| crates.io `gpui` | 0.2.2(2025-10-22)가 최신. 0.2.1, 0.2.0 뒤로 새 판 없음 | 없음 | 없음 | 없음 |
| Zed `main`(`c486b4eb`, 2026-12-05, 미배포. `crates/gpui/Cargo.toml`의 판 번호는 여전히 0.2.2) | git 의존으로만 쓸 수 있다 | `VisualTestAppContext`(`crates/gpui/src/app/visual_test_context.rs`): 실제 macOS 플랫폼과 실제 글자 시스템. 창은 `(-10000,-10000)`에 `show: true`로 연다 | `Window::render_to_image` → `gpui_apple/src/metal_renderer.rs`의 `render_to_image`/`render_offscreen`(자기 텍스처에 그려 읽음) | 선택자 기반 `debug_bounds`뿐. 전체 트리 공개 API는 찾지 못했다 |
| `gpui-ce` 0.3.0(2026-10-20, 커뮤니티 포크) | `gpui_ce_macos` 등 플랫폼이 별도 크레이트, `rust-version = "1.95"` | `VisualTestAppContext`, `HeadlessAppContext`(`src/app/headless_app_context.rs`) | `Window::render_to_image`(`src/window.rs:3683`, `test-support` feature), macOS는 wgpu 렌더러(`gpui_ce_macos/src/wgpu_renderer.rs:128`) | `debug_bounds` 계열뿐 |

- 판 올림은 지금 답이 아니다. crates.io에는 새 판이 없고, Zed `main`은 플랫폼을 별도 크레이트로 나눈 미배포 코드라 git 의존과 API 이전이 필요하다. `gpui-ce`는 macOS에서도 글자를 Parley로, 그리기를 wgpu로 한다(README "Platform backends", `gpui_ce_macos/src/wgpu_renderer.rs`). 지금 제품은 CoreText와 Metal이라 글자 치수가 바뀌고, 그것 자체가 화면 변경이다. 두 경로 모두 전체 요소 트리는 주지 않으므로 L01~L13을 돌리려면 관측 패치는 여전히 필요하다. 이전 비용은 재지 않았다 `[미확인]`.
- §7.3의 첫 Unship 조건(공개 API로 이미지 렌더)은 Zed `main`에서 절반이 충족됐다. 그 코드가 crates.io에 배포되면 P-b 부분을 지우고 다시 잰다.

### 10.3 D1의 `Cargo.lock` 동작 (R2)

- 같은 판 번호(0.2.2)의 경로 패치를 제품 워크스페이스에 걸면 cargo가 잠금 파일의 `gpui` 항목에서 `source`와 `checksum` 두 줄을 지운다. 다른 패키지의 판은 하나도 바뀌지 않았다(`target/gallery-spike/product-copy`에 워크스페이스를 복사해 `cargo metadata --offline --config …`를 돌린 diff).
- 그래서 `--locked`를 붙이면 제품 매니페스트에 직접 패치를 거는 빌드는 rc=101(`cannot update the lock file … because --locked was passed`)로 멈추고 잠금 파일은 그대로다. `--locked`를 빼면 제품 잠금 파일이 바뀐다.
- 결론: §2.1처럼 갤러리를 제품 크레이트의 feature로 두고 제품 매니페스트에 `--config` 패치를 거는 방식은 제품 잠금 파일을 더럽힌다. 패치 빌드는 제품 매니페스트 밖에서 해야 한다.

| 안 | 영향 범위 | 장점 | 단점 |
|---|---|---|---|
| D1-a 별도 매니페스트(스파이크 방식) | `tools/gallery/` 아래 별도 `[workspace]` 크레이트가 제품 `src/`를 `#[path]`로 읽는다. 제품 쪽 변경 0 | 측정한 방식이다. 제품 잠금 파일·빌드·바이너리에 닿지 않는다. 지우면 끝이다(Class B) | 지금 시험처럼 `#[path]`로 모듈을 끌어오고 `backend` 대역이 필요하다(§1). `main.rs`의 비공개 타입(`CenterMode`)에 닿지 못해 §2.3의 컴파일 층이 약해진다 |
| D1-b 워크스페이스 복사 | 게이트가 `experiments/desk-gpui`를 `target/` 아래로 복사해 그 사본에 패치를 건다. 사본의 잠금 파일만 두 줄 바뀐다 | §2.1의 feature 설계를 그대로 쓴다. 비공개 타입에 닿는다 | 복사 비용(소스 10MB, 측정)과 별도 빌드 캐시. 갤러리 코드가 제품 크레이트 안에 `cfg(feature = "gallery")`로 들어간다 |
| D2 워크스페이스 전체를 패치본으로 | 제품 잠금 파일이 경로 의존이 된다 | 빌드가 하나다 | 제품이 포크에 묶인다. `ADR-0002` §2.3의 Class B 격리에 어긋난다 |

### 10.4 패치의 크기와 성질 (§3.1 D, §5.2 P-b, R1)

- 세는 법: 패치의 추가 줄을 빈 줄까지 센다(`+++` 머리 줄 제외). 1라운드 수정 뒤 값이다.
- 트리 관측: `element.rs` +9(`Drawable::prepaint`에서 노드 진입. 이탈은 `ObserveScope`의 `Drop`이라 되감기 때도 짝이 맞는다), `elements/div.rs` +1(`Interactivity::prepaint`에서 계산된 스타일), `elements/text.rs` +1(`TextLayout::prepaint`에서 글자 정보), `gpui.rs` +2(`#[doc(hidden)] pub mod observe;`), 새 `observe.rs` 중 트리 부분 약 205줄. 합계 약 218줄로 §3.1의 추정(150줄 안팎)보다 크다. 퍼센트 패딩은 부모 내용 상자의 너비, 간격은 자기 내용 상자의 너비·높이를 기준으로 푼다(taffy 0.9.0 `compute/flexbox.rs:174,455`와 같은 기준). 기록기는 스레드 지역 변수이고 `Window::observe_begin`/`observe_take`로 켜고 꺼낸다. 배치 계산을 바꾸는 줄은 없고, D2의 "패치하지 않은 시험과 같은 좌표"가 그 확인이다.
- 픽셀(P-b): `platform/mac/metal_renderer.rs` +71/−4, `platform/mac/window.rs` +11, `platform.rs` +7, `observe.rs` +11, 합계 약 100줄. `draw_primitives`와 `new_command_encoder`의 인자를 drawable에서 그 텍스처로 바꿨다(호출부는 `drawable.texture()`를 넘겨 동작이 같다). 자기 텍스처(`Managed`)에 마지막 프레임의 장면을 그리고 blit 동기화 뒤 `get_bytes`로 읽는다. `MetalRenderer::draw`처럼 인스턴스 버퍼가 모자라면 두 배로 늘려 다시 그리고(256 MiB 상한), 경로 중간 텍스처가 캡처 크기와 다르면 캡처 크기로 맞췄다가 그린 뒤 레이어 크기로 되돌린다. 헤더 화면에는 경로가 없고 버퍼도 넘치지 않아 이 두 분기는 이번 실행에서 돌지 않았다 `[미확인]`. `metal` 0.29의 `get_bytes`가 안전 함수라 패치에 `unsafe` 블록은 없다. 크레이트의 `unsafe_code = "forbid"`와 무관하다.
- 패치 전체: 8개 파일, 추가 318줄(빈 줄 포함). 패치를 빼고 스파이크를 빌드하면 `observe_*` 메서드가 없어 컴파일 오류 7건으로 실패한다(`cargo check`를 패치 없이 돌린 결과). 장치를 끄면 게이트가 실패한다.
- `apply-gpui-observe.sh`는 제품 잠금 파일의 gpui 판이 0.2.2가 아니면 rc=2로 멈춘다(§3.1 "판이 다르면 게이트 실패"). 다시 복사할지는 패치 sha와 원본 gpui 소스 파일 전체의 sha로 정한다.

### 10.5 노드 모델에 대해 확인한 것 (§3.2, §3.3)

- 소스 위치: 디버그 빌드에서 `Div`, `Stateful<Div>`, `Svg` 노드 16개는 `파일:줄:열`이 붙는다(예: 삭제 버튼 `project_header_bar.rs:295:27`). 글자 노드(`&str`, `SharedString`)는 gpui가 위치를 주지 않아 비어 있다(`gpui:src/elements/text.rs:27-29`). 글자의 위치는 부모 노드로 짚는다.
- 계산된 값: 패딩·테두리·간격·모서리는 px로 나온다. 예: 헤더 바 패딩 8/14/8/14, 간격 10×6, 아래 테두리 1. 탭 버튼 패딩 4.5/10, 테두리 1이고 그 안 글자 노드의 왼쪽이 25.0 = 14 + 1 + 10이다. §4.2의 "안쪽 테두리 선" 기준 계산을 트리에서 바로 할 수 있다.
- L11 기준선: 글자 노드마다 첫 줄의 `ascent`·`descent`를 기록한다. gpui는 줄 위쪽 + `(line_height − ascent − descent) / 2` + `ascent`에 기준선을 둔다(`gpui:src/text_system/line.rs:207-208`). 그래서 L11을 세로 중심이 아니라 기준선으로 정의할 수 있다. `[미확인]` 해소.
- 클립: 노드마다 조상 클립(`content_mask`)과 자기 `overflow` 클립을 따로 기록한다. 예: 브랜치 배지 안 글자의 클립 `[15, 47, 138×21]`.
- 크기: 예쁘게 찍은 JSON이 노드당 약 980바이트(260노드 254,369바이트). 1,600장 규모에서는 압축 형식과 캐시가 필요하다 `[추정]`.

### 10.6 P-a, P-c

- P-a: `show: false` 창은 `CGWindowList`에 크기 0×0, `onscreen=false` 항목 하나로만 보이고, 그 id로 `screencapture -x -o -l <id>`를 한 번 돌리자 `could not create image from window`(rc=1)로 실패했다. 권한 창은 뜨지 않았다. `show: true`로 화면 밖에 여는 방식(Zed의 `open_offscreen_window`)은 사용자 화면과 포커스에 닿을 수 있어 돌리지 않았다 `[미확인]`.
- P-c(`screen-capture` feature)는 시험하지 않았다 `[미확인]`. P-b가 조건 ①~③을 통과해 필요가 줄었다.

### 10.7 고른 안

| 결정 | 고른 것 | 근거 |
|---|---|---|
| 트리 수집 | **D1**. 패치 빌드는 제품 매니페스트 밖에서 한다. G1에서 D1-a(별도 매니페스트)와 D1-b(워크스페이스 복사) 중 하나를 고른다 `[결정 필요]` | D1~D3 통과. D4는 제품 매니페스트에 직접 걸면 실패하고 밖에서 걸면 통과한다. C로 물러설 이유가 없다 |
| 픽셀 | **P-b**, 단 갤러리 창은 커서가 닿지 않는 화면 밖 원점에 연다 | 숨긴 창, 권한 없음, 연속 6회 40/40 동일, 40장 6.4초 이내. P-a는 숨긴 창에서 실패했다. 호버는 P-a·P-c에도 같이 걸리므로(§10.9) 대안으로 바꿔도 이 조치는 필요하다. P-d는 P-b가 CI에서 안 될 때의 대안으로 남긴다 |

- P-b를 고르면 패치가 렌더러까지 넓어진다(약 69줄). R1의 비용이 그만큼 늘지만, Zed `main`의 `render_to_image`가 배포되면 이 부분을 먼저 지울 수 있다(§7.3).

### 10.8 남은 `[미확인]`

- P4·R5: GitHub macOS 러너에서 숨긴 창과 Metal 읽기가 되는지, 요금.
- §2.4: macOS 판마다 글꼴 치수가 달라지는지. 호버는 §10.9에서 원인을 확인했지만, 지금 시험 16개(창 원점 `(0,0)`)와 트리 JSON이 호버의 영향을 받는지는 재지 않았다. 트리에는 배경 유무만 기록하고 색은 기록하지 않아 배경색만 바꾸는 호버는 트리에 드러나지 않는다.
- 창 단계(R3), 모달 닫힌 열거형(§2.3), 시계 75곳 중 화면에 드러나는 곳(§2.4)은 S0 범위 밖이다.
- M6: 이번에 잰 것은 헤더 한 화면이다(트리 10조합 17ms, 프로세스 0.6초, 픽셀 40장 6.1~7.9초). 전체 갤러리 시간은 G1에서 잰다.
- Zed `main` 또는 `gpui-ce`로 옮기는 비용.

### 10.9 P1이 재실행에서 흔들린 원인 (1라운드 리뷰)

- 증상: 첫 커밋 `c3bb56b98`에서 리뷰어가 다시 돌리자 `P1 FAIL identical=33/40`이 나왔다. 다른 장은 모두 900×640이었고(`v2` 라이트, `v3` 다크·라이트, `v8` 라이트 등), `v8@900x640/light`는 칠한 픽셀 수도 48,420에서 52,231로 달랐다 `[전달]`.
- 원인: 숨긴 창도 실제 커서 위치를 읽는다. gpui는 창을 만들 때 `mouseLocationOutsideOfEventStream`으로 커서 위치를 가져와(`gpui:src/platform/mac/window.rs:1073-1081`, `gpui:src/window.rs:982`) 히트 테스트에 쓰고(`gpui:src/window.rs:2065`), 히트 테스트가 `.hover(...)` 스타일을 정한다(`gpui:src/window.rs:500-506`). 첫 커밋은 캡처 창을 원점 `(0,0)`에 열었으므로, 커서가 화면 왼쪽 위 헤더 자리에 있으면 그 버튼이 호버 색으로 그려졌다. 헤더의 탭·버튼 6곳에 `.hover`가 있다(`project_header_bar.rs:81,119,169,200,246,306`).
- 확인 실험(`GALLERY_SPIKE_HOVER_AT`, `main.rs`의 `PixelState::hover_at`): 첫 창의 커서 위치로 화면 좌표를 구하고, 다음 창부터 커서가 창 안 `(181,22)`(QA 탭 자리)에 오도록 창 원점을 정수로 옮겨 40장을 찍었다.

| 실행 | 창 원점 | 화면 밖 원점 첫 실행과 해시가 다른 장 | 예 |
|---|---|---|---|
| 화면 밖 원점, 두 번째 | `(-20000,-20000)` | 0/40 | |
| 커서를 QA 탭에 둔 실행 1 | 커서 − `(181,22)` | 27/40 | `v0@900x640/light` 칠한 픽셀 52,547 → 44,965, `v1@1440x900/light` 64,998 → 61,388 |
| 커서를 QA 탭에 둔 실행 2(실행 중 커서가 움직임) | 같음 | 14/40 | 기록된 창 안 커서가 `(124.8,24.3)`~`(274.9,22.8)`로 흩어졌다 |

- 조치: 갤러리 창을 원점 `(-20000,-20000)`에 연다(`main.rs:24`). 이렇게 연 80장에서 기록된 창 안 커서 위치는 모두 창 밖이었고(예: `mouse=20853.3,20995.7`), 스크립트는 커서가 창 안에 있던 장이 하나라도 있으면 P1을 FAIL로 낸다. 화면 밖에 열어도 장면 크기는 1800×1280, 2880×1800 그대로다.
- 흔들릴 다른 원인을 본 결과: 헤더 화면에는 애니메이션, 시계, 커서 깜박임, 비동기 이미지가 없다(`project_header_bar.rs`는 `icons.rs`의 내장 SVG만 쓴다). 캡처는 첫 그리기가 끝난 뒤 `window.defer`에서 마지막 프레임의 장면을 읽는다. 화면 밖 원점으로 바꾼 뒤 연속 6회 실행, 실행마다 두 프로세스에서 40/40이 같았다.
- 남는 위험: 같은 원인이 지금 시험 16개에도 있다. 그 시험들은 창을 `(0,0)`에 연다(예: `tests/project_header_layout.rs`의 `main`). 호버가 크기를 바꾸는 스타일이면 좌표 시험도 커서 위치에 따라 흔들릴 수 있다. 이번에는 재지 않았다 `[미확인]`.

## 11. 결정 기록 (2026-12-05, 사용자)

사용자는 "권장안대로 진행"을 지시했고, 디자인 값은 전부 토큰으로 옮기고 CI로 막으라고 지시했다.

| # | 결정 | 근거 |
|---|---|---|
| 1 | 요소 트리 수집은 D(gpui 관측 패치, D1 격리)로 간다. S0의 ①~③이 실패하면 C(프로브 래퍼)로 물러선다 | §3.1 비교 |
| 2 | 기준 이미지를 저장하지 않고 같은 기계에서 기준 커밋과 현재를 그려 견준다 | §5.1 |
| 3 | 승인 기록 위치는 G5에서 정한다. 이미 정해진 `review-gate-rust-fable52.md` Q11(사람 승인의 증거는 `af` 원장의 사람 주체뿐)과 맞는 `af` 사람 승인 경로를 먼저 검토한다 | §5.5, `design/SPEC/notes/review-gate-rust-fable52.md` Q11(질문 :877, 결정 표 :893) |
| 4 | macOS CI 러너는 G 슬라이스 착수 때 정한다 | 비용과 Metal 지원이 확인되지 않았다 |
| 5 | 글자 눈금은 T1에서 `type_scale::legacy`로 이름만 주고, 어느 단계로 당길지는 T2 착수 때 정한다 | 11.5가 260곳, `UI`(12.5)가 49곳으로 쓰임새가 엇갈린다(§4.3) |
| 6 | `border_1` 계열은 값이 아닌 헬퍼로 허용한다 | §4.4, §4.5 E3 |
| 7 | Web에 같은 규칙을 거는 것은 GPUI T3 뒤 별도 이슈다 | §4.8 |
| 8 | T0-a는 GPUI 스웜의 main 반영(`1c2b7368e`) 뒤라 지금 진행한다 | §7.0 |
