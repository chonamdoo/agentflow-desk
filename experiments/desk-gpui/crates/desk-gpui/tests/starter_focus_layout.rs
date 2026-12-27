use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, HostMode, MessageAttachment,
    StarterIssueItem, StarterIssueLinkSource, StarterIssueReasonKind,
    StarterIssueRevalidationResponse, StarterIssueRevalidationStatus, StarterIssuesListResponse,
    StarterIssuesStatus,
};
use gpui::{
    App, AppContext, Application, Bounds, ClickEvent, Context, Entity, EntityInputHandler,
    IntoElement, Keystroke, ParentElement, Render, Styled, Window, WindowBounds, WindowHandle,
    WindowOptions, div, point, px, size,
};

use crate::new_session_modal::{
    NewSessionModal, ProjectOption, StarterBlockKind, StarterDraftFillOutcome,
    StarterIssueRevalidationRequest, StarterKeyTarget, StarterSubmitAction,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;

struct ProbeRoot {
    modal: Entity<NewSessionModal>,
    height: f32,
}

impl Render for ProbeRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .w(px(900.0))
            .h(px(self.height))
            .child(render_modal_scrim(
                ThemePalette::for_mode(ThemeMode::Dark),
                self.modal.clone(),
            ))
    }
}

struct Probe {
    root: WindowHandle<ProbeRoot>,
    modal: Entity<NewSessionModal>,
}

impl Probe {
    fn with<R>(
        &self,
        cx: &mut App,
        edit: impl FnOnce(&mut NewSessionModal, &mut Window, &mut Context<NewSessionModal>) -> R,
    ) -> R {
        let any: gpui::AnyWindowHandle = self.root.into();
        any.update(cx, |_, window, cx| {
            self.modal.update(cx, |m, cx| {
                let out = edit(m, window, cx);
                cx.notify();
                out
            })
        })
        .expect("update modal")
    }

    fn draw(&self, cx: &mut App) {
        let any: gpui::AnyWindowHandle = self.root.into();
        for _ in 0..3 {
            any.update(cx, |_, window, cx| window.draw(cx).clear())
                .expect("draw");
        }
    }

    fn press(&self, cx: &mut App, key: &str) {
        let any: gpui::AnyWindowHandle = self.root.into();
        let keystroke = Keystroke::parse(key).expect("keystroke");
        let releases_click = matches!(keystroke.key.as_str(), "enter" | "space");
        any.update(cx, |_, window, cx| {
            window.dispatch_keystroke(keystroke, cx);
            window.draw(cx).clear();
        })
        .expect("press key");
        if releases_click {
            self.with(cx, |m, window, cx| {
                if let Some(target) = m.focused_starter_target(window) {
                    let release = ClickEvent::Keyboard(Default::default());
                    m.handle_starter_click(target, &release, cx);
                }
            });
        }
        self.draw(cx);
    }

    fn focused(&self, cx: &mut App) -> (Option<StarterKeyTarget>, bool) {
        self.with(cx, |m, window, _| {
            (
                m.focused_starter_target(window),
                m.focus_handle.is_focused(window),
            )
        })
    }

    fn assert_focus(&self, cx: &mut App, target: Option<StarterKeyTarget>, label: &str) {
        assert_eq!(
            self.focused(cx),
            (target, target.is_none()),
            "{label}: window focus"
        );
    }

    fn assert_focused_item_visible(&self, cx: &mut App, label: &str) {
        let (frame, offset) = self.with(cx, |m, _, _| {
            (
                m.starter_focus_frame().expect("focused item layout"),
                f32::from(m.starter_scroll.offset().y),
            )
        });
        let [item_top, item_height, view_height] = frame;
        let top = item_top + offset;
        assert!(view_height > 0.0, "{label}: empty viewport");
        assert!(
            top >= -1.5 && (top + item_height <= view_height + 1.5 || item_height >= view_height),
            "{label}: focused item is offscreen top={top} height={item_height} view={view_height}"
        );
    }

    fn tab_to(&self, cx: &mut App, target: StarterKeyTarget) {
        self.with(cx, |m, window, _| m.focus_handle.focus(window));
        self.draw(cx);
        for _ in 0..20 {
            self.press(cx, "tab");
            if self.focused(cx).0 == Some(target) {
                return;
            }
        }
        panic!("tab never reached {target:?}");
    }
}

