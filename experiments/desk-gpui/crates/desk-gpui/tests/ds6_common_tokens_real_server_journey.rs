use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, rgb, size,
};
use serde_json::Value;

use crate::evidence_decision_card::render_recommendation_badge;
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, component_size, genui, opacity, radius, space,
    status_pill, type_scale,
};
use crate::ui_components::{render_mono_tag_chip, render_popover_panel, render_secondary_button};

const TEST_TOKEN: &str = "ds6-common-tokens-real-server-token-0123456789abcdef0123456789ab";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN does not point to an existing file: {}",
            path.display()
        );
        return path;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");

    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build: {}",
        candidate.display()
    );
    candidate
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", fake_host_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(
        n > 0,
        "af-desk-server exited before emitting ready JSON line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, guard)
}

fn measure_child_bounds(
    el: impl IntoElement,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Bounds<Pixels> {
    let cap: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let cap_w = Rc::clone(&cap);
    let mut host = div()
        .w(px(width))
        .h(px(height))
        .flex()
        .items_start()
        .justify_start()
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first() {
                *cap_w.borrow_mut() = Some(*first);
            }
        })
        .child(el)
        .into_any_element();
    let avail = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::Definite(px(height)),
    );
    host.layout_as_root(avail, window, cx);
    host.prepaint_as_root(point(px(0.0), px(0.0)), avail, window, cx);
    cap.borrow().expect("measured child bounds")
}

fn measure_padded_symmetry(
    palette: &ThemePalette,
    server_tag: &str,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> (f32, f32, f32, bool) {
    let outer_cap: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let inner_cap: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let outer_w = Rc::clone(&outer_cap);
    let inner_w = Rc::clone(&inner_cap);
    let inner = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(status_pill(palette, "●", "실행 중", StatusTone::Running))
        .child(status_pill(palette, "✓", "완료", StatusTone::Done))
        .child(render_recommendation_badge(palette))
        .child(render_mono_tag_chip(server_tag.to_string(), palette))
        .child(render_secondary_button("ds6-sym-sec", "취소", palette));
    let panel = div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .bg(rgb(palette.surface_card))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first() {
                *inner_w.borrow_mut() = Some(*first);
            }
        })
        .child(inner);
    let mut root = div()
        .w(px(width))
        .h(px(height))
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first() {
                *outer_w.borrow_mut() = Some(*first);
            }
        })
        .child(panel)
        .into_any_element();
    let avail = size(
        AvailableSpace::Definite(px(width)),
        AvailableSpace::Definite(px(height)),
    );
    root.layout_as_root(avail, window, cx);
    root.prepaint_as_root(point(px(0.0), px(0.0)), avail, window, cx);
    let ob = outer_cap.borrow().expect("outer bounds");
    let ib = inner_cap.borrow().expect("inner bounds");
    let left_pad = f32::from(ib.origin.x - ob.origin.x);
    let right_pad = f32::from((ob.origin.x + ob.size.width) - (ib.origin.x + ib.size.width));
    let top_pad = f32::from(ib.origin.y - ob.origin.y);
    let bottom_pad = f32::from((ob.origin.y + ob.size.height) - (ib.origin.y + ib.size.height));
    let h_diff = (left_pad - right_pad).abs();
    let v_diff = (top_pad - bottom_pad).abs();
    let clipped = f32::from(ib.origin.x + ib.size.width)
        > f32::from(ob.origin.x + ob.size.width) + 0.5
        || f32::from(ib.origin.y + ib.size.height) > f32::from(ob.origin.y + ob.size.height) + 0.5;
    (h_diff, v_diff, h_diff.max(v_diff), clipped)
}

