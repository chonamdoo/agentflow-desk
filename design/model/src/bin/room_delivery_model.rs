#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receipt {
    Reserved,
    Unknown,
    Accepted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Terminal {
    Active,
    LegacyEvent,
    Completed,
    Halted,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    receipt: Receipt,
    origin_present: bool,
    executed: bool,
    handed_off: bool,
    terminal: Terminal,
    order: [usize; 4],
    length: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    AcceptCompletes,
    RecreateOrigin,
    RetryUnknown,
    HandoffReplies,
    TrustSender,
    CrossRoom,
    CrossGeneration,
    MissingExecution,
    InferByOrder,
    RecipientOnly,
    CountDuplicates,
    ReuseAcrossPairs,
    RequireKnownReceipt,
    DropReservedReply,
    LegacyCompletes,
    IgnoreTerminal,
    DropOnRestart,
}

#[derive(Debug, Default)]
struct State {
    replies: [Option<usize>; 4],
    received: usize,
    complete: bool,
    retries: usize,
}

#[derive(Clone, Copy)]
struct Reply {
    key: usize,
    id: usize,
    current_room: bool,
    current_generation: bool,
    confirmed_sender: bool,
}

fn record(state: &mut State, case: Case, reply: Reply, fault: Fault) {
    if (reply.key < 2
        && ((case.receipt == Receipt::Unknown && fault == Fault::RequireKnownReceipt)
            || (case.receipt == Receipt::Reserved && fault == Fault::DropReservedReply)
            || (!case.executed && fault != Fault::MissingExecution)
            || (!case.origin_present && fault != Fault::RecreateOrigin)))
        || (!reply.confirmed_sender && fault != Fault::TrustSender)
        || (!reply.current_room && fault != Fault::CrossRoom)
        || (!reply.current_generation && fault != Fault::CrossGeneration)
    {
        return;
    }
    let key = match fault {
        Fault::InferByOrder => state.received % 4,
        Fault::RecipientOnly => reply.key % 2,
        _ => reply.key,
    };
    if fault != Fault::ReuseAcrossPairs
        && state
            .replies
            .iter()
            .enumerate()
            .any(|(k, id)| k != key && *id == Some(reply.id))
    {
        return;
    }
    if state.replies[key].is_none() || fault == Fault::CountDuplicates {
        state.replies[key] = Some(reply.id);
        state.received += 1;
    }
}

fn observe(case: Case, fault: Fault) -> State {
    let mut state = State::default();
    if case.receipt == Receipt::Unknown && fault == Fault::RetryUnknown {
        state.retries += 1;
    }
    let authentic = Reply {
        key: 0,
        id: 100,
        current_room: true,
        current_generation: true,
        confirmed_sender: true,
    };
    for invalid in [
        Reply {
            confirmed_sender: false,
            ..authentic
        },
        Reply {
            current_room: false,
            ..authentic
        },
        Reply {
            current_generation: false,
            ..authentic
        },
    ] {
        record(&mut state, case, invalid, fault);
    }
    if case.handed_off && fault == Fault::HandoffReplies {
        record(&mut state, case, authentic, fault);
    }
    for (i, key) in case.order[..case.length].iter().copied().enumerate() {
        let reply = Reply {
            key,
            id: i + 1,
            ..authentic
        };
        record(&mut state, case, reply, fault);
        if state.replies[key] == Some(reply.id) {
            record(
                &mut state,
                case,
                Reply {
                    key: key ^ 1,
                    ..reply
                },
                fault,
            );
        }
        if i == 0 && fault == Fault::DropOnRestart {
            state.replies.fill(None);
            state.received = 0;
        } else {
            record(&mut state, case, reply, fault);
        }
    }
    state.complete = match fault {
        Fault::AcceptCompletes => case.receipt == Receipt::Accepted,
        Fault::LegacyCompletes if case.terminal == Terminal::LegacyEvent => true,
        Fault::IgnoreTerminal => state.received == 4,
        _ => case.terminal == Terminal::Completed && state.received == 4,
    };
    state
}

