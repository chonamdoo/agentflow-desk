use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use chrono::{SecondsFormat, Utc};
use serde::Serialize;

use super::coords::{
    CoordDiffReport, DeltaKind, DiffGroup, GroupItemRef, KeyFilter, NodeDelta, ScreenSummary,
    TreeDump, TreeNode, diff_trees, nearest_source, nearest_stable_id, sha256_hex,
};
use super::rules::RULES;
use crate::theme::{ThemeMode, ThemePalette};

pub const SCHEMA_VERSION: u32 = 1;
pub const SPLIT_PR_GROUP_THRESHOLD: usize = 40;
pub const SPLIT_PR_WARNING_KO: &str = "한 번에 승인하기에 크다. PR을 나눈다";
const MAX_HTML_DELTAS_PER_GROUP: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Pass,
    NeedsApproval,
    Fail,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::NeedsApproval => "needs-approval",
            Verdict::Fail => "fail",
        }
    }

    fn label_ko(self) -> &'static str {
        match self {
            Verdict::Pass => "통과 (바뀐 화면 없음)",
            Verdict::NeedsApproval => "승인 필요 (바뀐 화면 있음)",
            Verdict::Fail => "실패 (규칙 위반 또는 검사 오류)",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetEnv {
    pub macos_version: String,
    pub scale: f32,
    pub gpui_version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetSummary {
    pub total_items: usize,
    pub total_screens: usize,
    pub changed_items: usize,
    pub changed_screens: usize,
    pub changed_groups: usize,
    pub unchanged_items: usize,
    pub enforced_violations: usize,
    pub observed_violations: usize,
    pub hard_failures: usize,
    pub rule_mode: String,
    pub split_pr_warning: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetViolation {
    pub item_key: String,
    pub mode: String,
    pub rule: String,
    pub rule_name: String,
    pub node: usize,
    pub id: Option<String>,
    pub source: Option<String>,
    pub over: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetGroup {
    pub id: String,
    pub screen: String,
    pub entry: String,
    pub status: &'static str,
    pub variant_count: usize,
    pub label: String,
    pub representative_key: String,
    pub items: Vec<GroupItemRef>,
    pub deltas: Vec<NodeDelta>,
}

#[derive(Debug, Clone, Serialize)]
struct DigestPayload<'a> {
    schema_version: u32,
    verdict: Verdict,
    base_sha: &'a str,
    head_sha: &'a str,
    head_dirty: bool,
    env: &'a SheetEnv,
    summary: &'a SheetSummary,
    screens: &'a [ScreenSummary],
    violations: &'a [SheetViolation],
    groups: &'a [SheetGroup],
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetDocument {
    pub schema_version: u32,
    pub verdict: Verdict,
    pub base_sha: String,
    pub head_sha: String,
    pub head_dirty: bool,
    pub env: SheetEnv,
    pub summary: SheetSummary,
    pub screens: Vec<ScreenSummary>,
    pub violations: Vec<SheetViolation>,
    pub groups: Vec<SheetGroup>,
    pub requested_at: String,
    pub sheet_digest: String,
}

#[derive(Debug, Clone)]
pub struct SheetMeta {
    pub base_sha: String,
    pub head_sha: String,
    pub head_dirty: bool,
    pub env: SheetEnv,
    pub rule_mode: String,
    pub hard_failures: usize,
    pub requested_at: String,
}

pub struct DiffArgs {
    pub base_tree: PathBuf,
    pub empty_base_list: bool,
    pub head_tree: PathBuf,
    pub base_sha: String,
    pub head_sha: String,
    pub head_dirty: bool,
    pub macos_version: String,
    pub scale: f32,
    pub gpui_version: String,
    pub sheet_dir: PathBuf,
    pub hard_failures: usize,
    pub filter: KeyFilter,
}

pub fn run_diff(args: DiffArgs) -> i32 {
    let base_raw = match fs::read_to_string(&args.base_tree) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("FAIL diff-base-read {}: {err}", args.base_tree.display());
            return 1;
        }
    };
    let head_raw = match fs::read_to_string(&args.head_tree) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("FAIL diff-head-read {}: {err}", args.head_tree.display());
            return 1;
        }
    };
    let base_dump: TreeDump = if args.empty_base_list {
        if args.filter.is_empty() || base_raw != "gallery list: items=0\n" {
            eprintln!("FAIL diff-base-list expected a filtered selection with no matches");
            return 1;
        }
        TreeDump { items: Vec::new() }
    } else {
        match serde_json::from_str(&base_raw) {
            Ok(dump) => dump,
            Err(err) => {
                eprintln!("FAIL diff-base-parse {}: {err}", args.base_tree.display());
                return 1;
            }
        }
    };
    let head_dump: TreeDump = match serde_json::from_str(&head_raw) {
        Ok(dump) => dump,
        Err(err) => {
            eprintln!("FAIL diff-head-parse {}: {err}", args.head_tree.display());
            return 1;
        }
    };
    if base_dump.items.is_empty() && !args.empty_base_list {
        eprintln!("FAIL diff-base-empty baseline tree JSON has 0 items");
        return 1;
    }
    if head_dump.items.is_empty() {
        eprintln!("FAIL diff-head-empty head tree JSON has 0 items");
        return 1;
    }

    let report = diff_trees(&base_dump, &head_dump, &args.filter);
    if report.total_items == 0 {
        eprintln!("FAIL diff-no-items no gallery item matched the filter");
        return 1;
    }

    let violations = collect_violations(&head_dump, &args.filter, "observe");
    let meta = SheetMeta {
        base_sha: args.base_sha,
        head_sha: args.head_sha,
        head_dirty: args.head_dirty,
        env: SheetEnv {
            macos_version: args.macos_version,
            scale: if args.scale == 0.0 { 0.0 } else { args.scale },
            gpui_version: args.gpui_version,
        },
        rule_mode: "observe".to_string(),
        hard_failures: args.hard_failures,
        requested_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    };
    let doc = match build_sheet(&report, violations, meta) {
        Ok(doc) => doc,
        Err(err) => {
            eprintln!("FAIL sheet-digest-encode: {err}");
            return 1;
        }
    };
    let html = render_html(&doc, &report.groups);

    if let Err(err) = fs::create_dir_all(&args.sheet_dir) {
        eprintln!("FAIL sheet-dir {}: {err}", args.sheet_dir.display());
        return 1;
    }
    let json_path = args.sheet_dir.join("sheet.json");
    let html_path = args.sheet_dir.join("index.html");
    let json_body = match serde_json::to_string_pretty(&doc) {
        Ok(text) => format!("{text}\n"),
        Err(err) => {
            eprintln!("FAIL sheet-json-encode: {err}");
            return 1;
        }
    };
    if let Err(err) = fs::write(&json_path, json_body) {
        eprintln!("FAIL sheet-json-write {}: {err}", json_path.display());
        return 1;
    }
    if let Err(err) = fs::write(&html_path, html) {
        eprintln!("FAIL sheet-html-write {}: {err}", html_path.display());
        return 1;
    }

    for screen in &doc.screens {
        if screen.changed_items > 0 {
            println!(
                "gallery diff: screen={} status={} changed_items={}/{} groups={}",
                screen.screen,
                screen.status,
                screen.changed_items,
                screen.total_items,
                screen.changed_groups
            );
        }
    }
    if doc.summary.split_pr_warning {
        println!(
            "gallery diff: WARN {SPLIT_PR_WARNING_KO} (groups={})",
            doc.summary.changed_groups
        );
    }
    println!(
        "gallery diff: verdict={} changed_screens={}/{} changed_items={}/{} changed_groups={} unchanged_items={} observed_violations={} enforced_violations={} sheet_digest={}",
        doc.verdict.as_str(),
        doc.summary.changed_screens,
        doc.summary.total_screens,
        doc.summary.changed_items,
        doc.summary.total_items,
        doc.summary.changed_groups,
        doc.summary.unchanged_items,
        doc.summary.observed_violations,
        doc.summary.enforced_violations,
        doc.sheet_digest
    );
    println!("gallery sheet: html={}", html_path.display());
    println!("gallery sheet: json={}", json_path.display());

    i32::from(doc.verdict == Verdict::Fail)
}

