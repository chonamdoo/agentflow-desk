use std::collections::BTreeSet;

const KIND_CHAT: u8 = 0;
const KIND_BOT: u8 = 1;
const KIND_AUTOMATION: u8 = 2;
const KIND_ROLE: u8 = 3;
const KIND_FACTORY: u8 = 4;

const KINDS: [u8; 5] = [
    KIND_CHAT,
    KIND_BOT,
    KIND_AUTOMATION,
    KIND_ROLE,
    KIND_FACTORY,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Decision {
    Allow,
    DenyBootHold,
    DenyScopePause,
    DenyProjectPause,
    DenyAutomationOff,
}

#[derive(Clone, Copy, Debug)]
struct Input {
    boot_hold: bool,
    scope_pause: bool,
    project_pause: bool,
    automation_on: bool,
    kind: u8,
}

#[derive(Clone, Copy, Debug, Default)]
struct Cfg {
    skip_boot_hold: bool,
    scope_pause_routine_only: bool,
    automation_skips_stop: bool,
    project_pause_skipped: bool,
    automation_off_ignored: bool,
    order_swapped: bool,
}

fn decide_stop(c: &Cfg, inp: &Input) -> Decision {
    if c.automation_skips_stop && inp.kind == KIND_AUTOMATION {
        return Decision::Allow;
    }
    if c.order_swapped && inp.boot_hold && inp.scope_pause {
        return Decision::DenyScopePause;
    }
    if inp.boot_hold && !c.skip_boot_hold {
        return Decision::DenyBootHold;
    }
    if inp.scope_pause && (!c.scope_pause_routine_only || inp.kind == KIND_BOT) {
        return Decision::DenyScopePause;
    }
    if inp.project_pause && !c.project_pause_skipped {
        return Decision::DenyProjectPause;
    }
    if inp.kind == KIND_AUTOMATION && !inp.automation_on && !c.automation_off_ignored {
        return Decision::DenyAutomationOff;
    }
    Decision::Allow
}

fn expected_stop(inp: &Input) -> Decision {
    if inp.boot_hold {
        Decision::DenyBootHold
    } else if inp.scope_pause {
        Decision::DenyScopePause
    } else if inp.project_pause {
        Decision::DenyProjectPause
    } else if inp.kind == KIND_AUTOMATION && !inp.automation_on {
        Decision::DenyAutomationOff
    } else {
        Decision::Allow
    }
}

fn evaluate_all(c: &Cfg) -> (usize, BTreeSet<&'static str>, BTreeSet<&'static str>) {
    let mut inputs = 0usize;
    let mut viols = BTreeSet::new();
    let mut goals = BTreeSet::new();

    for boot_hold in [false, true] {
        for scope_pause in [false, true] {
            for project_pause in [false, true] {
                for automation_on in [false, true] {
                    for kind in KINDS {
                        inputs += 1;
                        let inp = Input {
                            boot_hold,
                            scope_pause,
                            project_pause,
                            automation_on,
                            kind,
                        };
                        let got = decide_stop(c, &inp);
                        let want = expected_stop(&inp);
                        if got != want {
                            if want == Decision::DenyBootHold && got == Decision::DenyScopePause {
                                viols.insert("P_ORDER");
                            } else if want == Decision::DenyAutomationOff {
                                viols.insert("P_AUTO");
                            } else {
                                viols.insert("P1_POST");
                            }
                        }
                        if !boot_hold && !scope_pause && !project_pause && kind == KIND_CHAT {
                            if got == Decision::Allow {
                                goals.insert("normal_chat_allowed");
                            }
                        }
                        if boot_hold && got == Decision::DenyBootHold {
                            goals.insert("boot_hold_denies_all");
                        }
                        if !boot_hold && scope_pause && got == Decision::DenyScopePause {
                            goals.insert("scope_pause_denies");
                        }
                        if !boot_hold
                            && !scope_pause
                            && project_pause
                            && got == Decision::DenyProjectPause
                        {
                            goals.insert("project_pause_denies");
                        }
                        if !boot_hold
                            && !scope_pause
                            && !project_pause
                            && !automation_on
                            && kind == KIND_AUTOMATION
                            && got == Decision::DenyAutomationOff
                        {
                            goals.insert("automation_off_denies_only_automation");
                        }
                    }
                }
            }
        }
    }

    (inputs, viols, goals)
}

pub(super) fn check() -> bool {
    println!(
        "== #5237 E-Stop 폐기 후 독립 정지 결정표 (host_boot_hold·scope·project·automations) =="
    );
    let (base_inputs, base_viols, base_goals) = evaluate_all(&Cfg::default());
    let mut ok = base_viols.is_empty();
    println!(
        "설계(estop 제거 후 stop_decision)  입력 {base_inputs}  반례 {}",
        base_viols.len()
    );
    let expected_goals = [
        "normal_chat_allowed",
        "boot_hold_denies_all",
        "scope_pause_denies",
        "project_pause_denies",
        "automation_off_denies_only_automation",
    ];
    let mut reached = 0usize;
    for g in expected_goals {
        if base_goals.contains(g) {
            reached += 1;
            println!("  도달 {g}");
        } else {
            println!("  !! 미도달 {g}");
            ok = false;
        }
    }
    println!(
        "#5237 stop_decision 도달 가능성: {reached} / {}",
        expected_goals.len()
    );

    let muts: [(&str, Cfg, &str); 6] = [
        (
            "boot_hold 건너뜀",
            Cfg {
                skip_boot_hold: true,
                ..Cfg::default()
            },
            "P1_POST",
        ),
        (
            "scope_pause를 봇에만 적용",
            Cfg {
                scope_pause_routine_only: true,
                ..Cfg::default()
            },
            "P1_POST",
        ),
        (
            "자동화가 정지 판정을 건너뜀",
            Cfg {
                automation_skips_stop: true,
                ..Cfg::default()
            },
            "P1_POST",
        ),
        (
            "project_pause 건너뜀",
            Cfg {
                project_pause_skipped: true,
                ..Cfg::default()
            },
            "P1_POST",
        ),
        (
            "settings.automations.enabled=false 무시",
            Cfg {
                automation_off_ignored: true,
                ..Cfg::default()
            },
            "P_AUTO",
        ),
        (
            "boot_hold와 scope_pause 순서 뒤바뀜",
            Cfg {
                order_swapped: true,
                ..Cfg::default()
            },
            "P_ORDER",
        ),
    ];
    let mut detected = 0usize;
    for (name, cfg, expected) in muts {
        let (n, viols, _) = evaluate_all(&cfg);
        let list: Vec<&str> = viols.iter().copied().collect();
        println!("  변이 {name}  입력 {n}  반례: {}", list.join(","));
        if viols.contains(expected) {
            detected += 1;
        } else {
            println!("    !! 기대 성질 {expected} 미검출");
            ok = false;
        }
    }
    println!("#5237 stop_decision 변이 검출: {detected} / {}", muts.len());
    ok && detected == muts.len()
}