fn verify_ds6_consumers(
    window: &mut Window,
    cx: &mut App,
    server_version: &str,
) -> Result<(), String> {
    assert!((genui::FORM_FIELD_MIN_HEIGHT_PX - component_size::CONTROL_MD).abs() < 0.01);
    assert!(border::HAIRLINE > 0.0 && opacity::TINT_BG > 0.0 && type_scale::UI > 0.0);

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        if palette.merged == palette.running || palette.merged == palette.sealed {
            return Err(format!("{mode:?}: merged status color is ambiguous"));
        }
        for (vw, vh) in [(900.0_f32, 640.0_f32), (1280.0_f32, 800.0_f32)] {
            let run_pill = measure_child_bounds(
                status_pill(palette, "●", "실행 중", StatusTone::Running),
                vw,
                vh,
                window,
                cx,
            );
            let merged_pill = measure_child_bounds(
                status_pill(palette, "✓", "병합됨", StatusTone::Merged),
                vw,
                vh,
                window,
                cx,
            );
            if merged_pill.size.height != run_pill.size.height
                || f32::from(merged_pill.size.width) <= 0.0
            {
                return Err(format!(
                    "{mode:?}@{vw}x{vh}: merged status pill layout changed"
                ));
            }
            let done_pill = measure_child_bounds(
                status_pill(palette, "✓", "완료", StatusTone::Done),
                vw,
                vh,
                window,
                cx,
            );
            let rec_badge =
                measure_child_bounds(render_recommendation_badge(palette), vw, vh, window, cx);
            let tag_chip = measure_child_bounds(
                render_mono_tag_chip(server_version.to_string(), palette),
                vw,
                vh,
                window,
                cx,
            );
            let sec_btn = measure_child_bounds(
                render_secondary_button("ds6-sec-btn", "다시 시도", palette),
                vw,
                vh,
                window,
                cx,
            );
            let form_field = measure_child_bounds(
                div()
                    .w(px(280.0))
                    .min_h(px(genui::FORM_FIELD_MIN_HEIGHT_PX))
                    .px(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .child("요청 입력"),
                vw,
                vh,
                window,
                cx,
            );
            let popover = measure_child_bounds(
                render_popover_panel(
                    "ds6-popover",
                    320.0,
                    "팝오버",
                    div().child("팝오버 본문"),
                    palette,
                ),
                vw,
                vh,
                window,
                cx,
            );
            let (h_diff, v_diff, sym_diff, clipped) =
                measure_padded_symmetry(palette, server_version, vw, vh, window, cx);

            if f32::from(run_pill.size.width) <= 0.0 || f32::from(done_pill.size.width) <= 0.0 {
                return Err(format!("{mode:?}@{vw}x{vh}: status_pill zero width"));
            }
            if f32::from(rec_badge.size.width) <= 0.0 || f32::from(tag_chip.size.width) <= 0.0 {
                return Err(format!("{mode:?}@{vw}x{vh}: badge/chip zero width"));
            }
            if f32::from(sec_btn.size.height) < component_size::CONTROL_SM - 0.5
                || f32::from(sec_btn.size.height) > component_size::CONTROL_SM + 4.0
            {
                return Err(format!(
                    "{mode:?}@{vw}x{vh}: secondary button height out of CONTROL_SM range: {}",
                    f32::from(sec_btn.size.height)
                ));
            }
            if (f32::from(form_field.size.height) - component_size::CONTROL_MD).abs() > 0.5 {
                return Err(format!(
                    "{mode:?}@{vw}x{vh}: form field height mismatch: {}",
                    f32::from(form_field.size.height)
                ));
            }
            if (f32::from(popover.size.width) - 320.0).abs() > 0.5 {
                return Err(format!(
                    "{mode:?}@{vw}x{vh}: popover width mismatch: {}",
                    f32::from(popover.size.width)
                ));
            }
            if clipped || h_diff > 1.5 || v_diff > 1.5 || sym_diff > 1.5 {
                return Err(format!(
                    "{mode:?}@{vw}x{vh}: clipped={clipped} h_diff={h_diff:.2} v_diff={v_diff:.2}"
                ));
            }
        }
    }
    Ok(())
}

struct Ds6JourneyRoot {
    server_version: String,
    server_slot: Arc<Mutex<Option<ChildGuard>>>,
    tmp_slot: Arc<Mutex<Option<TempDirGuard>>>,
}

impl Render for Ds6JourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let server_version = self.server_version.clone();
        let server_slot = Arc::clone(&self.server_slot);
        let tmp_slot = Arc::clone(&self.tmp_slot);
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verify_ds6_consumers(window, cx, &server_version)
                }));
                if let Some(mut guard) = server_slot.lock().expect("server slot").take() {
                    guard.shutdown();
                }
                let _ = tmp_slot.lock().expect("tmp slot").take();
                match outcome {
                    Ok(Ok(())) => {
                        println!(
                            "PASSED ds6_common_tokens_real_server_journey server_version={server_version} themes=dark,light viewports=900x640,1280x800 control_md={} control_sm={}",
                            component_size::CONTROL_MD,
                            component_size::CONTROL_SM
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during ds6_common_tokens_real_server_journey");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = PathBuf::from(format!("/tmp/af-1278-ds6-{}-{nonce}", std::process::id()));
    let tmp_guard = TempDirGuard(root.clone());
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    std::fs::create_dir_all(&data_dir).expect("create data_dir");
    std::fs::create_dir_all(&fake_home).expect("create fake_home");
    let (base_url, server_guard) = start_isolated_desk_server(&root, &data_dir, &fake_home);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let client = DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).expect("DeskConfig"))
        .expect("client");
    let snapshot = rt
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(10), client.get_snapshot()).await
        })
        .expect("snapshot timeout")
        .expect("GET /api/snapshot");
    let server_version = if snapshot.server_version.trim().is_empty() {
        "live-server".to_string()
    } else {
        snapshot.server_version.clone()
    };

    let server_slot = Arc::new(Mutex::new(Some(server_guard)));
    let tmp_slot = Arc::new(Mutex::new(Some(tmp_guard)));
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Ds6JourneyRoot {
                    server_version: server_version.clone(),
                    server_slot: Arc::clone(&server_slot),
                    tmp_slot: Arc::clone(&tmp_slot),
                })
            },
        ) {
            if let Some(mut guard) = server_slot.lock().expect("server slot").take() {
                guard.shutdown();
            }
            let _ = tmp_slot.lock().expect("tmp slot").take();
            eprintln!("FAIL: failed to open hidden DS6 journey window: {err}");
            std::process::exit(1);
        }
    });
}