pub fn collect_violations(head: &TreeDump, filter: &KeyFilter, mode: &str) -> Vec<SheetViolation> {
    let mut violations = Vec::new();
    for item in &head.items {
        if !filter.matches_key(&item.key) {
            continue;
        }
        for v in &item.violations {
            let (id, source) = if v.node < item.nodes.len() {
                (
                    nearest_stable_id(&item.nodes, v.node),
                    nearest_source(&item.nodes, v.node),
                )
            } else {
                (None, None)
            };
            violations.push(SheetViolation {
                item_key: item.key.clone(),
                mode: mode.to_string(),
                rule: v.rule.clone(),
                rule_name: rule_name_for(&v.rule).to_string(),
                node: v.node,
                id,
                source,
                over: if v.over == 0.0 { 0.0 } else { v.over },
            });
        }
    }
    violations.sort_by(|a, b| (&a.item_key, &a.rule, a.node).cmp(&(&b.item_key, &b.rule, b.node)));
    violations
}

fn rule_name_for(code: &str) -> &'static str {
    RULES
        .iter()
        .find(|rule| rule.code() == code)
        .map_or("unknown", |rule| rule.name())
}

pub fn build_sheet(
    report: &CoordDiffReport,
    violations: Vec<SheetViolation>,
    meta: SheetMeta,
) -> Result<SheetDocument, serde_json::Error> {
    let enforced_violations = violations.iter().filter(|v| v.mode == "enforce").count();
    let observed_violations = violations.iter().filter(|v| v.mode != "enforce").count();
    let total_screens = report.screens.len();
    let changed_screens = report
        .screens
        .iter()
        .filter(|s| s.changed_items > 0)
        .count();
    let changed_groups = report.groups.len();
    let verdict = if meta.hard_failures > 0 || enforced_violations > 0 {
        Verdict::Fail
    } else if changed_groups > 0 {
        Verdict::NeedsApproval
    } else {
        Verdict::Pass
    };

    let summary = SheetSummary {
        total_items: report.total_items,
        total_screens,
        changed_items: report.changed_items,
        changed_screens,
        changed_groups,
        unchanged_items: report.unchanged_items,
        enforced_violations,
        observed_violations,
        hard_failures: meta.hard_failures,
        rule_mode: meta.rule_mode,
        split_pr_warning: changed_groups > SPLIT_PR_GROUP_THRESHOLD,
    };

    let groups: Vec<SheetGroup> = report
        .groups
        .iter()
        .map(|g| SheetGroup {
            id: g.id.clone(),
            screen: g.screen.clone(),
            entry: g.entry.clone(),
            status: g.status,
            variant_count: g.variant_count,
            label: g.label.clone(),
            representative_key: g.representative_key.clone(),
            items: g.items.clone(),
            deltas: g.deltas.clone(),
        })
        .collect();

    let payload = DigestPayload {
        schema_version: SCHEMA_VERSION,
        verdict,
        base_sha: &meta.base_sha,
        head_sha: &meta.head_sha,
        head_dirty: meta.head_dirty,
        env: &meta.env,
        summary: &summary,
        screens: &report.screens,
        violations: &violations,
        groups: &groups,
    };
    let canonical = serde_json::to_string(&payload)?;
    let sheet_digest = sha256_hex(canonical.as_bytes());

    Ok(SheetDocument {
        schema_version: SCHEMA_VERSION,
        verdict,
        base_sha: meta.base_sha,
        head_sha: meta.head_sha,
        head_dirty: meta.head_dirty,
        env: meta.env,
        summary,
        screens: report.screens.clone(),
        violations,
        groups,
        requested_at: meta.requested_at,
        sheet_digest,
    })
}

