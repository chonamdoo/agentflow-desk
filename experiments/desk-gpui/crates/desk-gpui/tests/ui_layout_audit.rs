#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/features"]
mod features {
    pub mod workflows {
        pub mod af_start_modal;
        pub mod af_workflow_codec;
        pub mod af_workflow_modal;
        pub mod review_slots_panel;
        pub mod workflow_modal;
    }
}
#[path = "../src/add_account_modal.rs"]
mod add_account_modal;
#[path = "../src/add_bot_modal/mod.rs"]
mod add_bot_modal;
#[path = "../src/add_project_modal.rs"]
mod add_project_modal;
#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/bot_import_views.rs"]
mod bot_import_views;
#[path = "../src/channels_ops_view.rs"]
mod channels_ops_view;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/connect_wizard_modal.rs"]
mod connect_wizard_modal;

#[path = "../src/connections_pane.rs"]
mod connections_pane;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/mcp_install_modal.rs"]
mod mcp_install_modal;
#[path = "../src/mcp_marketplace_pane.rs"]
mod mcp_marketplace_pane;
#[path = "../src/model_picker.rs"]
mod model_picker;
#[path = "../src/new_session_modal.rs"]
mod new_session_modal;
#[path = "../src/provider_accounts_view.rs"]
mod provider_accounts_view;
#[path = "../src/routine_modal.rs"]
mod routine_modal;
#[path = "../src/selectable_text.rs"]
mod selectable_text;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

mod backend {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum AddProjectSource {
        LocalFolder(String),
        GitClone(String),
        CleanupV1AndAdd(String),
    }
}

mod bots_pane {
    pub type LayoutProbe = std::sync::Arc<
        std::sync::Mutex<std::collections::BTreeMap<&'static str, gpui::Bounds<gpui::Pixels>>>,
    >;
}

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    BotTemplateCategory, BotTemplateListing, HostDeploymentKind, McpCatalogEntry,
    McpMarketplaceCategory, McpMarketplaceConfigField, McpMarketplaceHostCompat,
    McpMarketplaceHostKind, McpMarketplacePreviewResponse, McpMarketplaceRequiredSecret,
    McpMarketplaceRiskTier, McpMarketplaceTransport, McpMarketplaceTrustTier, McpServerSpec,
    ProjectRemoveBlocker, ProjectRemoveErrorCode, WorkflowStepKind,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, ScrollHandle, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, rgb, size,
};

use crate::add_account_modal::AddAccountModal;
use crate::add_bot_modal::{
    AddBotModal, AddBotModalMode, BOT_TEMPLATES, PickerBotEntry, PickerBotMessageEntry,
    PickerBotRunEntry, PickerSelection,
};
use crate::add_project_modal::AddProjectModal;
use crate::bot_import_views::AddBotTab;
use crate::connect_wizard_modal::{ConnectWizardCallbacks, ConnectWizardModal, WizardStep};
use crate::features::workflows::af_start_modal::{AfStartModalCallbacks, AfStartTaskModal};
use crate::features::workflows::af_workflow_codec::AfStageKind;
use crate::features::workflows::af_workflow_modal::{
    AfWorkflowModal, AfWorkflowModalCallbacks, AfWorkflowTab, ReviewApprovalsProbe,
};
use crate::features::workflows::workflow_modal::{WorkflowModal, WorkflowTriggerChoice};
use crate::mcp_install_modal::{McpInstallCallbacks, McpInstallModal, McpInstallStep};
use crate::model_picker::{
    ModelSelection, PickerModelOption, PickerProvider, render_model_picker_popover,
};
use crate::new_session_modal::{NewSessionModal, ProjectOption};
use crate::routine_modal::RoutineModal;
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, dashed_unfilled_pill, kbd_chip, status_pill,
};
use crate::ui_components::{
    BotCallDisplayKind, BotExecutionMode, BotMentionCandidate, UserMessageBubbleStyle,
    render_block_scroll_viewport, render_bot_call_row, render_bot_mention_popup,
    render_bot_model_badge, render_centered_block_scroll_viewport, render_delete_blocker_banner,
    render_modal_scrim, render_restart_recovery_card, render_user_message_bubble,
};

const WINDOW_SIZES: [(f32, f32); 4] = [
    (900.0, 640.0),
    (1024.0, 700.0),
    (1280.0, 800.0),
    (1440.0, 900.0),
];

const SCRIM_PAD: f32 = 24.0;

fn sample_picker_bots() -> Vec<PickerBotEntry> {
    vec![
        PickerBotEntry {
            bot_id: "bot-deep-drill".to_string(),
            slug: "deep-drill".to_string(),
            name: "아주긴이름을가진딥드릴분석전용에이전트봇테스트".to_string(),
            role: "깊이 있는 리서치 및 설계 검증".to_string(),
            avatar_seed: None,
            origin_template_id: Some("deep-drill".to_string()),
            state: "running".to_string(),
            autonomy_level: 0,
            exec_host_id: Some("local".to_string()),
            provider_badge: Some("Claude · claude-opus-4-6-enterprise-preview".to_string()),
            active_runs: vec![PickerBotRunEntry {
                title: "매우긴작업제목으로레이아웃폭과잘림을검증하는실행항목테스트입니다"
                    .to_string(),
                state_label: "진행 중".to_string(),
                running: true,
            }],
            last_message: Some(PickerBotMessageEntry {
                preview: "설계 검토 결과와 수정 목록을 정리했습니다.".to_string(),
                timestamp_label: "방금 전".to_string(),
            }),
        },
        PickerBotEntry {
            bot_id: "bot-qa".to_string(),
            slug: "qa-bot".to_string(),
            name: "QA 검증 봇".to_string(),
            role: "회귀 테스트 및 시각 검증".to_string(),
            avatar_seed: None,
            origin_template_id: None,
            state: "idle".to_string(),
            autonomy_level: 1,
            exec_host_id: Some("local".to_string()),
            provider_badge: Some("Codex · gpt-5.4".to_string()),
            active_runs: Vec::new(),
            last_message: None,
        },
    ]
}

fn sample_templates() -> Vec<BotTemplateListing> {
    (0..12)
        .map(|ix| BotTemplateListing {
            template_id: format!("tpl-{ix}"),
            pack_id: format!("pack-{ix}"),
            pack_version: 1,
            gallery_category: "general".to_string(),
            title_ko: format!("큐레이션 봇 템플릿 #{ix} — 아주 긴 한글 제목 테스트"),
            summary_ko: "외부 연동과 자동 요약, PR 리뷰, 장애 분류를 안전하게 처리합니다."
                .to_string(),
            source: Some("local-pack".to_string()),
            sample_chat_md: String::new(),
            first_steps_ko: Vec::new(),
            bundled_skills: Vec::new(),
            default_triggers: Vec::new(),
            integrations: Vec::new(),
            needs_setup: ix % 2 == 0,
        })
        .collect()
}

fn sample_providers() -> Vec<PickerProvider> {
    let models: Vec<PickerModelOption> = (0..18)
        .map(|ix| PickerModelOption {
            id: format!("model-{ix}"),
            label: format!("Model Option {ix} Long Display Name"),
            resolved_id: Some(format!("provider/model-option-{ix}-enterprise-long-id")),
            description: Some("복잡한 추론과 코드 검증을 위한 모델".to_string()),
            efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
            default_effort: Some("medium".to_string()),
            is_default: ix == 0,
        })
        .collect();
    vec![
        PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models,
        },
        PickerProvider {
            id: "codex".to_string(),
            display_name: "Codex".to_string(),
            supports_effort: true,
            discovery_status: None,
            discovery_error: None,
            models: Vec::new(),
        },
    ]
}

