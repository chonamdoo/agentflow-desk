use std::sync::Arc;

use desk_protocol::SwarmBatchDetail;
use gpui::{AppContext, ParentElement, ScrollHandle, Styled, div, px};
use serde_json::json;

use super::{centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::swarm_revise_editor::SwarmReviseEditor;
use crate::theme::space;

const SOURCES: &[&str] = &["swarm_revise_editor.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SwarmReviseEditor, SOURCES;
    "typical", Typical, typical, || sv(&["병렬 계획 수정 (승인 전)"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let editor = fx.app.new(|cx| {
        let mut editor = SwarmReviseEditor::new(cx, Arc::new(|_, _, _, _| {}), Arc::new(|| {}));
        editor.set_theme(theme, cx);
        let batch: SwarmBatchDetail = serde_json::from_value(json!({
            "batchId": "batch-demo",
            "planSha": "abc123def456",
            "state": "proposed",
            "baseOid": "0123456789abcdef",
            "slices": [
                {
                    "sliceId": "s1",
                    "ref": "slice-1",
                    "title": "갤러리 정적 검사 연결",
                    "task": "미등록 파일 sources 연결",
                    "ownedPaths": ["experiments/desk-gpui/crates/desk-gpui/src/gallery/"],
                    "acceptanceCommand": "cargo test --locked",
                    "status": "pending"
                },
                {
                    "sliceId": "s2",
                    "ref": "slice-2",
                    "title": "누락 예시 추가",
                    "task": "컴포넌트 예시 작성",
                    "ownedPaths": ["experiments/desk-gpui/crates/desk-gpui/src/gallery/fixtures/"],
                    "acceptanceCommand": "sh tools/lint-diff.sh --staged",
                    "status": "pending"
                }
            ]
        }))
        .expect("gallery swarm batch detail");
        editor.open_for_batch("proj-demo".to_string(), &batch, 1, cx);
        editor
    });
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let content = div()
            .w_full()
            .max_w(px(720.0))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(editor.clone());
        centered_scroll("gallery-swarm-revise-scroll", &scroll, theme, content)
    })
}