pub fn render_html(doc: &SheetDocument, groups: &[DiffGroup]) -> String {
    let mut out = String::with_capacity(16_384);
    let verdict_class = match doc.verdict {
        Verdict::Pass => "verdict-pass",
        Verdict::NeedsApproval => "verdict-approval",
        Verdict::Fail => "verdict-fail",
    };

    out.push_str("<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(
        &mut out,
        "<title>화면 변화 시트 v1 · {}</title>",
        escape_html(short_sha(&doc.head_sha))
    );
    out.push_str("<style>\n");
    write_sheet_css(&mut out, ThemePalette::for_mode(ThemeMode::Dark));
    out.push_str("</style>\n</head>\n<body>\n<main class=\"page\">\n");

    if doc.summary.split_pr_warning {
        let _ = writeln!(
            &mut out,
            "<div class=\"banner-warn\" role=\"alert\"><strong>{}</strong> (바뀐 묶음 {}개, 권장 상한 {}개)</div>",
            escape_html(SPLIT_PR_WARNING_KO),
            doc.summary.changed_groups,
            SPLIT_PR_GROUP_THRESHOLD
        );
    }

    out.push_str("<section class=\"card summary\">\n");
    let _ = writeln!(
        &mut out,
        "<div class=\"verdict-row\"><span class=\"pill {verdict_class}\">{}</span><h1>{}</h1></div>",
        escape_html(doc.verdict.as_str()),
        escape_html(doc.verdict.label_ko())
    );
    out.push_str("<div class=\"metrics\">\n");
    write_metric(
        &mut out,
        "전체 항목",
        &format!("{}건", doc.summary.total_items),
    );
    write_metric(
        &mut out,
        "바뀐 화면",
        &format!(
            "{} / {}",
            doc.summary.changed_screens, doc.summary.total_screens
        ),
    );
    write_metric(
        &mut out,
        "바뀐 묶음",
        &format!("{}개", doc.summary.changed_groups),
    );
    write_metric(
        &mut out,
        "강제 위반",
        &format!("{}건", doc.summary.enforced_violations),
    );
    write_metric(
        &mut out,
        "관측 위반",
        &format!(
            "{}건 ({})",
            doc.summary.observed_violations, doc.summary.rule_mode
        ),
    );
    write_metric(
        &mut out,
        "바뀌지 않은 항목",
        &format!("{}건", doc.summary.unchanged_items),
    );
    out.push_str("</div>\n");

    let dirty_suffix = if doc.head_dirty {
        " (미커밋 변경 포함)"
    } else {
        ""
    };
    let _ = writeln!(
        &mut out,
        "<dl class=\"meta\"><div><dt>기준 커밋</dt><dd><code>{}</code></dd></div><div><dt>현재 커밋</dt><dd><code>{}</code>{}</dd></div><div><dt>환경</dt><dd>macOS {} · 배율 {}x · gpui {}</dd></div><div><dt>생성 시각</dt><dd><code>{}</code></dd></div><div class=\"meta-wide\"><dt>시트 다이제스트 (SHA-256)</dt><dd><code>{}</code></dd></div></dl>",
        escape_html(&doc.base_sha),
        escape_html(&doc.head_sha),
        dirty_suffix,
        escape_html(&doc.env.macos_version),
        doc.env.scale,
        escape_html(&doc.env.gpui_version),
        escape_html(&doc.requested_at),
        escape_html(&doc.sheet_digest),
    );

    out.push_str("<div class=\"screen-strip\">\n");
    for screen in &doc.screens {
        let chip_class = if screen.changed_items > 0 {
            "chip-changed"
        } else {
            "chip-same"
        };
        let _ = writeln!(
            &mut out,
            "<span class=\"chip {chip_class}\"><code>{}</code> · {} ({}/{})</span>",
            escape_html(&screen.screen),
            escape_html(screen.status),
            screen.changed_items,
            screen.total_items
        );
    }
    out.push_str("</div>\n</section>\n");

    out.push_str("<section class=\"card violations\">\n<h2>규칙 위반</h2>\n");
    if doc.summary.hard_failures > 0 || doc.summary.enforced_violations > 0 {
        let _ = writeln!(
            &mut out,
            "<p class=\"fail-note\">규칙 위반({}건) 또는 검사 오류({}건)가 있어 승인 대상이 아니라 실패로 판정했습니다.</p>",
            doc.summary.enforced_violations, doc.summary.hard_failures
        );
    }
    if doc.violations.is_empty() {
        out.push_str("<p class=\"muted\">규칙 위반 0건</p>\n");
    } else {
        if doc.summary.enforced_violations == 0 {
            let _ = writeln!(
                &mut out,
                "<p class=\"observe-note\">관측 모드 위반 {}건이 기록됐습니다. 강제 전환은 G4에서 적용합니다.</p>",
                doc.summary.observed_violations
            );
        }
        out.push_str("<div class=\"table-wrap\"><table><thead><tr><th>모드</th><th>규칙</th><th>항목 키</th><th>요소 ID</th><th>소스 위치</th><th>초과 (px)</th></tr></thead><tbody>\n");
        for v in &doc.violations {
            let _ = writeln!(
                &mut out,
                "<tr><td>{}</td><td><code>{} {}</code></td><td><code>{}</code></td><td><code>{}</code></td><td><code>{}</code></td><td class=\"num\">{:.1}</td></tr>",
                escape_html(&v.mode),
                escape_html(&v.rule),
                escape_html(&v.rule_name),
                escape_html(&v.item_key),
                escape_html(v.id.as_deref().unwrap_or("-")),
                escape_html(v.source.as_deref().unwrap_or("-")),
                v.over,
            );
        }
        out.push_str("</tbody></table></div>\n");
    }
    out.push_str("</section>\n");

    out.push_str("<section class=\"groups\">\n<h2>바뀐 묶음</h2>\n");
    if groups.is_empty() {
        out.push_str("<div class=\"card\"><p class=\"muted\">바뀐 화면이 없습니다.</p></div>\n");
    } else {
        for group in groups {
            render_group_html(&mut out, group);
        }
    }
    out.push_str("</section>\n");

    let unchanged_screens = doc.summary.total_screens - doc.summary.changed_screens;
    out.push_str("<section class=\"card unchanged\">\n<h2>바뀌지 않은 항목</h2>\n");
    let _ = writeln!(
        &mut out,
        "<p class=\"muted\">바뀌지 않은 항목 {}건 (바뀌지 않은 화면 {}개)</p>",
        doc.summary.unchanged_items, unchanged_screens
    );
    out.push_str("</section>\n</main>\n</body>\n</html>\n");
    out
}