fn sample_mcp_entry() -> McpCatalogEntry {
    McpCatalogEntry {
        id: "linear".to_string(),
        name: "linear".to_string(),
        title_ko: "Linear 이슈 연동".to_string(),
        summary_ko: "Linear 프로젝트와 이슈를 조회하고 안전하게 상태를 업데이트합니다.".to_string(),
        publisher: "Linear".to_string(),
        trust_tier: McpMarketplaceTrustTier::VerifiedOfficial,
        category: McpMarketplaceCategory::DevCode,
        transport: McpMarketplaceTransport::Stdio,
        host_compat: McpMarketplaceHostCompat::Both,
        risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
        default_action_classes: vec!["read".to_string(), "write".to_string()],
        pinned_package: None,
        command_template: None,
        url_template: None,
        required_secrets: vec![McpMarketplaceRequiredSecret {
            env_or_header: "LINEAR_API_KEY".to_string(),
            label_ko: "API 키".to_string(),
            kind: "api_key".to_string(),
            header_name: None,
            required: true,
            help_url: None,
        }],
        config_fields: vec![
            McpMarketplaceConfigField {
                key: "workspace".to_string(),
                label_ko: "워크스페이스".to_string(),
                placeholder: Some("my-team".to_string()),
                default_value: None,
                required: true,
                kind: "text".to_string(),
            },
            McpMarketplaceConfigField {
                key: "team_key".to_string(),
                label_ko: "팀 키".to_string(),
                placeholder: Some("ENG".to_string()),
                default_value: None,
                required: false,
                kind: "text".to_string(),
            },
        ],
        expected_tools_preview: vec!["list_issues".to_string(), "create_issue".to_string()],
        tags: Vec::new(),
    }
}

fn check_scrim_fit(
    label: &str,
    win_w: f32,
    win_h: f32,
    modal_bounds: Bounds<Pixels>,
    failures: &mut Vec<String>,
) {
    let min_x = SCRIM_PAD - 0.5;
    let max_x = win_w - SCRIM_PAD + 0.5;
    let min_y = SCRIM_PAD - 0.5;
    let max_y = win_h - SCRIM_PAD + 0.5;
    let left = f32::from(modal_bounds.left());
    let right = f32::from(modal_bounds.right());
    let top = f32::from(modal_bounds.top());
    let bottom = f32::from(modal_bounds.bottom());
    let w = f32::from(modal_bounds.size.width);
    let h = f32::from(modal_bounds.size.height);

    println!(
        "AUDIT {label:32} win={win_w:6.1}x{win_h:5.1} box=({left:5.1},{top:5.1},{w:5.1}x{h:5.1}) right={right:6.1}/{max_x:6.1} bottom={bottom:6.1}/{max_y:6.1}"
    );

    if left < min_x || right > max_x {
        failures.push(format!(
            "{label}@{win_w}x{win_h}: horizontal overflow left={left:.1} right={right:.1} allowed=[{min_x:.1}..{max_x:.1}]"
        ));
    }
    if top < min_y || bottom > max_y {
        failures.push(format!(
            "{label}@{win_w}x{win_h}: vertical overflow top={top:.1} bottom={bottom:.1} allowed=[{min_y:.1}..{max_y:.1}]"
        ));
    }
    let max_modal_h = (win_h - SCRIM_PAD * 2.0).max(0.0);
    if h > max_modal_h + 1.0 {
        failures.push(format!(
            "{label}@{win_w}x{win_h}: modal height {h:.1} exceeds scrim inner height {max_modal_h:.1}"
        ));
    }
}

fn check_no_vertical_crush(
    label: &str,
    win_w: f32,
    win_h: f32,
    b: Bounds<Pixels>,
    failures: &mut Vec<String>,
) {
    let w = f32::from(b.size.width);
    let h = f32::from(b.size.height);
    if w < 28.0 && h > 44.0 {
        failures.push(format!(
            "{label}@{win_w}x{win_h}: vertical text crush detected w={w:.1} (<28.0) h={h:.1} (>44.0)"
        ));
    }
}

