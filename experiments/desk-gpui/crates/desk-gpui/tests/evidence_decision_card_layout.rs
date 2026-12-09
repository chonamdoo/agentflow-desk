#![forbid(unsafe_code)]

#[path = "../src/evidence_decision_card.rs"]
mod evidence_decision_card;
#[path = "../src/theme.rs"]
mod theme;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use desk_protocol::decision_evidence::{
    MAX_CLAIM_TEXT_CHARS, MAX_EVIDENCE_PATH_CHARS, MAX_EVIDENCE_URL_CHARS,
    MAX_RECOMMENDATION_REASON_CHARS,
};
use desk_protocol::{
    CardEvidence, GenUiOption, OptionClaims, RoomActionKind, RoomActionProposalOption,
    RoomCardEvidenceState as S, RoomOwnerCard,
};
use gpui::{
    AnyElement, App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement,
    ParentElement, Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point,
    px, size,
};
use serde::de::DeserializeOwned;

use crate::evidence_decision_card::*;
use crate::theme::{ThemeMode, ThemePalette, neutral_chip, space, type_scale};

const CRUSH_W: f32 = 28.0;
const CRUSH_H: f32 = 44.0;
const EPS: f32 = 0.5;
const KO_PAT: &str =
    "긴 한국어 근거 문장이 좁은 폭과 넓은 폭에서 찌그러짐 없이 배치되는지 점검합니다. ";

fn de<T: DeserializeOwned>(s: &str) -> T {
    serde_json::from_str(s).expect("json")
}

fn jstr(s: &str) -> String {
    serde_json::to_string(s).expect("json")
}

fn fill(pre: &str, pat: &str, suf: &str, total: usize) -> String {
    let n = total - pre.len() - suf.len();
    let mid: String = pat.chars().cycle().take(n).collect();
    format!("{pre}{mid}{suf}")
}

struct Checker<'a> {
    win: &'a mut Window,
    cx: &'a mut App,
    out: Vec<String>,
}

impl Checker<'_> {
    fn run(&mut self, tag: &str, w: f32, el: gpui::Div) -> (f32, usize) {
        let os = Rc::new(RefCell::new(None));
        let ks = Rc::new(RefCell::new(Vec::new()));
        let (oc, kc) = (Rc::clone(&os), Rc::clone(&ks));
        let mut root: AnyElement = div()
            .w(px(w))
            .on_children_prepainted(move |kids, _, _| *oc.borrow_mut() = kids.first().copied())
            .child(el.on_children_prepainted(move |k, _, _| *kc.borrow_mut() = k))
            .into_any_element();
        let avail = size(AvailableSpace::Definite(px(w)), AvailableSpace::MinContent);
        root.prepaint_as_root(point(px(0.0), px(0.0)), avail, self.win, self.cx);
        let o: Bounds<Pixels> = os.borrow().expect("bounds");
        let kids = ks.borrow().clone();
        let (ow, oh) = (f32::from(o.size.width), f32::from(o.size.height));
        let (ol, or) = (f32::from(o.left()), f32::from(o.right()));
        if ow <= 0.0 || oh <= 0.0 || ol < -EPS || or > w + EPS || (ow < CRUSH_W && oh > CRUSH_H) {
            self.out
                .push(format!("{tag}: box {ow:.1}x{oh:.1} r={or:.1}/{w:.1}"));
        }
        for (i, c) in kids.iter().enumerate() {
            let (cw, ch) = (f32::from(c.size.width), f32::from(c.size.height));
            let (cl, cr) = (f32::from(c.left()), f32::from(c.right()));
            if cl < ol - EPS || cr > or + EPS || (cw < CRUSH_W && ch > CRUSH_H) {
                self.out.push(format!(
                    "{tag}[{i}]: child {cw:.1}x{ch:.1} {cl:.1}..{cr:.1}"
                ));
            }
        }
        (oh, kids.len())
    }

    fn run_h(&mut self, tag: &str, w: f32, el: gpui::Div, want: f32) {
        let (h, _) = self.run(tag, w, el);
        if (h - want).abs() > 1.5 {
            self.out.push(format!("{tag}: h={h:.1} want={want:.1}"));
        }
    }

    fn run_k(&mut self, tag: &str, w: f32, el: gpui::Div, want: usize) {
        let (_, k) = self.run(tag, w, el);
        if k != want {
            self.out.push(format!("{tag}: children {k} != {want}"));
        }
    }
}