fn render_group_html(out: &mut String, group: &DiffGroup) {
    let group_max_delta = group.items.iter().fold(0.0_f32, |acc, item| {
        if !acc.is_finite() || !item.max_delta_px.is_finite() {
            f32::INFINITY
        } else {
            acc.max(item.max_delta_px)
        }
    });
    let _ = writeln!(
        out,
        "<article class=\"card group\" id=\"{}\">\n<header class=\"group-head\"><div><span class=\"pill pill-changed\">{}</span><h3><code>{}</code></h3><span class=\"group-label\">{}</span></div><div class=\"rep-key\">대표 항목: <code>{}</code> · 조합 최대 이동 {:.1}px</div></header>",
        escape_html(&group.id),
        escape_html(group.status),
        escape_html(&group.entry),
        escape_html(&group.label),
        escape_html(&group.representative_key),
        group_max_delta
    );

    out.push_str("<div class=\"tri-grid\">\n");
    let frame = group
        .representative_head_frame
        .or(group.representative_base_frame)
        .unwrap_or([0.0, 0.0, 640.0, 640.0]);
    let changed_base: BTreeSet<usize> = group.deltas.iter().filter_map(|d| d.base_index).collect();
    let changed_head: BTreeSet<usize> = group.deltas.iter().filter_map(|d| d.head_index).collect();

    out.push_str("<figure class=\"wf-col\"><figcaption>기준</figcaption>");
    render_wireframe_single(
        out,
        frame,
        &group.representative_base_nodes,
        &changed_base,
        "var(--diff-del)",
    );
    out.push_str("</figure>\n");

    out.push_str("<figure class=\"wf-col\"><figcaption>현재</figcaption>");
    render_wireframe_single(
        out,
        frame,
        &group.representative_head_nodes,
        &changed_head,
        "var(--diff-add)",
    );
    out.push_str("</figure>\n");

    out.push_str("<figure class=\"wf-col\"><figcaption>차이 겹침</figcaption>");
    render_wireframe_overlay(
        out,
        frame,
        &group.representative_base_nodes,
        &group.representative_head_nodes,
        &group.deltas,
    );
    out.push_str("</figure>\n");
    out.push_str("</div>\n");

    out.push_str("<div class=\"table-wrap\"><table><thead><tr><th>구분</th><th>요소 ID</th><th>소스 위치</th><th>기준 좌표 (x, y, w×h)</th><th>현재 좌표 (x, y, w×h)</th><th>최대 이동 (px)</th></tr></thead><tbody>\n");
    for delta in group.deltas.iter().take(MAX_HTML_DELTAS_PER_GROUP) {
        let fallback_id = if delta.id_path.is_empty() {
            "-"
        } else {
            delta.id_path.as_str()
        };
        let id_display = delta
            .id
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback_id);
        let kind_class = match delta.kind {
            DeltaKind::Moved => "delta-moved",
            DeltaKind::Added => "delta-added",
            DeltaKind::Removed => "delta-removed",
        };
        let label_suffix = match delta.text.as_deref() {
            Some(text) if !text.is_empty() => format!(" · \"{}\"", escape_html(text)),
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "<tr><td><span class=\"tag {kind_class}\">{}</span></td><td><code>{}</code>{}</td><td><code>{}</code></td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{:.1}</td></tr>",
            escape_html(delta.kind.label_ko()),
            escape_html(id_display),
            label_suffix,
            escape_html(delta.source.as_deref().unwrap_or("-")),
            format_opt_rect(delta.before),
            format_opt_rect(delta.after),
            delta.max_delta_px,
        );
    }
    out.push_str("</tbody></table></div>\n");
    if group.deltas.len() > MAX_HTML_DELTAS_PER_GROUP {
        let _ = writeln!(
            out,
            "<p class=\"muted\">외 {}개 변화 노드가 더 있습니다. 전체 목록은 <code>sheet.json</code>에 있습니다.</p>",
            group.deltas.len() - MAX_HTML_DELTAS_PER_GROUP
        );
    }

    let _ = writeln!(
        out,
        "<details class=\"variants\"><summary>포함된 조합 {}건 (기준·현재 해시·최대 이동)</summary><ul>",
        group.items.len()
    );
    for item in &group.items {
        let _ = writeln!(
            out,
            "<li><code>{}</code> · 최대 이동 {:.1}px · 기준 <code>{}</code> → 현재 <code>{}</code></li>",
            escape_html(&item.key),
            item.max_delta_px,
            escape_html(item.base_hash.as_deref().map_or("-", short_sha)),
            escape_html(item.head_hash.as_deref().map_or("-", short_sha)),
        );
    }
    out.push_str("</ul></details>\n</article>\n");
}

