use gpui::{IntoElement, ParentElement, Styled, StyledText, div, px, rgb};

use super::{card_panel, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::selectable_text::{
    ChatTextSelection, SelectableText, context_menu_container, context_menu_danger_item,
    context_menu_disabled_item, context_menu_divider, context_menu_header, context_menu_human_item,
    context_menu_item, context_menu_section_label, context_menu_toggle_item, make_block_id,
    render_copy_chip,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["selectable_text.rs"];
const SAMPLE_PROSE: &str = "변경된 파일의 검증 로그를 확인한 뒤 다음 단계로 진행합니다.";
const LONG_PROSE: &str = "https://ci.internal.example.com/organizations/platform-engineering/runs/20261207-release-check/artifacts/summary.json 결과를 확인해 주세요. 긴 다국어 문단과 URL이 선택 가능한 텍스트 블록 안에서 자연스럽게 줄바꿈되는지 검증합니다.";
const LONG_MENU_REASON: &str =
    "긴급 정지(E-Stop) 상태 또는 상위 작업 잠금이 걸려 있어 지금은 실행할 수 없습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SelectableText, SOURCES;
    "typical", Typical, typical, || sv(&[SAMPLE_PROSE, "✓ 복사됨", "복사"]), None;
    "dense", Dense, dense, || sv(&["메시지 작업", "후속 작업", "작업 중 삭제 불가"]), None;
    "long-text", LongText, long_text, || sv(&[LONG_PROSE, LONG_MENU_REASON]), None;
);

fn build_view(
    fx: &mut FixtureCx,
    body: &'static str,
    show_menu: bool,
    disabled_reason: &'static str,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let focus = fx.app.focus_handle();
    let theme = fx.theme;
    let selection = ChatTextSelection::shared();
    Box::new(move || {
        let block = SelectableText::new(
            make_block_id(1, 0, 0),
            StyledText::new(body),
            selection.clone(),
            focus.clone(),
            theme,
        );
        let chips = div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(render_copy_chip(
                "copy-chip-idle",
                false,
                palette,
                |_, _| {},
            ))
            .child(render_copy_chip("copy-chip-done", true, palette, |_, _| {}));
        let cards_col = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S4U))
            .child(
                card_panel(palette, "선택 가능한 텍스트")
                    .child(block)
                    .child(SelectableText::new(
                        make_block_id(1, 0, 1),
                        StyledText::new("보조 설명 문단을 선택해 복사할 수 있습니다."),
                        selection.clone(),
                        focus.clone(),
                        theme,
                    ))
                    .child(chips),
            )
            .child(
                card_panel(palette, "요약 미리보기")
                    .child(SelectableText::new(
                        make_block_id(1, 0, 2),
                        StyledText::new("핵심 변경 요약과 후속 확인 항목을 함께 표시합니다."),
                        selection.clone(),
                        focus.clone(),
                        theme,
                    ))
                    .child(div().flex().items_center().gap(px(space::S2U)).child(
                        render_copy_chip("copy-chip-summary", false, palette, |_, _| {}),
                    )),
            );
        let mut root = div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(space::S4U))
            .child(cards_col);
        if show_menu {
            let menu = context_menu_container("gallery-ctx-menu", palette)
                .flex_shrink_0()
                .child(context_menu_header("메시지 작업", Some("msg-01"), palette))
                .child(context_menu_section_label("선택 영역", palette))
                .child(context_menu_item(
                    "ctx-copy",
                    "복사",
                    Some("⌘C"),
                    palette,
                    |_, _| {},
                ))
                .child(context_menu_toggle_item(
                    "ctx-diff",
                    "변경 요약 표시",
                    true,
                    palette,
                    |_, _| {},
                ))
                .child(context_menu_divider(palette))
                .child(context_menu_human_item(
                    "ctx-followup",
                    "후속 작업",
                    palette,
                    |_, _| {},
                ))
                .child(context_menu_danger_item(
                    "ctx-delete",
                    "삭제",
                    palette,
                    |_, _| {},
                ))
                .child(context_menu_disabled_item(
                    "작업 중 삭제 불가",
                    disabled_reason,
                    palette,
                ));
            root = root.child(menu);
        }
        root.into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, SAMPLE_PROSE, false, "")
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, SAMPLE_PROSE, true, "응답을 생성 중입니다.")
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_view(fx, LONG_PROSE, true, LONG_MENU_REASON)
}
