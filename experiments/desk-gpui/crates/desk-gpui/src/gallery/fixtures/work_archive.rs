use std::sync::Arc;

use gpui::IntoElement;
use serde_json::{Value, json};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::ThemePalette;
use crate::ui_components::render_modal_scrim;
use crate::work_archive::{
    ArchiveFlow, ArchiveHandler, ArchiveTarget, LeftWork, UnfinishedWork, render_archive_card,
};
use crate::work_board::WorkTask;

const SOURCES: &[&str] = &["work_archive.rs", "work_archive_host.rs"];
const NOW_MS: i64 = 1_798_002_360_000;
const LONG_TITLE: &str = "신청 화면에 모집 기간과 남은 자리를 함께 보여 주고 마감된 뒤에는 다음 모집 일정을 안내하도록 바꾸는 작업";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(WorkArchive, SOURCES;
    "unfinished", Typical, unfinished, || sv(&["끝나지 않은 작업이 2개 있어요", "작업은 계속하고 보관하기", "모두 멈추고 보관하기", "취소"]), None;
    "many", Dense, many, || sv(&["끝나지 않은 작업이 12개 있어요", "작업은 계속하고 보관하기"]), None;
    "start-unknown", Blocked, start_unknown, || sv(&["작업 1개를 멈추지 못했어요", "시작됐는지 확인하지 못한 작업이에요. 나머지 작업 1개는 멈췄어요. 그래서 대화를 아직 보관하지 않았어요.", "이 작업은 두고 보관하기"]), None;
    "not-stopped", Blocked, not_stopped, || sv(&["작업 2개를 멈추지 못했어요", "멈췄는지 확인하지 못한 작업이에요. 그래서 대화를 아직 보관하지 않았어요.", "이 작업들은 두고 보관하기"]), None;
    "not-stopped-count-only", Blocked, count_only, || sv(&["작업 2개를 멈추지 못했어요", "이 작업들은 두고 보관하기"]), None;
    "archived", Typical, archived, || sv(&["대화를 보관했어요.", "작업 2개를 모두 멈췄어요. 바뀐 파일은 남아 있어요.", "보관함 열기", "닫기"]), Some(12);
    "project", Typical, project_unfinished, || sv(&["이 프로젝트에 끝나지 않은 작업이 2개 있어요", "보관한 대화의 작업 · 6분", "작업은 계속하고 프로젝트 제거하기", "모두 멈추고 프로젝트 제거하기", "취소"]), None;
    "project-partly-read", Typical, project_partly_read, || sv(&["이 프로젝트에 끝나지 않은 작업이 2개 이상 있어요"]), None;
    "project-held", Blocked, project_held, || sv(&["작업 1개를 멈추지 못했어요", "시작됐는지 확인하지 못한 작업이에요. 나머지 작업 1개는 멈췄어요. 그래서 프로젝트를 아직 제거하지 않았어요.", "이 작업은 두고 프로젝트 제거하기", "다시 시도"]), None;
    "project-removed", Typical, project_removed, || sv(&["프로젝트를 목록에서 뺐어요.", "작업 2개를 모두 멈췄어요. 디스크의 파일은 그대로 남아 있어요."]), Some(10);
    "long-text", LongText, long_text, || sv(&[LONG_TITLE]), None;
);

fn task(title: &str, status: &str, reason: Option<&str>) -> Value {
    json!({
        "id": title, "ref": title, "batchId": "batch-1", "kind": "design", "title": title,
        "status": status, "reason": reason, "activity": null, "completion": "human_choice",
        "waitingFor": [], "todo": null, "provider": "codex", "model": "모델 이름",
        "sessionId": "s-1", "runId": null, "startedAt": "2026-12-23T05:00:00.000Z",
        "endedAt": null, "elapsedMs": 0, "canPause": true, "canResume": false
    })
}

fn two_tasks() -> Vec<Value> {
    vec![
        task("모집 포스터 시안 2장", "needs_review", Some("result")),
        task("모집 문구 3가지", "running", None),
    ]
}