fn issue(number: i64) -> StarterIssueItem {
    StarterIssueItem {
        repo: "acme/desk".to_string(),
        number,
        title: "아주 긴 이슈 제목 ".repeat(20),
        state: "open".to_string(),
        reason_kind: StarterIssueReasonKind::NeedsConfirmation,
        last_activity_at: "2026-12-16T12:00:00Z".to_string(),
        latest_session_id: Some(format!("sess-{number}")),
        latest_session_title: Some("이전 작업".to_string()),
        linked_session_count: 1,
        link_source: StarterIssueLinkSource::Session,
    }
}

fn apply_list(
    probe: &Probe,
    cx: &mut App,
    project_id: &str,
    seq: u64,
    items: Vec<StarterIssueItem>,
) {
    probe.with(cx, |m, _, cx| {
        assert!(m.apply_starter_issues_result(
            0,
            project_id,
            seq,
            Ok(StarterIssuesListResponse {
                status: StarterIssuesStatus::Ok,
                repo: Some("acme/desk".to_string()),
                synced_at: Some("2026-12-16T12:00:00Z".to_string()),
                stale_after_sec: 900,
                items,
            }),
            cx,
        ));
    });
}

fn verify_toggle_keys(probe: &Probe, submits: &AtomicUsize, cx: &mut App) {
    let toggle = Some(StarterKeyTarget::ToggleVisibility);
    let expect = |cx: &mut App, expanded: bool, text: &str, label: &str| {
        probe.with(cx, |m, _, _| {
            assert_eq!(m.state.should_show_starter_section(), expanded, "{label}");
            assert_eq!(m.state.composer.text(), text, "{label}");
        });
    };
    probe.press(cx, "shift-tab");
    probe.press(cx, "space");
    expect(cx, true, "한글", "space expands");
    probe.assert_focus(cx, toggle, "space expands");
    probe.press(cx, "shift-space");
    expect(cx, false, "한글", "shift-space hides");
    for _ in 0..3 {
        probe.with(cx, |m, window, cx| {
            m.replace_text_in_range(None, " ", window, cx);
        });
        probe.draw(cx);
        expect(cx, false, "한글", "text callback of a consumed space");
        probe.assert_focus(cx, toggle, "text callback of a consumed space");
    }
    probe.press(cx, "space");
    expect(cx, true, "한글", "next space key expands");
    probe.assert_focus(cx, toggle, "next space key expands");

    probe.with(cx, |m, _, _| m.state.composer.clear());
    probe.draw(cx);
    probe.press(cx, "space");
    expect(cx, false, "", "space hides without a draft");
    probe.press(cx, "space");
    expect(cx, true, "", "space shows without a draft");
    probe.assert_focus(cx, toggle, "toggle before prefill");

    probe.with(cx, |m, window, cx| {
        m.state
            .composer
            .replace_text_in_range(None, "미리 채운 초안");
        assert!(m.handle_starter_key("enter", false, false, window, cx));
        assert!(m.focus_handle.is_focused(window));
        assert!(!m.handle_starter_key("enter", false, false, window, cx));
        assert!(!m.handle_starter_key("tab", false, false, window, cx));
    });
    probe.draw(cx);
    expect(cx, false, "미리 채운 초안", "prefilled draft");
    probe.assert_focus(cx, None, "prefilled draft");
    assert_eq!(submits.load(Ordering::SeqCst), 0);

    probe.with(cx, |m, window, cx| {
        m.state.composer.clear();
        m.state.modal_open = false;
        assert!(!m.handle_starter_key("tab", false, false, window, cx));
        assert!(!m.handle_starter_key("enter", false, false, window, cx));
        assert!(m.focus_handle.is_focused(window));
        m.state.modal_open = true;
    });
    probe.draw(cx);
}

