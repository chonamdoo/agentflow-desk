use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
};

use super::registry::{DEFAULT_VIEWPORTS, Frame};
use super::rules::{RULES, Rule};
use super::runner::{TREE_UNAVAILABLE, UNAVAILABLE, render_view, run_in_hidden_window};
use super::tree;
use crate::theme::{ThemeMode, border, space};

const CRUSH_TEXT: &str = "프로젝트 제거";
const CLIP_TEXT: &str = "프로젝트 제거 확인";

pub struct Planted {
    pub rule: Rule,
    pub bad: fn() -> AnyElement,
    pub good: fn() -> AnyElement,
}

pub const PLANTED: &[Planted] = &[
    Planted {
        rule: Rule::WindowOverflow,
        bad: overflow_bad,
        good: overflow_good,
    },
    Planted {
        rule: Rule::TextCrush,
        bad: crush_bad,
        good: crush_good,
    },
    Planted {
        rule: Rule::TextClipped,
        bad: clipped_bad,
        good: clipped_good,
    },
    Planted {
        rule: Rule::SharedInset,
        bad: shared_inset_bad,
        good: shared_inset_good,
    },
];

fn overflow_bad() -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(
            div()
                .absolute()
                .top_0()
                .left_full()
                .w(px(space::S9U))
                .h(px(space::S6U)),
        )
        .into_any_element()
}

fn overflow_good() -> AnyElement {
    div()
        .relative()
        .size_full()
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(px(space::S9U))
                .h(px(space::S6U)),
        )
        .into_any_element()
}

fn crush_bad() -> AnyElement {
    div()
        .size_full()
        .child(div().w(px(space::S5U)).child(CRUSH_TEXT))
        .into_any_element()
}

fn crush_good() -> AnyElement {
    div()
        .size_full()
        .child(div().child(CRUSH_TEXT))
        .into_any_element()
}

fn clipped_bad() -> AnyElement {
    div()
        .size_full()
        .child(
            div()
                .w(px(space::S9U))
                .overflow_hidden()
                .flex()
                .whitespace_nowrap()
                .child(CLIP_TEXT),
        )
        .into_any_element()
}

fn clipped_good() -> AnyElement {
    div()
        .size_full()
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .flex()
                .whitespace_nowrap()
                .child(CLIP_TEXT),
        )
        .into_any_element()
}

fn shared_inset_bad() -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(space::S1U))
                .py(px(space::S2U))
                .border_b_1()
                .child("공유 여백 머리말")
                .child(
                    div()
                        .id("selftest-header-action")
                        .px(px(space::S2U))
                        .child("닫기"),
                ),
        )
        .child(div().w_full().border_b_1().h(px(border::HAIRLINE)))
        .child(
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::S3U))
                .child("공유 여백 본문 행"),
        )
        .child(
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::S3U))
                .child("공유 여백 하단 행"),
        )
        .into_any_element()
}

fn shared_inset_good() -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(px(space::S3_5U))
                .py(px(space::S2U))
                .border_b_1()
                .child("공유 여백 머리말")
                .child(
                    div()
                        .id("selftest-header-action")
                        .px(px(space::S2U))
                        .child("닫기"),
                ),
        )
        .child(div().w_full().border_b_1().h(px(border::HAIRLINE)))
        .child(div().w_full().border_1().h(px(space::S0_5U)))
        .child(
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::S3U))
                .child("공유 여백 본문 행"),
        )
        .child(
            div()
                .w_full()
                .px(px(space::S3_5U))
                .py(px(space::S3U))
                .child("공유 여백 하단 행"),
        )
        .into_any_element()
}

pub fn coverage_gaps(rules: &[Rule], planted: &[Planted]) -> Vec<String> {
    let mut gaps = Vec::new();
    for rule in rules {
        match planted.iter().filter(|case| case.rule == *rule).count() {
            1 => {}
            0 => gaps.push(format!(
                "{} {} has no planted fixture",
                rule.code(),
                rule.name()
            )),
            n => gaps.push(format!(
                "{} {} has {n} planted fixtures",
                rule.code(),
                rule.name()
            )),
        }
    }
    for case in planted {
        if !rules.contains(&case.rule) {
            gaps.push(format!(
                "{} {} is planted but not in the rule list",
                case.rule.code(),
                case.rule.name()
            ));
        }
    }
    gaps
}

