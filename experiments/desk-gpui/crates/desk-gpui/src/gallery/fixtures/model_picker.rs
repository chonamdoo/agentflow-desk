use std::sync::{Arc, Mutex};

use gpui::{Bounds, IntoElement, ParentElement, Pixels, Styled, div, px, rgb};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::model_picker::{
    ModelPickerHandlers, ModelPickerPopover, ModelSelection, PickerModelOption, PickerProvider,
    format_picker_trigger_label, render_model_picker_popover, render_model_picker_trigger,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["model_picker.rs"];
const LONG_DISCOVERY_ERR: &str = "https://models.internal.example.com/v1/providers/custom-gateway/discovery 호출이 시간 초과되어 모델 목록을 불러오지 못했습니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ModelPicker, SOURCES;
    "typical", Typical, typical, || sv(&["Claude", "Claude Opus 4.5", "생각하는 정도"]), None;
    "empty", Empty, empty, || sv(&["Codex", "모델 목록을 불러오는 중..."]), None;
    "dense", Dense, dense, || sv(&["Claude", "id:gallery-model-popover-101", "id:gallery-model-popover-102", "생각하는 정도"]), None;
    "blocked", Blocked, blocked, || sv(&["진행 중인 대화는 현재 프로바이더 모델만 변경 가능"]), None;
    "long-text", LongText, long_text, || sv(&["Custom Gateway", LONG_DISCOVERY_ERR]), None;
);

fn model_opt(
    id: &str,
    label: &str,
    default: bool,
    desc: Option<&str>,
    efforts: &[&str],
) -> PickerModelOption {
    PickerModelOption {
        id: id.into(),
        label: label.into(),
        resolved_id: Some(id.into()),
        is_default: default,
        efforts: efforts.iter().map(|s| (*s).into()).collect(),
        default_effort: efforts.first().map(|s| (*s).into()),
        description: desc.map(Into::into),
        service_tiers: Vec::new(),
    }
}

fn render_picker(
    fx: &mut FixtureCx,
    providers: Vec<PickerProvider>,
    selection: Option<ModelSelection>,
    active_tab: Option<&str>,
    locked: bool,
    show_refresh: bool,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let active_tab = active_tab.map(str::to_string);
    let label = format_picker_trigger_label(&providers, selection.as_ref(), true);
    let trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>> = Arc::new(Mutex::new(None));
    Box::new(move || {
        let on_refresh = show_refresh
            .then(|| Arc::new(|_: String, _: &mut gpui::Window, _: &mut gpui::App| {}) as Arc<_>);
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S3U))
            .child(render_model_picker_trigger(
                "gallery-model-trigger",
                label.clone(),
                true,
                false,
                palette,
                trigger_bounds.clone(),
                |_, _, _| {},
            ))
            .child(render_model_picker_popover(
                ModelPickerPopover {
                    id_prefix: "gallery-model-popover",
                    providers: &providers,
                    selection: selection.as_ref(),
                    active_tab_provider: active_tab.as_deref(),
                    lock_provider_for_session: locked,
                    show_effort: true,
                    show_service_tier: true,
                    palette,
                    trigger_bounds: trigger_bounds.clone(),
                    auth_needed_providers: None,
                },
                ModelPickerHandlers {
                    on_switch_tab: Arc::new(|_, _, _| {}),
                    on_select: Arc::new(|_, _, _| {}),
                    on_close: Arc::new(|_, _| {}),
                    on_refresh,
                    on_connect: Some(Arc::new(|_, _, _| {})),
                },
            ))
            .into_any_element()
    })
}

fn live(
    id: &str,
    name: &str,
    supports_effort: bool,
    models: Vec<PickerModelOption>,
) -> PickerProvider {
    PickerProvider {
        id: id.into(),
        display_name: name.into(),
        supports_effort,
        models,
        discovery_status: Some("live".into()),
        discovery_error: None,
        discovery_failure_kind: None,
        omitted_model_count: 0,
        omitted_model_reasons: Vec::new(),
        dropped_models: Default::default(),
    }
}

fn empty_prov(id: &str, name: &str, status: &str, err: Option<&str>) -> PickerProvider {
    PickerProvider {
        id: id.into(),
        display_name: name.into(),
        supports_effort: false,
        models: Vec::new(),
        discovery_status: Some(status.into()),
        discovery_error: err.map(Into::into),
        discovery_failure_kind: None,
        omitted_model_count: 0,
        omitted_model_reasons: Vec::new(),
        dropped_models: Default::default(),
    }
}

fn claude_provider() -> PickerProvider {
    live(
        "claude",
        "Claude",
        true,
        vec![
            model_opt(
                "opus",
                "Claude Opus 4.5",
                true,
                Some("심층 추론 모델"),
                &["low", "medium", "high", "max"],
            ),
            model_opt(
                "sonnet",
                "Claude Sonnet 4.5",
                false,
                Some("균형 잡힌 코딩 모델"),
                &["low", "medium", "high"],
            ),
        ],
    )
}

fn sel(provider: &str, model: &str, effort: &str) -> Option<ModelSelection> {
    Some(ModelSelection {
        provider: provider.into(),
        model: Some(model.into()),
        effort: Some(effort.into()),
        service_tier: None,
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    render_picker(
        fx,
        vec![claude_provider()],
        sel("claude", "opus", "high"),
        Some("claude"),
        false,
        true,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    render_picker(
        fx,
        vec![empty_prov("codex", "Codex", "pending", None)],
        None,
        Some("codex"),
        false,
        true,
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let providers = vec![
        claude_provider(),
        live(
            "codex",
            "Codex",
            true,
            vec![model_opt(
                "gpt-5",
                "GPT-5 Codex",
                true,
                None,
                &["medium", "high"],
            )],
        ),
        live(
            "gemini",
            "Gemini",
            false,
            vec![model_opt("gemini-pro", "Gemini Pro", true, None, &[])],
        ),
    ];
    render_picker(
        fx,
        providers,
        sel("claude", "sonnet", "medium"),
        Some("claude"),
        false,
        true,
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let providers = vec![
        claude_provider(),
        live(
            "codex",
            "Codex",
            false,
            vec![model_opt("gpt-5", "GPT-5", true, None, &[])],
        ),
    ];
    render_picker(
        fx,
        providers,
        sel("claude", "opus", "medium"),
        Some("claude"),
        true,
        false,
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let prov = empty_prov(
        "custom",
        "Custom Gateway",
        "failed",
        Some(LONG_DISCOVERY_ERR),
    );
    render_picker(fx, vec![prov], None, Some("custom"), false, true)
}
