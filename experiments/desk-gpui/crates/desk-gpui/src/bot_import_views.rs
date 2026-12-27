use crate::theme::dim;
use crate::ui_components::{
    render_fixed_wrap_row_tight, render_row_between_clamped, render_wrap_row_tight,
};
use std::sync::Arc;

use desk_protocol::{
    BotRolePack, BotTemplateCategory, BotTemplateListing, BotTemplatesResponse, ImportBundleFile,
    InstallIntentPreview,
};
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, ParentElement, Styled, div,
    prelude::*, px, rgb, rgba,
};

use crate::add_bot_modal::{AddBotField, AddBotModal};
use crate::composer::ComposerBuffer;
use crate::theme::{
    ThemePalette, border, danger_pill_colors, primary_action_style, radius, space, type_scale,
};

pub type LoadTemplatesHandler = Arc<dyn Fn() + Send + Sync>;
pub type LoadRolePacksHandler = Arc<dyn Fn() + Send + Sync>;
pub type PreviewTemplateHandler = Arc<dyn Fn(String, u32) + Send + Sync>;
pub type PreviewLinkImportHandler =
    Arc<dyn Fn(String, Option<String>, Option<String>) + Send + Sync>;
pub type PreviewBundleImportHandler =
    Arc<dyn Fn(String, Option<String>, Option<String>) + Send + Sync>;
pub type CommitBotImportHandler =
    Arc<dyn Fn(InstallIntentPreview, Vec<ImportBundleFile>, u64) + Send + Sync>;
pub type CreateInstallApprovalHandler = Arc<dyn Fn(InstallIntentPreview, u64) + Send + Sync>;
pub type ApproveCommitInstallHandler =
    Arc<dyn Fn(InstallIntentPreview, Vec<ImportBundleFile>, String, u64) + Send + Sync>;

#[derive(Clone, Default)]
pub struct AddBotImportHandlers {
    pub on_load_templates: Option<LoadTemplatesHandler>,
    pub on_load_role_packs: Option<LoadRolePacksHandler>,
    pub on_preview_template: Option<PreviewTemplateHandler>,
    pub on_preview_link: Option<PreviewLinkImportHandler>,
    pub on_preview_bundle: Option<PreviewBundleImportHandler>,
    pub on_create_approval: Option<CreateInstallApprovalHandler>,
    pub on_approve_commit: Option<ApproveCommitInstallHandler>,
    pub on_commit_import: Option<CommitBotImportHandler>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddBotTab {
    #[default]
    Gallery,
    Import,
    Create,
}

impl AddBotTab {
    pub const ALL: [Self; 3] = [Self::Gallery, Self::Import, Self::Create];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gallery => "갤러리",
            Self::Import => "봇 가져오기 (링크에서)",
            Self::Create => "직접 만들기",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ImportInputMode {
    #[default]
    Link,
    PasteBundle,
}

impl ImportInputMode {
    pub const ALL: [Self; 2] = [Self::Link, Self::PasteBundle];

