use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, Render, ShapedLine,
    StatefulInteractiveElement, Styled, UTF16Selection, Window, div, prelude::*, px, rgb, rgba,
    size,
};

use crate::composer::{
    ComposerBuffer, SingleLineInputContent, SingleLineInputStyle, paint_single_line_input,
    request_single_line_input_layout, shape_single_line_input,
};
use crate::icons::{IconName, icon_svg};
use crate::settings_pane::SettingsTab;
use crate::theme::{ThemePalette, component_size, nara_layout, radius, space, type_scale};
use crate::ui_components::nara::{NaraDesktopTier, NaraDisplayLang, UiCopyKey};
use crate::{SettingsLink, SettingsPage};

const SETTINGS_SEARCH_INPUT_HEIGHT_PX: f32 = component_size::CONTROL_SM;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SettingsOverlayLayout {
    pub(crate) tier: NaraDesktopTier,
    pub(crate) single_column: bool,
    pub(crate) width_px: f32,
    pub(crate) height_px: f32,
    pub(crate) nav_width_px: f32,
}

pub(crate) fn compute_settings_overlay_layout(
    viewport_width: f32,
    viewport_height: f32,
) -> SettingsOverlayLayout {
    let vw = if viewport_width.is_finite() {
        viewport_width.max(nara_layout::ZERO_PX)
    } else {
        nara_layout::SETTINGS_OVERLAY_WIDTH_PX
    };
    let vh = if viewport_height.is_finite() {
        viewport_height.max(nara_layout::ZERO_PX)
    } else {
        nara_layout::SETTINGS_OVERLAY_HEIGHT_PX
    };
    let tier = NaraDesktopTier::from_viewport(vw, vh);
    let single_column = tier == NaraDesktopTier::Narrow
        || vw <= nara_layout::SETTINGS_OVERLAY_SINGLE_COL_WIDTH_PX
        || vh <= nara_layout::SETTINGS_OVERLAY_SINGLE_COL_HEIGHT_PX;
    let margin = nara_layout::SETTINGS_OVERLAY_MARGIN_PX;
    let width_px = (vw - margin * 2.0)
        .max(nara_layout::ZERO_PX)
        .min(nara_layout::SETTINGS_OVERLAY_WIDTH_PX);
    let height_px = (vh - margin * 2.0)
        .max(nara_layout::ZERO_PX)
        .min(nara_layout::SETTINGS_OVERLAY_HEIGHT_PX);
    let nav_width_px = if single_column {
        width_px
    } else {
        nara_layout::SETTINGS_OVERLAY_NAV_WIDTH_PX.min(width_px)
    };
    SettingsOverlayLayout {
        tier,
        single_column,
        width_px,
        height_px,
        nav_width_px,
    }
}

pub(crate) fn settings_link_keywords(page: SettingsPage) -> &'static str {
    match page {
        SettingsPage::Native(SettingsTab::General) => {
            "일반 화면 언어 테마 다크 라이트 색상 압축 대화 말투 개인정보 기기 권한 진단 미리보기 사용 통계 검색 범위 general appearance theme dark light language compaction privacy permissions diagnostics telemetry search scope"
        }
        SettingsPage::Native(SettingsTab::Media) => {
            "알림 말하기 음성 받아쓰기 이미지 생성 media voice dictation alert notification image"
        }
        SettingsPage::Native(SettingsTab::Shortcuts) => "단축키 키보드 shortcuts keyboard hotkey",
        SettingsPage::Native(SettingsTab::Models) => {
            "프로바이더 계정 모델 로그인 구독 추가 provider account model login subscription"
        }
        SettingsPage::Native(SettingsTab::CodeReview) => {
            "코드 리뷰 병렬 라운드 슬롯 code review parallel"
        }
        SettingsPage::ReviewOutcomes => "코드 리뷰 평가 결과 후속 review outcomes",
        SettingsPage::Native(SettingsTab::Environment) => {
            "권한 안전 프로젝트 환경 시크릿 github permission safety environment secret"
        }
        SettingsPage::Bots => "봇 관리 프로필 색상 캐릭터 bot profile avatar",
        SettingsPage::Flow => {
            "작업 흐름 에이전트 예약 일정 팩토리 자동화 workflow agent schedule routine factory automation"
        }
        SettingsPage::Connections => {
            "연결 도구 mcp 메신저 이메일 채널 외부 봇 connection channel mail external bot"
        }
        SettingsPage::Usage => "사용량 예산 한도 토큰 비용 리포트 usage budget quota token cost",
        SettingsPage::Devices => {
            "휴대폰 기기 qr 페어링 원격 tailscale 연결 phone device pairing remote"
        }
        SettingsPage::Native(SettingsTab::UpdatesNetwork) => {
            "서버 업데이트 네트워크 버전 진단 문제 해결 server update network diagnostics"
        }
        SettingsPage::Native(SettingsTab::About) => {
            "정보 버전 오픈소스 고지 라이선스 개인정보 진단 도움말 기타 about version notices license privacy diagnostics"
        }
    }
}