fn verify_native_space(probe: &Probe, cx: &mut App) {
    let toggle = StarterKeyTarget::ToggleVisibility;
    let native_space = |cx: &mut App, held: bool| {
        probe.with(cx, |m, window, cx| {
            m.handle_starter_key("space", false, held, window, cx);
            m.replace_text_in_range(None, " ", window, cx);
        });
        probe.draw(cx);
    };
    let release = |cx: &mut App| probe.with(cx, |m, _, _| m.release_starter_key("space"));
    let text = |cx: &mut App| probe.with(cx, |m, _, _| m.state.composer.text().to_string());
    let shown = |cx: &mut App| probe.with(cx, |m, _, _| m.state.should_show_starter_section());

    probe.tab_to(cx, StarterKeyTarget::Example("plan_change"));
    native_space(cx, false);
    let filled = text(cx);
    assert!(!filled.is_empty() && !filled.ends_with(' '));
    probe.assert_focus(cx, None, "native space fills the draft");
    for _ in 0..3 {
        native_space(cx, true);
        assert_eq!(text(cx), filled, "repeat after focus moved to the composer");
    }
    release(cx);
    native_space(cx, false);
    native_space(cx, true);
    assert_eq!(text(cx), format!("{filled}  "), "typed space and repeat");
    release(cx);
    probe.with(cx, |m, _, _| m.state.composer.clear());
    probe.draw(cx);

    probe.tab_to(cx, toggle);
    native_space(cx, false);
    for _ in 0..3 {
        native_space(cx, true);
        assert!(!shown(cx), "repeat must not toggle again");
        assert_eq!(text(cx), "");
        probe.assert_focus(cx, Some(toggle), "repeat on the toggle");
    }
    release(cx);
    native_space(cx, false);
    assert!(shown(cx), "a new press after release toggles once");
    probe.with(cx, |m, window, cx| {
        m.replace_text_in_range(Some(0..0), "\u{3000}", window, cx);
        assert_eq!(m.state.composer.text(), "\u{3000}", "edit while held");
        m.state.composer.clear();
    });
    release(cx);
    probe.draw(cx);

    for (range, input, expected) in [
        (None, " ", "가나 "),
        (None, "\u{a0}", "가나\u{a0}"),
        (None, "\u{3000}", "가나\u{3000}"),
        (Some(0..1), " ", " 나"),
        (Some(0..1), "\u{a0}", "\u{a0}나"),
        (Some(0..1), "\u{3000}", "\u{3000}나"),
    ] {
        probe.tab_to(cx, toggle);
        probe.with(cx, |m, window, cx| {
            m.state.composer.replace_text_in_range(None, "가나");
            assert!(!m.state.composer.is_composing());
            assert_eq!(m.focused_starter_target(window), Some(toggle));
            m.replace_text_in_range(range, input, window, cx);
            assert_eq!(m.state.composer.text(), expected);
            assert!(m.focus_handle.is_focused(window));
            assert!(!m.state.starter_hidden, "text input must not activate");
            m.state.composer.clear();
        });
        probe.draw(cx);
    }

    probe.tab_to(cx, toggle);
    probe.with(cx, |m, window, cx| {
        m.replace_and_mark_text_in_range(None, "か", None, window, cx);
        assert!(m.state.composer.is_composing());
        m.replace_text_in_range(None, "\u{3000}", window, cx);
        assert_eq!(m.state.composer.text(), "\u{3000}");
        assert!(!m.state.composer.is_composing());
        m.state.composer.clear();
    });
    probe.draw(cx);
    assert!(shown(cx));
    probe.assert_focus(cx, None, "IME commit");
}

