use super::*;
use crate::diff_pane::InspectorTab;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

pub(super) fn prepare(root: &Path, url: &str, token: &str) -> (String, String) {
    let other = root.join("other");
    let a = root.join("gpui-owner-workspace");
    let b = other.join("gpui-owner-workspace");
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    git(&a, &["init", "-b", "main"]);
    std::fs::write(a.join("same.txt"), "a").unwrap();
    let commit = [
        "-c",
        "user.name=fixture",
        "-c",
        "user.email=test@example.invalid",
        "commit",
        "-m",
        "base",
    ];
    git(&a, &["add", "same.txt"]);
    git(&a, &commit);
    git(
        &a,
        &["worktree", "add", "-b", "codex/c35", b.to_str().unwrap()],
    );
    std::fs::write(b.join("same.txt"), "b").unwrap();
    git(&b, &["add", "same.txt"]);
    git(&b, &commit);
    assert_ne!(
        git(&a, &["rev-parse", "HEAD"]),
        git(&b, &["rev-parse", "HEAD"])
    );
    let first = create_local_project(root, url, token, "C35 A");
    let second = create_local_project(&other, url, token, "C35 B");
    (
        start_turnless_session(url, token, &first, "C35 A", "idle"),
        start_turnless_session(url, token, &second, "C35 B", "idle"),
    )
}

pub(super) async fn check(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    win: AnyWindowHandle,
    root: &Path,
    first: &str,
    second: &str,
) {
    let pane = app.read_with(cx, |app, _| app.diff_pane.clone()).unwrap();
    let wb = pane.read_with(cx, |p, _| p.workbench_git.clone()).unwrap();
    let a = root.join("gpui-owner-workspace");
    let b = root.join("other/gpui-owner-workspace");
    for (sid, dir, marker) in [(first, &a, "a"), (second, &b, "b")] {
        app.update(cx, |app, cx| {
            app.select_session(sid.to_owned(), cx);
            if !app.right_panel.diff_open {
                app.handle_backend_msg(BackendMsg::ToggleDiffPane, &app.session_slot.clone(), cx);
            }
        })
        .unwrap();
        settle_and_draw(cx, win).await;
        wb.read_with(cx, |wb, _| wb.assert_terminal_reset())
            .unwrap();
        if sid == second {
            release_terminal(cx, app, &a).await;
            wb.read_with(cx, |wb, _| wb.assert_terminal_reset())
                .unwrap();
        }
        pane.update(cx, |p, cx| p.open_file("same.txt".into(), cx))
            .unwrap();
        wait_for_ui(cx, app, "C35 file in current worktree", |cx| {
            pane.read_with(cx, |p, _| {
                p.loaded_file.as_ref().is_some_and(|f| f.content == marker)
            })
            .unwrap()
        })
        .await;
        pane.update(cx, |p, cx| p.set_tab(InspectorTab::Workbench, cx))
            .unwrap();
        let probe = crate::ui_components::ChildLayoutProbe::default();
        wb.update(cx, |wb, cx| {
            wb.layout_probe = Some(probe.clone());
            wb.open_test_terminal(cx)
        })
        .unwrap();
        wait_for_ui(cx, app, "C35 active terminal", |cx| {
            wb.read_with(cx, |wb, _| wb.test_terminal_connected())
                .unwrap()
        })
        .await;
        settle_and_draw(cx, win).await;
        wb.update(cx, |wb, _| wb.layout_probe = None).unwrap();
        let bounds = probe
            .borrow()
            .iter()
            .find(|(name, _)| name.starts_with("wb-pty-actions["))
            .expect("terminal visible")
            .1;
        assert!(bounds.size.width > px(0.) && bounds.size.height > px(0.));
        eprintln!("C35 terminal action {marker}: {bounds:?}");
        wb.update(cx, |wb, cx| {
            wb.send_test_command("printf x >> same.txt; i=0; while [ ! -e release ] && [ $i -lt 80 ]; do i=$((i+1)); sleep .1; done; printf late; touch done; exit", cx)
        })
        .unwrap();
        wait_for_ui(cx, app, "C35 terminal write", |_| {
            std::fs::read_to_string(dir.join("same.txt")).unwrap() == format!("{marker}x")
        })
        .await;
        assert_eq!(git(dir, &["diff", "--name-only"]), "same.txt\n");
        app.update(cx, |app, cx| {
            app.refresh_active_workspace_inspector(sid, cx)
        })
        .unwrap();
        wait_for_ui(cx, app, "C35 changed file and Git status", |cx| {
            pane.read_with(cx, |p, _| {
                p.loaded_file
                    .as_ref()
                    .is_some_and(|f| f.content == format!("{marker}x"))
                    && p.changed_files().iter().any(|f| f.path == "same.txt")
            })
            .unwrap()
        })
        .await;
    }
    app.update(cx, |app, cx| app.select_session(first.to_owned(), cx))
        .unwrap();
    settle_and_draw(cx, win).await;
    wb.read_with(cx, |wb, _| wb.assert_terminal_reset())
        .unwrap();
    release_terminal(cx, app, &b).await;
    wb.read_with(cx, |wb, _| wb.assert_terminal_reset())
        .unwrap();
    assert_eq!(std::fs::read_to_string(a.join("same.txt")).unwrap(), "ax");
    assert_eq!(std::fs::read_to_string(b.join("same.txt")).unwrap(), "bx");
    git(&b, &["restore", "--", "same.txt"]);
    assert_eq!(git(&b, &["diff", "--name-only"]), "");
    assert_eq!(std::fs::read_to_string(b.join("same.txt")).unwrap(), "b");
    assert_eq!(std::fs::read_to_string(a.join("same.txt")).unwrap(), "ax");
    eprintln!("C35 GPUI worktree A/B/A terminal and file isolation verified");
}

async fn release_terminal(cx: &mut gpui::AsyncApp, app: &Entity<DeskApp>, dir: &Path) {
    assert!(!dir.join("done").exists());
    std::fs::write(dir.join("release"), "").unwrap();
    wait_for_ui(cx, app, "C35 late output", |_| dir.join("done").exists()).await;
}
pub(super) async fn check_new_window(
    cx: &mut gpui::AsyncApp,
    app: &Entity<DeskApp>,
    win: AnyWindowHandle,
    second: &str,
) {
    let pane = app
        .update(cx, |app, cx| {
            app.select_session(second.to_owned(), cx);
            if !app.right_panel.diff_open {
                app.handle_backend_msg(BackendMsg::ToggleDiffPane, &app.session_slot.clone(), cx);
            }
            app.diff_pane.clone()
        })
        .unwrap();
    settle_and_draw(cx, win).await;
    pane.update(cx, |p, cx| {
        p.workbench_git.read(cx).assert_terminal_reset();
        p.open_file("same.txt".into(), cx);
    })
    .unwrap();
    wait_for_ui(cx, app, "C35 restored file in second window", |cx| {
        pane.read_with(cx, |p, _| {
            p.loaded_file.as_ref().is_some_and(|f| f.content == "b")
                && p.git_status.is_some()
                && !p.changed_files().iter().any(|f| f.path == "same.txt")
        })
        .unwrap()
    })
    .await;
    eprintln!("C35 restored file in second GPUI window verified");
}
