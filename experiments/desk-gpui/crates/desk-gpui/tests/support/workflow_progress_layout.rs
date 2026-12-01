use super::*;
use crate::composer::{ComposerAttachment, ComposerAttachmentKind};
use crate::workflow_progress::{FactoryObservation, ObservedItem, WorkflowRecords, detail, summary, with_drawer};
use serde_json::json;

pub(super) fn run(window: &mut Window, cx: &mut App) {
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
    let progress = records.for_conversation("s", Some("p")).expect("scoped fixture");
    let thread = cx.new(|cx| {
        let mut pane = ThreadPane::new(cx, Arc::new(|_| panic!("unexpected main message")),
            Arc::new(|| panic!("unexpected interrupt")), Arc::new(|| panic!("unexpected stop")));
        pane.set_on_send_with_attachments(Arc::new(|_, _| panic!("unexpected attachment submission")));
        pane.session_id = Some("s".to_owned());
        pane.displayed_session_id = pane.session_id.clone();
        pane.session_title = "진행 중인 대화".to_owned();
        pane.session_status = "running".to_owned();
        pane
    });
    let palette = ThemePalette::for_mode(ThemeMode::Dark);
    for (w, h) in [(360.0, 420.0), (640.0, 570.0), (1020.0, 700.0)] {
        let facts = FactoryObservation::Observed {
            in_run: (0..12).map(|i| ObservedItem {
                id: format!("작업-{i}"), stage: "reviewing".into(), reason: None,
            }).collect(),
            session_history_count: 4,
        };
        let summary_bounds = Rc::new(RefCell::new(Vec::new()));
        let drawer_bounds = Rc::new(RefCell::new(Vec::new()));
        let detail_bounds = Rc::new(RefCell::new(Vec::new()));
        let conversation = || {
            let cap = summary_bounds.clone();
            div().min_w_0().min_h_0().flex_1().flex().flex_col()
                .on_children_prepainted(move |kids, _, _| *cap.borrow_mut() = kids)
                .child(summary(&progress, palette, |_, _, _| {})).child(thread.clone())
        };
        let root = |body: gpui::Div| div().w(px(w)).h(px(h)).flex().flex_col().child(body).into_any_element();
        prepaint_sized(root(conversation()), w, h, window, cx);
        let closed_width = px_f(summary_bounds.borrow()[0].size.width);
        let cap = detail_bounds.clone();
        let panel = detail(&progress, None, crate::ui_components::factory_stop::StopState::Unknown, &facts, palette, |_, _, _| {})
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
        println!("[workflow_progress] {w}x{h}: closed={closed_width:.1}, open chat={cw:.1}x{ch:.1}, panel={pw:.1}x{ph:.1}, summary_h={:.1}, detail_scroll_h={:.1}", px_f(summary.size.height), px_f(scroll.size.height));
        assert!((closed_width-w).abs() <= EPS && cw >= 280.0 && ch >= 180.0);
        assert!(px_f(summary.size.height) >= 16.0 && px_f(summary.size.height) < 48.0);
        assert!(px_f(header.size.height) >= 16.0 && px_f(scroll.size.height) >= 64.0);
        assert!(right_of(panel) <= w + EPS && px_f(panel.origin.y) + ph <= h + EPS);
        if w < 760.0 {
            assert!((pw-w).abs() <= EPS && (cw-w).abs() <= EPS && px_f(panel.origin.y) >= ch-EPS);
        } else {
            assert!((pw-288.0).abs() <= EPS && px_f(panel.origin.x) >= cw-EPS);
        }
    }
    workflow_progress_btw_never_executes_main_message(thread, cx);
}

fn workflow_progress_btw_never_executes_main_message(thread: Entity<ThreadPane>, cx: &mut App) {
    let observer = cx.new(|cx: &mut Context<Vec<Option<String>>>| {
        cx.subscribe(&thread, |seen, _, event: &thread_pane::InspectWorkflow, _| seen.push(event.0.clone())).detach();
        Vec::new()
    });
    cx.defer(move |cx| {
        let result = catch_unwind(AssertUnwindSafe(|| thread.update(cx, |pane, cx| {
            let attachment = ComposerAttachment { path: "draft.txt".into(), name: "draft.txt".into(), size_bytes: 4,
                kind: ComposerAttachmentKind::File, media_type: "text/plain".into() };
            pane.pending_attachments.push(attachment.clone());
            for (busy, draft) in [(true, "/btw 검토는 어디까지 됐어?"), (false, "/btw")] {
                pane.sending = busy;
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, draft);
                pane.trigger_send(cx);
                assert_eq!(pane.composer.text(), draft);
                assert_eq!(pane.sending, busy);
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