fn verify_issue_panel_focus(probe: &Probe, cx: &mut App, project_id: &str) {
    let view = Some(StarterKeyTarget::IssueView(42));
    let panel = Some(StarterKeyTarget::PreviewClose);
    probe.tab_to(cx, StarterKeyTarget::IssueView(42));
    probe.press(cx, "enter");
    probe.assert_focus(cx, panel, "issue preview opened");
    probe.assert_focused_item_visible(cx, "issue preview opened");
    probe.draw(cx);
    probe.assert_focus(cx, panel, "issue preview redraw");
    probe.assert_focused_item_visible(cx, "issue preview redraw");
    probe.press(cx, "space");
    probe.assert_focus(cx, None, "issue preview closed");

    probe.with(cx, |m, _, _| {
        m.on_revalidate_starter_issue = Some(Arc::new(|_, _, _, _, _| {}));
    });
    for moved in [false, true] {
        probe.tab_to(cx, StarterKeyTarget::IssueView(42));
        probe.press(cx, "space");
        probe.assert_focus(cx, view, "issue preview loading");
        if moved {
            probe.with(cx, |m, window, _| m.focus_handle.focus(window));
            probe.draw(cx);
        }
        probe.with(cx, |m, _, cx| {
            let request = StarterIssueRevalidationRequest {
                connection: 0,
                project_id: project_id.to_string(),
                number: 42,
                expected_repo: None,
                for_send: false,
                request_seq: m.state.starter_detail_seq,
            };
            let response = StarterIssueRevalidationResponse {
                valid: true,
                status: StarterIssueRevalidationStatus::Ok,
                repo: Some("acme/desk".to_string()),
                number: 42,
                synced_at: None,
                stale_after_sec: 900,
                item: Some(issue(42)),
            };
            assert!(m.apply_starter_issue_revalidation(&request, Ok(response), cx));
        });
        probe.draw(cx);
        if moved {
            probe.assert_focus(cx, None, "late preview must not take focus back");
        } else {
            probe.assert_focus(cx, panel, "late preview opened");
            probe.assert_focused_item_visible(cx, "late preview opened");
        }
        probe.with(cx, |m, _, _| {
            assert!(m.state.starter_preview_issue.is_some());
            assert!(m.state.composer.text().is_empty());
            m.state.close_starter_issue_preview();
        });
        probe.draw(cx);
    }
    probe.with(cx, |m, _, _| m.on_revalidate_starter_issue = None);
}