pub(crate) fn filter_settings_groups<'a>(
    links: &'a [SettingsLink],
    query: &str,
    lang: NaraDisplayLang,
    parallel_review_ok: bool,
    current_page: SettingsPage,
) -> Vec<(&'static str, Vec<&'a SettingsLink>)> {
    let needle = query.trim().to_lowercase();
    let mut groups: Vec<(&'static str, Vec<&'a SettingsLink>)> = Vec::new();
    for link in links {
        if !parallel_review_ok
            && link.page == SettingsPage::Native(SettingsTab::CodeReview)
            && current_page != link.page
        {
            continue;
        }
        if !needle.is_empty() {
            let group_ko = link.group_label(NaraDisplayLang::Ko);
            let group_en = link.group_label(NaraDisplayLang::En);
            let title_ko = link.title_label(NaraDisplayLang::Ko);
            let title_en = link.title_label(NaraDisplayLang::En);
            let detail_ko = link.detail_label(NaraDisplayLang::Ko);
            let detail_en = link.detail_label(NaraDisplayLang::En);
            let keywords = settings_link_keywords(link.page);
            let matches = [
                group_ko, group_en, title_ko, title_en, detail_ko, detail_en, keywords,
            ]
            .iter()
            .any(|text| text.to_lowercase().contains(&needle));
            if !matches {
                continue;
            }
        }
        let group_label = link.group_label(lang);
        if let Some((_, items)) = groups.iter_mut().find(|(label, _)| *label == group_label) {
            items.push(link);
        } else {
            groups.push((group_label, vec![link]));
        }
    }
    groups
}

pub(crate) fn render_settings_overlay_shell(
    content: AnyElement,
    layout: SettingsOverlayLayout,
    palette: &'static ThemePalette,
    on_backdrop_click: impl Fn(&mut App) + 'static,
) -> gpui::Stateful<Div> {
    let margin = nara_layout::SETTINGS_OVERLAY_MARGIN_PX;
    let modal = div()
        .id("settings-overlay-modal")
        .w(px(layout.width_px))
        .h(px(layout.height_px))
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_row()
        .overflow_hidden()
        .rounded(px(radius::XL))
        .bg(rgb(palette.bg))
        .text_color(rgb(palette.fg))
        .shadow(palette.lift_3())
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(content);

    div()
        .id("settings-overlay-backdrop")
        .absolute()
        .inset_0()
        .w_full()
        .h_full()
        .overflow_hidden()
        .occlude()
        .bg(rgba(palette.scrim))
        .flex()
        .items_center()
        .justify_center()
        .p(px(margin))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            on_backdrop_click(cx);
        })
        .child(modal)
}

pub(crate) struct SettingsSearchInput {
    pub(crate) focus_handle: FocusHandle,
    composer: ComposerBuffer,
    display_lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    bounds: Option<Bounds<Pixels>>,
    caret_x: Option<Pixels>,
}