fn render_wireframe_single(
    out: &mut String,
    frame: [f32; 4],
    nodes: &[TreeNode],
    highlighted: &BTreeSet<usize>,
    highlight_color: &str,
) {
    let vw = frame[2].max(1.0);
    let vh = frame[3].max(1.0);
    let _ = writeln!(out, "<svg class=\"wf\" viewBox=\"0 0 {vw:.1} {vh:.1}\">");
    let _ = writeln!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{vw:.1}\" height=\"{vh:.1}\" fill=\"var(--sunk)\" stroke=\"var(--line2)\" stroke-width=\"1\"/>"
    );
    for (idx, node) in nodes.iter().enumerate() {
        if highlighted.contains(&idx) {
            continue;
        }
        let [x, y, w, h] = node.bounds;
        if !bounds_drawable(x, y, w, h) {
            continue;
        }
        let stroke = if node.kind == "Text" {
            "var(--fg-muted)"
        } else {
            "var(--line2)"
        };
        let fill = if node.kind == "Text" {
            "var(--fg-muted)"
        } else {
            "none"
        };
        let fill_opacity = if node.kind == "Text" { "0.1" } else { "0" };
        let _ = writeln!(
            out,
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"{fill}\" fill-opacity=\"{fill_opacity}\" stroke=\"{stroke}\" stroke-width=\"0.75\"/>"
        );
    }
    for &idx in highlighted {
        let Some(node) = nodes.get(idx) else {
            continue;
        };
        let [x, y, w, h] = node.bounds;
        if !bounds_drawable(x, y, w, h) {
            continue;
        }
        let title = format!(
            "{} ({:.1},{:.1} {:.1}x{:.1})",
            node.id.as_deref().unwrap_or(&node.kind),
            x,
            y,
            w,
            h
        );
        let _ = writeln!(
            out,
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"{highlight_color}\" fill-opacity=\"0.16\" stroke=\"{highlight_color}\" stroke-width=\"1.5\"><title>{}</title></rect>",
            escape_html(&title)
        );
    }
    out.push_str("</svg>");
}

fn render_wireframe_overlay(
    out: &mut String,
    frame: [f32; 4],
    base_nodes: &[TreeNode],
    head_nodes: &[TreeNode],
    deltas: &[NodeDelta],
) {
    let vw = frame[2].max(1.0);
    let vh = frame[3].max(1.0);
    let _ = writeln!(out, "<svg class=\"wf\" viewBox=\"0 0 {vw:.1} {vh:.1}\">");
    let _ = writeln!(
        out,
        "<rect x=\"0\" y=\"0\" width=\"{vw:.1}\" height=\"{vh:.1}\" fill=\"var(--sunk)\" stroke=\"var(--line2)\" stroke-width=\"1\"/>"
    );
    let context_nodes = if head_nodes.is_empty() {
        base_nodes
    } else {
        head_nodes
    };
    for node in context_nodes {
        let [x, y, w, h] = node.bounds;
        if !bounds_drawable(x, y, w, h) {
            continue;
        }
        let _ = writeln!(
            out,
            "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"none\" stroke=\"var(--fg-muted)\" stroke-opacity=\"0.25\" stroke-width=\"0.6\"/>"
        );
    }
    for delta in deltas {
        if let Some([x, y, w, h]) = delta.before
            && bounds_drawable(x, y, w, h)
        {
            let _ = writeln!(
                out,
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"var(--diff-del)\" fill-opacity=\"0.12\" stroke=\"var(--diff-del)\" stroke-width=\"1.4\" stroke-dasharray=\"4 2\"/>"
            );
        }
        if let Some([x, y, w, h]) = delta.after
            && bounds_drawable(x, y, w, h)
        {
            let _ = writeln!(
                out,
                "<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"var(--diff-add)\" fill-opacity=\"0.12\" stroke=\"var(--diff-add)\" stroke-width=\"1.4\"/>"
            );
        }
        if let (Some(b), Some(a)) = (delta.before, delta.after)
            && bounds_drawable(b[0], b[1], b[2], b[3])
            && bounds_drawable(a[0], a[1], a[2], a[3])
        {
            let bx = b[0] + b[2] * 0.5;
            let by = b[1] + b[3] * 0.5;
            let ax = a[0] + a[2] * 0.5;
            let ay = a[1] + a[3] * 0.5;
            let _ = writeln!(
                out,
                "<line x1=\"{bx:.1}\" y1=\"{by:.1}\" x2=\"{ax:.1}\" y2=\"{ay:.1}\" stroke=\"var(--warn)\" stroke-width=\"1.2\"/>"
            );
        }
    }
    out.push_str("</svg>");
}