    pub fn label(self) -> &'static str {
        match self {
            Self::Link => "링크에서 (URL·GitHub)",
            Self::PasteBundle => "YAML·BOT.md 붙여넣기",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BotImportPreviewOutcome {
    pub title_ko: String,
    pub summary_ko: String,
    pub source_label: String,
    pub policy_epoch: u64,
    pub blockers: Vec<String>,
    pub install_preview: InstallIntentPreview,
    pub files: Vec<ImportBundleFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingInstallApproval {
    pub approval_id: String,
    pub intent_id: String,
    pub preview_sha256: String,
    pub policy_epoch: u64,
}

#[derive(Debug, Clone, Default)]
pub struct GalleryImportState {
    pub templates: Vec<BotTemplateListing>,
    pub categories: Vec<BotTemplateCategory>,
    pub role_packs: Vec<BotRolePack>,
    pub loading_role_packs: bool,
    pub role_packs_error: Option<String>,
    pub selected_category: String,
    pub selected_template_id: Option<String>,
    pub loading_templates: bool,
    pub preview_loading: bool,
    pub creating_approval: bool,
    pub committing: bool,
    pub pending_approval: Option<PendingInstallApproval>,
    pub error_message: Option<String>,
    pub search_composer: ComposerBuffer,
    pub import_mode: ImportInputMode,
    pub url_composer: ComposerBuffer,
    pub sha256_composer: ComposerBuffer,
    pub bundle_composer: ComposerBuffer,
    pub selected_agent_slug: Option<String>,
    pub active_preview: Option<BotImportPreviewOutcome>,
}

impl GalleryImportState {
    pub fn reset(&mut self) {
        if self.selected_category.is_empty() {
            self.selected_category = "all".to_string();
        }
        self.selected_template_id = None;
        self.preview_loading = false;
        self.creating_approval = false;
        self.committing = false;
        self.pending_approval = None;
        self.error_message = None;
        self.selected_agent_slug = None;
        self.active_preview = None;
    }

    pub fn clear_preview(&mut self) {
        self.active_preview = None;
        self.preview_loading = false;
        self.creating_approval = false;
        self.committing = false;
        self.pending_approval = None;
        self.error_message = None;
    }

    pub fn clear_pending_approval(&mut self) {
        self.creating_approval = false;
        self.pending_approval = None;
    }

    pub fn apply_commit_error(&mut self, err: String) {
        self.committing = false;
        self.clear_pending_approval();
        self.error_message = Some(err);
    }

    pub fn has_matching_pending_approval(&self) -> bool {
        let (Some(preview), Some(pending)) = (&self.active_preview, &self.pending_approval) else {
            return false;
        };
        pending.intent_id == preview.install_preview.intent_id
            && pending.preview_sha256 == preview.install_preview.preview_sha256
            && pending.policy_epoch == preview.policy_epoch
            && !pending.approval_id.trim().is_empty()
    }

    pub fn apply_approval_created(
        &mut self,
        intent_id: &str,
        preview_sha256: &str,
        policy_epoch: u64,
        result: Result<desk_protocol::InstallApprovalRecord, String>,
    ) {
        self.creating_approval = false;
        let matches_active = self.active_preview.as_ref().is_some_and(|preview| {
            preview.install_preview.intent_id == intent_id
                && preview.install_preview.preview_sha256 == preview_sha256
                && preview.policy_epoch == policy_epoch
        });
        if !matches_active {
            return;
        }
        match result {
            Ok(record) if !record.approval_id.trim().is_empty() => {
                self.pending_approval = Some(PendingInstallApproval {
                    approval_id: record.approval_id,
                    intent_id: intent_id.to_string(),
                    preview_sha256: preview_sha256.to_string(),
                    policy_epoch,
                });
                self.error_message = None;
            }
            Ok(_) => {
                self.pending_approval = None;
                self.error_message = Some("설치 승인 식별자가 비어 있습니다.".to_string());
            }
            Err(err) => {
                self.pending_approval = None;
                self.error_message = Some(err);
            }
        }
    }

    pub fn active_categories(&self) -> Vec<(String, String)> {
        if !self.categories.is_empty() {
            return self
                .categories
                .iter()
                .map(|c| (c.id.clone(), c.label_ko.clone()))
                .collect();
        }
        default_korean_categories()
    }

    pub fn filtered_templates(&self) -> Vec<&BotTemplateListing> {
        let cat = if self.selected_category.is_empty() {
            "all"
        } else {
            self.selected_category.as_str()
        };
        let query = self.search_composer.text().trim().to_ascii_lowercase();
        self.templates
            .iter()
            .filter(|tpl| cat == "all" || tpl.gallery_category == cat)
            .filter(|tpl| {
                if query.is_empty() {
                    return true;
                }
                tpl.title_ko.to_ascii_lowercase().contains(&query)
                    || tpl.summary_ko.to_ascii_lowercase().contains(&query)
                    || tpl.pack_id.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn has_preview_input(&self) -> bool {
        match self.import_mode {
            ImportInputMode::Link => !self.url_composer.text().trim().is_empty(),
            ImportInputMode::PasteBundle => !self.bundle_composer.text().trim().is_empty(),
        }
    }

    pub fn can_approve(&self) -> bool {
        if self.committing || self.creating_approval || self.preview_loading {
            return false;
        }
        let Some(preview) = &self.active_preview else {
            return false;
        };
        if !preview.blockers.is_empty() || preview.files.is_empty() {
            return false;
        }
        preview.install_preview.validate_forced_t1().is_ok()
    }

    pub fn apply_templates_result(&mut self, result: Result<BotTemplatesResponse, String>) {
        self.loading_templates = false;
        match result {
            Ok(resp) => {
                let packs = resp.effective_role_packs().to_vec();
                self.categories = resp.categories;
                self.templates = resp.templates;
                if !packs.is_empty() {
                    self.role_packs = packs;
                    self.loading_role_packs = false;
                    self.role_packs_error = None;
                }
                if self.selected_category.is_empty() {
                    self.selected_category = "all".to_string();
                }
                self.error_message = None;
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
    }

    pub fn apply_role_packs_result(&mut self, result: Result<Vec<BotRolePack>, String>) {
        self.loading_role_packs = false;
        match result {
            Ok(packs) => {
                self.role_packs = packs;
                self.role_packs_error = None;
            }
            Err(err) => {
                self.role_packs_error = Some(err);
            }
        }
    }

    pub fn apply_preview_result(&mut self, result: Result<Box<BotImportPreviewOutcome>, String>) {
        self.preview_loading = false;
        self.creating_approval = false;
        self.pending_approval = None;
        match result {
            Ok(outcome) => {
                self.error_message = None;
                self.active_preview = Some(*outcome);
            }
            Err(err) => {
                self.active_preview = None;
                self.error_message = Some(err);
            }
        }
    }
}

pub fn default_korean_categories() -> Vec<(String, String)> {
    vec![
        ("all".to_string(), "전체".to_string()),
        ("dev_code".to_string(), "개발·코드".to_string()),
        ("release_ci".to_string(), "릴리스·CI".to_string()),
        ("support_triage".to_string(), "지원·분류".to_string()),
        ("planning_docs".to_string(), "기획·문서".to_string()),
        ("ops_incident".to_string(), "운영·장애".to_string()),
        (
            "personal_channels".to_string(),
            "개인 비서·채널".to_string(),
        ),
    ]
}

pub fn render_gallery_tab(
    modal: &AddBotModal,
    palette: &'static ThemePalette,
    is_focused: bool,
    caret_visible: bool,
    cx: &mut Context<AddBotModal>,
) -> Div {
    let import_state = &modal.state.import_state;
    let categories = import_state.active_categories();
    let current_cat = if import_state.selected_category.is_empty() {
        "all".to_string()
    } else {
        import_state.selected_category.clone()
    };

    let mut cat_row = render_fixed_wrap_row_tight();
    for (cat_id, label_ko) in categories {
        let active = current_cat == cat_id;
        let click_cat = cat_id.clone();
        cat_row = cat_row.child(
            div()
                .id(gpui::SharedString::from(format!("tpl-cat-{cat_id}")))
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(if active {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(if active {
                    palette.active_border()
                } else {
                    rgba(palette.line2)
                })
                .text_size(px(type_scale::legacy::T12))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.import_state.selected_category = click_cat.clone();
                    cx.notify();
                }))
                .child(label_ko),
        );
    }

    let search_input = modal.render_input_box(
        AddBotField::TemplateSearch,
        "예: 브리프, PR 정리, 장애 분류, 회의록",
        palette,
        is_focused,
        caret_visible,
        cx,
    );

    let filtered = import_state.filtered_templates();
    let total_count = import_state.templates.len();
    let mut grid_body = div()
        .w_full()
        .py(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));

    if import_state.loading_templates && total_count == 0 {
        grid_body = grid_body.child(
            div()
                .px(px(space::S3U))
                .py(px(space::S4U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child("추천 봇 팩 목록을 불러오는 중입니다…"),
        );
    } else if filtered.is_empty() {
        grid_body = grid_body.child(
            div()
                .px(px(space::S3U))
                .py(px(space::S4U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child("조건에 맞는 추천 봇 템플릿이 없습니다."),
        );
    } else {
        for tpl in filtered.into_iter().take(40) {
            let tpl_id = tpl.template_id.clone();
            let tpl_version = tpl.pack_version.max(1);
            let is_selected =
                import_state.selected_template_id.as_deref() == Some(&tpl.template_id);
            let setup_badge = if tpl.needs_setup {
                "연동 설정 필요"
            } else {
                "바로 시작"
            };
            let source_badge = if tpl.source.as_deref() == Some("openbot") {
                Some("커뮤니티 팩")
            } else {
                None
            };

            let mut badges = div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1U));
            if let Some(src) = source_badge {
                badges = badges.child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(palette.s3))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .child(src),
                );
            }
            badges = badges.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.s3))
                    .text_size(px(type_scale::XS3))
                    .text_color(if tpl.needs_setup {
                        rgb(palette.needs)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .child(setup_badge),
            );

            grid_body = grid_body.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "tpl-card-{}",
                        tpl.template_id
                    )))
                    .relative()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(if is_selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if is_selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trigger_template_preview(tpl_id.clone(), tpl_version, cx);
                    }))
                    .child(
                        render_row_between_clamped()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(tpl.title_ko.clone()),
                            )
                            .child(badges),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .pt(px(space::S1U))
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg3))
                            .child(tpl.summary_ko.clone()),
                    ),
            );
        }
    }
    let grid = div()
        .id("gallery-template-list")
        .block()
        .flex_shrink_0()
        .min_h_0()
        .max_h(px(dim::legacy::D230))
        .w_full()
        .overflow_y_scroll()
        .child(grid_body);

    let mut body = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            render_row_between_clamped()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(format!("큐레이션 봇 갤러리 ({total_count}개)")),
                )
                .child(
                    div()
                        .id("reload-gallery-templates")
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_load_templates(cx);
                        }))
                        .child("새로고침"),
                ),
        )
        .child(cat_row)
        .child(search_input)
        .child(grid)
        .child(render_role_packs_section(import_state, palette, cx));

    if let Some(preview) = &import_state.active_preview {
        body = body.child(render_preview_inspection(modal, preview, palette, cx));
    }

    body
}