fn layout_checks(win: &mut Window, cx: &mut App) -> Vec<String> {
    let mut chk = Checker {
        win,
        cx,
        out: Vec::new(),
    };
    let ro: RoomActionProposalOption =
        de(r#"{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"시작"}"#);
    let card: RoomOwnerCard = de(
        r#"{"cardId":"c","kind":"action_proposal","roomId":"r","chainId":"ch","reason":"x","optionsJson":"[]","evidenceJson":null}"#,
    );
    let ctx = RoomDecisionEvidenceContext::from_card(
        &card,
        &[(RoomActionKind::StartCodingNewBranch, ro)],
    );
    let go: [GenUiOption; 1] = [de(r#"{"id":"a","title":"안 A"}"#)];
    let (ec, ee) = (OptionClaims::default(), CardEvidence::default());
    let er = GenUiDecisionEvidenceRef {
        evidence: &ee,
        block_claims: &ec,
    };
    if ctx.state != S::Legacy
        || !ctx.labels.is_empty()
        || !ctx.option_claims.is_empty()
        || ctx.recommended_option_id().is_some()
        || !ctx.split_option_ids().is_empty()
        || ctx.can_trigger_manual_triangulation()
        || build_genui_option_labels(&go).len() != 1
        || genui_choice_has_evidence(&go, er)
        || genui_form_has_evidence(er)
    {
        chk.out.push("empty context check failed".into());
    }

    let ko = |n| fill("", KO_PAT, "", n);
    let pbase = "experiments/desk-gpui/crates/desk-gpui/src/";
    let jp = jstr(&fill(
        pbase,
        "unbroken_seg_",
        ".rs",
        MAX_EVIDENCE_PATH_CHARS,
    ));
    let ju = jstr(&fill(
        "https://example.com/evidence/",
        "0123456789abcdef",
        "",
        MAX_EVIDENCE_URL_CHARS,
    ));
    let labels = HashMap::from([("opt-1".to_string(), ko(64))]);
    let cmd_out = (1..=9)
        .map(|i| format!("l{i}: {}", "abcdef".repeat(8)))
        .collect::<Vec<_>>()
        .join("\n");
    let (t, n90, n80) = (
        jstr(&ko(MAX_CLAIM_TEXT_CHARS)),
        jstr(&ko(90)),
        jstr(&ko(80)),
    );
    let (jcmd, jout) = (
        jstr(&format!("cargo test {}", "seg_".repeat(12))),
        jstr(&cmd_out),
    );
    let rr = jstr(&ko(MAX_RECOMMENDATION_REASON_CHARS));
    let claims: OptionClaims = de(&format!(
        r#"{{"impact":[{{"text":{t},"evidence":[{{"kind":"file_line","path":{jp},"line":12,"lineEnd":88,"note":{n90}}}]}}],"pros":[{{"text":{t},"evidence":[{{"kind":"command_output","command":{jcmd},"output":{jout}}},{{"kind":"measured_value","metric":"metric_long_token","value":"16 KiB"}}]}}],"cons":[{{"text":{t},"evidence":[{{"kind":"link","url":{ju},"title":{n80}}}]}}]}}"#
    ));
    let quote80 = jstr(&ko(80));
    let quote_claims: OptionClaims = de(&format!(
        r#"{{"impact":[{{"text":{t},"evidence":[{{"kind":"conversation_ref","messageId":"m1","quote":{quote80},"note":{n90}}}]}}]}}"#
    ));
    let ev: CardEvidence = de(&format!(
        r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"unverified":[{{"text":{t},"optionId":"opt-1","field":"impact","origin":"agent"}},{{"text":"형식 오류","optionId":"opt-1","field":"pros","origin":"host","code":"invalid_evidence"}},{{"text":"없는 옵션","field":"recommendation","origin":"host","code":"option_mismatch"}}],"unverifiedOverflow":5}}"#
    ));
    let spaceless_labels = HashMap::from([(
        "opt-1".to_string(),
        "공백없는아주긴한국어옵션이름이좁은화면칩폭을넘지않고안전하게줄여지는지점검".to_string(),
    )]);
    let want_m = type_scale::LH_XS2 + 2.0 * space::S1U + 2.0;
    let want_b = type_scale::LH_XS2 + 2.0 * space::S0_5U + 2.0;

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let p = ThemePalette::for_mode(theme);
        let hdr = |s, e| render_room_evidence_header(s, e, &labels, p);
        if hdr(S::Legacy, &ee).is_some() {
            chk.out.push(format!("{theme:?}: Legacy must return None"));
        }
        let u_cjk = render_unverified_section_with_heading(
            &ev,
            &spaceless_labels,
            p,
            UNVERIFIED_HEADING_KO,
            0,
        )
        .expect("u_cjk");
        chk.run_k(&format!("{theme:?}@360/unv-spaceless-cjk"), 360.0, u_cjk, 5);
        let chip = format_unverified_row(&ev.unverified[0], &spaceless_labels)
            .and_then(|r| r.source_chip)
            .expect("chip");
        chk.run(
            &format!("{theme:?}@323/unv-chip-spaceless-cjk"),
            323.0,
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .child(neutral_chip(p, chip)),
        );
        let vote_chip =
            format_triangulation_source_label("provider:very_long_provider_slug_name_0123456789");
        chk.run(
            &format!("{theme:?}@283/tri-source-chip-spaceless-cjk"),
            283.0,
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .child(neutral_chip(p, vote_chip)),
        );
        let long_ref_a = jstr(&format!(
            "file:{}:10-20",
            fill(pbase, "unbroken_seg_", ".rs", MAX_EVIDENCE_PATH_CHARS)
        ));
        let long_ref_b = jstr(&format!(
            "file:{}:99 (line_out_of_range)",
            fill(pbase, "other_long_seg_", ".rs", MAX_EVIDENCE_PATH_CHARS)
        ));
        let tri_labels =
            HashMap::from([("opt-1".to_string(), ko(48)), ("opt-2".to_string(), ko(44))]);
        let tri_agree: CardEvidence = de(&format!(
            r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"triangulation":{{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[{{"source":"proposer","optionId":"opt-1","reason":{t},"evidenceRefs":[{long_ref_a}]}},{{"source":"provider:codex","optionId":"opt-1","reason":{t},"evidenceRefs":[{long_ref_a}]}}],"evidenceCheck":{{"verified":[{long_ref_a}],"failed":[]}}}}}}"#
        ));
        let tri_split: CardEvidence = de(&format!(
            r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"triangulation":{{"mode":"manual","independence":"same_provider","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","reason":{t},"evidenceRefs":[{long_ref_a}]}},{{"source":"provider:very_long_provider_slug_name_0123456789","optionId":"opt-2","reason":{t},"evidenceRefs":[{long_ref_b}]}}],"evidenceCheck":{{"verified":[{long_ref_a}],"failed":[{long_ref_b}]}}}}}}"#
        ));
        let tri_abstain: CardEvidence = de(&format!(
            r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"triangulation":{{"mode":"auto","independence":"same_provider","outcome":"abstain","votes":[{{"source":"proposer","optionId":"opt-1","reason":{t},"evidenceRefs":[{long_ref_a}]}}]}}}}"#
        ));
        let tri_off: CardEvidence = de(&format!(
            r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"triangulation":{{"mode":"off","independence":"cross_provider","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","reason":{t}}}]}}}}"#
        ));
        if render_triangulation_section(&tri_off, &tri_labels, p).is_some()
            || !valid_split_option_ids(&tri_off, &tri_labels).is_empty()
            || valid_split_option_ids(&tri_split, &tri_labels).len() != 2
            || can_trigger_manual_triangulation(&tri_off, &tri_labels)
            || !can_trigger_manual_triangulation(&tri_abstain, &tri_labels)
        {
            chk.out
                .push(format!("{theme:?}: triangulation guard check failed"));
        }
        for w in [323.0_f32, 360.0, 600.0, 900.0] {
            let tag = format!("{theme:?}@{w:.0}");
            let ta = render_triangulation_section(&tri_agree, &tri_labels, p).expect("ta");
            chk.run(&format!("{tag}/tri-agree"), w, ta);
            let ts = render_triangulation_section(&tri_split, &tri_labels, p).expect("ts");
            chk.run(&format!("{tag}/tri-split"), w, ts);
            let tb = render_triangulation_section(&tri_abstain, &tri_labels, p).expect("tb");
            chk.run(&format!("{tag}/tri-abstain"), w, tb);
            let badges = render_option_decision_badges(true, true, p);
            chk.run(&format!("{tag}/tri-badges"), w, badges);
            let act_idle = render_triangulation_action_row(
                ("tri-act-idle", w as usize),
                true,
                false,
                p,
                Some(std::sync::Arc::new(|| {})),
            );
            chk.run(&format!("{tag}/tri-act-idle"), w, act_idle);
            let act_busy =
                render_triangulation_action_row(("tri-act-busy", w as usize), true, true, p, None);
            chk.run(&format!("{tag}/tri-act-busy"), w, act_busy);
        }
        for w in [360.0_f32, 600.0, 900.0] {
            let tag = format!("{theme:?}@{w:.0}");
            let m = hdr(S::MissingEvidence, &ee).expect("m");
            chk.run_h(&format!("{tag}/missing"), w, m, want_m);
            chk.run_h(
                &format!("{tag}/badge"),
                w,
                render_recommendation_badge(p),
                want_b,
            );
            chk.run(&format!("{tag}/hdr"), w, hdr(S::Present, &ev).expect("h"));
            let g = render_genui_evidence_header(
                &ev,
                true,
                EvidenceNotice::new(BlockProvenance::HostStored),
                &labels,
                p,
            )
            .expect("g");
            chk.run(&format!("{tag}/ghdr"), w, g);
            for (prov, other) in [
                (BlockProvenance::HostStored, BlockProvenance::ClientParsed),
                (BlockProvenance::ClientParsed, BlockProvenance::HostStored),
            ] {
                let probe: GenUiLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
                let probed = render_genui_evidence_header(
                    &ev,
                    true,
                    EvidenceNotice::probed(prov, Some(Arc::clone(&probe)), "blk-n"),
                    &labels,
                    p,
                )
                .expect("probed");
                chk.run(
                    &format!("{tag}/notice-{prov:?}"),
                    w,
                    div().w_full().child(probed),
                );
                let map = probe.lock().expect("probe");
                let own = map.get(&evidence_notice_probe_key("blk-n", prov));
                if !own.is_some_and(|b| {
                    f32::from(b.size.width) > 0.0 && f32::from(b.size.height) > 0.0
                }) || map.contains_key(&evidence_notice_probe_key("blk-n", other))
                {
                    chk.out.push(format!(
                        "{tag}/notice-{prov:?}: probe keys {:?}",
                        map.keys()
                    ));
                }
            }
            for (note, extra) in [
                (None, 0.0),
                (Some("소유자 제약"), type_scale::LH_XS2 + space::S0_5U),
            ] {
                let item: desk_protocol::EvidenceItem = de(&format!(
                    r#"{{"kind":"conversation_ref","quote":{quote80},"note":{}}}"#,
                    note.map_or("null".to_string(), jstr)
                ));
                let chip = format_evidence_item(&item).expect("quote chip");
                let (h, _) = chk.run(
                    &format!("{tag}/quote-chip"),
                    w,
                    render_recommendation_chip_views(&[chip], p).expect("chips"),
                );
                let max_h = 2.0 * type_scale::LH_XS2 + extra + 2.0 * space::S1U + 2.0 + 1.5;
                if h > max_h {
                    chk.out
                        .push(format!("{tag}/quote-chip: h={h:.1} > {max_h:.1}"));
                }
            }
            let qc = render_option_claims_section(&quote_claims, p).expect("qc");
            chk.run_k(&format!("{tag}/quote-claims"), w, qc, 1);
            let c = render_option_claims_section(&claims, p).expect("c");
            chk.run_k(&format!("{tag}/claims"), w, c, 3);
            let u =
                render_unverified_section_with_heading(&ev, &labels, p, UNVERIFIED_HEADING_KO, 0)
                    .expect("u");
            chk.run_k(&format!("{tag}/unv"), w, u, 5);
        }
    }
    chk.out
}