fn measure_scrim_modal(
    window: &mut Window,
    cx: &mut App,
    win_w: f32,
    win_h: f32,
    palette: &'static ThemePalette,
    modal_elem: impl IntoElement,
) -> Bounds<Pixels> {
    let slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cap = Rc::clone(&slot);
    let scrim =
        render_modal_scrim(palette, modal_elem).on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *cap.borrow_mut() = Some(first);
            }
        });
    let mut root = div()
        .w(px(win_w))
        .h(px(win_h))
        .relative()
        .child(scrim)
        .into_any_element();
    let available = size(
        AvailableSpace::Definite(px(win_w)),
        AvailableSpace::Definite(px(win_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);
    slot.borrow().expect("scrim child bounds captured")
}

fn audit_shared_primitives(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    mode_label: &str,
    failures: &mut Vec<String>,
) {
    let scroll_handle = ScrollHandle::new();

    for &(win_w, _) in &WINDOW_SIZES {
        let row_w = (win_w - 48.0).min(800.0);
        let row_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let vp_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let btn_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));

        let row_cap = Rc::clone(&row_slot);
        let vp_cap = Rc::clone(&vp_slot);
        let btn_cap = Rc::clone(&btn_slot);

        let detail_header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .on_children_prepainted(move |children, _, _| {
                if let Some(last) = children.last().copied() {
                    *btn_cap.borrow_mut() = Some(last);
                }
            })
            .child(div().flex_1().min_w_0().child("딥 드릴 템플릿"))
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_1p5()
                    .child("이 템플릿 쓰기"),
            );

        let detail_body = div()
            .w_full()
            .px_5()
            .py(px(20.0))
            .flex()
            .flex_col()
            .gap_3p5()
            .child(detail_header)
            .child(
                div()
                    .whitespace_nowrap()
                    .text_xs()
                    .child("긴단일행텍스트로flex_row내부스크롤뷰포트의min_w_0누락시부모행폭을초과해우측버튼이클리핑되는지측정합니다_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789"),
            );

        let right_vp =
            render_block_scroll_viewport("audit-flex-row-vp", &scroll_handle, detail_body);
        let row = div()
            .w(px(row_w))
            .h(px(480.0))
            .flex()
            .flex_row()
            .on_children_prepainted(move |children, _, _| {
                if let Some(second) = children.get(1).copied() {
                    *vp_cap.borrow_mut() = Some(second);
                }
            })
            .child(div().w(px(292.0)).flex_shrink_0().h_full())
            .child(right_vp);

        let mut root = div()
            .w(px(row_w))
            .h(px(480.0))
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *row_cap.borrow_mut() = Some(first);
                }
            })
            .child(row)
            .into_any_element();
        let available = size(
            AvailableSpace::Definite(px(row_w)),
            AvailableSpace::Definite(px(480.0)),
        );
        root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

        let row_b = row_slot.borrow().unwrap();
        let vp_b = vp_slot.borrow().unwrap();
        let btn_b = btn_slot.borrow().unwrap();
        let row_r = f32::from(row_b.right());
        let vp_r = f32::from(vp_b.right());
        let vp_w = f32::from(vp_b.size.width);
        let btn_r = f32::from(btn_b.right());
        let expected_w = row_w - 292.0;
        println!(
            "AUDIT flex_row_scroll_vp          row_w={row_w:5.1} vp_w={vp_w:5.1} (exp={expected_w:5.1}) vp_r={vp_r:6.1} btn_r={btn_r:6.1} row_r={row_r:6.1}"
        );
        if vp_r > row_r + 0.5 || btn_r > row_r + 0.5 {
            failures.push(format!(
                "flex_row_scroll_vp@{row_w}: right overflow vp_r={vp_r:.1} btn_r={btn_r:.1} > row_r={row_r:.1}"
            ));
        }

        let centered_vp = render_centered_block_scroll_viewport(
            "audit-flex-row-centered-vp",
            &scroll_handle,
            16.0,
            20.0,
            20.0,
            div().w_full().max_w(px(760.0)).child("가운데 정렬 본문"),
        );
        let c_vp_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let c_vp_cap = Rc::clone(&c_vp_slot);
        let mut c_root = div()
            .w(px(row_w))
            .h(px(300.0))
            .flex()
            .flex_row()
            .on_children_prepainted(move |children, _, _| {
                if let Some(second) = children.get(1).copied() {
                    *c_vp_cap.borrow_mut() = Some(second);
                }
            })
            .child(div().w(px(240.0)).flex_shrink_0().h_full())
            .child(centered_vp)
            .into_any_element();
        let c_avail = size(
            AvailableSpace::Definite(px(row_w)),
            AvailableSpace::Definite(px(300.0)),
        );
        c_root.prepaint_as_root(point(px(0.0), px(0.0)), c_avail, window, cx);
        let c_vp_b = c_vp_slot.borrow().unwrap();
        let c_vp_r = f32::from(c_vp_b.right());
        println!(
            "AUDIT flex_row_centered_vp        row_w={row_w:5.1} vp_w={:5.1} vp_r={c_vp_r:6.1} row_r={row_w:6.1}",
            f32::from(c_vp_b.size.width)
        );
        if c_vp_r > row_w + 0.5 {
            failures.push(format!(
                "flex_row_centered_vp@{row_w}: right overflow vp_r={c_vp_r:.1} > row_r={row_w:.1}"
            ));
        }
    }

    let narrow_bubble_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let nb_cap = Rc::clone(&narrow_bubble_slot);
    let mut bubble_root = div()
        .w(px(420.0))
        .h(px(200.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *nb_cap.borrow_mut() = Some(first);
            }
        })
        .child(render_user_message_bubble(
            UserMessageBubbleStyle::BOTS,
            palette,
            div().child("긴 사용자 말풍선 텍스트가 420px 좁은 폭에서 절대 넘치지 않아야 합니다."),
        ))
        .into_any_element();
    bubble_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(420.0)),
            AvailableSpace::Definite(px(200.0)),
        ),
        window,
        cx,
    );
    let nb = narrow_bubble_slot.borrow().unwrap();
    if f32::from(nb.size.width) > 420.0 + 0.5 {
        failures.push(format!(
            "user_message_bubble@420: width {:.1} > 420.0",
            f32::from(nb.size.width)
        ));
    }

    let badge_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let badge_cap = Rc::clone(&badge_slot);
    let mut badge_root = div()
        .w(px(280.0))
        .h(px(40.0))
        .flex()
        .items_center()
        .gap_2()
        .on_children_prepainted(move |children, _, _| {
            badge_cap.borrow_mut().extend(children);
        })
        .child(div().flex_shrink_0().child("봇 이름"))
        .child(render_bot_model_badge(
            "Claude · claude-opus-4-6-very-long-enterprise-preview-identifier",
            palette,
        ))
        .into_any_element();
    badge_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(280.0)),
            AvailableSpace::Definite(px(40.0)),
        ),
        window,
        cx,
    );
    let badge_r = badge_slot
        .borrow()
        .last()
        .map(|b| f32::from(b.right()))
        .unwrap_or(0.0);
    println!("AUDIT bot_model_badge@280         badge_r={badge_r:6.1}/280.0");
    if badge_r > 280.0 + 0.5 {
        failures.push(format!("bot_model_badge@280: badge_r {badge_r:.1} > 280.0"));
    }

    let banner_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let banner_cap = Rc::clone(&banner_slot);
    let blocker = ProjectRemoveBlocker {
        error_code: Some(ProjectRemoveErrorCode::PendingCleanup),
        message: "정리가 필요한 작업 공간입니다".to_string(),
        path: Some("/very/long/workspace/path/for/overflow/check".to_string()),
        can_force_cleanup: true,
    };
    let mut banner_root = div()
        .w(px(420.0))
        .h(px(140.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *banner_cap.borrow_mut() = Some(first);
            }
        })
        .child(render_delete_blocker_banner(
            "아주긴프로젝트이름테스트",
            &blocker,
            false,
            palette,
            |_| {},
            |_| {},
            |_| {},
            |_, _| {},
        ))
        .into_any_element();
    banner_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(420.0)),
            AvailableSpace::Definite(px(140.0)),
        ),
        window,
        cx,
    );
    let br = banner_slot
        .borrow()
        .map(|b| f32::from(b.right()))
        .unwrap_or(0.0);
    println!("AUDIT delete_blocker_banner@420   row_r={br:6.1}/420.0");
    if br > 420.0 + 0.5 {
        failures.push(format!("delete_blocker_banner@420: row_r {br:.1} > 420.0"));
    }

    let mention_kids: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let mk_cap = Rc::clone(&mention_kids);
    let candidates = vec![BotMentionCandidate {
        bot_id: "b1".to_string(),
        slug: "deep-drill".to_string(),
        display_name: "딥드릴".to_string(),
        role: "리서치".to_string(),
        avatar_key: None,
    }];
    let mention_el = crate::ui_components::render_user_message_with_mentions_observed(
        "@딥드릴 긴 한국어 안내 문장과 함께 좁은 폭에서도 글자가 세로로 꺾이지 않는지 점검합니다",
        &candidates,
        palette,
        Some(Rc::new(move |children| {
            mk_cap.borrow_mut().extend(children);
        })),
    );
    let mut mention_root = div().w(px(280.0)).child(mention_el).into_any_element();
    mention_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(280.0)),
            AvailableSpace::Definite(px(200.0)),
        ),
        window,
        cx,
    );
    for (idx, b) in mention_kids.borrow().iter().copied().enumerate() {
        check_no_vertical_crush(
            &format!("user_mention[{mode_label}]:seg-{idx}"),
            280.0,
            200.0,
            b,
            failures,
        );
    }

    let pill_shrink = status_pill(palette, "●", "실행 중", StatusTone::Running)
        .style()
        .flex_shrink;
    let kbd_shrink = kbd_chip(palette, "⌘K").style().flex_shrink;
    let dashed_shrink = dashed_unfilled_pill(palette, "?", "실행 미확인")
        .style()
        .flex_shrink;
    if pill_shrink != Some(0.0) || kbd_shrink != Some(0.0) || dashed_shrink != Some(0.0) {
        failures.push(format!(
            "{mode_label}: theme pills missing flex_shrink_0: status={pill_shrink:?} kbd={kbd_shrink:?} dashed={dashed_shrink:?}"
        ));
    }

    let pad_outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let pad_inner_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> = Rc::new(RefCell::new(Vec::new()));
    let po_cap = Rc::clone(&pad_outer_slot);
    let pi_cap = Rc::clone(&pad_inner_slot);
    let mut pad_root = div()
        .w(px(320.0))
        .h(px(120.0))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *po_cap.borrow_mut() = Some(first);
            }
        })
        .child(
            div()
                .px_4()
                .py(px(12.0))
                .flex()
                .flex_col()
                .gap_2()
                .on_children_prepainted(move |children, _, _| {
                    pi_cap.borrow_mut().extend(children);
                })
                .child(div().h(px(16.0)).child("첫 행"))
                .child(div().h(px(16.0)).child("둘째 행")),
        )
        .into_any_element();
    pad_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(320.0)),
            AvailableSpace::Definite(px(120.0)),
        ),
        window,
        cx,
    );
    let po = pad_outer_slot.borrow().unwrap();
    let pis = pad_inner_slot.borrow();
    if let (Some(first), Some(last)) = (pis.first(), pis.last()) {
        let top_pad = f32::from(first.top()) - f32::from(po.top());
        let bot_pad = f32::from(po.bottom()) - f32::from(last.bottom());
        let delta = (top_pad - bot_pad).abs();
        println!(
            "AUDIT pad_symmetry[{mode_label:5}]       top={top_pad:4.1} bottom={bot_pad:4.1} delta={delta:4.2}"
        );
        if delta > 1.5 {
            failures.push(format!(
                "{mode_label}: vertical padding asymmetry top={top_pad:.1} bottom={bot_pad:.1} delta={delta:.2}"
            ));
        }
    }
}