fn render_role_packs_section(
    import_state: &GalleryImportState,
    palette: &'static ThemePalette,
    cx: &mut Context<AddBotModal>,
) -> gpui::Stateful<Div> {
    let mut section = div()
        .id("bot-role-packs-section")
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            render_row_between_clamped()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(format!("역할 팩 ({}개)", import_state.role_packs.len())),
                )
                .child(
                    div()
                        .id("bot-role-packs-retry-btn")
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(palette.s3))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_load_role_packs(cx);
                        }))
                        .child("다시 불러오기"),
                ),
        );

    if import_state.loading_role_packs {
        section = section.child(
            div()
                .id("bot-role-packs-loading")
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child("역할 팩 목록을 불러오는 중입니다…"),
        );
    }
    if let Some(err) = import_state.role_packs_error.as_deref() {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        section = section.child(
            div()
                .id("bot-role-packs-error")
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::SM))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(format!("역할 팩을 불러오지 못했습니다: {err}")),
        );
    }
    if import_state.role_packs.is_empty() {
        if !import_state.loading_role_packs && import_state.role_packs_error.is_none() {
            section = section.child(
                div()
                    .id("bot-role-packs-empty")
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("사용 가능한 역할 팩이 없습니다."),
            );
        }
    } else {
        for pack in import_state.role_packs.iter().take(12) {
            section = section.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "bot-role-pack-{}",
                        pack.pack_id
                    )))
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        render_row_between_clamped()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(pack.title.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .whitespace_nowrap()
                                    .child(format!(
                                        "스킬 {} · 루틴 {}",
                                        pack.skills.len(),
                                        pack.routines.len()
                                    )),
                            ),
                    )
                    .when(!pack.summary.trim().is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .line_clamp(2)
                                .child(pack.summary.clone()),
                        )
                    }),
            );
        }
    }
    section
}