fn view(fx: &mut FixtureCx, flow: ArchiveFlow) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let focus = fx.app.focus_handle();
    let ignore: ArchiveHandler = Arc::new(|_, _| {});
    Box::new(move || {
        let card = flow.card().expect("open card");
        render_modal_scrim(
            palette,
            render_archive_card(card, NOW_MS, &focus, palette, &ignore),
        )
        .into_any_element()
    })
}

fn conversation() -> ArchiveTarget {
    ArchiveTarget::Conversation {
        project_id: "p-1".to_string(),
        session_id: "pm-1".to_string(),
    }
}

fn project() -> ArchiveTarget {
    ArchiveTarget::Project {
        project_id: "p-1".to_string(),
        is_af_managed: false,
    }
}

fn all(tasks: Vec<WorkTask>) -> LeftWork {
    LeftWork {
        tasks,
        all_read: true,
    }
}

fn asked_about(target: ArchiveTarget, left: LeftWork) -> ArchiveFlow {
    let mut flow = ArchiveFlow::default();
    flow.start_reading(&target);
    flow.found(target, left);
    flow
}

fn asked(target: ArchiveTarget, tasks: &[Value]) -> ArchiveFlow {
    asked_about(target, all(WorkTask::list_from_wire(tasks)))
}

fn asked_again(
    target: ArchiveTarget,
    first: &[Value],
    count: usize,
    left: &[Value],
) -> ArchiveFlow {
    let id = match &target {
        ArchiveTarget::Conversation { session_id, .. } => session_id.clone(),
        ArchiveTarget::Project { project_id, .. } => project_id.clone(),
    };
    let mut flow = asked(target.clone(), first);
    flow.choose(UnfinishedWork::Stop);
    flow.not_stopped(&id, count);
    flow.found(target, all(WorkTask::list_from_wire(left)));
    flow
}

fn unfinished(fx: &mut FixtureCx) -> GalleryView {
    view(fx, asked(conversation(), &two_tasks()))
}

fn many(fx: &mut FixtureCx) -> GalleryView {
    let tasks: Vec<_> = (1..=12)
        .map(|index| task(&format!("모집 문구 {index}"), "running", None))
        .collect();
    view(fx, asked(conversation(), &tasks))
}

fn unknown_start() -> Value {
    task(
        "모집 포스터 시안 2장",
        "needs_review",
        Some("start_unknown"),
    )
}

fn start_unknown(fx: &mut FixtureCx) -> GalleryView {
    let left = [unknown_start()];
    view(fx, asked_again(conversation(), &two_tasks(), 1, &left))
}

fn not_stopped(fx: &mut FixtureCx) -> GalleryView {
    view(
        fx,
        asked_again(conversation(), &two_tasks(), 2, &two_tasks()),
    )
}

fn count_only(fx: &mut FixtureCx) -> GalleryView {
    view(fx, asked_again(conversation(), &two_tasks(), 2, &[]))
}

fn archived(fx: &mut FixtureCx) -> GalleryView {
    let mut flow = asked(conversation(), &two_tasks());
    flow.choose(UnfinishedWork::Stop);
    flow.archived("pm-1");
    view(fx, flow)
}

fn project_unfinished(fx: &mut FixtureCx) -> GalleryView {
    let mut tasks = WorkTask::list_from_wire(&two_tasks());
    tasks[1].parent_archived = true;
    view(fx, asked_about(project(), all(tasks)))
}

fn project_partly_read(fx: &mut FixtureCx) -> GalleryView {
    let left = LeftWork {
        tasks: WorkTask::list_from_wire(&two_tasks()),
        all_read: false,
    };
    view(fx, asked_about(project(), left))
}

fn project_held(fx: &mut FixtureCx) -> GalleryView {
    let left = [unknown_start()];
    view(fx, asked_again(project(), &two_tasks(), 1, &left))
}

fn project_removed(fx: &mut FixtureCx) -> GalleryView {
    let mut flow = asked(project(), &two_tasks());
    flow.choose(UnfinishedWork::Stop);
    flow.archived("p-1");
    view(fx, flow)
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let tasks = [task(LONG_TITLE, "running", None)];
    view(fx, asked(conversation(), &tasks))
}