fn audit_model_picker(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    mode_label: &str,
    failures: &mut Vec<String>,
) {
    let providers = sample_providers();
    let sel = ModelSelection {
        provider: "claude".to_string(),
        model: Some("model-0".to_string()),
        effort: Some("medium".to_string()),
    };
    for &(win_w, win_h) in &[(900.0_f32, 640.0_f32), (1024.0_f32, 700.0_f32)] {
        let trigger_bounds = Arc::new(std::sync::Mutex::new(None));
        let card_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let cap = Rc::clone(&card_slot);
        let popover = render_model_picker_popover(
            "audit-mp",
            &providers,
            Some(&sel),
            Some("claude"),
            false,
            true,
            palette,
            trigger_bounds,
            Arc::new(|_, _, _| {}),
            Arc::new(|_, _, _| {}),
            Arc::new(|_, _| {}),
            Some(Arc::new(|_, _, _| {})),
        );
        let mut root = div()
            .w(px(win_w))
            .h(px(win_h))
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *cap.borrow_mut() = Some(first);
                }
            })
            .child(popover)
            .into_any_element();
        root.prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(win_w)),
                AvailableSpace::Definite(px(win_h)),
            ),
            window,
            cx,
        );
        let card_b = card_slot.borrow().unwrap();
        let w = f32::from(card_b.size.width);
        let h = f32::from(card_b.size.height);
        println!("AUDIT model_picker[{mode_label:5}]@{win_w:.0}x{win_h:.0} w={w:.1} h={h:.1}");
        if h > 520.0 {
            failures.push(format!(
                "{mode_label} model_picker@{win_w}x{win_h}: height {h:.1} exceeded expected cap 520.0"
            ));
        }
        if w > win_w + 0.5 {
            failures.push(format!(
                "{mode_label} model_picker@{win_w}x{win_h}: width {w:.1} exceeded {win_w:.1}"
            ));
        }
    }
}