pub fn run() -> i32 {
    if !tree::AVAILABLE {
        println!("gallery selftest: unavailable ({TREE_UNAVAILABLE})");
        return UNAVAILABLE;
    }
    run_in_hidden_window(DEFAULT_VIEWPORTS[0], evaluate_planted)
}

fn evaluate_planted(window: &mut Window, cx: &mut App) -> i32 {
    let viewport = DEFAULT_VIEWPORTS[0];
    let mut failures = coverage_gaps(RULES, PLANTED);
    let (mut detected, mut clean) = (0usize, 0usize);
    for case in PLANTED {
        let bad = render_view(
            Frame::Center,
            viewport,
            ThemeMode::Dark,
            &case.bad,
            window,
            cx,
        );
        let good = render_view(
            Frame::Center,
            viewport,
            ThemeMode::Dark,
            &case.good,
            window,
            cx,
        );
        let bad_found = bad.violations();
        let good_found = good.violations();
        let hits = bad_found.iter().filter(|v| v.rule == case.rule).count();
        let others = bad_found.len() - hits;
        let caught = !bad.nodes.is_empty() && hits > 0 && others == 0;
        let quiet = !good.nodes.is_empty() && good_found.is_empty();
        detected += usize::from(caught);
        clean += usize::from(quiet);
        println!(
            "selftest {} {} bad_nodes={} hits={hits} others={others} good_nodes={} good_violations={} {}",
            case.rule.code(),
            case.rule.name(),
            bad.nodes.len(),
            good.nodes.len(),
            good_found.len(),
            if caught && quiet { "PASS" } else { "FAIL" }
        );
        for violation in &bad_found {
            println!("  bad {}", violation.describe(&bad.nodes));
        }
        for violation in &good_found {
            println!("  good {}", violation.describe(&good.nodes));
        }
        if !caught {
            failures.push(format!(
                "{} {} bad fixture: hits={hits} others={others} nodes={}",
                case.rule.code(),
                case.rule.name(),
                bad.nodes.len()
            ));
        }
        if !quiet {
            failures.push(format!(
                "{} {} good fixture: violations={} nodes={}",
                case.rule.code(),
                case.rule.name(),
                good_found.len(),
                good.nodes.len()
            ));
        }
    }
    for failure in &failures {
        eprintln!("FAIL selftest {failure}");
    }
    println!(
        "gallery selftest: rules={} planted={} detected={detected} clean={clean} failed={}",
        RULES.len(),
        PLANTED.len(),
        failures.len()
    );
    i32::from(!failures.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{PLANTED, Planted, coverage_gaps};
    use crate::gallery::rules::{RULES, Rule};

    #[test]
    fn every_rule_has_exactly_one_planted_fixture() {
        assert_eq!(coverage_gaps(RULES, PLANTED), Vec::<String>::new());
    }

    #[test]
    fn a_rule_dropped_from_the_list_is_reported() {
        let rules = [Rule::WindowOverflow, Rule::TextCrush, Rule::TextClipped];
        assert_eq!(
            coverage_gaps(&rules, PLANTED),
            vec!["L09 shared-inset is planted but not in the rule list".to_string()]
        );
    }

    #[test]
    fn a_rule_without_a_fixture_is_reported() {
        let planted: Vec<Planted> = PLANTED
            .iter()
            .filter(|case| case.rule != Rule::TextCrush)
            .map(|case| Planted {
                rule: case.rule,
                bad: case.bad,
                good: case.good,
            })
            .collect();
        assert_eq!(
            coverage_gaps(RULES, &planted),
            vec!["L02 text-crush has no planted fixture".to_string()]
        );
    }
}
