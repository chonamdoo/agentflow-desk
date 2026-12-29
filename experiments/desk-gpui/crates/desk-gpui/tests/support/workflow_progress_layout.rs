use super::*;
use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
use crate::features::workflows::workflow_progress::{
    FactoryObservation, ObservedItem, WorkflowRecords, detail, summary, with_drawer,
};
use crate::thread_pane;
use serde_json::json;

pub(super) fn run(window: &mut Window, cx: &mut App) {
    new_draft_completion_preserves_next_composer(cx);
    let snapshot: desk_protocol::Snapshot = serde_json::from_value(json!({
        "seq": 1, "runner": {"state": "connected"},
        "projects": [{"id":"p", "name":"프로젝트", "path":"/p"}],
        "sessions": [{"id":"s", "projectId":"p", "af_run":"r", "status":"running"}],
        "af":{"projects":[{"id":"p","path":"/p",
            "cards":[{"key":"card-r", "run":"r", "title":"검토 중인 아주 긴 작업 이름".repeat(8), "card_state":"BLOCKED"}],
            "runs":[{"run":"r", "card_state":"BLOCKED", "waiting_on":"검토 결과 대기", "attempt":{"task":"review", "n":2}}]
        }]}
    })).unwrap();
    let records = WorkflowRecords::from(snapshot);
    let progress = records
        .for_conversation("s", Some("p"))
        .expect("scoped fixture");
    let thread = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(|intent| assert_eq!(intent.content.text, "첫 메시지")),
            Arc::new(|| panic!("unexpected interrupt")),
            Arc::new(|| panic!("unexpected stop")),
        );
        pane.set_send_connection(1, Arc::from("workflow-fixture"));
        pane.begin_session_load("s");
        pane.displayed_session_id = pane.session_id.clone();
        pane.session_title = "진행 중인 대화".to_owned();
        pane.session_status = "running".to_owned();
        pane
    });
    let palette = ThemePalette::for_mode(ThemeMode::Dark);
    for (w, h) in [(360.0, 420.0), (640.0, 570.0), (1020.0, 700.0)] {
        let facts = FactoryObservation::Observed {
            in_run: (0..12)
                .map(|i| ObservedItem {
                    id: format!("작업-{i}"),
                    stage: "reviewing".into(),
                    reason: None,
                })
                .collect(),
            session_history_count: 4,
        };
        let summary_bounds = Rc::new(RefCell::new(Vec::new()));
        let drawer_bounds = Rc::new(RefCell::new(Vec::new()));
        let detail_bounds = Rc::new(RefCell::new(Vec::new()));
        let conversation = || {
            let cap = summary_bounds.clone();
            div()
                .min_w_0()
                .min_h_0()
                .flex_1()
                .flex()
                .flex_col()
                .on_children_prepainted(move |kids, _, _| *cap.borrow_mut() = kids)
                .child(summary(&progress, palette, |_, _, _| {}))
                .child(thread.clone())
        };
        let root = |body: gpui::Div| {
            div()
                .w(px(w))
                .h(px(h))
                .flex()
                .flex_col()
                .child(body)
                .into_any_element()
        };
        prepaint_sized(root(conversation()), w, h, window, cx);
        let closed_width = px_f(summary_bounds.borrow()[0].size.width);
        let cap = detail_bounds.clone();
        let panel = detail(
            &progress,
            None,
            None,
            crate::ui_components::factory_stop::StopState::Unknown,
            &facts,
            palette,
            |_, _, _| {},
        )
        .on_children_prepainted(move |kids, _, _| *cap.borrow_mut() = kids);
        let cap = drawer_bounds.clone();
        let row = with_drawer(conversation(), panel, w)
            .on_children_prepainted(move |kids, _, _| *cap.borrow_mut() = kids);
        prepaint_sized(root(row), w, h, window, cx);
        let pair = drawer_bounds.borrow();
        let (chat, panel) = (pair[0], pair[1]);
        let parts = detail_bounds.borrow();
        let (header, scroll) = (parts[0], parts[1]);
        let summary = summary_bounds.borrow()[0];
        let (cw, ch) = (px_f(chat.size.width), px_f(chat.size.height));
        let (pw, ph) = (px_f(panel.size.width), px_f(panel.size.height));
        println!(
            "[workflow_progress] {w}x{h}: closed={closed_width:.1}, open chat={cw:.1}x{ch:.1}, panel={pw:.1}x{ph:.1}, summary_h={:.1}, detail_scroll_h={:.1}",
            px_f(summary.size.height),
            px_f(scroll.size.height)
        );
        assert!((closed_width - w).abs() <= EPS && cw >= 280.0 && ch >= 180.0);
        assert!(px_f(summary.size.height) >= 16.0 && px_f(summary.size.height) < 48.0);
        assert!(px_f(header.size.height) >= 16.0 && px_f(scroll.size.height) >= 64.0);
        assert!(right_of(panel) <= w + EPS && px_f(panel.origin.y) + ph <= h + EPS);
        if w < 760.0 {
            assert!(
                (pw - w).abs() <= EPS && (cw - w).abs() <= EPS && px_f(panel.origin.y) >= ch - EPS
            );
        } else {
            assert!((pw - 288.0).abs() <= EPS && px_f(panel.origin.x) >= cw - EPS);
        }
    }
    workflow_progress_btw_never_executes_main_message(thread, cx);
}