fn audit_add_bot_modal(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    mode_label: &str,
    failures: &mut Vec<String>,
) {
    let theme_mode = if mode_label == "light" {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let modal = cx.new(|cx| {
        let mut m = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        let mut bots = sample_picker_bots();
        for ix in 0..8 {
            bots.push(PickerBotEntry {
                bot_id: format!("bot-extra-{ix}"),
                slug: format!("extra-{ix}"),
                name: format!("추가 봇 #{ix}"),
                role: "보조 역할".to_string(),
                avatar_seed: None,
                origin_template_id: None,
                state: "idle".to_string(),
                autonomy_level: 0,
                exec_host_id: Some("local".to_string()),
                provider_badge: Some("Codex · gpt-5.4".to_string()),
                active_runs: Vec::new(),
                last_message: None,
            });
        }
        m.state.set_existing_bots(bots);
        m.state.import_state.templates = sample_templates();
        m.state.picker_selection = PickerSelection::Template(BOT_TEMPLATES[0].id);
        m
    });

    for &(win_w, win_h) in &WINDOW_SIZES {
        modal.update(cx, |m, _| {
            m.state.mode = AddBotModalMode::Picker;
            m.state.link_import_open = false;
            m.state.picker_selection = PickerSelection::Template(BOT_TEMPLATES[0].id);
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:Picker"),
            win_w,
            win_h,
            card_b,
            failures,
        );
        let (detail_vp, detail_item, list_vp, list_max_h, detail_max_h) =
            modal.read_with(cx, |m, _| {
                (
                    m.detail_scroll.bounds(),
                    m.detail_scroll.bounds_for_item(0),
                    m.list_scroll.bounds(),
                    f32::from(m.list_scroll.max_offset().height),
                    f32::from(m.detail_scroll.max_offset().height),
                )
            });
        let card_r = f32::from(card_b.right());
        let card_bot = f32::from(card_b.bottom());
        let dvp_r = f32::from(detail_vp.right());
        let dvp_bot = f32::from(detail_vp.bottom());
        let ditem_r = detail_item.map(|b| f32::from(b.right())).unwrap_or(0.0);
        let lvp_bot = f32::from(list_vp.bottom());
        println!(
            "AUDIT add_bot[{mode_label:5}]:Picker detail win={win_w:6.1}x{win_h:5.1} dvp_w={:5.1} dvp_r={dvp_r:6.1} ditem_r={ditem_r:6.1} card_r={card_r:6.1} list_max={list_max_h:5.1} detail_max={detail_max_h:5.1}",
            f32::from(detail_vp.size.width)
        );
        if dvp_r > card_r + 0.5 || ditem_r > card_r + 0.5 {
            failures.push(format!(
                "add_bot[{mode_label}]:Picker@{win_w}x{win_h}: detail horizontal overflow dvp_r={dvp_r:.1} ditem_r={ditem_r:.1} > card_r={card_r:.1}"
            ));
        }
        if dvp_bot > card_bot + 0.5 || lvp_bot > card_bot + 0.5 {
            failures.push(format!(
                "add_bot[{mode_label}]:Picker@{win_w}x{win_h}: body vertical overflow dvp_b={dvp_bot:.1} lvp_b={lvp_bot:.1} > card_b={card_bot:.1}"
            ));
        }
        if win_w <= 1024.0 && list_max_h <= 0.0 {
            failures.push(format!(
                "add_bot[{mode_label}]:Picker@{win_w}x{win_h}: list_scroll max_offset={list_max_h:.1} expected > 0"
            ));
        }
        if list_max_h > 0.0 {
            modal.read_with(cx, |m, _| {
                m.list_scroll.set_offset(point(px(0.0), px(-list_max_h)));
            });
            let _ = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
            let reached = modal.read_with(cx, |m, _| {
                let vp_b = f32::from(m.list_scroll.bounds().bottom());
                let off_y = f32::from(m.list_scroll.offset().y);
                m.list_scroll
                    .bounds_for_item(0)
                    .map(|it| {
                        let scrolled_b = f32::from(it.bottom()) + off_y;
                        (
                            scrolled_b <= vp_b + 1.5,
                            off_y,
                            f32::from(it.bottom()),
                            vp_b,
                        )
                    })
                    .unwrap_or((false, off_y, 0.0, vp_b))
            });
            if !reached.0 {
                failures.push(format!(
                    "add_bot[{mode_label}]:Picker@{win_w}x{win_h}: list_scroll bottom not reachable (off_y={:.1}, it_b={:.1}, vp_b={:.1}, max={list_max_h:.1})",
                    reached.1, reached.2, reached.3
                ));
            }
            modal.read_with(cx, |m, _| {
                m.list_scroll.set_offset(point(px(0.0), px(0.0)));
            });
        }
        if detail_max_h > 0.0 {
            modal.read_with(cx, |m, _| {
                m.detail_scroll
                    .set_offset(point(px(0.0), px(-detail_max_h)));
            });
            let _ = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
            let reached = modal.read_with(cx, |m, _| {
                let vp_b = f32::from(m.detail_scroll.bounds().bottom());
                let off_y = f32::from(m.detail_scroll.offset().y);
                m.detail_scroll
                    .bounds_for_item(0)
                    .map(|it| {
                        let scrolled_b = f32::from(it.bottom()) + off_y;
                        (
                            scrolled_b <= vp_b + 1.5,
                            off_y,
                            f32::from(it.bottom()),
                            vp_b,
                        )
                    })
                    .unwrap_or((false, off_y, 0.0, vp_b))
            });
            if !reached.0 {
                failures.push(format!(
                    "add_bot[{mode_label}]:Picker@{win_w}x{win_h}: detail_scroll bottom not reachable (off_y={:.1}, it_b={:.1}, vp_b={:.1}, max={detail_max_h:.1})",
                    reached.1, reached.2, reached.3
                ));
            }
            modal.read_with(cx, |m, _| {
                m.detail_scroll.set_offset(point(px(0.0), px(0.0)));
            });
        }

        modal.update(cx, |m, _| {
            m.state.link_import_open = true;
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:Picker+Link"),
            win_w,
            win_h,
            card_b,
            failures,
        );
        let (detail_vp, list_vp) = modal.read_with(cx, |m, _| {
            (m.detail_scroll.bounds(), m.list_scroll.bounds())
        });
        if f32::from(detail_vp.bottom()) > f32::from(card_b.bottom()) + 0.5
            || f32::from(list_vp.bottom()) > f32::from(card_b.bottom()) + 0.5
        {
            failures.push(format!(
                "add_bot[{mode_label}]:Picker+Link@{win_w}x{win_h}: body overflows card bottom ({:.1} > {:.1})",
                f32::from(detail_vp.bottom()),
                f32::from(card_b.bottom())
            ));
        }

        modal.update(cx, |m, _| {
            m.state.link_import_open = false;
            m.state.picker_selection = PickerSelection::MyBot("bot-deep-drill".to_string());
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:PickerMyBot"),
            win_w,
            win_h,
            card_b,
            failures,
        );
        let detail_vp = modal.read_with(cx, |m, _| m.detail_scroll.bounds());
        if f32::from(detail_vp.right()) > f32::from(card_b.right()) + 0.5 {
            failures.push(format!(
                "add_bot[{mode_label}]:PickerMyBot@{win_w}x{win_h}: detail_r {:.1} > card_r {:.1}",
                f32::from(detail_vp.right()),
                f32::from(card_b.right())
            ));
        }

        modal.update(cx, |m, _| {
            m.state.open_blank_form();
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:CreateForm"),
            win_w,
            win_h,
            card_b,
            failures,
        );

        modal.update(cx, |m, _| {
            m.open_instructions_editor(
                "bot-1".to_string(),
                "1. 첫 번째 지침\n2. 두 번째 지침\n3. 세 번째 지침\n4. 네 번째 지침",
            );
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:EditInstructions"),
            win_w,
            win_h,
            card_b,
            failures,
        );

        for tab in [AddBotTab::Gallery, AddBotTab::Import] {
            modal.update(cx, |m, _| {
                m.state.mode = AddBotModalMode::ImportPack;
                m.state.active_tab = tab;
            });
            let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
            let name = match tab {
                AddBotTab::Gallery => format!("add_bot[{mode_label}]:ImportGallery"),
                _ => format!("add_bot[{mode_label}]:ImportLink"),
            };
            check_scrim_fit(&name, win_w, win_h, card_b, failures);
        }

        modal.update(cx, |m, _| {
            m.state.open_create_room();
            m.state.room_member_ids = (0..8)
                .map(|ix| format!("bot-extra-{ix}"))
                .chain(["bot-deep-drill".to_string(), "bot-qa".to_string()])
                .collect();
        });
        let card_b = measure_scrim_modal(window, cx, win_w, win_h, palette, modal.clone());
        check_scrim_fit(
            &format!("add_bot[{mode_label}]:CreateRoom"),
            win_w,
            win_h,
            card_b,
            failures,
        );
        let form_vp = modal.read_with(cx, |m, _| m.form_scroll.bounds());
        if f32::from(form_vp.bottom()) > f32::from(card_b.bottom()) + 0.5 {
            failures.push(format!(
                "add_bot[{mode_label}]:CreateRoom@{win_w}x{win_h}: form_vp bottom {:.1} > card_b {:.1}",
                f32::from(form_vp.bottom()),
                f32::from(card_b.bottom())
            ));
        }
    }
}

fn audit_other_modals(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    mode_label: &str,
    failures: &mut Vec<String>,
) {
    let theme_mode = if mode_label == "light" {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    let providers = sample_providers();

    let af_wf_probe: crate::bots_pane::LayoutProbe =
        Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new()));
    let af_wf_review_probe: ReviewApprovalsProbe = Arc::new(std::sync::Mutex::new(None));
    let af_wf = cx.new(|cx| {
        let mut m = AfWorkflowModal::new(
            cx,
            AfWorkflowModalCallbacks {
                on_refresh: Arc::new(|_, _| {}),
                on_refresh_models: Arc::new(|_| {}),
                on_check: Arc::new(|_, _| {}),
                on_save: Arc::new(|_, _| {}),
                on_delete: Arc::new(|_, _| {}),
                on_install_kit: Arc::new(|_| {}),
                on_save_model_default: Arc::new(|_, _, _| {}),
                on_apply_all_model_defaults: Arc::new(|_, _, _| {}),
                on_close: Arc::new(|| {}),
            },
        );
        m.theme_mode = theme_mode;
        m.state.set_capabilities(Some(desk_protocol::Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: desk_protocol::CapabilityId::ALL
                .iter()
                .map(|id| {
                    (
                        id.id().to_string(),
                        desk_protocol::CapabilityState::Available,
                    )
                })
                .collect(),
        }));
        m.layout_probe = Some(Arc::clone(&af_wf_probe));
        m.review_approvals_probe = Some(Arc::clone(&af_wf_review_probe));
        m.state.project_name = "매우긴프로젝트이름테스트저장소".to_string();
        m.state.has_live_runs = true;
        m.state.active_run_count = 3;
        m.state.diagnostics_open = true;
        m.state.raw_diagnostic_detail = Some("line1\nline2\nline3\nline4\nline5".to_string());
        m.state.picker_providers = providers.clone();
        m.state.clone_builtin_template("core-stage1");
        m
    });

    let wf = cx.new(|cx| {
        let mut m = WorkflowModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        m.state.set_capabilities(Some(desk_protocol::Capabilities {
            schema: desk_protocol::CAPABILITIES_SCHEMA,
            items: desk_protocol::CapabilityId::ALL
                .iter()
                .map(|id| {
                    (
                        id.id().to_string(),
                        desk_protocol::CapabilityState::Available,
                    )
                })
                .collect(),
        }));
        m.state.trigger_choice = WorkflowTriggerChoice::Schedule;
        m.state.steps = vec![
            WorkflowStepKind::Check.default_step_json(0),
            WorkflowStepKind::AskOwner.default_step_json(1),
            WorkflowStepKind::Check.default_step_json(2),
            WorkflowStepKind::AskOwner.default_step_json(3),
            WorkflowStepKind::Check.default_step_json(4),
            WorkflowStepKind::AskOwner.default_step_json(5),
        ];
        m.state.error_message = Some("오류 안내 배너 테스트 문구입니다.".to_string());
        m
    });

    let af_start = cx.new(|cx| {
        let mut m = AfStartTaskModal::new(
            cx,
            AfStartModalCallbacks {
                on_submit: Arc::new(|_| {}),
                on_open_workflow_editor: Arc::new(|_, _| {}),
                on_install_kit: Arc::new(|_| {}),
                on_refresh_models: Arc::new(|_| {}),
                on_open_tasks_pr: Arc::new(|| {}),
                on_close: Arc::new(|| {}),
            },
        );
        m.theme_mode = theme_mode;
        m.state.project_name = "매우긴프로젝트이름테스트저장소".to_string();
        m.state.picker_providers = providers.clone();
        m
    });

    let routine = cx.new(|cx| {
        let mut m = RoutineModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        m
    });

    let wizard = cx.new(|cx| {
        let mut m = ConnectWizardModal::new(
            cx,
            ConnectWizardCallbacks {
                on_submit_upsert: Arc::new(|_| {}),
                on_start_oauth: Arc::new(|_, _| {}),
                on_complete_oauth: Arc::new(|_, _| {}),
                on_open_url: Arc::new(|_| {}),
                on_close: Arc::new(|| {}),
            },
        );
        m.theme_mode = theme_mode;
        m.state.step = WizardStep::SafetyPolicy;
        m
    });

    let add_proj = cx.new(|cx| {
        let mut m = AddProjectModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        m
    });
    let add_acct = cx.new(|cx| {
        let mut m = AddAccountModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        m.state.host_kind = HostDeploymentKind::CloudVm;
        m.state.error_message = Some("원격 호스트 인증 안내 메시지 테스트".to_string());
        m
    });
    let new_sess = cx.new(|cx| {
        let mut m = NewSessionModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
        m.theme_mode = theme_mode;
        m.state.sync_options(
            vec![ProjectOption {
                id: "p1".to_string(),
                name: "매우긴프로젝트이름테스트저장소".to_string(),
            }],
            vec!["claude".to_string(), "codex".to_string()],
        );
        m.state
            .composer
            .replace_text_in_range(None, "첫 줄\n둘째 줄\n셋째 줄\n넷째 줄");
        m.state.error_message = Some("테스트 오류 배너".to_string());
        m
    });

    let mcp_inst = cx.new(|cx| {
        let mut m = McpInstallModal::new(
            cx,
            McpInstallCallbacks {
                on_request_preview: Arc::new(|_| {}),
                on_test_preview: Arc::new(|_| {}),
                on_confirm_install: Arc::new(|_| {}),
                on_close: Arc::new(|| {}),
            },
        );
        m.theme_mode = theme_mode;
        m.state.open(
            sample_mcp_entry(),
            None,
            vec![("b1".to_string(), "딥 드릴".to_string())],
        );
        m
    });

    for &(win_w, win_h) in &WINDOW_SIZES {
        af_wf_probe.lock().expect("af_wf_probe").clear();
        *af_wf_review_probe.lock().expect("af_wf_review_probe") = None;
        af_wf.update(cx, |m, _| {
            m.state.active_tab = AfWorkflowTab::Stages;
            if let Some(review_idx) = m
                .state
                .parsed_graph
                .as_ref()
                .and_then(|g| g.nodes.iter().position(|n| n.kind == AfStageKind::Review))
            {
                m.state.selected_stage_idx = review_idx;
            }
        });
        let b1 = measure_scrim_modal(window, cx, win_w, win_h, palette, af_wf.clone());
        check_scrim_fit(
            &format!("af_workflow[{mode_label}]:Stages"),
            win_w,
            win_h,
            b1,
            failures,
        );
        {
            if let Some((child_bounds, interactive_hitbox_count, label)) = af_wf_review_probe
                .lock()
                .expect("af_wf_review_probe")
                .clone()
            {
                if child_bounds.len() != 1 {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h} review min-approvals row: expected 1 read-only child (no adjust buttons), got {}",
                        child_bounds.len()
                    ));
                }
                if label != "최소 승인 수: 2명 (고정)" {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h} review min-approvals label: expected '최소 승인 수: 2명 (고정)', got '{label}'"
                    ));
                }
                match interactive_hitbox_count {
                    Some(0) => {}
                    Some(count) => {
                        failures.push(format!(
                            "af_workflow[{mode_label}]@{win_w}x{win_h} review min-approvals row: expected 0 interactive hitboxes, got {count}"
                        ));
                    }
                    None => {
                        failures.push(format!(
                            "af_workflow[{mode_label}]@{win_w}x{win_h} review min-approvals row: failed to measure interactive hitbox count"
                        ));
                    }
                }
                if let Some(b) = child_bounds.first().copied() {
                    let w = f32::from(b.size.width);
                    let h = f32::from(b.size.height);
                    println!(
                        "REVIEW_MIN_APPROVALS[{mode_label}] {win_w}x{win_h}: w={w:.1} h={h:.1} hitboxes={interactive_hitbox_count:?} label={label}"
                    );
                    if w < 60.0 || h > 26.0 {
                        failures.push(format!(
                            "af_workflow[{mode_label}]@{win_w}x{win_h} review min-approvals fixed display: expected w>=60.0 && h<=26.0, got w={w:.1} h={h:.1}"
                        ));
                    }
                    check_no_vertical_crush(
                        &format!("af_workflow[{mode_label}]:review-min-approvals"),
                        win_w,
                        win_h,
                        b,
                        failures,
                    );
                } else {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h}: missing review min-approvals child bounds"
                    ));
                }
            } else {
                failures.push(format!(
                    "af_workflow[{mode_label}]@{win_w}x{win_h}: missing review min-approvals probe data"
                ));
            }
            let map = af_wf_probe.lock().expect("af_wf_probe");
            for (idx, label) in ["1. spec", "2. plan", "3. work"].iter().enumerate() {
                let key = match idx {
                    0 => "af-stage-title-0",
                    1 => "af-stage-title-1",
                    _ => "af-stage-title-2",
                };
                if let Some(b) = map.get(key).copied() {
                    let w = f32::from(b.size.width);
                    let h = f32::from(b.size.height);
                    println!(
                        "STAGE_TITLE[{mode_label}] {win_w}x{win_h} {label}: w={w:.1} h={h:.1}"
                    );
                    if w < 45.0 || h > 26.0 {
                        failures.push(format!(
                            "af_workflow[{mode_label}]@{win_w}x{win_h} {label}: expected w>=45.0 && h<=26.0, got w={w:.1} h={h:.1}"
                        ));
                    }
                    check_no_vertical_crush(
                        &format!("af_workflow[{mode_label}]:{label}"),
                        win_w,
                        win_h,
                        b,
                        failures,
                    );
                } else {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h} {label}: missing stage title bounds"
                    ));
                }
            }
            if let Some(crushed) = map.get("af-stage-crushed").copied() {
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:stage-header-child"),
                    win_w,
                    win_h,
                    crushed,
                    failures,
                );
            }
            if let Some(b) = map.get("af-model-card-title").copied() {
                let w = f32::from(b.size.width);
                let h = f32::from(b.size.height);
                if w < 45.0 || h > 26.0 {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h} model-card-title: expected w>=45.0 && h<=26.0, got w={w:.1} h={h:.1}"
                    ));
                }
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:model-card-title"),
                    win_w,
                    win_h,
                    b,
                    failures,
                );
            } else {
                failures.push(format!(
                    "af_workflow[{mode_label}]@{win_w}x{win_h}: missing af-model-card-title bounds"
                ));
            }
            if let Some(crushed) = map.get("af-model-card-crushed").copied() {
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:model-card-child"),
                    win_w,
                    win_h,
                    crushed,
                    failures,
                );
            }
        }

        af_wf_probe.lock().expect("af_wf_probe").clear();
        af_wf.update(cx, |m, _| m.state.active_tab = AfWorkflowTab::YamlRaw);
        let b1y = measure_scrim_modal(window, cx, win_w, win_h, palette, af_wf.clone());
        check_scrim_fit(
            &format!("af_workflow[{mode_label}]:YamlRaw"),
            win_w,
            win_h,
            b1y,
            failures,
        );
        {
            let map = af_wf_probe.lock().expect("af_wf_probe");
            if let Some(b) = map.get("af-yaml-header-id").copied() {
                let w = f32::from(b.size.width);
                let h = f32::from(b.size.height);
                if w < 45.0 || h > 26.0 {
                    failures.push(format!(
                        "af_workflow[{mode_label}]@{win_w}x{win_h} yaml-header-id: expected w>=45.0 && h<=26.0, got w={w:.1} h={h:.1}"
                    ));
                }
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:yaml-header-id"),
                    win_w,
                    win_h,
                    b,
                    failures,
                );
            } else {
                failures.push(format!(
                    "af_workflow[{mode_label}]@{win_w}x{win_h}: missing af-yaml-header-id bounds"
                ));
            }
            if let Some(crushed) = map.get("af-yaml-crushed").copied() {
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:yaml-header-child"),
                    win_w,
                    win_h,
                    crushed,
                    failures,
                );
            }
        }

        let b2 = measure_scrim_modal(window, cx, win_w, win_h, palette, wf.clone());
        check_scrim_fit(
            &format!("workflow_modal[{mode_label}]"),
            win_w,
            win_h,
            b2,
            failures,
        );
        let wf_max_h = wf.read_with(cx, |m, _| f32::from(m.body_scroll.max_offset().height));
        if win_h <= 640.0 && wf_max_h <= 0.0 {
            failures.push(format!(
                "workflow_modal[{mode_label}]@{win_w}x{win_h}: expected body_scroll max_offset > 0 for 6 steps"
            ));
        }

        let b3 = measure_scrim_modal(window, cx, win_w, win_h, palette, af_start.clone());
        check_scrim_fit(
            &format!("af_start_modal[{mode_label}]"),
            win_w,
            win_h,
            b3,
            failures,
        );

        let b4 = measure_scrim_modal(window, cx, win_w, win_h, palette, routine.clone());
        check_scrim_fit(
            &format!("routine_modal[{mode_label}]"),
            win_w,
            win_h,
            b4,
            failures,
        );

        let b5 = measure_scrim_modal(window, cx, win_w, win_h, palette, wizard.clone());
        check_scrim_fit(
            &format!("connect_wizard[{mode_label}]"),
            win_w,
            win_h,
            b5,
            failures,
        );

        let b6 = measure_scrim_modal(window, cx, win_w, win_h, palette, add_proj.clone());
        check_scrim_fit(
            &format!("add_project[{mode_label}]"),
            win_w,
            win_h,
            b6,
            failures,
        );

        let b7 = measure_scrim_modal(window, cx, win_w, win_h, palette, add_acct.clone());
        check_scrim_fit(
            &format!("add_account[{mode_label}]"),
            win_w,
            win_h,
            b7,
            failures,
        );

        new_sess.update(cx, |m, _| {
            m.state.select_model(crate::model_picker::ModelSelection {
                provider: "claude".to_string(),
                model: None,
                effort: None,
            });
            m.state.error_message = Some("테스트 오류 배너".to_string());
        });
        let b8 = measure_scrim_modal(window, cx, win_w, win_h, palette, new_sess.clone());
        check_scrim_fit(
            &format!("new_session[{mode_label}]"),
            win_w,
            win_h,
            b8,
            failures,
        );
        new_sess.update(cx, |m, _| {
            m.state.set_registry(audit_provider_registry(3));
            m.state.sync_options(
                vec![ProjectOption {
                    id: "p1".to_string(),
                    name: "매우긴프로젝트이름테스트저장소".to_string(),
                }],
                vec!["claude".to_string(), "codex".to_string(), "agy".to_string()],
            );
            m.state.error_message = None;
            m.state.select_model(crate::model_picker::ModelSelection {
                provider: "agy".to_string(),
                model: None,
                effort: None,
            });
        });
        let b8_agy = measure_scrim_modal(window, cx, win_w, win_h, palette, new_sess.clone());
        check_scrim_fit(
            &format!("new_session[{mode_label}]:agy_ro_guard"),
            win_w,
            win_h,
            b8_agy,
            failures,
        );

        mcp_inst.update(cx, |m, _| {
            m.state.step = McpInstallStep::Configure;
            m.state.preview = None;
        });
        let b9 = measure_scrim_modal(window, cx, win_w, win_h, palette, mcp_inst.clone());
        check_scrim_fit(
            &format!("mcp_install[{mode_label}]:Cfg"),
            win_w,
            win_h,
            b9,
            failures,
        );

        mcp_inst.update(cx, |m, _| {
            m.state.step = McpInstallStep::Confirm;
            m.state.preview = Some(McpMarketplacePreviewResponse {
                intent_id: "int-1".to_string(),
                intent_hash: "hash-1".to_string(),
                expires_at: 9_999_999_999,
                catalog_id: "linear".to_string(),
                install_id: "inst-1".to_string(),
                pinned_version: "1.2.3".to_string(),
                transport: McpMarketplaceTransport::Stdio,
                host_compat: McpMarketplaceHostCompat::Both,
                current_host_kind: McpMarketplaceHostKind::CloudVm,
                host_compatible: false,
                risk_tier: McpMarketplaceRiskTier::MutatingRequiresApproval,
                default_action_classes: vec!["read".to_string(), "write".to_string()],
                resolved_spec_without_secrets: McpServerSpec::Stdio {
                    command: "npx".to_string(),
                    args: vec![
                        "-y".to_string(),
                        "@linear/mcp-server@1.2.3".to_string(),
                        "--very-long-flag-argument-for-layout-check".to_string(),
                    ],
                    env: None,
                    cwd: None,
                    enabled: Some(true),
                },
                required_secrets: Vec::new(),
                target_providers: Vec::new(),
                target_bot_ids: vec!["b1".to_string()],
                policy_epoch: 1,
            });
        });
        let b9c = measure_scrim_modal(window, cx, win_w, win_h, palette, mcp_inst.clone());
        check_scrim_fit(
            &format!("mcp_install[{mode_label}]:Conf"),
            win_w,
            win_h,
            b9c,
            failures,
        );
    }

    let custom_review_cases = [
        (
            "min-approvals-three",
            "id: custom-three\nversion: 1\nkind: graph\nentry: work\nnodes:\n  work: {kind: agent_step, phase: executing}\n  review: {kind: review, phase: verifying, scope: run, min_approvals: 3}\n  done: {kind: done, disposition: pr}\nroutes:\n  work: {exited: review}\n  review: {approve: done, request-changes: work}\n",
            "최소 승인 수: 3명 (고정)",
        ),
        (
            "min-approvals-absent",
            "# block comment\nid: custom-absent\nversion: 1\nkind: graph\nmodel: top-model\nentry: work\nnodes:\n  work:\n    kind: agent_step\n    phase: executing\n    model: work-model\n    effort: high\n  review:\n    kind: review\n    phase: verifying\n    scope: run\n  done:\n    kind: done\n    disposition: pr\nroutes:\n  work:\n    exited: review\n  review:\n    approve: done\n    request-changes: work\n",
            "최소 승인 수: 2명 (고정)",
        ),
    ];
    for (case_name, yaml_text, expected_label) in custom_review_cases {
        *af_wf_review_probe.lock().expect("af_wf_review_probe") = None;
        let custom_item = desk_protocol::AfCompositionItem {
            id: case_name.to_string(),
            selector: format!(".agent-flow/compositions/{case_name}.yaml"),
            source: desk_protocol::AfCompositionSource::Custom,
            read_only: false,
            cloneable: true,
            label: case_name.to_string(),
            summary: case_name.to_string(),
            disposition: Some(desk_protocol::AfCompositionDisposition::Pr),
            rel_path: Some(format!(".agent-flow/compositions/{case_name}.yaml")),
            yaml: Some(yaml_text.to_string()),
            sha256: Some("b".repeat(64)),
            valid: true,
            digest_expanded: None,
            fuel_bound: None,
            errors: Vec::new(),
            nodes: None,
            edges: None,
            nodes_summary: None,
            has_active_run: Some(false),
        };
        af_wf.update(cx, |m, _| {
            m.state.load_composition_item(&custom_item);
            m.state.active_tab = AfWorkflowTab::Stages;
            if let Some(review_idx) = m
                .state
                .parsed_graph
                .as_ref()
                .and_then(|g| g.nodes.iter().position(|n| n.kind == AfStageKind::Review))
            {
                m.state.selected_stage_idx = review_idx;
            }
        });
        let _ = measure_scrim_modal(window, cx, 1280.0, 800.0, palette, af_wf.clone());
        if let Some((child_bounds, interactive_hitbox_count, label)) = af_wf_review_probe
            .lock()
            .expect("af_wf_review_probe")
            .clone()
        {
            if child_bounds.len() != 1 {
                failures.push(format!(
                    "af_workflow[{mode_label}]:{case_name} review min-approvals row: expected 1 read-only child, got {}",
                    child_bounds.len()
                ));
            }
            if interactive_hitbox_count != Some(0) {
                failures.push(format!(
                    "af_workflow[{mode_label}]:{case_name} review min-approvals row: expected 0 interactive hitboxes, got {interactive_hitbox_count:?}"
                ));
            }
            if label != expected_label {
                failures.push(format!(
                    "af_workflow[{mode_label}]:{case_name} review min-approvals label: expected '{expected_label}', got '{label}'"
                ));
            }
            if let Some(b) = child_bounds.first().copied() {
                println!(
                    "REVIEW_MIN_APPROVALS[{mode_label}] {case_name}: w={:.1} h={:.1} hitboxes={interactive_hitbox_count:?} label={label}",
                    f32::from(b.size.width),
                    f32::from(b.size.height)
                );
                check_no_vertical_crush(
                    &format!("af_workflow[{mode_label}]:{case_name}"),
                    1280.0,
                    800.0,
                    b,
                    failures,
                );
            }
        } else {
            failures.push(format!(
                "af_workflow[{mode_label}]:{case_name}: missing review min-approvals probe data"
            ));
        }
    }
}