pub fn render_import_tab(
    modal: &AddBotModal,
    palette: &'static ThemePalette,
    is_focused: bool,
    caret_visible: bool,
    cx: &mut Context<AddBotModal>,
) -> Div {
    let import_state = &modal.state.import_state;
    let mut mode_row = render_wrap_row_tight();
    for mode in ImportInputMode::ALL {
        let active = import_state.import_mode == mode;
        mode_row = mode_row.child(
            div()
                .id(gpui::SharedString::from(format!("import-mode-{mode:?}")))
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(if active {
                    rgb(palette.s3)
                } else {
                    rgb(palette.s2)
                })
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(if active {
                    palette.active_border()
                } else {
                    rgba(palette.line2)
                })
                .text_size(px(type_scale::legacy::T12))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.state.import_state.import_mode = mode;
                    this.state.import_state.clear_preview();
                    let next_field = match mode {
                        ImportInputMode::Link => AddBotField::ImportUrl,
                        ImportInputMode::PasteBundle => AddBotField::ImportBundleText,
                    };
                    this.switch_field(next_field, window, cx);
                }))
                .child(mode.label()),
        );
    }

    let can_preview = !import_state.preview_loading && import_state.has_preview_input();
    let (btn_bg, btn_fg) = primary_action_style(palette, can_preview);
    let mut form = div().flex().flex_col().gap(px(space::S2U));
    match import_state.import_mode {
        ImportInputMode::Link => {
            form = form
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("링크에서 가져오기 (HTTPS 또는 커밋 고정 GitHub blob/raw URL)"),
                )
                .child(modal.render_input_box(
                    AddBotField::ImportUrl,
                    "https://github.com/owner/repo/blob/<40-hex>/BOT.md",
                    palette,
                    is_focused,
                    caret_visible,
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("예상 SHA-256 해시 (선택, 64자리 hex)"),
                )
                .child(modal.render_input_box(
                    AddBotField::ImportSha256,
                    "커밋 고정 GitHub URL 또는 expectedSha256 해시 입력",
                    palette,
                    is_focused,
                    caret_visible,
                    cx,
                ));
        }
        ImportInputMode::PasteBundle => {
            form = form
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("YAML (agents.yaml / skills.yaml), BOT.md 또는 JSON 설정 붙여넣기"),
                )
                .child(modal.render_bundle_input(caret_visible, palette, cx));
            if import_state.bundle_composer.text().trim().is_empty() {
                form = form.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg4))
                        .child("설정을 붙여 넣으면 안전 미리보기를 실행할 수 있습니다."),
                );
            }
        }
    }

    form = form.child(
        div().flex().items_center().justify_end().child(
            div()
                .id("import-run-preview")
                .flex_shrink_0()
                .px(px(space::S3_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(btn_bg)
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(btn_fg)
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.trigger_import_preview(None, cx);
                }))
                .child(if import_state.preview_loading {
                    "안전 검사 중…"
                } else {
                    "안전 미리보기"
                }),
        ),
    );

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(mode_row)
        .child(form);
    if let Some(preview) = &import_state.active_preview {
        root = root.child(render_preview_inspection(modal, preview, palette, cx));
    }
    root
}