fn bounds_drawable(x: f32, y: f32, w: f32, h: f32) -> bool {
    x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
}

fn format_opt_rect(rect: Option<[f32; 4]>) -> String {
    match rect {
        Some([x, y, w, h]) => format!("({x:.1}, {y:.1}, {w:.1}×{h:.1})"),
        None => "-".to_string(),
    }
}

fn write_metric(out: &mut String, label: &str, value: &str) {
    let _ = writeln!(
        out,
        "<div class=\"metric\"><span class=\"metric-label\">{}</span><strong class=\"metric-val\">{}</strong></div>",
        escape_html(label),
        escape_html(value)
    );
}

fn short_sha(sha: &str) -> &str {
    sha.get(..12).unwrap_or(sha)
}

fn escape_html(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            other => escaped.push(other),
        }
    }
    escaped
}

fn write_sheet_css(out: &mut String, palette: &ThemePalette) {
    let _ = writeln!(
        out,
        ":root {{\n  color-scheme: dark;\n  --bg: #{:06x};\n  --sunk: #{:06x};\n  --card: #{:06x};\n  --line: #{:06x};\n  --line2: #{:06x};\n  --fg: #{:06x};\n  --fg-muted: #{:06x};\n  --pass: #{:06x};\n  --warn: #{:06x};\n  --fail: #{:06x};\n  --diff-add: #{:06x};\n  --diff-del: #{:06x};\n}}",
        palette.bg,
        palette.sunk,
        palette.s1,
        palette.line,
        palette.line2,
        palette.fg,
        palette.fg3,
        palette.done,
        palette.needs,
        palette.failed,
        palette.diff_add,
        palette.diff_del,
    );
    out.push_str(SHEET_CSS_RULES);
}