fn verify_blocked_issue_unlink_focus(
    probe: &Probe,
    submits: &AtomicUsize,
    cx: &mut App,
    project_id: &str,
) {
    let toggle = StarterKeyTarget::ToggleVisibility;
    let draft = "#42 재현 경로 정리해줘";
    let setup_blocked_issue = |cx: &mut App| {
        probe.with(cx, |m, window, cx| {
            m.state.starter_hidden = false;
            m.state.starter_force_expanded = false;
            m.state.composer.clear();
            m.state.attachments.clear();
            m.state.unlink_starter_issue();
            m.state
                .sync_runtime_status(false, HostMode::Normal, false, false, false);
            assert!(matches!(
                m.state.fill_starter_issue_draft(project_id, &issue(42)),
                StarterDraftFillOutcome::Filled { .. }
            ));
            m.state
                .composer
                .replace_text_in_range(None, "재현 경로 정리해줘");
            m.state.composer.set_cursor_utf8(4);
            m.state.attachments.push(MessageAttachment::File {
                path: "/tmp/trace.log".to_string(),
                name: Some("trace.log".to_string()),
                media_type: Some("text/plain".to_string()),
                source: None,
            });
            let StarterSubmitAction::NeedsPreSendRevalidation { request_seq, .. } =
                m.state.prepare_submit()
            else {
                panic!("expected NeedsPreSendRevalidation");
            };
            let request = StarterIssueRevalidationRequest {
                connection: m.state.host_connection,
                project_id: project_id.to_string(),
                number: 42,
                expected_repo: Some("acme/desk".to_string()),
                for_send: true,
                request_seq,
            };
            let response = StarterIssueRevalidationResponse {
                valid: false,
                status: StarterIssueRevalidationStatus::Closed,
                repo: Some("acme/desk".to_string()),
                number: 42,
                synced_at: None,
                stale_after_sec: 900,
                item: None,
            };
            assert!(m.apply_starter_issue_revalidation(&request, Ok(response), cx));
            assert!(!m.state.submitting);
            assert!(!m.state.should_show_starter_section());
            assert!(
                m.state
                    .selected_starter_issue
                    .as_ref()
                    .and_then(|item| item.blocked_reason.as_ref())
                    .is_some()
            );
            m.focus_handle.focus(window);
        });
        probe.draw(cx);
    };

    let submits_before = submits.load(Ordering::SeqCst);
    setup_blocked_issue(cx);
    probe.assert_focus(cx, None, "blocked issue starts in composer");

    probe.press(cx, "shift-tab");
    let unlink = probe
        .focused(cx)
        .0
        .expect("shift-tab must focus blocked unlink");
    assert_ne!(unlink, toggle, "shift-tab must reach unlink");
    probe.assert_focus(cx, Some(unlink), "shift-tab focuses blocked unlink");

    probe.press(cx, "shift-tab");
    probe.assert_focus(cx, Some(toggle), "shift-tab from unlink to toggle");
    probe.press(cx, "tab");
    probe.assert_focus(cx, Some(unlink), "tab from toggle to unlink");
    probe.press(cx, "tab");
    probe.assert_focus(cx, None, "tab from unlink returns to composer");

    probe.press(cx, "tab");
    probe.assert_focus(cx, Some(toggle), "forward tab reaches toggle");
    probe.press(cx, "tab");
    probe.assert_focus(cx, Some(unlink), "forward tab reaches unlink");

    probe.press(cx, "enter");
    probe.assert_focus(cx, None, "enter unlink returns focus to composer");
    probe.with(cx, |m, window, cx| {
        assert!(m.state.selected_starter_issue.is_none());
        assert!(m.state.starter_send_block_notice.is_none());
        assert_eq!(m.state.composer.text(), draft);
        assert_eq!(m.state.composer.cursor_utf8(), 4);
        assert_eq!(m.state.attachments.len(), 1);
        assert!(!m.state.submitting);
        assert!(m.handle_starter_key("enter", false, true, window, cx));
        assert!(matches!(
            m.state.prepare_submit(),
            StarterSubmitAction::DirectSubmit(_)
        ));
    });
    assert_eq!(
        submits.load(Ordering::SeqCst),
        submits_before,
        "enter unlink must not send"
    );

    setup_blocked_issue(cx);
    probe.with(cx, |m, _, _| {
        m.state.toggle_starter_hidden();
        assert!(m.state.should_show_starter_section());
        m.state
            .sync_runtime_status(false, HostMode::Normal, false, false, true);
        assert_eq!(
            m.state.starter_block_kind(),
            Some(StarterBlockKind::ReadOnlyScope)
        );
    });
    probe.draw(cx);
    probe.press(cx, "shift-tab");
    probe.assert_focus(cx, Some(unlink), "shift-tab reaches expanded unlink");
    probe.press(cx, "shift-tab");
    probe.assert_focus(
        cx,
        Some(StarterKeyTarget::Example("plan_change")),
        "expanded example",
    );
    probe.press(cx, "tab");
    probe.assert_focus(cx, Some(unlink), "tab reaches expanded unlink");
    probe.with(cx, |m, window, cx| {
        assert!(m.handle_starter_key("space", false, false, window, cx));
        m.replace_text_in_range(None, " ", window, cx);
        assert!(m.handle_starter_key("space", false, true, window, cx));
        m.replace_text_in_range(None, " ", window, cx);
        m.release_starter_key("space");
    });
    probe.draw(cx);
    probe.assert_focus(cx, None, "space unlink returns focus to composer");
    probe.with(cx, |m, _, cx| {
        assert!(m.state.selected_starter_issue.is_none());
        assert!(m.state.starter_send_block_notice.is_none());
        assert_eq!(m.state.composer.text(), draft);
        assert_eq!(m.state.composer.cursor_utf8(), 4);
        assert_eq!(m.state.attachments.len(), 1);
        assert_eq!(
            m.state.starter_block_kind(),
            Some(StarterBlockKind::ReadOnlyScope)
        );
        m.submit(cx);
        assert!(!m.state.submitting);
        assert!(matches!(
            m.state.prepare_submit(),
            StarterSubmitAction::Blocked(_)
        ));
        m.state
            .sync_runtime_status(false, HostMode::Normal, false, false, false);
        m.state.starter_hidden = false;
        m.state.starter_force_expanded = false;
    });
    probe.draw(cx);
    assert_eq!(
        submits.load(Ordering::SeqCst),
        submits_before,
        "space unlink must not send"
    );

    setup_blocked_issue(cx);
    probe.with(cx, |m, window, cx| {
        m.replace_and_mark_text_in_range(None, "ㅎ", None, window, cx);
        assert!(m.state.composer.is_composing());
        assert!(!m.handle_starter_key("tab", true, false, window, cx));
        assert!(!m.handle_starter_key("tab", false, false, window, cx));
        assert!(m.focus_handle.is_focused(window));
        m.state.composer.clear();
        m.state.attachments.clear();
        m.state.unlink_starter_issue();
    });
    probe.draw(cx);
}