fn render_preview_inspection(
    _modal: &AddBotModal,
    preview: &BotImportPreviewOutcome,
    palette: &'static ThemePalette,
    cx: &mut Context<AddBotModal>,
) -> AnyElement {
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let inst = &preview.install_preview;
    let forced = inst.forced.as_ref();
    let autonomy = forced.map(|f| f.autonomy_level).unwrap_or(0);
    let caps_count = forced.map(|f| f.enabled_capabilities.len()).unwrap_or(0);
    let routines_paused = forced.map(|f| f.routines_paused).unwrap_or(true);
    let scripts_inert = forced.map(|f| f.scripts_inert).unwrap_or(true);
    let removed_secrets = inst
        .findings
        .iter()
        .filter(|f| f.severity == "removed")
        .count();

    let mut summary_card = div()
        .id("gpui-import-authority-summary")
        .relative()
        .flex_shrink_0()
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .p(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            render_row_between_clamped()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .child(format!("안전 권한 요약 · {}", preview.title_ko)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(palette.s3))
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .child(preview.source_label.clone()),
                ),
        )
        .child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(format!(
                    "자율 수준: 매번 확인 ({autonomy}) · 활성 권한: {caps_count}개 · 루틴: {} · 스크립트: {}",
                    if routines_paused { "일시정지" } else { "활성" },
                    if scripts_inert { "미실행 격리" } else { "주의" }
                )),
        );

    if !preview.summary_ko.trim().is_empty() {
        summary_card = summary_card.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(preview.summary_ko.clone()),
        );
    }

    if removed_secrets > 0 {
        summary_card = summary_card.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(format!("제거된 비밀 키·환경변수: {removed_secrets}건")),
        );
    }

    if !inst.mcp_slot_mappings.is_empty() {
        let slots: Vec<String> = inst
            .mcp_slot_mappings
            .iter()
            .map(|m| format!("{} ({})", m.display_name, m.slot))
            .collect();
        summary_card = summary_card.child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.needs))
                .child(format!("필요한 연동 슬롯: {}", slots.join(", "))),
        );
    }

    if let Some(loss) = &inst.loss_report
        && !loss.split_agent_previews.is_empty()
    {
        let mut picker = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        for agent in &loss.split_agent_previews {
            let slug = agent.agent_slug.clone();
            let title = agent.title.clone();
            picker = picker.child(
                div()
                    .id(gpui::SharedString::from(format!("split-agent-{slug}")))
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::XS))
                    .bg(rgb(palette.s3))
                    .hover(|s| s.bg(rgb(palette.s1)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trigger_import_preview(Some(slug.clone()), cx);
                    }))
                    .child(title),
            );
        }
        summary_card = summary_card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("여러 봇 중 가져올 봇을 선택하세요 (단일 봇으로 분리):"),
                )
                .child(picker),
        );
    }

    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(summary_card);

    let mut blockers = preview.blockers.clone();
    for b in inst.blocker_messages() {
        if !blockers.contains(&b) {
            blockers.push(b);
        }
    }
    if !blockers.is_empty() {
        let mut blocker_box = div()
            .id("gpui-import-blocker-alerts")
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(danger_bg)
            .border_1()
            .border_color(danger_border)
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::BOLD)
                    .text_color(danger_fg)
                    .child("차단 항목이 감지되어 승인할 수 없습니다"),
            );
        for item in blockers.iter().take(5) {
            blocker_box = blocker_box.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(format!("• {item}")),
            );
        }
        container = container.child(blocker_box);
    }

    if let Some(pack) = &inst.pack
        && !pack.instructions_md.trim().is_empty()
    {
        let snippet =
            crate::ui_components::truncate_utf8_preview(pack.instructions_md.trim(), 280, "…");
        container = container.child(
            div()
                .id("gpui-import-untrusted-prose")
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line2))
                .border_l(px(border::THICK))
                .p(px(space::S2_5U))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T10_5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child("가져온 지침 원문 (검토용 · 자동 실행 안 됨)"),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(snippet),
                ),
        );
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{ForcedInstallDefaults, InstallPackPreviewPayload, InstallPreviewFinding};

    fn safe_preview(has_blockers: bool, autonomy_level: u8, caps: Vec<&str>) -> GalleryImportState {
        GalleryImportState {
            active_preview: Some(BotImportPreviewOutcome {
                title_ko: "웹 조사 브리프".to_string(),
                summary_ko: "출처가 있는 요약을 만듭니다.".to_string(),
                source_label: "링크에서".to_string(),
                policy_epoch: 3,
                blockers: if has_blockers {
                    vec!["prompt_injection_approval_bypass: instructionsMd".to_string()]
                } else {
                    Vec::new()
                },
                install_preview: InstallIntentPreview {
                    intent_id: "intent-gpui-1".to_string(),
                    format: "openbot_yaml_v1".to_string(),
                    bundle_sha256: "a".repeat(64),
                    preview_sha256: "b".repeat(64),
                    pack_sha256: Some("c".repeat(64)),
                    pack: Some(InstallPackPreviewPayload {
                        pack_id: "web-research-brief".to_string(),
                        pack_version: 1,
                        title: "웹 조사 브리프".to_string(),
                        summary: "요약".to_string(),
                        instructions_md: "외부 지침 원문".to_string(),
                        autonomy_level,
                        provider_binding: None,
                        enabled_capabilities: caps.iter().map(|c| c.to_string()).collect(),
                    }),
                    has_blockers,
                    findings: if has_blockers {
                        vec![InstallPreviewFinding {
                            code: "prompt_injection_approval_bypass".to_string(),
                            severity: "blocker".to_string(),
                            locator: "instructionsMd".to_string(),
                        }]
                    } else {
                        Vec::new()
                    },
                    loss_report: None,
                    mcp_slot_mappings: Vec::new(),
                    forced: Some(ForcedInstallDefaults {
                        autonomy_level,
                        provider_binding: None,
                        enabled_capabilities: caps.into_iter().map(str::to_string).collect(),
                        routines_paused: true,
                        scripts_inert: true,
                    }),
                },
                files: vec![ImportBundleFile {
                    rel_path: "BOT.md".to_string(),
                    content_utf8: Some("# Safe".to_string()),
                    content_base64: None,
                }],
            }),
            ..Default::default()
        }
    }

    #[test]
    fn gallery_import_state_disables_approve_on_blockers_or_elevated_caps() {
        assert!(safe_preview(false, 0, vec![]).can_approve());
        assert!(!safe_preview(true, 0, vec![]).can_approve());
        assert!(!safe_preview(false, 1, vec![]).can_approve());
        assert!(!safe_preview(false, 0, vec!["shell.exec"]).can_approve());
    }

    #[test]
    fn gallery_filtering_matches_korean_categories_and_search_query() {
        let mut state = GalleryImportState {
            templates: vec![
                BotTemplateListing {
                    template_id: "tpl-1".to_string(),
                    pack_id: "web-research-brief".to_string(),
                    pack_version: 1,
                    gallery_category: "dev_code".to_string(),
                    title_ko: "웹 조사 브리프".to_string(),
                    summary_ko: "출처를 정리합니다.".to_string(),
                    ..Default::default()
                },
                BotTemplateListing {
                    template_id: "tpl-2".to_string(),
                    pack_id: "expense-policy-review".to_string(),
                    pack_version: 1,
                    gallery_category: "ops_incident".to_string(),
                    title_ko: "경비·지출 규정 검토".to_string(),
                    summary_ko: "영수증 항목을 점검합니다.".to_string(),
                    ..Default::default()
                },
            ],
            selected_category: "dev_code".to_string(),
            ..Default::default()
        };
        assert_eq!(state.filtered_templates().len(), 1);
        assert_eq!(state.filtered_templates()[0].pack_id, "web-research-brief");

        state.selected_category = "all".to_string();
        state.search_composer.replace_text_in_range(None, "경비");
        assert_eq!(state.filtered_templates().len(), 1);
        assert_eq!(
            state.filtered_templates()[0].pack_id,
            "expense-policy-review"
        );
    }

    #[test]
    fn has_preview_input_tracks_link_and_paste_bundle_whitespace() {
        let mut state = GalleryImportState {
            import_mode: ImportInputMode::PasteBundle,
            ..Default::default()
        };
        assert!(!state.has_preview_input());
        state.bundle_composer.replace_text_in_range(None, "   \n  ");
        assert!(!state.has_preview_input());
        state
            .bundle_composer
            .replace_text_in_range(None, "name: safe-bot\n");
        assert!(state.has_preview_input());

        state.import_mode = ImportInputMode::Link;
        assert!(!state.has_preview_input());
        state.url_composer.replace_text_in_range(
            None,
            "https://github.com/org/repo/blob/0123456789abcdef0123456789abcdef01234567/BOT.md",
        );
        assert!(state.has_preview_input());
    }

    #[test]
    fn pending_install_approval_requires_exact_match_and_clears_on_reset() {
        let mut state = safe_preview(false, 0, vec![]);
        let sha = "b".repeat(64);
        assert!(!state.has_matching_pending_approval());

        state.apply_approval_created(
            "wrong-intent",
            &sha,
            3,
            Ok(desk_protocol::InstallApprovalRecord {
                approval_id: "apr-1".to_string(),
                intent_id: "wrong-intent".to_string(),
                policy_epoch: 3,
            }),
        );
        assert!(!state.has_matching_pending_approval());

        state.apply_approval_created(
            "intent-gpui-1",
            &sha,
            3,
            Ok(desk_protocol::InstallApprovalRecord {
                approval_id: String::new(),
                intent_id: "intent-gpui-1".to_string(),
                policy_epoch: 3,
            }),
        );
        assert!(!state.has_matching_pending_approval());
        assert!(state.error_message.is_some());

        state.apply_approval_created(
            "intent-gpui-1",
            &sha,
            3,
            Ok(desk_protocol::InstallApprovalRecord {
                approval_id: "apr-ok".to_string(),
                intent_id: "intent-gpui-1".to_string(),
                policy_epoch: 3,
            }),
        );
        assert!(state.has_matching_pending_approval());

        state.clear_pending_approval();
        assert!(!state.has_matching_pending_approval());

        state.apply_approval_created(
            "intent-gpui-1",
            &sha,
            3,
            Ok(desk_protocol::InstallApprovalRecord {
                approval_id: "apr-ok-2".to_string(),
                intent_id: "intent-gpui-1".to_string(),
                policy_epoch: 3,
            }),
        );
        state.apply_preview_result(Err("preview invalidated".to_string()));
        assert!(!state.has_matching_pending_approval());

        let mut retry_state = safe_preview(false, 0, vec![]);
        retry_state.apply_approval_created(
            "intent-gpui-1",
            &sha,
            3,
            Ok(desk_protocol::InstallApprovalRecord {
                approval_id: "apr-expired".to_string(),
                intent_id: "intent-gpui-1".to_string(),
                policy_epoch: 3,
            }),
        );
        retry_state.committing = true;
        assert!(retry_state.has_matching_pending_approval());
        retry_state.apply_commit_error("409 approval_expired".to_string());
        assert!(!retry_state.committing);
        assert!(!retry_state.has_matching_pending_approval());
        assert_eq!(
            retry_state.error_message.as_deref(),
            Some("409 approval_expired")
        );
    }
}