const SHEET_CSS_RULES: &str = r#"
* { box-sizing: border-box; }
body {
  margin: 0;
  background: var(--bg);
  color: var(--fg);
  font: 14px/1.5 -apple-system, BlinkMacSystemFont, "Apple SD Gothic Neo", sans-serif;
}
.page { max-width: 1360px; margin: 0 auto; padding: 24px; display: flex; flex-direction: column; gap: 20px; }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 10px; padding: 18px 20px; }
.banner-warn { background: color-mix(in srgb, var(--warn) 22%, var(--card)); border: 1px solid var(--warn); color: var(--fg); border-radius: 10px; padding: 14px 18px; font-size: 15px; }
.verdict-row { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
h1 { margin: 0; font-size: 20px; }
h2 { margin: 0 0 12px; font-size: 16px; }
h3 { margin: 0; font-size: 15px; display: inline; }
code { font-family: Menlo, Monaco, ui-monospace, monospace; font-size: 12px; }
.pill { display: inline-block; padding: 3px 10px; border-radius: 999px; font-weight: 600; font-size: 12px; text-transform: lowercase; }
.verdict-pass { background: color-mix(in srgb, var(--pass) 20%, transparent); color: var(--pass); border: 1px solid var(--pass); }
.verdict-approval { background: color-mix(in srgb, var(--warn) 20%, transparent); color: var(--warn); border: 1px solid var(--warn); }
.verdict-fail { background: color-mix(in srgb, var(--fail) 20%, transparent); color: var(--fail); border: 1px solid var(--fail); }
.pill-changed { background: color-mix(in srgb, var(--warn) 20%, transparent); color: var(--warn); border: 1px solid var(--warn); margin-right: 8px; }
.metrics { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 10px; margin-top: 14px; }
.metric { background: var(--sunk); border: 1px solid var(--line); border-radius: 8px; padding: 10px 12px; }
.metric-label { display: block; color: var(--fg-muted); font-size: 12px; }
.metric-val { font-size: 16px; }
.meta { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 8px 16px; margin: 14px 0 0; }
.meta dt { color: var(--fg-muted); font-size: 12px; }
.meta dd { margin: 2px 0 0; word-break: break-all; }
.meta-wide { grid-column: 1 / -1; }
.screen-strip { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
.chip { padding: 4px 10px; border-radius: 6px; font-size: 12px; border: 1px solid var(--line); }
.chip-changed { background: color-mix(in srgb, var(--warn) 16%, transparent); border-color: var(--warn); color: var(--warn); }
.chip-same { background: var(--sunk); color: var(--fg-muted); }
.fail-note { color: var(--fail); margin: 0 0 10px; }
.observe-note { color: var(--warn); margin: 0 0 10px; }
.muted { color: var(--fg-muted); margin: 0; }
.groups { display: flex; flex-direction: column; gap: 16px; }
.group-head { display: flex; justify-content: space-between; align-items: baseline; flex-wrap: wrap; gap: 8px; margin-bottom: 12px; }
.group-label { margin-left: 8px; color: var(--warn); font-weight: 600; font-size: 13px; }
.rep-key { color: var(--fg-muted); font-size: 12px; }
.tri-grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; margin-bottom: 14px; }
@media (max-width: 900px) { .tri-grid { grid-template-columns: 1fr; } }
.wf-col { margin: 0; background: var(--sunk); border: 1px solid var(--line); border-radius: 8px; padding: 8px; }
.wf-col figcaption { font-size: 12px; color: var(--fg-muted); margin-bottom: 6px; }
.wf { width: 100%; height: auto; display: block; border-radius: 4px; }
.table-wrap { overflow-x: auto; }
table { width: 100%; border-collapse: collapse; font-size: 12px; }
th, td { text-align: left; padding: 6px 8px; border-bottom: 1px solid var(--line); vertical-align: top; }
th { color: var(--fg-muted); font-weight: 600; }
.num { font-variant-numeric: tabular-nums; white-space: nowrap; }
.tag { display: inline-block; padding: 1px 6px; border-radius: 4px; font-size: 11px; font-weight: 600; }
.delta-moved { background: color-mix(in srgb, var(--warn) 18%, transparent); color: var(--warn); }
.delta-added { background: color-mix(in srgb, var(--diff-add) 18%, transparent); color: var(--diff-add); }
.delta-removed { background: color-mix(in srgb, var(--diff-del) 18%, transparent); color: var(--diff-del); }
.variants { margin-top: 10px; color: var(--fg-muted); font-size: 12px; }
.variants ul { margin: 6px 0 0; padding-left: 18px; }
"#;

#[cfg(test)]
mod tests {
    use super::{
        SPLIT_PR_GROUP_THRESHOLD, SPLIT_PR_WARNING_KO, SheetEnv, SheetMeta, Verdict, build_sheet,
        collect_violations, render_html,
    };
    use crate::gallery::coords::{
        KeyFilter, TreeDump, TreeItem, TreeNode, TreeViolation, diff_trees,
    };

    fn make_node(id: Option<&str>, source: Option<&str>, bounds: [f32; 4]) -> TreeNode {
        TreeNode {
            parent: None,
            kind: "Div".to_string(),
            id: id.map(str::to_string),
            source: source.map(str::to_string),
            bounds,
            clip: [0.0, 0.0, 640.0, 640.0],
            mask: None,
            border: [0.0; 4],
            padding: [0.0; 4],
            gap: None,
            flow: "InFlow".to_string(),
            scroll: None,
            interactive: false,
            text: None,
            colors: None,
        }
    }

    fn meta(requested_at: &str, hard_failures: usize) -> SheetMeta {
        SheetMeta {
            base_sha: "1111111111111111111111111111111111111111".to_string(),
            head_sha: "2222222222222222222222222222222222222222".to_string(),
            head_dirty: false,
            env: SheetEnv {
                macos_version: "27.2.1".to_string(),
                scale: 2.0,
                gpui_version: "0.2.2".to_string(),
            },
            rule_mode: "observe".to_string(),
            hard_failures,
            requested_at: requested_at.to_string(),
        }
    }

    #[test]
    fn sheet_digest_is_stable_across_requested_at_and_changes_on_coord_shift() {
        let base = TreeDump {
            items: vec![TreeItem {
                key: "settings.general/typical@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("settings-pane-root"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [16.0, 16.0, 600.0, 400.0],
                )],
                violations: Vec::new(),
            }],
        };
        let head_a = TreeDump {
            items: vec![TreeItem {
                key: "settings.general/typical@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("settings-pane-root"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [24.0, 16.0, 600.0, 400.0],
                )],
                violations: Vec::new(),
            }],
        };
        let head_b = TreeDump {
            items: vec![TreeItem {
                key: "settings.general/typical@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("settings-pane-root"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [25.0, 16.0, 600.0, 400.0],
                )],
                violations: Vec::new(),
            }],
        };

        let report_a = diff_trees(&base, &head_a, &KeyFilter::default());
        let doc1 = build_sheet(&report_a, Vec::new(), meta("2026-12-06T01:00:00Z", 0))
            .expect("build sheet");
        let doc2 = build_sheet(&report_a, Vec::new(), meta("2026-12-06T02:30:00Z", 0))
            .expect("build sheet");
        assert_eq!(doc1.verdict, Verdict::NeedsApproval);
        assert_eq!(doc1.sheet_digest, doc2.sheet_digest);

        let report_b = diff_trees(&base, &head_b, &KeyFilter::default());
        let doc3 = build_sheet(&report_b, Vec::new(), meta("2026-12-06T01:00:00Z", 0))
            .expect("build sheet");
        assert_ne!(doc1.sheet_digest, doc3.sheet_digest);
    }

    #[test]
    fn html_has_no_external_resources_and_shows_split_warning_over_40_groups() {
        let mut base_items = Vec::new();
        let mut head_items = Vec::new();
        for idx in 0..=SPLIT_PR_GROUP_THRESHOLD {
            let key = format!("screen.{idx}/state@900x640/dark");
            base_items.push(TreeItem {
                key: key.clone(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("card"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [10.0, 10.0, 100.0, 50.0],
                )],
                violations: Vec::new(),
            });
            head_items.push(TreeItem {
                key,
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("card"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [18.0, 10.0, 100.0, 50.0],
                )],
                violations: Vec::new(),
            });
        }
        let report = diff_trees(
            &TreeDump { items: base_items },
            &TreeDump { items: head_items },
            &KeyFilter::default(),
        );
        let doc =
            build_sheet(&report, Vec::new(), meta("2026-12-06T01:00:00Z", 0)).expect("build sheet");
        assert!(doc.summary.split_pr_warning);
        let html = render_html(&doc, &report.groups);
        assert!(html.contains(SPLIT_PR_WARNING_KO));
        assert!(html.contains("기준"));
        assert!(html.contains("현재"));
        assert!(html.contains("차이 겹침"));
        assert!(!html.contains("http://"));
        assert!(!html.contains("https://"));
    }

    #[test]
    fn observe_violations_do_not_fail_verdict_while_enforced_or_hard_failures_do() {
        let tree = TreeDump {
            items: vec![TreeItem {
                key: "project.header/long-branch@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("branch"),
                    Some("crates/desk-gpui/src/project_header_bar.rs:218:13"),
                    [10.0, 10.0, 120.0, 20.0],
                )],
                violations: vec![TreeViolation {
                    rule: "L03".to_string(),
                    node: 0,
                    over: 12.5,
                }],
            }],
        };
        let report = diff_trees(&tree, &tree, &KeyFilter::default());
        let observed = collect_violations(&tree, &KeyFilter::default(), "observe");
        let doc_obs =
            build_sheet(&report, observed, meta("2026-12-06T01:00:00Z", 0)).expect("build sheet");
        assert_eq!(doc_obs.verdict, Verdict::Pass);
        assert_eq!(doc_obs.summary.observed_violations, 1);
        assert_eq!(doc_obs.summary.enforced_violations, 0);

        let enforced = collect_violations(&tree, &KeyFilter::default(), "enforce");
        let doc_enf =
            build_sheet(&report, enforced, meta("2026-12-06T01:00:00Z", 0)).expect("build sheet");
        assert_eq!(doc_enf.verdict, Verdict::Fail);

        let doc_hard =
            build_sheet(&report, Vec::new(), meta("2026-12-06T01:00:00Z", 1)).expect("build sheet");
        assert_eq!(doc_hard.verdict, Verdict::Fail);
    }

    #[test]
    fn html_escapes_untrusted_text_and_ids() {
        let base = TreeDump {
            items: vec![TreeItem {
                key: "settings.general/typical@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("<script>alert(1)</script>"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [10.0, 10.0, 100.0, 40.0],
                )],
                violations: Vec::new(),
            }],
        };
        let head = TreeDump {
            items: vec![TreeItem {
                key: "settings.general/typical@900x640/dark".to_string(),
                frame: [0.0, 0.0, 640.0, 640.0],
                nodes: vec![make_node(
                    Some("<script>alert(1)</script>"),
                    Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                    [20.0, 10.0, 100.0, 40.0],
                )],
                violations: Vec::new(),
            }],
        };
        let report = diff_trees(&base, &head, &KeyFilter::default());
        let doc =
            build_sheet(&report, Vec::new(), meta("2026-12-06T01:00:00Z", 0)).expect("build sheet");
        let html = render_html(&doc, &report.groups);
        assert!(!html.contains("<script>alert(1)</script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    #[test]
    fn html_displays_non_representative_variant_larger_max_delta_px() {
        let base = TreeDump {
            items: vec![
                TreeItem {
                    key: "settings.general/typical@900x640/dark".to_string(),
                    frame: [0.0, 0.0, 640.0, 640.0],
                    nodes: vec![make_node(
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [10.0, 10.0, 100.0, 40.0],
                    )],
                    violations: Vec::new(),
                },
                TreeItem {
                    key: "settings.general/typical@1440x900/dark".to_string(),
                    frame: [0.0, 0.0, 1180.0, 900.0],
                    nodes: vec![make_node(
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [10.0, 10.0, 100.0, 40.0],
                    )],
                    violations: Vec::new(),
                },
            ],
        };
        let head = TreeDump {
            items: vec![
                TreeItem {
                    key: "settings.general/typical@900x640/dark".to_string(),
                    frame: [0.0, 0.0, 640.0, 640.0],
                    nodes: vec![make_node(
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [14.0, 10.0, 100.0, 40.0],
                    )],
                    violations: Vec::new(),
                },
                TreeItem {
                    key: "settings.general/typical@1440x900/dark".to_string(),
                    frame: [0.0, 0.0, 1180.0, 900.0],
                    nodes: vec![make_node(
                        Some("card"),
                        Some("crates/desk-gpui/src/settings_pane.rs:10:5"),
                        [38.0, 10.0, 100.0, 40.0],
                    )],
                    violations: Vec::new(),
                },
            ],
        };
        let report = diff_trees(&base, &head, &KeyFilter::default());
        let doc =
            build_sheet(&report, Vec::new(), meta("2026-12-06T01:00:00Z", 0)).expect("build sheet");
        let html = render_html(&doc, &report.groups);
        assert!(html.contains("조합 최대 이동 28.0px"));
        assert!(html.contains("최대 이동 28.0px"));
        assert!(html.contains("최대 이동 4.0px"));
    }
}