fn verify(probe: &Probe, submits: &AtomicUsize, cx: &mut App) {
    let guide = Some(StarterKeyTarget::Guide);
    let (project_id, seq) = probe.with(cx, |m, window, _| {
        m.focus_handle.focus(window);
        m.state.begin_starter_issues_load().expect("start loading")
    });
    probe.draw(cx);
    probe.assert_focus(cx, None, "open");

    probe.press(cx, "tab");
    probe.assert_focus(cx, Some(StarterKeyTarget::ToggleVisibility), "first tab");
    probe.press(cx, "tab");
    probe.assert_focus(cx, guide, "second tab");
    probe.assert_focused_item_visible(cx, "before delayed list");

    let before = probe.with(cx, |m, _, _| m.starter_scroll.offset().y);
    apply_list(
        probe,
        cx,
        &project_id,
        seq,
        vec![issue(41), issue(42), issue(43)],
    );
    probe.draw(cx);
    probe.assert_focus(cx, guide, "delayed list");
    probe.assert_focused_item_visible(cx, "delayed list");
    assert!(
        probe.with(cx, |m, _, _| m.starter_scroll.offset().y) < before,
        "issues inserted above the focused guide must move the real scroll offset"
    );

    probe.with(cx, |m, _, _| {
        m.starter_scroll.set_offset(point(px(0.0), px(0.0)));
    });
    probe.draw(cx);
    assert_eq!(
        probe.with(cx, |m, _, _| m.starter_scroll.offset().y),
        px(0.0),
        "redraw without a layout change must not fight manual scrolling"
    );
    probe.press(cx, "enter");
    assert!(
        !probe.with(cx, |m, _, _| m.state.starter_guide_open),
        "offscreen action must be revealed before it can run"
    );
    probe.assert_focused_item_visible(cx, "reveal before activation");

    probe.press(cx, "enter");
    assert!(
        probe.with(cx, |m, _, _| m.state.starter_guide_open),
        "one Enter press and release must toggle the guide exactly once"
    );
    let guide_close = Some(StarterKeyTarget::GuideClose);
    probe.assert_focus(cx, guide_close, "guide opened");
    probe.assert_focused_item_visible(cx, "guide opened");
    probe.with(cx, |m, window, cx| {
        assert!(m.handle_starter_key("enter", false, true, window, cx));
        assert!(m.handle_starter_key("space", false, true, window, cx));
        assert!(m.state.starter_guide_open, "key repeat must not activate");
    });
    probe.draw(cx);
    probe.assert_focus(cx, guide_close, "guide panel keeps focus");
    probe.assert_focused_item_visible(cx, "guide panel stays in view");
    probe.tab_to(cx, StarterKeyTarget::Guide);

    probe.with(cx, |m, _, _| {
        m.state.starter_preview_issue = Some(issue(42));
    });
    probe.draw(cx);
    probe.assert_focus(cx, guide, "preview opened");
    probe.assert_focused_item_visible(cx, "preview opened");

    let view_height = |cx: &mut App| {
        probe.with(cx, |m, _, _| {
            f32::from(m.starter_scroll.bounds().size.height)
        })
    };
    let full = view_height(cx);
    probe
        .root
        .update(cx, |root, _, cx| {
            root.height = 440.0;
            cx.notify();
        })
        .expect("shrink");
    probe.draw(cx);
    assert!(view_height(cx) < full, "shrinking must reduce the viewport");
    probe.assert_focus(cx, guide, "resized");
    probe.assert_focused_item_visible(cx, "resized");
    probe
        .root
        .update(cx, |root, _, cx| {
            root.height = 640.0;
            cx.notify();
        })
        .expect("restore");
    probe.draw(cx);

    probe.press(cx, "a");
    probe.assert_focus(cx, None, "typing from a starter");
    probe.with(cx, |m, _, _| {
        assert_eq!(m.state.composer.text(), "a");
        m.state.composer.clear();
        m.state.close_starter_issue_preview();
        m.state.close_starter_guide();
    });

    probe.tab_to(cx, StarterKeyTarget::Guide);
    probe.with(cx, |m, window, cx| {
        m.replace_and_mark_text_in_range(None, "한", None, window, cx);
        assert!(m.state.composer.is_composing());
        assert!(m.focus_handle.is_focused(window));
        assert!(!m.handle_starter_key("tab", false, false, window, cx));
        assert!(m.focus_handle.is_focused(window));
        assert_eq!(m.state.composer.text(), "한");
        m.state.composer.unmark_text();
        m.state.composer.replace_text_in_range(None, "글");
        m.state.composer.set_cursor_utf8(3);
    });
    probe.draw(cx);
    probe.press(cx, "tab");
    probe.assert_focus(cx, None, "tab while a draft is being written");
    probe.with(cx, |m, window, cx| {
        assert_eq!(m.state.composer.text().replace('\t', ""), "한글");
        assert!(!m.state.should_show_starter_section());
        assert!(!m.handle_starter_key("tab", false, false, window, cx));
        assert!(!m.handle_starter_key("enter", false, false, window, cx));
        m.state.composer.clear();
        m.state.composer.replace_text_in_range(None, "한글");
        m.state.composer.set_cursor_utf8(3);
    });
    probe.draw(cx);
    let toggle = Some(StarterKeyTarget::ToggleVisibility);
    probe.press(cx, "shift-tab");
    probe.assert_focus(cx, toggle, "collapsed toggle");
    probe.press(cx, "tab");
    probe.assert_focus(cx, None, "return to composer");
    probe.with(cx, |m, _, _| {
        assert_eq!(m.state.composer.text(), "한글");
        assert_eq!(m.state.composer.cursor_utf8(), 3);
    });
    verify_toggle_keys(probe, submits, cx);
    verify_native_space(probe, cx);

    probe.press(cx, "shift-tab");
    probe.assert_focus(
        cx,
        Some(StarterKeyTarget::Example("plan_change")),
        "reverse tab",
    );
    probe.assert_focused_item_visible(cx, "reverse tab");
    probe.press(cx, "space");
    probe.assert_focus(cx, None, "example filled");
    probe.with(cx, |m, window, cx| {
        let filled = m.state.composer.text().to_string();
        assert!(!filled.is_empty() && !filled.ends_with(' '));
        assert_eq!(m.state.composer.cursor_utf8(), filled.len());
        assert!(m.handle_starter_key("space", false, true, window, cx));
        assert!(m.handle_starter_key("enter", false, true, window, cx));
        assert_eq!(m.state.composer.text(), filled);
        m.state.composer.clear();
    });

    verify_issue_panel_focus(probe, cx, &project_id);

    probe.tab_to(cx, StarterKeyTarget::IssueView(42));
    let (project_id, seq) = probe.with(cx, |m, _, _| {
        m.state.begin_starter_issues_load().expect("reload")
    });
    apply_list(probe, cx, &project_id, seq, Vec::new());
    probe.draw(cx);
    probe.assert_focus(cx, None, "focused issue removed");
    verify_blocked_issue_unlink_focus(probe, submits, cx, &project_id);
    assert_eq!(submits.load(Ordering::SeqCst), 0);
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        let submits = Arc::new(AtomicUsize::new(0));
        let submits_cb = Arc::clone(&submits);
        let modal = cx.new(|cx| {
            let mut m = NewSessionModal::new(
                cx,
                Arc::new(move |_| {
                    submits_cb.fetch_add(1, Ordering::SeqCst);
                }),
                Arc::new(|| {}),
            );
            let mut items = BTreeMap::new();
            items.insert(
                CapabilityId::SessionsStarterIssues.id().to_string(),
                CapabilityState::Available,
            );
            m.state.set_capabilities(Some(Capabilities {
                schema: CAPABILITIES_SCHEMA,
                items,
                ..Default::default()
            }));
            m.state.sync_options(
                vec![ProjectOption {
                    id: "proj-a".to_string(),
                    name: "Alpha".to_string(),
                }],
                vec!["claude".to_string()],
            );
            m
        });
        let root_modal = modal.clone();
        let root = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.0), px(0.0)),
                        size(px(900.0), px(640.0)),
                    ))),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| ProbeRoot {
                        modal: root_modal,
                        height: 640.0,
                    })
                },
            )
            .expect("open hidden starter window");
        let probe = Probe { root, modal };
        let outcome = catch_unwind(AssertUnwindSafe(|| verify(&probe, &submits, cx)));
        if outcome.is_err() {
            eprintln!("FAIL: starter_focus_layout");
            std::process::exit(1);
        }
        println!(
            "starter_focus_layout: PASSED (window focus, delayed list, preview, resize, reveal before activation, key repeat, IME, cursor)"
        );
        std::process::exit(0);
    });
}
