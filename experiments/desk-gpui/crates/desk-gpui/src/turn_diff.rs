use desk_protocol::file_evidence::{FileAction, FileActivity, FileEvidence, FileState};
use gpui::{App, Div, MouseButton, SharedString, div, prelude::*, px, rgb};

use crate::bots_pane::LayoutProbe;
use crate::theme::{ThemePalette, neutral_chip, space, type_scale, well_surface};

fn activity_label(file: &FileActivity) -> String {
    let action = match file.action {
        FileAction::Read => "파일 읽기",
        FileAction::Edit => "파일 수정",
        FileAction::Add => "파일 추가",
        FileAction::Delete => "파일 삭제",
        FileAction::Rename => "이름 변경",
    };
    let state = match file.state {
        FileState::Read => "읽음",
        FileState::Requested => "요청됨",
        FileState::Proposed => "제안됨",
        FileState::Applied => "적용됨",
        FileState::Reported => "봇이 보고함",
        FileState::Failed => "실패",
    };
    format!("{action} ({state})")
}

fn patch_preview(file: &FileActivity) -> (SharedString, bool) {
    match file.patch.as_ref() {
        None if file.patch_truncated => ("변경 내용이 생략되었습니다.".into(), false),
        None => ("저장된 변경 내용이 없습니다.".into(), false),
        Some(text) if text.is_empty() && file.patch_truncated => {
            ("변경 내용이 생략되었습니다.".into(), false)
        }
        Some(text) if text.is_empty() => ("저장된 변경 내용이 비어 있습니다.".into(), false),
        Some(text) => {
            if let Some((end, _)) = text.match_indices('\n').nth(23)
                && end + 1 < text.len()
            {
                return (SharedString::new(&text[..end]), true);
            }
            (SharedString::new(text.clone()), file.patch_truncated)
        }
    }
}

fn observe_children(el: Div, probe: Option<&LayoutProbe>, keys: &'static [&'static str]) -> Div {
    el.when_some(probe.cloned(), |el, probe| {
        el.on_children_prepainted(move |children, _, _| {
            let mut bounds = probe.lock().expect("layout probe");
            bounds.extend(keys.iter().copied().zip(children.iter().copied()));
        })
    })
}

fn display_path(path: &std::sync::Arc<str>) -> SharedString {
    let must_escape = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    if !path.chars().any(must_escape) {
        return SharedString::new(path.clone());
    }
    let mut display = String::with_capacity(path.len());
    for c in path.chars() {
        if must_escape(c) {
            display.extend(c.escape_default());
        } else {
            display.push(c);
        }
    }
    display.into()
}

fn entry(file: &FileActivity, palette: &ThemePalette, probe: Option<&LayoutProbe>) -> Div {
    let (patch, partial) = patch_preview(file);
    let mut row = well_surface(palette)
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .p(px(space::S2U))
        .child(observe_children(div(), probe, &["file-state-text"]).child(activity_label(file)))
        .child(
            observe_children(
                div().w_full().min_w_0().font_family(type_scale::FONT_MONO),
                probe,
                &["file-path-text"],
            )
            .child(display_path(&file.path)),
        )
        .child(
            observe_children(
                div().w_full().min_w_0().text_color(rgb(palette.fg3)),
                probe,
                &["file-patch-text"],
            )
            .when(file.patch.as_ref().is_some_and(|s| !s.is_empty()), |el| {
                el.font_family(type_scale::FONT_MONO)
            })
            .child(patch),
        );
    if partial {
        row = row.child("변경 내용을 일부만 표시합니다.");
    }
    row
}

pub(super) fn render(
    ix: usize,
    evidence: Option<&FileEvidence>,
    expanded: bool,
    palette: &'static ThemePalette,
    probe: Option<&LayoutProbe>,
    toggle: impl Fn(&mut App) + 'static,
) -> Div {
    let root = observe_children(
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S1U))
            .text_color(rgb(palette.fg2))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI)),
        probe,
        &["file-summary", "file-details"],
    );
    let Some(evidence) = evidence.filter(|e| !e.files().is_empty()) else {
        return root.child(if evidence.is_some_and(|e| e.truncated) {
            "파일 기록이 일부 누락되어 표시할 항목이 없습니다."
        } else {
            "저장된 파일 기록이 없습니다."
        });
    };
    let count = evidence.files().len();
    let disclosure = if expanded { "접기" } else { "보기" };
    let label = if evidence.truncated {
        format!("파일 기록 일부 {count}건 {disclosure}")
    } else {
        format!("파일 기록 {count}건 {disclosure}")
    };
    let button = observe_children(neutral_chip(palette, label), probe, &["file-summary-text"])
        .id(("response-file-records", ix))
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(rgb(palette.s2)))
        .focus(|style| style.border_color(rgb(palette.ember)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(cx);
        });
    root.child(button).when(expanded, |root| {
        let rows = evidence.files().iter().map(|f| entry(f, palette, probe));
        root.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .children(rows),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::Item;
    use serde_json::json;

    #[test]
    fn turn_diff_bounds_untrusted_records_without_losing_states_or_empty_patches() {
        let states = [
            "requested",
            "proposed",
            "applied",
            "reported",
            "failed",
            "read",
        ];
        let huge = "한".repeat(2000);
        let mut files: Vec<_> = (0..70).map(|ix| json!({
            "action": if ix == 5 { "read" } else { "edit" }, "state": states[ix % states.len()],
            "path": "한글.rs", "patch": huge,
        })).collect();
        files[0].as_object_mut().unwrap().remove("patch");
        files[1]["patch"] = json!("");
        files[2]["patch"] = json!("+저장된 부분");
        files[2]["patchTruncated"] = json!(true);
        files[63]["action"] = json!("unknown");
        let Item::AssistantMessage(a) = serde_json::from_value(json!({
            "kind":"assistant_message", "status":"completed", "id":"a", "text":"답변",
            "fileEvidence": {"files":files, "truncated":false}
        }))
        .unwrap() else {
            panic!("assistant response missing")
        };
        let evidence = a.file_evidence.unwrap();
        assert!(evidence.truncated);
        let records = evidence.files();
        assert_eq!(records.len(), 63);
        for (file, label) in records.iter().zip([
            "파일 수정 (요청됨)",
            "파일 수정 (제안됨)",
            "파일 수정 (적용됨)",
            "파일 수정 (봇이 보고함)",
            "파일 수정 (실패)",
            "파일 읽기 (읽음)",
        ]) {
            assert_eq!(activity_label(file), label);
        }
        assert_eq!(
            patch_preview(&records[0]),
            ("저장된 변경 내용이 없습니다.".into(), false)
        );
        assert_eq!(
            patch_preview(&records[1]),
            ("저장된 변경 내용이 비어 있습니다.".into(), false)
        );
        assert_eq!(patch_preview(&records[2]), ("+저장된 부분".into(), true));
        let lengths: Vec<_> = records
            .iter()
            .filter_map(|f| f.patch.as_ref().map(|p| p.len()))
            .collect();
        assert_eq!(records[3].patch.as_ref().unwrap().len(), 4095);
        assert!(lengths.iter().sum::<usize>() <= 16_384);
        assert!(lengths.iter().all(|n| *n <= 4096));
        assert!(records.last().unwrap().patch_truncated);
    }
}