fn violation(case: Case, state: &State) -> Option<&'static str> {
    if state.retries > 0 {
        return Some("unknown");
    }
    let expected: [Option<usize>; 4] = std::array::from_fn(|key| {
        if key / 2 == 0 && (!case.executed || !case.origin_present) {
            return None;
        }
        case.order[..case.length]
            .iter()
            .position(|k| *k == key)
            .map(|i| i + 1)
    });
    if state.replies != expected || state.received != expected.iter().flatten().count() {
        return Some("pair");
    }
    if state.complete
        != (case.terminal == Terminal::Completed && expected.iter().all(Option::is_some))
    {
        return Some("completion");
    }
    None
}

fn cases(mut test: impl FnMut(Case)) {
    for receipt in [Receipt::Reserved, Receipt::Unknown, Receipt::Accepted] {
        for flags in 0..8 {
            for terminal in [
                Terminal::Active,
                Terminal::LegacyEvent,
                Terminal::Completed,
                Terminal::Halted,
            ] {
                for length in 0..=4 {
                    for order in 0..4usize.pow(length) {
                        test(Case {
                            receipt,
                            origin_present: flags & 1 != 0,
                            executed: flags & 2 != 0,
                            handed_off: flags & 4 != 0,
                            terminal,
                            order: std::array::from_fn(|i| (order >> (i * 2)) & 3),
                            length: length as usize,
                        });
                    }
                }
            }
        }
    }
}

fn main() {
    let trace = std::env::args().any(|arg| arg == "--trace");
    let reversed = Case {
        receipt: Receipt::Accepted,
        origin_present: true,
        executed: true,
        handed_off: false,
        terminal: Terminal::Completed,
        order: [2, 0, 0, 0],
        length: 2,
    };
    let state = observe(reversed, Fault::None);
    assert_eq!(state.replies, [Some(2), None, Some(1), None]);
    assert!(!state.complete);
    println!(
        "Q2-A → Q1-A  답장 {}/4  완료 {}",
        state.received, state.complete
    );
    let mut count = 0;
    cases(|case| {
        let result = observe(case, Fault::None);
        assert_eq!(violation(case, &result), None, "{case:?} {result:?}");
        count += 1;
    });
    println!("원문과 수신자별 답장 #1744  경로 {count}  반례 0");
    let mutations = [
        (Fault::AcceptCompletes, "completion"),
        (Fault::RecreateOrigin, "pair"),
        (Fault::RetryUnknown, "unknown"),
        (Fault::HandoffReplies, "pair"),
        (Fault::TrustSender, "pair"),
        (Fault::CrossRoom, "pair"),
        (Fault::CrossGeneration, "pair"),
        (Fault::MissingExecution, "pair"),
        (Fault::InferByOrder, "pair"),
        (Fault::RecipientOnly, "pair"),
        (Fault::CountDuplicates, "pair"),
        (Fault::ReuseAcrossPairs, "pair"),
        (Fault::RequireKnownReceipt, "pair"),
        (Fault::DropReservedReply, "pair"),
        (Fault::LegacyCompletes, "completion"),
        (Fault::IgnoreTerminal, "completion"),
        (Fault::DropOnRestart, "pair"),
    ];
    for (fault, expected) in mutations {
        let mut witness = None;
        cases(|case| {
            if witness.is_none() {
                let result = observe(case, fault);
                if violation(case, &result) == Some(expected) {
                    witness = Some((case, result));
                }
            }
        });
        let (case, result) = witness.expect("mutation survived");
        println!("  {fault:?} -> {expected}");
        if trace {
            println!("    {case:?} -> {result:?}");
        }
    }
    println!("변이 검출: {} / {}", mutations.len(), mutations.len());
}
