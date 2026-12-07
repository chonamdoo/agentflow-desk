use std::sync::Arc;

use desk_protocol::{
    BotTemplateCategory, BotTemplateListing, ImportBundleFile, InstallIntentPreview,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::add_bot_modal::{AddBotModal, AddBotModalMode};
use crate::bot_import_views::{AddBotTab, BotImportPreviewOutcome, ImportInputMode};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["bot_import_views.rs"];
const LONG_IMPORT_ERR: &str = "https://registry.internal.example.com/packs/security-audit-bot/v2/bundle.yaml 번들 서명 검증에 실패했습니다. 커밋 SHA를 확인해 주세요.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(BotImportViews, SOURCES;
    "typical", Typical, typical, || sv(&["봇 가져오기 · 큐레이션 팩", "코드 리뷰 봇"]), None;
    "loading", Empty, loading, || sv(&["봇 가져오기 · 큐레이션 팩", "추천 봇 팩 목록을 불러오는 중입니다…"]), None;
    "paste-empty", Empty, paste_empty, || sv(&["봇 가져오기 · 큐레이션 팩", "설정을 붙여 넣으면 안전 미리보기를 실행할 수 있습니다."]), None;
    "import-preview", Dense, import_preview, || sv(&["봇 가져오기 · 큐레이션 팩", "링크에서 가져오기 (HTTPS 또는 커밋 고정 GitHub blob/raw URL)", "안전 권한 요약 · 보안 감사 봇 팩"]), None;
    "paste-multiline", Dense, paste_multiline, || sv(&["봇 가져오기 · 큐레이션 팩", "YAML (agents.yaml / skills.yaml), BOT.md 또는 JSON 설정 붙여넣기"]), None;
    "blocked", Blocked, blocked, || sv(&["봇 가져오기 · 큐레이션 팩", "외부 링크가 허용 목록에 없습니다."]), None;
    "long-text", LongText, long_text, || sv(&["봇 가져오기 · 큐레이션 팩", LONG_IMPORT_ERR]), None;
);

fn sample_template(id: &str, title: &str, summary: &str) -> BotTemplateListing {
    BotTemplateListing {
        template_id: id.into(),
        pack_id: format!("pack-{id}"),
        pack_version: 1,
        gallery_category: "dev_code".into(),
        title_ko: title.into(),
        summary_ko: summary.into(),
        ..Default::default()
    }
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut AddBotModal) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let modal = fx.app.new(|cx| {
        let mut modal = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        modal.theme_mode = theme;
        modal.state.mode = AddBotModalMode::ImportPack;
        configure(&mut modal);
        modal
    });
    Box::new(move || modal.clone().into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Gallery;
        m.state.import_state.categories = vec![
            BotTemplateCategory {
                id: "all".into(),
                label_ko: "전체".into(),
            },
            BotTemplateCategory {
                id: "dev_code".into(),
                label_ko: "개발·코드".into(),
            },
        ];
        m.state.import_state.templates = vec![
            sample_template("reviewer", "코드 리뷰 봇", "PR 변경점을 점검합니다."),
            sample_template("triage", "이슈 분류 봇", "새 이슈에 라벨을 붙입니다."),
        ];
        m.state.import_state.selected_template_id = Some("reviewer".into());
    })
}

fn loading(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Gallery;
        m.state.import_state.loading_templates = true;
    })
}

fn import_preview(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Import;
        m.state.import_state.import_mode = ImportInputMode::Link;
        m.state
            .import_state
            .url_composer
            .replace_text_in_range(None, "https://github.com/example/bots/blob/abcdef1/BOT.md");
        m.state.import_state.active_preview = Some(BotImportPreviewOutcome {
            title_ko: "보안 감사 봇 팩".into(),
            summary_ko: "읽기 전용 기본값으로 가져옵니다.".into(),
            source_label: "github.com/example/bots".into(),
            policy_epoch: 1,
            blockers: Vec::new(),
            install_preview: serde_json::from_value::<InstallIntentPreview>(serde_json::json!({
                "intentId": "intent-1",
                "format": "pack",
                "pack": {"packId": "audit-pack", "packVersion": 1, "title": "보안 감사 봇 팩", "summary": "읽기 전용 기본값으로 가져옵니다."},
                "forced": {"autonomyLevel": 0, "routinesPaused": true, "scriptsInert": true}
            })).unwrap(),
            files: vec![ImportBundleFile {
                rel_path: "BOT.md".into(),
                content_utf8: Some("# Audit Bot".into()),
                content_base64: None,
            }],
        });
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Import;
        m.state.import_state.import_mode = ImportInputMode::PasteBundle;
        m.state
            .import_state
            .bundle_composer
            .replace_text_in_range(None, "name: blocked-bot");
        m.state.import_state.error_message = Some("외부 링크가 허용 목록에 없습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Import;
        m.state.import_state.import_mode = ImportInputMode::Link;
        m.state.import_state.error_message = Some(LONG_IMPORT_ERR.into());
    })
}

fn paste_empty(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Import;
        m.state.import_state.import_mode = ImportInputMode::PasteBundle;
    })
}

fn paste_multiline(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |m| {
        m.state.active_tab = AddBotTab::Import;
        m.state.import_state.import_mode = ImportInputMode::PasteBundle;
        m.state.import_state.bundle_composer.replace_text_in_range(
            None,
            "---\nname: release-audit-bot\nmode: plan\n---\n# Role\nInspect changes.\n",
        );
    })
}
