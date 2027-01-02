#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const SCREEN: &str = concat!(
    "export const App = (id: string) => (\n",
    "  <>\n",
    "    <div data-testid=\"sidebar-projects\" />\n",
    "    <Ask testId=\"device-ask-phone\" />\n",
    "    <div data-testid={`send-preview-target-${id}`} />\n",
    "    <button data-testid={id ? \"cond-a\" : \"cond-b\"} />\n",
    "    <button data-testid={id ? \"cond-partial\" : id} />\n",
    "    <button data-testid={id ? `cond-tmpl-a-${id}` : `cond-tmpl-b-${id}`} />\n",
    "    <button data-testid={/* ) */ (id /* ? 'ghost' : */ ? /* : */ `note-${id}` : // ) ?\n",
    "      'fallback' /* ? */)} />\n",
    "  </>\n",
    ");\n",
);
const CITED: &str = concat!(
    "- `testid:note-*`\n",
    "- `testid:fallback`\n",
    "- `testid:device-ask-phone`\n",
    "- `testid:send-preview-target-*`\n",
    "- `testid:cond-a`\n",
    "- `testid:cond-b`\n",
    "- `testid:cond-partial`\n",
    "- `testid:cond-tmpl-a-*`\n",
    "- `testid:cond-tmpl-b-*`\n",
);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for entry in fs::read_dir(from).expect("read fixture dir") {
        let entry = entry.expect("fixture entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

fn violations(screen: &str, extra_map: &str) -> Vec<String> {
    let repo = tempfile::tempdir().expect("temp dir");
    copy_tree(
        &repo_root().join(".agent-flow/checks/fixtures/control-desk-sync/positive"),
        repo.path(),
    );
    fs::write(repo.path().join("app/apps/web/src/App.tsx"), screen).expect("write screen");
    let map_path = repo.path().join("docs/qa/desk-feature-map.md");
    let map = fs::read_to_string(&map_path).expect("read map");
    let map = format!("{map}{CITED}{extra_map}");
    let ids = af_desk_tools::feature_map::collect_citable_web_testids(repo.path());
    let rust_missing: Vec<_> = af_desk_tools::feature_map::parse_cited_tokens_str(&map)
        .into_iter()
        .filter(|token| token.kind == "testid" && !ids.contains(&token.value))
        .flat_map(|token| missing(&token.value))
        .collect();
    fs::write(&map_path, map).expect("write map");
    let out = Command::new("sh")
        .arg(repo_root().join(".agent-flow/checks/control-desk-sync.sh"))
        .arg(repo.path())
        .env_remove("AF_ARCH_RULE_ID")
        .output()
        .expect("run check");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("check report");
    let shell_missing: Vec<_> = report["violations"]
        .as_array()
        .expect("violations")
        .iter()
        .map(|v| v["message"].as_str().expect("message").to_string())
        .collect();
    assert_eq!(shell_missing, rust_missing);
    shell_missing
}

fn missing(name: &str) -> Vec<String> {
    vec![format!(
        "cited selector testid:{name} not found in repository sources"
    )]
}

#[test]
fn accepts_test_id_props_and_template_test_ids() {
    assert_eq!(violations(SCREEN, ""), Vec::<String>::new());
    assert_eq!(violations(SCREEN, "- `testid:ghost`\n"), missing("ghost"));
}

#[test]
fn reports_a_renamed_test_id_prop() {
    let screen = SCREEN.replace("device-ask-phone", "device-ask-tablet");
    assert_eq!(violations(&screen, ""), missing("device-ask-phone"));
}

#[test]
fn reports_a_renamed_template_test_id() {
    let screen = SCREEN.replace("send-preview-target-", "send-preview-row-");
    assert_eq!(violations(&screen, ""), missing("send-preview-target-*"));
}

#[test]
fn reports_a_map_name_no_screen_has() {
    assert_eq!(
        violations(SCREEN, "- `testid:device-ask-nobody`\n"),
        missing("device-ask-nobody")
    );
}

#[test]
fn reports_a_concrete_name_under_a_template_test_id() {
    assert_eq!(
        violations(SCREEN, "- `testid:send-preview-target-ghost`\n"),
        missing("send-preview-target-ghost")
    );
}

const GPUI_WRAPPER_SRC: &str = r#"
fn render(dynamic_id: &'static str) {
    div().id("direct-gpui-id");
    nara_header_tab("wrapper-tab-id", "second-arg-label", true, palette);
    nara_header_tab(dynamic_id, "dynamic-second-arg", false, palette);
    other_nara_header_tab("wrong-prefix-id", "ignored", true, palette);
    nara_header_tab_extra("wrong-suffix-id", "ignored", true, palette);
    self.render_work_item_draft_field("wrapper-field-id", field, "field-label", window, palette, cx);
    ui_components::render_toolbar_icon_button("wrapper-toolbar-id", icon, "toolbar-label", palette);
    crate::task_pane::render_primary_sidebar_row("wrapper-sidebar-id", icon, "row-label", true, None, palette);
    render_primary_sidebar_row_with_shortcut("wrapper-sidebar-shortcut-id", icon, "shortcut-label", false, None, Some("cmd-n"), palette);
    context_menu_container("wrapper-context-menu-id", palette);
    context_menu_scroll_container("wrapper-scroll-id", height, scroll, palette);
    context_menu_item_styled("wrapper-item-id", "menu-item-label", None, true, false, palette, cb);
    composer_chrome_with_height("wrapper-height-id", parts, false, palette);
    render_page_button("wrapper-page-id", button, palette, cb);
    render_page_button(dynamic_id, text_button("ignored-button-label"), palette, cb);
    other_context_menu_container("wrong-context-menu-id", palette);
    secondary_btn(palette, "wrapper-secondary-btn-id", "secondary-label", false, cb);
    secondary_btn("not-ident-secondary", "ignored-after-str-secondary", "ignored", false, cb);
    secondary_btn(palette, dynamic_id, "secondary-dyn-label", false, cb);
    secondary_btn(palette, ("ignored-secondary-tuple", 0), "ignored", false, cb);
    other_secondary_btn(palette, "wrong-secondary-prefix", "ignored", false, cb);
    small_btn(palette, "wrapper-small-btn-id", "small-label", cb);
    small_btn("not-ident-small", "ignored-after-str-small", "ignored", cb);
    small_btn(palette, dynamic_id, "small-dyn-label", cb);
    small_btn(palette, ("ignored-small-tuple", 0), "ignored", cb);
    cli_small_btn(palette, "wrong-small-prefix", "ignored", cb);
    composer_chrome("wrapper-composer-id", parts, palette);
    self.render_bots_composer_chrome("wrapper-bots-composer-id", parts, palette, cx);
    room_send_mode_button("wrapper-room-mode-id", mode, true);
    let _plain = "plain-string-not-id";
}
#[cfg(test)]
mod tests {
    fn t() {
        nara_header_tab("cfg-test-only-id", "ignored", true, palette);
        small_btn(palette, "cfg-test-small-btn", "ignored", cb);
    }
}
"#;

const GPUI_VALID_IDS: [&str; 18] = [
    "direct-gpui-id",
    "wrapper-tab-id",
    "wrapper-field-id",
    "wrapper-toolbar-id",
    "wrapper-sidebar-id",
    "wrapper-sidebar-shortcut-id",
    "wrapper-context-menu-id",
    "wrapper-scroll-id",
    "wrapper-item-id",
    "wrapper-height-id",
    "wrapper-page-id",
    "wrapper-secondary-btn-id",
    "wrapper-small-btn-id",
    "wrapper-composer-id",
    "wrapper-bots-composer-id",
    "wrapper-room-mode-id",
    "ui-kit-direct-id",
    "pane-chat-direct-id",
];

const GPUI_IGNORED_IDS: [&str; 24] = [
    "second-arg-label",
    "dynamic-second-arg",
    "wrong-prefix-id",
    "wrong-suffix-id",
    "field-label",
    "toolbar-label",
    "shortcut-label",
    "wrong-context-menu-id",
    "menu-item-label",
    "ignored-button-label",
    "secondary-label",
    "not-ident-secondary",
    "ignored-after-str-secondary",
    "secondary-dyn-label",
    "ignored-secondary-tuple",
    "wrong-secondary-prefix",
    "small-label",
    "not-ident-small",
    "ignored-after-str-small",
    "small-dyn-label",
    "ignored-small-tuple",
    "wrong-small-prefix",
    "plain-string-not-id",
    "cfg-test-only-id",
];

fn gpui_violations(src: &str, cited_ids: &[&str]) -> (Vec<String>, Vec<String>) {
    let repo = tempfile::tempdir().expect("temp dir");
    copy_tree(
        &repo_root().join(".agent-flow/checks/fixtures/control-desk-sync/positive"),
        repo.path(),
    );
    let gpui_dir = repo
        .path()
        .join("experiments/desk-gpui/crates/desk-gpui/src");
    fs::write(gpui_dir.join("sample.rs"), src).expect("write gpui src");
    fs::write(
        gpui_dir.join("sample_test.rs"),
        "fn t() { nara_header_tab(\"test-file-only-id\", \"ignored\", true, palette); }\n",
    )
    .expect("write gpui test src");
    let ui_kit_dir = repo
        .path()
        .join("experiments/desk-gpui/crates/desk-ui-kit/src");
    fs::create_dir_all(&ui_kit_dir).expect("mkdir ui kit");
    fs::write(
        ui_kit_dir.join("shell.rs"),
        "fn u() { div().id(\"ui-kit-direct-id\"); }\n#[cfg(test)] mod tests { fn t() { div().id(\"ui-kit-test-id\"); } }\n",
    )
    .expect("write ui kit src");
    let pane_dir = repo
        .path()
        .join("experiments/desk-gpui/crates/desk-pane-chat/src");
    fs::create_dir_all(&pane_dir).expect("mkdir pane chat");
    fs::write(
        pane_dir.join("lib.rs"),
        "fn p() { div().id(\"pane-chat-direct-id\"); }\n",
    )
    .expect("write pane chat src");
    let protocol_dir = repo
        .path()
        .join("experiments/desk-gpui/crates/desk-protocol/src");
    fs::create_dir_all(&protocol_dir).expect("mkdir protocol");
    fs::write(
        protocol_dir.join("lib.rs"),
        "fn r() { x.id(\"protocol-ignored-id\"); }\n",
    )
    .expect("write protocol src");
    let map_path = repo.path().join("docs/qa/desk-feature-map.md");
    let map = fs::read_to_string(&map_path).expect("read map");
    let extra: String = cited_ids
        .iter()
        .map(|id| format!("- `gpui-id:{id}`\n"))
        .collect();
    fs::write(&map_path, format!("{map}{extra}")).expect("write map");

    let out = Command::new("sh")
        .arg(repo_root().join(".agent-flow/checks/control-desk-sync.sh"))
        .arg(repo.path())
        .env_remove("AF_ARCH_RULE_ID")
        .output()
        .expect("run check");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).expect("check report");
    let script_missing: Vec<String> = report["violations"]
        .as_array()
        .expect("violations")
        .iter()
        .map(|v| v["message"].as_str().expect("message").to_string())
        .collect();

    let rust_ids = af_desk_tools::feature_map::collect_gpui_ids(repo.path());
    let rust_missing: Vec<String> = cited_ids
        .iter()
        .filter(|id| !rust_ids.contains(**id))
        .map(|id| format!("cited selector gpui-id:{id} not found in repository sources"))
        .collect();

    (script_missing, rust_missing)
}

#[test]
fn accepts_gpui_wrapper_ids_and_matches_rust_collector() {
    let (script_missing, rust_missing) = gpui_violations(GPUI_WRAPPER_SRC, &GPUI_VALID_IDS);
    assert_eq!(script_missing, Vec::<String>::new());
    assert_eq!(rust_missing, Vec::<String>::new());

    let ignored = [
        GPUI_IGNORED_IDS.as_slice(),
        &[
            "test-file-only-id",
            "cfg-test-small-btn",
            "ui-kit-test-id",
            "protocol-ignored-id",
        ],
    ]
    .concat();
    let (script_ignored, rust_ignored) = gpui_violations(GPUI_WRAPPER_SRC, &ignored);
    let expected: Vec<String> = ignored
        .iter()
        .map(|id| format!("cited selector gpui-id:{id} not found in repository sources"))
        .collect();
    assert_eq!(script_ignored, expected);
    assert_eq!(rust_ignored, expected);

    let repo = tempfile::tempdir().expect("temp dir");
    let gpui = repo
        .path()
        .join("experiments/desk-gpui/crates/desk-gpui/src");
    fs::create_dir_all(&gpui).expect("gpui dir");
    let file = gpui.join("modal.rs");
    let call = r#"fn close() {
    crate::ui_components::render_modal_close_button("wrapper-close-id", "close-label", palette);
    render_modal_close_button(dynamic, "close-second-id", palette);
}
#[cfg(test)]
mod tests { fn t() { render_modal_close_button("test-close-id", "x", palette); } }
"#;
    for (source, expected) in [
        (call.to_string(), vec!["wrapper-close-id"]),
        (
            call.replace("wrapper-close-id", "renamed-close"),
            vec!["renamed-close"],
        ),
        (String::new(), vec![]),
    ] {
        fs::write(&file, source).expect("write gpui");
        let ids = af_desk_tools::feature_map::collect_gpui_ids(repo.path());
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), expected);
    }
}

#[test]
fn reports_renamed_gpui_wrapper_ids_in_both_checkers() {
    let renamed = GPUI_WRAPPER_SRC
        .replace("wrapper-tab-id", "wrapper-tab-renamed")
        .replace("wrapper-sidebar-id", "wrapper-sidebar-renamed");
    let (script_missing, rust_missing) = gpui_violations(&renamed, &GPUI_VALID_IDS);
    let expected = vec![
        "cited selector gpui-id:wrapper-tab-id not found in repository sources".to_string(),
        "cited selector gpui-id:wrapper-sidebar-id not found in repository sources".to_string(),
    ];
    assert_eq!(script_missing, expected);
    assert_eq!(rust_missing, expected);
}