fn new_draft_completion_preserves_next_composer(cx: &mut App) {
    let (sent, requests) = std::sync::mpsc::channel();
    let picker = std::rc::Rc::new(std::cell::Cell::new("A"));
    let captured_picker = picker.clone();
    let thread = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(move |intent| sent.send(intent).unwrap()),
            Arc::new(|| panic!("unexpected interrupt")),
            Arc::new(|| panic!("unexpected stop")),
        );
        pane.set_start_options(move || desk_protocol::StartSessionRequest {
            project_id: Some(captured_picker.get().into()),
            model: Some(format!("model-{}", captured_picker.get())),
            account_id: Some(format!("account-{}", captured_picker.get())),
            ..Default::default()
        });
        pane.set_send_connection(3, Arc::from("desktop"));
        pane.begin_new_task_draft(Some("A".into()));
        pane
    });
    thread.update(cx, |pane, cx| {
        pane.composer.replace_text_in_range(None, "first");
        pane.trigger_send(cx);
        pane.trigger_send(cx);
        let a = requests.try_recv().unwrap();
        assert!(requests.try_recv().is_err());
        assert!(pane.sending());
        pane.composer.replace_text_in_range(None, "newer A");
        assert!(!pane.unchanged_start(&a));
        picker.set("B");
        pane.begin_new_task_draft(Some("B".into()));
        assert!(pane.composer.text().is_empty());
        let options = a.content.start.as_ref().unwrap();
        assert_eq!(options.project_id.as_deref(), Some("A"));
        assert_eq!(options.model.as_deref(), Some("model-A"));
        assert_eq!(options.account_id.as_deref(), Some("account-A"));
        pane.composer.replace_text_in_range(None, "second");
        pane.trigger_send(cx);
        let b = requests.try_recv().unwrap();
        assert_ne!(a.origin.chat, b.origin.chat);
        assert_eq!(
            b.content.start.as_ref().unwrap().project_id.as_deref(),
            Some("B")
        );
        pane.composer.replace_text_in_range(None, "keep typing");
        assert!(pane.finish_send(a.id, Ok(()), cx).is_none());
        assert!(pane.sending());
        assert!(!pane.unchanged_start(&a));
        assert_eq!(pane.composer.text(), "keep typing");
        assert!(
            pane.finish_send(
                b.id,
                Err(thread_pane::chat_send::SendFailure::Rejected("거절".into())),
                cx
            )
            .is_some()
        );
        assert!(!pane.sending());
        assert_eq!(pane.composer.text(), "keep typing");
        let (thread_pane::chat_send::Chat::New(first), thread_pane::chat_send::Chat::New(second)) =
            (&a.origin.chat, &b.origin.chat)
        else {
            panic!("expected distinct new-chat identities");
        };
        assert!(!pane.reopen_draft(*first));
        picker.set("A");
        pane.begin_new_task_draft(Some("A".into()));
        assert!(pane.reopen_draft(*first));
        assert_eq!(pane.composer.text(), "newer A");
        assert!(!pane.reopen_draft(*second));
        picker.set("B");
        pane.begin_new_task_draft(Some("B".into()));
        assert!(pane.reopen_draft(*second));
        assert_eq!(pane.composer.text(), "keep typing");
        assert!(!pane.retry_session_prompt(2, "original", "stale".into(), cx));
        assert!(pane.retry_session_prompt(3, "original", "confirmed".into(), cx));
        assert!(!pane.retry_session_prompt(3, "original", "duplicate".into(), cx));
        let retry = requests.try_recv().unwrap();
        assert_eq!(
            retry.origin.chat,
            thread_pane::chat_send::Chat::Existing(Arc::from("original"))
        );
        assert_eq!(retry.content.text.as_ref(), "confirmed");
        assert!(requests.try_recv().is_err());
        assert!(pane.finish_send(retry.id, Ok(()), cx).is_none());
        assert_eq!(pane.composer.text(), "keep typing");
        assert!(!pane.sending());
        pane.begin_new_task_draft(Some("B".into()));
        pane.draft_autonomy = Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly);
        pane.composer.replace_text_in_range(None, "read only task");
        pane.trigger_send(cx);
        let c = requests.try_recv().unwrap();
        assert_eq!(
            c.content.start.as_ref().and_then(|s| s.autonomy.as_deref()),
            Some("read_only")
        );
        assert_eq!(
            pane.draft_autonomy,
            Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly)
        );
        assert!(pane.finish_send(c.id, Ok(()), cx).is_some());
        assert!(pane.unchanged_start(&c));
        pane.draft_autonomy = None;
        assert!(!pane.unchanged_start(&c));
        pane.draft_autonomy = Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly);
        pane.composer.replace_text_in_range(None, "blocked task");
        pane.trigger_send(cx);
        let blocked = requests.try_recv().unwrap();
        assert!(
            pane.finish_send(
                blocked.id,
                Err(thread_pane::chat_send::SendFailure::Rejected(
                    "blocked".into()
                )),
                cx
            )
            .is_some()
        );
        assert_eq!(
            pane.draft_autonomy,
            Some(crate::ui_components::nara::NaraAutonomyLevel::ReadOnly)
        );
    });
}