struct ProbeRoot(Rc<RefCell<bool>>);

impl Render for ProbeRoot {
    fn render(&mut self, _win: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ran = Rc::clone(&self.0);
        canvas(
            move |_, win, cx| {
                if ran.replace(true) {
                    return;
                }
                let exit_code = match catch_unwind(AssertUnwindSafe(|| layout_checks(win, cx))) {
                    Ok(f) if f.is_empty() => {
                        println!(
                            "evidence_decision_card_layout: PASS (Dark+Light x 360/600/900px)"
                        );
                        0
                    }
                    Ok(f) => {
                        f.iter().for_each(|m| eprintln!("FAIL {m}"));
                        1
                    }
                    Err(_) => {
                        eprintln!("FAIL panic in evidence_decision_card_layout");
                        1
                    }
                };
                std::process::exit(exit_code);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let bounds = Bounds::new(
            point(px(-20000.0), px(-20000.0)),
            size(px(1200.0), px(900.0)),
        );
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            show: false,
            focus: false,
            ..Default::default()
        };
        if let Err(err) = cx.open_window(opts, |_, cx| {
            cx.new(|_| ProbeRoot(Rc::new(RefCell::new(false))))
        }) {
            eprintln!("evidence_decision_card_layout: window open failed: {err}");
            std::process::exit(1);
        }
    });
}