impl SettingsSearchInput {
    pub(crate) fn new(palette: &'static ThemePalette, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            composer: ComposerBuffer::new(),
            display_lang: NaraDisplayLang::Ko,
            palette,
            bounds: None,
            caret_x: None,
        }
    }

    pub(crate) fn set_appearance(&mut self, palette: &'static ThemePalette, lang: NaraDisplayLang) {
        self.palette = palette;
        self.display_lang = lang;
    }

    pub(crate) fn query(&self) -> &str {
        self.composer.text()
    }

    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.composer.text().is_empty() {
            self.composer = ComposerBuffer::new();
            cx.notify();
        }
    }

    pub(crate) fn finalize_composition(&mut self, cx: &mut Context<Self>) {
        if self.composer.is_composing() {
            self.composer.unmark_text();
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };

        if primary && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let single = text.replace(['\r', '\n'], "");
                self.composer.replace_text_in_range(None, &single);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("a") {
            self.composer.select_all();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("c") {
            cx.write_to_clipboard(ClipboardItem::new_string(self.composer.text().to_string()));
            cx.stop_propagation();
            return;
        }
        if self.composer.is_composing() {
            return;
        }

        match key {
            "backspace" => {
                self.composer.backspace();
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                self.composer.delete();
                cx.notify();
                cx.stop_propagation();
            }
            "left" => {
                self.composer.move_left();
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.composer.move_right();
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.composer.move_home();
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.composer.move_end();
                cx.notify();
                cx.stop_propagation();
            }
            "escape" => {
                if !self.composer.text().is_empty() {
                    self.composer = ComposerBuffer::new();
                    cx.notify();
                    cx.stop_propagation();
                } else {
                    window.blur();
                }
            }
            _ => {
                if let Some(ch) = &event.keystroke.key_char
                    && !mods.control
                    && !mods.platform
                    && !mods.alt
                    && !ch.chars().all(|c| c.is_control())
                {
                    let clean = ch.replace(['\r', '\n'], "");
                    self.composer.replace_text_in_range(None, &clean);
                    cx.notify();
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Focusable for SettingsSearchInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SettingsSearchInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_text_in_range(range_utf16, &single);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_and_mark_text_in_range(
            range_utf16,
            &single,
            new_selected_range_utf16,
        );
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.bounds.unwrap_or(element_bounds);
        let x = self.caret_x.unwrap_or_else(|| base.left());
        Some(Bounds::new(
            Point::new(x, base.top() + px(space::S1U)),
            size(px(space::S0_5U), px(space::S4U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct SettingsSearchElement {
    entity: Entity<SettingsSearchInput>,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_focused: bool,
}

impl IntoElement for SettingsSearchElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl SettingsSearchElement {
    fn style() -> SingleLineInputStyle {
        SingleLineInputStyle {
            height: SETTINGS_SEARCH_INPUT_HEIGHT_PX,
            font_size: type_scale::UI,
            line_height: type_scale::LH_UI,
            pad_x: 0.0,
            pad_y: space::S1_5U,
            caret_height: type_scale::LH_UI,
        }
    }
}

impl Element for SettingsSearchElement {
    type RequestLayoutState = ();
    type PrepaintState = (ShapedLine, Pixels);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (
            request_single_line_input_layout(SETTINGS_SEARCH_INPUT_HEIGHT_PX, window, cx),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (shaped, caret_x) = shape_single_line_input(
            bounds,
            SingleLineInputContent {
                palette: self.palette,
                placeholder: self.placeholder,
                text: &self.text,
                masked: false,
                selected: &self.selected,
                marked: self.marked.as_ref(),
            },
            Self::style(),
            window,
        );
        self.entity.update(cx, |input, _| {
            input.bounds = Some(bounds);
            input.caret_x = Some(caret_x);
        });
        (shaped, caret_x)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.entity.read(cx).focus_handle.clone();
        if self.is_focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.entity.clone()),
                cx,
            );
        }
        paint_single_line_input(
            bounds,
            prepaint.0.clone(),
            &self.text,
            false,
            self.selected.end,
            self.is_focused,
            self.palette,
            Self::style(),
            window,
            cx,
        );
    }
}

impl Render for SettingsSearchInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let is_focused = self.focus_handle.is_focused(window);
        let has_text = !self.composer.text().is_empty();
        let placeholder = UiCopyKey::ShellSettingsSearch.text(self.display_lang);
        let element = SettingsSearchElement {
            entity: cx.entity(),
            palette,
            placeholder,
            text: self.composer.text().to_string(),
            selected: self.composer.selected_range(),
            marked: self.composer.marked_range(),
            is_focused,
        };

        div()
            .id("settings-search-input")
            .w_full()
            .h(px(SETTINGS_SEARCH_INPUT_HEIGHT_PX))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .px(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(if is_focused {
                palette.active_border()
            } else {
                rgba(palette.line).into()
            })
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .child(icon_svg(
                IconName::Search,
                component_size::ICON_SM,
                rgb(palette.fg3).into(),
            ))
            .child(div().flex_1().min_w_0().child(element))
            .when(has_text, |row| {
                row.child(
                    div()
                        .id("settings-search-clear")
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.clear(cx);
                            this.focus_handle.focus(window);
                        }))
                        .child(icon_svg(
                            IconName::Close,
                            component_size::ICON_SM,
                            rgb(palette.fg3).into(),
                        )),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SETTINGS_LINKS;

    #[test]
    fn overlay_layout_folds_from_three_panes_to_one() {
        let wide = compute_settings_overlay_layout(1440.0, 900.0);
        assert_eq!(wide.tier, NaraDesktopTier::Wide);
        assert!(!wide.single_column);
        assert_eq!(wide.width_px, nara_layout::SETTINGS_OVERLAY_WIDTH_PX);
        assert_eq!(wide.height_px, nara_layout::SETTINGS_OVERLAY_HEIGHT_PX);
        assert_eq!(
            wide.nav_width_px,
            nara_layout::SETTINGS_OVERLAY_NAV_WIDTH_PX
        );

        let medium = compute_settings_overlay_layout(960.0, 720.0);
        assert_eq!(medium.tier, NaraDesktopTier::Medium);
        assert!(!medium.single_column);
        assert!(medium.width_px <= 960.0 - nara_layout::SETTINGS_OVERLAY_MARGIN_PX * 2.0);
        assert!(medium.nav_width_px < medium.width_px);

        let narrow_w = compute_settings_overlay_layout(720.0, 640.0);
        assert!(narrow_w.single_column);
        assert_eq!(narrow_w.nav_width_px, narrow_w.width_px);

        let narrow_h = compute_settings_overlay_layout(900.0, 540.0);
        assert!(narrow_h.single_column);

        let tiny = compute_settings_overlay_layout(280.0, 300.0);
        assert!(tiny.single_column);
        assert_eq!(
            tiny.width_px,
            280.0 - nara_layout::SETTINGS_OVERLAY_MARGIN_PX * 2.0
        );
        assert_eq!(
            tiny.height_px,
            300.0 - nara_layout::SETTINGS_OVERLAY_MARGIN_PX * 2.0
        );
        assert_eq!(tiny.nav_width_px, tiny.width_px);
    }

    #[test]
    fn settings_groups_follow_nara_four_sections_with_devices_under_connections() {
        let groups = filter_settings_groups(
            SETTINGS_LINKS,
            "",
            NaraDisplayLang::Ko,
            true,
            SettingsPage::Native(SettingsTab::General),
        );
        let labels: Vec<&str> = groups.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, vec!["나", "일하기", "연결", "기타"]);
        let connections = groups
            .iter()
            .find(|(label, _)| *label == "연결")
            .expect("connections group");
        assert!(
            connections
                .1
                .iter()
                .any(|link| link.page == SettingsPage::Devices)
        );
    }

    #[test]
    fn search_filters_by_keywords_and_respects_parallel_review_gate() {
        let qr = filter_settings_groups(
            SETTINGS_LINKS,
            "qr",
            NaraDisplayLang::Ko,
            false,
            SettingsPage::Native(SettingsTab::General),
        );
        assert_eq!(qr.len(), 1);
        assert_eq!(qr[0].0, "연결");
        assert_eq!(qr[0].1[0].page, SettingsPage::Devices);

        let budget = filter_settings_groups(
            SETTINGS_LINKS,
            "예산",
            NaraDisplayLang::Ko,
            false,
            SettingsPage::Native(SettingsTab::General),
        );
        assert_eq!(budget.len(), 1);
        assert_eq!(budget[0].1[0].page, SettingsPage::Usage);

        let review_hidden = filter_settings_groups(
            SETTINGS_LINKS,
            "코드 리뷰",
            NaraDisplayLang::Ko,
            false,
            SettingsPage::Native(SettingsTab::General),
        );
        assert!(
            review_hidden
                .iter()
                .flat_map(|(_, items)| items.iter())
                .all(|link| link.page != SettingsPage::Native(SettingsTab::CodeReview))
        );

        let about = filter_settings_groups(
            SETTINGS_LINKS,
            "오픈소스",
            NaraDisplayLang::Ko,
            false,
            SettingsPage::Native(SettingsTab::General),
        );
        assert_eq!(about.len(), 1);
        assert_eq!(about[0].0, "기타");
        assert_eq!(about[0].1[0].page, SettingsPage::Native(SettingsTab::About));

        let empty = filter_settings_groups(
            SETTINGS_LINKS,
            "존재하지않는설정키워드",
            NaraDisplayLang::Ko,
            true,
            SettingsPage::Native(SettingsTab::General),
        );
        assert!(empty.is_empty());
    }
}
