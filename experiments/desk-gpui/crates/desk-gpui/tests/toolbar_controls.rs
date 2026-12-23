const APP: &str = include_str!("../src/main.rs");

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    source
        .split_once(start)
        .unwrap()
        .1
        .split_once(end)
        .unwrap()
        .0
}

#[test]
fn global_stop_is_in_settings_and_header_only_reports_status() {
    let header = between(
        APP,
        "fn render_top_header(",
        "fn render_server_error_banner(",
    );
    assert!(header.contains("if self.bots_estop"));
    assert!(header.contains("show_interrupt"));
    assert!(!header.contains("toggle_bots_estop"));
    assert!(!header.contains("header-global-stop-btn"));

    let settings = between(
        APP,
        ".when(page == SettingsPage::Bots,",
        ".when(page == SettingsPage::Flow,",
    );
    let button = between(settings, "settings-toggle-estop", "header-global-stop-btn");
    assert!(button.contains("palette.text_disabled"));
    let enabled = between(button, ".when(can_toggle,", ".child(div()");
    assert!(enabled.contains(".cursor_pointer()"));
    assert!(enabled.contains(".on_click("));
    let guarded = between(enabled, "if this.surface_state.can_mutate() {", "}");
    assert!(guarded.contains("toggle_bots_estop(!estop_active)"));
    assert!(settings.contains(r#".id("header-global-stop-btn").child(estop_label)"#));
    let (_, toggle) = settings.split_once("settings-toggle-estop").unwrap();
    assert_eq!(toggle.matches(".on_click(").count(), 1);
    assert_eq!(
        settings.matches("toggle_bots_estop(!estop_active)").count(),
        1
    );
}

#[test]
fn home_target_bar_has_no_add_project_and_only_labels_a_selected_project() {
    let home = between(
        APP,
        "fn render_home_body(",
        "fn render_workspace_empty_body(",
    );
    let picker = between(home, "on_change_target:", "on_clear_target:");
    let pre_send = between(
        include_str!("../src/project_home_confirm.rs"),
        "fn render_pre_send_target_bar(",
        "#[cfg(test)]",
    );
    assert!(!home.contains("홈 전체"));
    assert!(!home.contains("home-add-project"));
    assert!(!home.contains("on_add_project"));
    assert!(!pre_send.contains("home-add-project"));
    assert!(!pre_send.contains("on_add_project"));
    let label = between(
        pre_send,
        "if !general {",
        "if let Some(on_change) = callbacks.on_change_target",
    );
    assert!(label.contains("summary.recipient_label"));
    assert_eq!(pre_send.matches("summary.recipient_label").count(), 1);
    assert!(picker.contains("pick_project(ProjectPicker::Recipient,"));
    assert!(APP.contains("pane.home_mode_active = home_mode_active_slot.clone()"));
    assert!(include_str!("../src/task_pane.rs").contains("sidebar-add-project-btn"));
    assert!(APP.contains("empty-workspace-add-project-btn"));
}

#[test]
fn picker_chevrons_share_trailing_inset() {
    for (source, control) in [
        (APP, "header-target-switcher-btn"),
        (
            include_str!("../src/model_picker.rs"),
            "fn render_model_picker_trigger(",
        ),
        (include_str!("../src/bots_pane.rs"), "room-reply-target-btn"),
    ] {
        let trigger = between(source, control, "IconName::ChevronDown");
        assert!(
            trigger.contains(".pr(px(space::S3U))") || trigger.contains(".px(px(space::S3U))"),
            "{control}"
        );
    }
}