fn workflow_progress_btw_never_executes_main_message(thread: Entity<ThreadPane>, cx: &mut App) {
    let observer = cx.new(|cx: &mut Context<Vec<Option<String>>>| {
        cx.subscribe(
            &thread,
            |seen, _, event: &thread_pane::InspectWorkflow, _| seen.push(event.0.clone()),
        )
        .detach();
        Vec::new()
    });
    cx.defer(move |cx| {
        let result = catch_unwind(AssertUnwindSafe(|| thread.update(cx, |pane, cx| {
            let attachment = ComposerAttachment { path: "draft.txt".into(), name: "draft.txt".into(), size_bytes: 4,
                kind: ComposerAttachmentKind::File, media_type: "text/plain".into() };
            pane.session_status = "idle".into();
            pane.composer.replace_text_in_range(None, "첫 메시지");
            pane.trigger_send(cx);
            pane.pending_attachments.push(attachment.clone());
            for (busy, draft) in [(true, "/btw 검토는 어디까지 됐어?"), (false, "/btw")] {
                if !busy {
                    assert!(pane.finish_send(1, Ok(()), cx).is_some());
                    assert!(pane.awaiting_turn_confirmation);
                    pane.sync_working_timer(cx);
                    assert!(pane.awaiting_turn_confirmation);
                }
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, draft);
                pane.trigger_send(cx);
                assert_eq!(pane.composer.text(), draft);
                assert_eq!(pane.sending(), busy);
                assert_eq!(&pane.pending_attachments[..], std::slice::from_ref(&attachment));
                assert!(pane.items.is_empty());
            }
        })));
        if result.is_err() { std::process::exit(1); }
        cx.defer(move |cx| {
            let seen = observer.read(cx);
            if seen.len() != 2 || !seen.iter().all(|id| id.as_deref() == Some("s")) {
                eprintln!("workflow_progress: expected two scoped lookups, got {seen:?}");
                std::process::exit(1);
            }
            drop(thread);
            println!("workflow_progress: scoped lookups preserved both drafts without sending or interrupting");
            std::process::exit(0);
        });
    });
}