fn audit_provider_registry(count: usize) -> desk_protocol::ProviderRegistry {
    let make = |id: &str, name: &str, delegation: bool, effort: bool| {
        desk_protocol::ProviderDescriptorDto {
            id: id.to_string(),
            display_name: name.to_string(),
            aliases: Vec::new(),
            enabled: true,
            setup_label: name.to_string(),
            setup_subtitle: format!("{name} 구독 CLI"),
            login_command: Some(format!("{id} login")),
            login_deferred_to_session: !delegation,
            manual_refresh_only: !delegation,
            model_refresh: if delegation {
                desk_protocol::ModelRefreshDto::Background
            } else {
                desk_protocol::ModelRefreshDto::Manual
            },
            capabilities: desk_protocol::ProviderCapabilitiesDto {
                reasoning_effort: effort,
                routing_tools: !delegation,
                auto_fallback: delegation,
                af_coding_delegation: delegation,
                read_only: delegation,
            },
            cli_sync_supported: true,
            cli_sync_path: Some(format!(".{id}/AGENTS.md")),
            config_root: delegation.then(|| id.to_string()),
        }
    };
    let mut items = Vec::new();
    if count >= 3 {
        items.push(make("claude", "Claude", true, true));
        items.push(make("codex", "Codex", true, true));
        items.push(make("agy", "Antigravity", false, false));
    }
    if count >= 4 {
        items.push(make("acme", "Acme CLI", true, true));
    }
    desk_protocol::ProviderRegistry::new(items)
}

fn audit_provider_registry_variants(
    window: &mut Window,
    cx: &mut App,
    palette: &'static ThemePalette,
    mode_label: &str,
    failures: &mut Vec<String>,
) {
    let theme_mode = if mode_label == "light" {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    for (reg_tag, count) in [("0p", 0usize), ("3p", 3), ("4p", 4)] {
        let registry = audit_provider_registry(count);
        let add_bot = cx.new(|cx| {
            let mut m = AddBotModal::new(cx, Arc::new(|_| {}), Arc::new(|| {}));
            m.theme_mode = theme_mode;
            m.set_registry(registry.clone(), cx);
            m
        });
        let af_start = cx.new(|cx| {
            let mut m = AfStartTaskModal::new(
                cx,
                AfStartModalCallbacks {
                    on_submit: Arc::new(|_| {}),
                    on_open_workflow_editor: Arc::new(|_, _| {}),
                    on_install_kit: Arc::new(|_| {}),
                    on_refresh_models: Arc::new(|_| {}),
                    on_open_tasks_pr: Arc::new(|| {}),
                    on_close: Arc::new(|| {}),
                },
            );
            m.theme_mode = theme_mode;
            m.state.set_registry(registry.clone());
            m.state.reset_for_project(
                "proj-1".to_string(),
                "레지스트리 감사 프로젝트".to_string(),
                registry
                    .ids()
                    .first()
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
            );
            m
        });
        let af_wf_probe: crate::bots_pane::LayoutProbe =
            Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new()));
        let af_wf = cx.new(|cx| {
            let mut m = AfWorkflowModal::new(
                cx,
                AfWorkflowModalCallbacks {
                    on_refresh: Arc::new(|_, _| {}),
                    on_refresh_models: Arc::new(|_| {}),
                    on_check: Arc::new(|_, _| {}),
                    on_save: Arc::new(|_, _| {}),
                    on_delete: Arc::new(|_, _| {}),
                    on_install_kit: Arc::new(|_| {}),
                    on_save_model_default: Arc::new(|_, _, _| {}),
                    on_apply_all_model_defaults: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|| {}),
                },
            );
            m.theme_mode = theme_mode;
            m.state.set_capabilities(Some(desk_protocol::Capabilities {
                schema: desk_protocol::CAPABILITIES_SCHEMA,
                items: desk_protocol::CapabilityId::ALL
                    .iter()
                    .map(|id| {
                        (
                            id.id().to_string(),
                            desk_protocol::CapabilityState::Available,
                        )
                    })
                    .collect(),
            }));
            m.layout_probe = Some(Arc::clone(&af_wf_probe));
            m.state.set_registry(registry.clone());
            m.state.project_name = "레지스트리 감사 프로젝트".to_string();
            m.state.clone_builtin_template("core-stage1");
            m.state.active_tab = AfWorkflowTab::Stages;
            m
        });

        for &(win_w, win_h) in &WINDOW_SIZES {
            add_bot.update(cx, |m, _| {
                m.state.open_blank_form();
                m.state
                    .set_subagent_mode(crate::add_bot_modal::SubagentModeChoice::Manual);
            });
            let bot_form_b =
                measure_scrim_modal(window, cx, win_w, win_h, palette, add_bot.clone());
            check_scrim_fit(
                &format!("add_bot[{mode_label}][{reg_tag}]:CreateForm"),
                win_w,
                win_h,
                bot_form_b,
                failures,
            );
            let form_vp = add_bot.read_with(cx, |m, _| m.form_scroll.bounds());
            if f32::from(form_vp.bottom()) > f32::from(bot_form_b.bottom()) + 0.5 {
                failures.push(format!(
                    "add_bot[{mode_label}][{reg_tag}]:CreateForm@{win_w}x{win_h}: form_vp bottom {:.1} > card_b {:.1}",
                    f32::from(form_vp.bottom()),
                    f32::from(bot_form_b.bottom())
                ));
            }

            add_bot.update(cx, |m, _| {
                m.state.open_create_room();
                m.state.apply_room_preset(0);
            });
            let bot_room_b =
                measure_scrim_modal(window, cx, win_w, win_h, palette, add_bot.clone());
            check_scrim_fit(
                &format!("add_bot[{mode_label}][{reg_tag}]:CreateRoom"),
                win_w,
                win_h,
                bot_room_b,
                failures,
            );

            let start_b = measure_scrim_modal(window, cx, win_w, win_h, palette, af_start.clone());
            check_scrim_fit(
                &format!("af_start_modal[{mode_label}][{reg_tag}]"),
                win_w,
                win_h,
                start_b,
                failures,
            );

            af_wf_probe.lock().expect("af_wf_probe").clear();
            let wf_b = measure_scrim_modal(window, cx, win_w, win_h, palette, af_wf.clone());
            check_scrim_fit(
                &format!("af_workflow[{mode_label}][{reg_tag}]:Stages"),
                win_w,
                win_h,
                wf_b,
                failures,
            );
            let map = af_wf_probe.lock().expect("af_wf_probe");
            for key in [
                "af-stage-title-0",
                "af-stage-title-1",
                "af-stage-title-2",
                "af-model-card-title",
            ] {
                if let Some(b) = map.get(key).copied() {
                    check_no_vertical_crush(
                        &format!("af_workflow[{mode_label}][{reg_tag}]:{key}"),
                        win_w,
                        win_h,
                        b,
                        failures,
                    );
                }
            }
        }
    }
}

fn run_all_checks(window: &mut Window, cx: &mut App) -> Vec<String> {
    let mut failures = Vec::new();
    for (mode, label) in [(ThemeMode::Dark, "dark"), (ThemeMode::Light, "light")] {
        let palette = ThemePalette::for_mode(mode);
        audit_shared_primitives(window, cx, palette, label, &mut failures);
        audit_model_picker(window, cx, palette, label, &mut failures);
        audit_add_bot_modal(window, cx, palette, label, &mut failures);
        audit_other_modals(window, cx, palette, label, &mut failures);
        audit_provider_registry_variants(window, cx, palette, label, &mut failures);
    }
    failures
}

struct AuditRoot;

impl Render for AuditRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| run_all_checks(window, cx)));
                match outcome {
                    Ok(failures) if failures.is_empty() => {
                        println!(
                            "ui_layout_audit: all CoreText/Taffy checks passed (viewport={:?})",
                            window.viewport_size()
                        );
                        std::process::exit(0);
                    }
                    Ok(failures) => {
                        for failure in &failures {
                            eprintln!("FAIL: {failure}");
                        }
                        eprintln!("ui_layout_audit: {} failures detected", failures.len());
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during ui_layout_audit");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(900.0), px(640.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| AuditRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
