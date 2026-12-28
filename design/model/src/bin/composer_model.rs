use std::cell::Cell;
use std::collections::BTreeSet;
use std::process::ExitCode;

use af_design_model::{ExploreResult, Outcome, Step, StepKind, explore, found, trace};

const MIB: u64 = 1_048_576;
const MAX_ATTS: usize = 4;
const MAX_SINGLE: u64 = 8 * MIB;
const MAX_TOTAL: u64 = 12 * MIB;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Img,
    File,
    Conv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Txt {
    Plain,
    Newline,
    FakeMarker,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Att {
    id: u8,
    kind: Kind,
    size_mib: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    Text(Txt),
    Chip(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mut {
    None,
    IncludeNonImageInNumber,
    NumberAfterPathFilter,
    NumberAfterConvert,
    RemoveArrayOnly,
    ReuseId,
    DoubleInsertChip,
    AutoLinkTypedMarker,
    AllowFifthAttachment,
    SkipTotalSizeLimit,
    InsertByCompletionOrder,
    UndoTextOnly,
    ApplyCancelledTicket,
    MergeLateFailedDraft,
    TrimEmptyCheck,
    ShiftIncludedOnly,
    DropImeGuard,
    DropOwnerGuard,
    AllowKeyRepeat,
    DropLevelFilter,
    IgnoreResponseGeneration,
    SwapOsLabels,
    BlockCompletionAndExpiry,
    InfiniteReconcileLoop,
    KeepDragLineOnLeave,
    StaleTimeoutLocksNewTarget,
    SkipReplaceBoundaryShift,
    RestoreWrongOwnerDraft,
    SkipRestoreDiverged,
    IgnoreGenerationSameTarget,
}

fn is_numbered_kind(kind: Kind, m: Mut) -> bool {
    match kind {
        Kind::Img => true,
        Kind::File => m == Mut::IncludeNonImageInNumber,
        Kind::Conv => m == Mut::NumberAfterConvert,
    }
}

fn compute_ranks(atts: &[Att], path_filtered: bool, m: Mut) -> Vec<(u8, u32)> {
    let mut r = 0u32;
    atts.iter()
        .enumerate()
        .filter(|(idx, _)| !(m == Mut::NumberAfterPathFilter && path_filtered && *idx == 0))
        .filter(|(_, a)| is_numbered_kind(a.kind, m))
        .map(|(_, a)| {
            r += 1;
            (a.id, r)
        })
        .collect()
}

fn ranks_true(atts: &[Att]) -> Vec<(u8, u32)> {
    compute_ranks(atts, false, Mut::None)
}

fn chip_count(parts: &[Part]) -> usize {
    parts.iter().filter(|p| matches!(p, Part::Chip(_))).count()
}

fn check_a1_a5(
    atts: &[Att],
    parts: &[Part],
    assigned_ranks: &[(u8, u32)],
    sel: (u8, u8),
) -> Option<&'static str> {
    if atts.len() > MAX_ATTS {
        return Some("A1 attachment count exceeded 4");
    }
    let mut ids = BTreeSet::new();
    let mut total = 0u8;
    for a in atts {
        if a.size_mib == 0 || a.size_mib > 8 {
            return Some("A1 single attachment size invalid");
        }
        total = total.saturating_add(a.size_mib);
        if !ids.insert(a.id) {
            return Some("A1 duplicate attachment id");
        }
    }
    if total > 12 {
        return Some("A1 total attachment size exceeded 12 MiB");
    }
    let expected_numbered: Vec<u8> = atts
        .iter()
        .filter(|a| a.kind == Kind::Img)
        .map(|a| a.id)
        .collect();
    let expected_set: BTreeSet<u8> = expected_numbered.iter().copied().collect();
    for a in atts {
        let count = parts
            .iter()
            .filter(|p| matches!(p, Part::Chip(id) if *id == a.id))
            .count();
        let want = usize::from(expected_set.contains(&a.id));
        if count != want {
            return Some("A2 chip/attachment bijection broken");
        }
    }
    for p in parts {
        if let Part::Chip(id) = p
            && !expected_set.contains(id)
        {
            return Some("A2 dangling chip references unknown or non-numbered id");
        }
    }
    let truth = ranks_true(atts);
    if assigned_ranks != truth.as_slice() {
        return Some("A3 numbering does not match verified original-order images");
    }
    let expected_nums: Vec<u32> = (1..=truth.len() as u32).collect();
    let actual_nums: Vec<u32> = assigned_ranks.iter().map(|(_, n)| *n).collect();
    if actual_nums != expected_nums {
        return Some("A3 number set is not contiguous 1..=N");
    }
    if sel.0 as usize > parts.len() || sel.1 as usize > parts.len() {
        return Some("A4 selection out of bounds");
    }
    None
}

fn check_fake_marker_post(
    prev_atts: &[Att],
    prev_parts: &[Part],
    next_atts: &[Att],
    next_parts: &[Part],
) -> Option<&'static str> {
    if next_atts != prev_atts {
        return Some("A5 user-typed marker altered attachments");
    }
    if chip_count(next_parts) != chip_count(prev_parts) {
        return Some("A5 user-typed marker auto-linked to attachment");
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CoreState {
    atts: Vec<Att>,
    parts: Vec<Part>,
    assigned_ranks: Vec<(u8, u32)>,
    sel: (u8, u8),
    drag: Option<u8>,
    drag_must_clear: bool,
    path_filtered: bool,
    next_id: u8,
}

fn canonicalize_core(mut s: CoreState) -> CoreState {
    let mut map: Vec<(u8, u8)> = Vec::new();
    let mut nxt = 1u8;
    for a in &mut s.atts {
        if let Some((_, mapped)) = map.iter().find(|(old, _)| *old == a.id) {
            a.id = *mapped;
        } else {
            map.push((a.id, nxt));
            a.id = nxt;
            nxt += 1;
        }
    }
    for p in &mut s.parts {
        if let Part::Chip(id) = p
            && let Some((_, mapped)) = map.iter().find(|(old, _)| *old == *id)
        {
            *id = *mapped;
        }
    }
    for (id, _) in &mut s.assigned_ranks {
        if let Some((_, mapped)) = map.iter().find(|(old, _)| *old == *id) {
            *id = *mapped;
        }
    }
    s.next_id = nxt;
    s
}

#[derive(Default)]
struct Reach {
    mid_deleted: Cell<usize>,
    fourth_added: Cell<usize>,
    fifth_rejected: Cell<usize>,
    mac_fired: Cell<usize>,
    win_fired: Cell<usize>,
    recovery: Cell<usize>,
    non_collapsed_sel: Cell<usize>,
    replace_shifted_pending: Cell<usize>,
    replace_text_replaced: Cell<usize>,
    persist_restored: Cell<usize>,
    persist_cross_owner_blocked: Cell<usize>,
    restore_diverged_send: Cell<usize>,
    same_target_stale_gen: Cell<usize>,
}

struct CoreCfg<'a> {
    m: Mut,
    reach: Option<&'a Reach>,
}

fn core_outcome(next: CoreState) -> Outcome<CoreState> {
    match check_a1_a5(&next.atts, &next.parts, &next.assigned_ranks, next.sel) {
        Some(v) => Outcome::Viol(v),
        None => Outcome::State(canonicalize_core(next)),
    }
}

fn core_steps(s: &CoreState, cfg: &CoreCfg<'_>) -> Vec<Step<CoreState>> {
    let m = cfg.m;
    let mut out = Vec::new();

    if s.drag_must_clear {
        let mut next = s.clone();
        if m != Mut::KeepDragLineOnLeave {
            next.drag = None;
            next.drag_must_clear = false;
        }
        out.push(Step {
            label: "clear_drag".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(next),
        });
        return out;
    }

    if s.drag.is_none() && !s.parts.is_empty() {
        let mut next = s.clone();
        next.drag = Some(0);
        out.push(Step {
            label: "hover_0".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    } else if s.drag.is_some() {
        let mut next = s.clone();
        next.drag_must_clear = true;
        out.push(Step {
            label: "leave_drag".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    }

    if !s.parts.is_empty() && s.sel.0 == s.sel.1 {
        let mut next = s.clone();
        next.sel = (0, next.parts.len() as u8);
        if next.sel.0 != next.sel.1
            && let Some(r) = cfg.reach
        {
            r.non_collapsed_sel.set(r.non_collapsed_sel.get() + 1);
        }
        out.push(Step {
            label: "select_all".to_string(),
            kind: StepKind::Env,
            target: core_outcome(next),
        });
    }

    let text_count = s
        .parts
        .iter()
        .filter(|p| matches!(p, Part::Text(_)))
        .count();
    if text_count < 2 {
        for txt in [Txt::Plain, Txt::Newline, Txt::FakeMarker] {
            let mut next = s.clone();
            let lo = (next.sel.0.min(next.sel.1) as usize).min(next.parts.len());
            let hi = (next.sel.0.max(next.sel.1) as usize).min(next.parts.len());
            if lo < hi {
                let removed: Vec<Part> = next.parts.drain(lo..hi).collect();
                let removed_ids: BTreeSet<u8> = removed
                    .into_iter()
                    .filter_map(|p| match p {
                        Part::Chip(id) => Some(id),
                        Part::Text(_) => None,
                    })
                    .collect();
                if !removed_ids.is_empty() {
                    next.atts.retain(|a| !removed_ids.contains(&a.id));
                    next.assigned_ranks = compute_ranks(&next.atts, next.path_filtered, m);
                }
            }
            next.parts.insert(lo, Part::Text(txt));
            if txt == Txt::FakeMarker && m == Mut::AutoLinkTypedMarker {
                if let Some(first_img) = next.atts.iter().find(|a| a.kind == Kind::Img) {
                    let id = first_img.id;
                    next.parts.push(Part::Chip(id));
                }
            }
            next.sel = ((lo + 1) as u8, (lo + 1) as u8);
            let target = if txt == Txt::FakeMarker && lo == hi {
                if let Some(v) = check_fake_marker_post(&s.atts, &s.parts, &next.atts, &next.parts)
                {
                    Outcome::Viol(v)
                } else {
                    core_outcome(next)
                }
            } else {
                core_outcome(next)
            };
            out.push(Step {
                label: format!("type_{txt:?}"),
                kind: StepKind::Env,
                target,
            });
        }
    }

    let cap = if m == Mut::AllowFifthAttachment {
        MAX_ATTS + 1
    } else {
        MAX_ATTS
    };
    if s.atts.len() <= MAX_ATTS {
        for kind in [Kind::Img, Kind::File, Kind::Conv] {
            if s.atts.len() >= cap {
                if s.atts.len() == MAX_ATTS
                    && let Some(r) = cfg.reach
                {
                    r.fifth_rejected.set(r.fifth_rejected.get() + 1);
                }
                continue;
            }
            let mut next = s.clone();
            let id = if m == Mut::ReuseId && !next.atts.is_empty() {
                next.atts[0].id
            } else {
                let v = next.next_id;
                next.next_id = next.next_id.saturating_add(1);
                v
            };
            next.atts.push(Att {
                id,
                kind,
                size_mib: 1,
            });
            if next.atts.len() == MAX_ATTS
                && let Some(r) = cfg.reach
            {
                r.fourth_added.set(r.fourth_added.get() + 1);
            }
            if kind == Kind::Img {
                let ins = (s.sel.1 as usize).min(next.parts.len());
                next.parts.insert(ins, Part::Chip(id));
                if m == Mut::DoubleInsertChip {
                    next.parts.insert(ins + 1, Part::Chip(id));
                }
                next.sel = ((ins + 1) as u8, (ins + 1) as u8);
            }
            next.assigned_ranks = compute_ranks(&next.atts, next.path_filtered, m);
            out.push(Step {
                label: format!("insert_{kind:?}"),
                kind: StepKind::Env,
                target: core_outcome(next),
            });
        }
    }

    if !s.atts.is_empty() && !s.path_filtered {
        let mut next = s.clone();
        next.path_filtered = true;
        next.assigned_ranks = compute_ranks(&next.atts, next.path_filtered, m);
        out.push(Step {
            label: "mark_path_filtered".to_string(),
            kind: StepKind::Env,
            target: core_outcome(next),
        });
    }

    for idx in 0..s.atts.len() {
        let img_count = s.atts.iter().filter(|a| a.kind == Kind::Img).count();
        if img_count >= 3
            && idx > 0
            && idx + 1 < s.atts.len()
            && s.atts[idx].kind == Kind::Img
            && let Some(r) = cfg.reach
        {
            r.mid_deleted.set(r.mid_deleted.get() + 1);
        }
        let mut next = s.clone();
        let removed = next.atts.remove(idx);
        if m != Mut::RemoveArrayOnly {
            let mut removed_before_0 = 0usize;
            let mut removed_before_1 = 0usize;
            let mut kept = Vec::with_capacity(next.parts.len());
            for (pos, p) in next.parts.into_iter().enumerate() {
                if matches!(p, Part::Chip(id) if id == removed.id) {
                    if pos < next.sel.0 as usize {
                        removed_before_0 += 1;
                    }
                    if pos < next.sel.1 as usize {
                        removed_before_1 += 1;
                    }
                } else {
                    kept.push(p);
                }
            }
            next.parts = kept;
            next.sel = (
                next.sel.0.saturating_sub(removed_before_0 as u8),
                next.sel.1.saturating_sub(removed_before_1 as u8),
            );
        }
        next.assigned_ranks = compute_ranks(&next.atts, next.path_filtered, m);
        out.push(Step {
            label: format!("remove_{idx}"),
            kind: StepKind::Env,
            target: core_outcome(next),
        });
    }

    if let Some((chip_pos, chip_id)) = s.parts.iter().enumerate().find_map(|(i, p)| match p {
        Part::Chip(id) => Some((i, *id)),
        Part::Text(_) => None,
    }) {
        for dst in [0usize, s.parts.len()] {
            if dst == chip_pos || dst == chip_pos + 1 {
                continue;
            }
            let mut next = s.clone();
            next.parts.remove(chip_pos);
            let adj = if dst > chip_pos { dst - 1 } else { dst };
            next.parts.insert(adj, Part::Chip(chip_id));
            next.sel = ((adj + 1) as u8, (adj + 1) as u8);
            next.assigned_ranks = compute_ranks(&next.atts, next.path_filtered, m);
            out.push(Step {
                label: format!("move_{chip_pos}_to_{dst}"),
                kind: StepKind::Env,
                target: core_outcome(next),
            });
        }
    }

    out
}

fn core_sinks(s: &CoreState) -> Vec<&'static str> {
    if s.drag_must_clear {
        vec!["L_DRAG"]
    } else {
        Vec::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct DraftSnap {
    atts: Vec<Att>,
    parts: Vec<Part>,
    assigned_ranks: Vec<(u8, u32)>,
    sel: u8,
    rev: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum TRes {
    Pending,
    Ok,
    Err,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Ticket {
    id: u8,
    owner: u8,
    boundary: u8,
    files: Vec<Kind>,
    results: Vec<TRes>,
    cancelled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SendFlight {
    owner: u8,
    diverged: bool,
    snap: DraftSnap,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct LifeState {
    owner: u8,
    drafts: [DraftSnap; 2],
    undos: [Vec<DraftSnap>; 2],
    redos: [Vec<DraftSnap>; 2],
    failed: [Option<DraftSnap>; 2],
    persisted: Option<(u8, DraftSnap)>,
    persisted_done: bool,
    queue: Vec<Ticket>,
    completed_order: Vec<u8>,
    next_id: u8,
    next_ticket: u8,
    send: Option<SendFlight>,
    send_done: bool,
}

fn check_snap(snap: &DraftSnap) -> Option<&'static str> {
    check_a1_a5(
        &snap.atts,
        &snap.parts,
        &snap.assigned_ranks,
        (snap.sel, snap.sel),
    )
}

fn check_life(s: &LifeState) -> Option<&'static str> {
    for d in &s.drafts {
        if let Some(v) = check_snap(d) {
            return Some(v);
        }
    }
    for stack in s.undos.iter().chain(s.redos.iter()) {
        for snap in stack {
            if let Some(v) = check_snap(snap) {
                return Some(v);
            }
        }
    }
    for snap in s.failed.iter().flatten() {
        if let Some(v) = check_snap(snap) {
            return Some(v);
        }
    }
    if let Some((_, ref snap)) = s.persisted
        && let Some(v) = check_snap(snap)
    {
        return Some(v);
    }
    if let Some(ref f) = s.send
        && let Some(v) = check_snap(&f.snap)
    {
        return Some(v);
    }
    let expected_order: Vec<u8> = {
        let mut sorted = s.completed_order.clone();
        sorted.sort();
        sorted
    };
    if s.completed_order != expected_order {
        return Some("A4 tickets committed in completion order instead of input order");
    }
    for t in &s.queue {
        if t.owner == s.owner && t.boundary as usize > s.drafts[s.owner as usize].parts.len() {
            return Some("A4 pending ticket boundary out of bounds after replace");
        }
    }
    None
}

fn life_steps(s: &LifeState, cfg: &CoreCfg<'_>) -> Vec<Step<LifeState>> {
    let m = cfg.m;
    let mut out = Vec::new();
    let cur = s.owner as usize;

    for (ti, t) in s.queue.iter().enumerate() {
        for (fi, res) in t.results.iter().enumerate() {
            if *res == TRes::Pending && m != Mut::BlockCompletionAndExpiry {
                for outcome in [TRes::Ok, TRes::Err] {
                    let mut next = s.clone();
                    next.queue[ti].results[fi] = outcome;
                    let target = match check_life(&next) {
                        Some(v) => Outcome::Viol(v),
                        None => Outcome::State(next),
                    };
                    out.push(Step {
                        label: format!("resolve_t{}_f{}_{outcome:?}", t.id, fi),
                        kind: StepKind::Prog,
                        target,
                    });
                }
            }
        }
    }

    let head_ready = s
        .queue
        .first()
        .is_some_and(|t| t.results.iter().all(|r| *r != TRes::Pending));
    let commit_idx = if m == Mut::InsertByCompletionOrder {
        s.queue
            .iter()
            .position(|t| t.results.iter().all(|r| *r != TRes::Pending))
    } else if head_ready {
        Some(0)
    } else {
        None
    };

    if let Some(ci) = commit_idx {
        let mut next = s.clone();
        let t = next.queue.remove(ci);
        let was_invalid_target = t.cancelled || t.owner != s.owner;
        if !t.cancelled || m == Mut::ApplyCancelledTicket {
            if t.owner == next.owner || m == Mut::ApplyCancelledTicket {
                let d_idx = next.owner as usize;
                let snap = next.drafts[d_idx].clone();
                let mut added_any = false;
                let mut k = (t.boundary as usize).min(next.drafts[d_idx].parts.len());
                for (fi, kind) in t.files.iter().enumerate() {
                    if t.results[fi] == TRes::Ok && next.drafts[d_idx].atts.len() < MAX_ATTS {
                        let id = next.next_id;
                        next.next_id = next.next_id.saturating_add(1);
                        next.drafts[d_idx].atts.push(Att {
                            id,
                            kind: *kind,
                            size_mib: 1,
                        });
                        if *kind == Kind::Img {
                            next.drafts[d_idx].parts.insert(k, Part::Chip(id));
                            k += 1;
                            next.drafts[d_idx].sel = k as u8;
                        }
                        next.drafts[d_idx].assigned_ranks = ranks_true(&next.drafts[d_idx].atts);
                        added_any = true;
                    }
                }
                if added_any {
                    if next.undos[d_idx].len() < 2 {
                        next.undos[d_idx].push(snap);
                    }
                    next.redos[d_idx].clear();
                    if let Some(ref mut f) = next.send
                        && f.owner == next.owner
                    {
                        f.diverged = true;
                    }
                    next.drafts[d_idx].rev = next.drafts[d_idx].rev.saturating_add(1).min(2);
                    if !t.cancelled {
                        next.completed_order.push(t.id);
                    }
                }
            }
        }
        let target = if was_invalid_target
            && (next.drafts != s.drafts
                || next.undos != s.undos
                || next.redos != s.redos
                || next.completed_order != s.completed_order)
        {
            Outcome::Viol("A4 cancelled ticket mutated active draft")
        } else {
            match check_life(&next) {
                Some(v) => Outcome::Viol(v),
                None => Outcome::State(next),
            }
        };
        out.push(Step {
            label: format!("commit_t{}", t.id),
            kind: StepKind::Prog,
            target,
        });
    }

    if s.queue.len() < 2 && s.next_ticket < 2 && s.next_id <= 3 {
        let mut next = s.clone();
        let tid = next.next_ticket;
        next.next_ticket += 1;
        next.queue.push(Ticket {
            id: tid,
            owner: next.owner,
            boundary: next.drafts[cur].sel,
            files: vec![Kind::Img],
            results: vec![TRes::Pending],
            cancelled: false,
        });
        out.push(Step {
            label: format!("enqueue_t{tid}"),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    }

    if !s.drafts[cur].parts.is_empty() && s.drafts[cur].rev < 3 {
        let mut next = s.clone();
        let len = next.drafts[cur].parts.len();
        let l = 0usize;
        let r = if len >= 2 { 2 } else { 1.min(len) };
        let removed: Vec<Part> = next.drafts[cur].parts.drain(l..r).collect();
        let removed_ids: BTreeSet<u8> = removed
            .into_iter()
            .filter_map(|p| match p {
                Part::Chip(id) => Some(id),
                Part::Text(_) => None,
            })
            .collect();
        if !removed_ids.is_empty() {
            next.drafts[cur]
                .atts
                .retain(|a| !removed_ids.contains(&a.id));
            next.drafts[cur].assigned_ranks = ranks_true(&next.drafts[cur].atts);
        }
        let insert_plain = len >= 2;
        if insert_plain {
            next.drafts[cur].parts.insert(l, Part::Text(Txt::Plain));
            if let Some(rc) = cfg.reach {
                rc.replace_text_replaced
                    .set(rc.replace_text_replaced.get() + 1);
            }
        }
        let new_len = next.drafts[cur].parts.len();
        next.drafts[cur].sel = next.drafts[cur].sel.min(new_len as u8);
        next.drafts[cur].rev = next.drafts[cur].rev.saturating_add(1).min(3);
        let delta = (r - l) as isize - isize::from(insert_plain);
        if m != Mut::SkipReplaceBoundaryShift {
            for t in &mut next.queue {
                if t.owner == next.owner && t.boundary as usize >= r {
                    let shifted = (t.boundary as isize - delta).max(l as isize) as usize;
                    t.boundary = shifted.min(new_len) as u8;
                    if let Some(rc) = cfg.reach {
                        rc.replace_shifted_pending
                            .set(rc.replace_shifted_pending.get() + 1);
                    }
                } else if t.owner == next.owner && t.boundary as usize > new_len {
                    t.boundary = new_len as u8;
                }
            }
        }
        if let Some(ref mut f) = next.send
            && f.owner == next.owner
        {
            f.diverged = true;
        }
        let target = match check_life(&next) {
            Some(v) => Outcome::Viol(v),
            None => Outcome::State(next),
        };
        out.push(Step {
            label: "replace_0_1_plain".to_string(),
            kind: StepKind::Env,
            target,
        });
    }

    if !s.persisted_done && s.persisted.is_none() && !s.drafts[cur].atts.is_empty() {
        let mut next = s.clone();
        next.persisted = Some((next.owner, next.drafts[cur].clone()));
        out.push(Step {
            label: "persist".to_string(),
            kind: StepKind::Env,
            target: match check_life(&next) {
                Some(v) => Outcome::Viol(v),
                None => Outcome::State(next),
            },
        });
    }

    if let Some((saved_owner, saved)) = s.persisted.clone() {
        if saved_owner == s.owner || m == Mut::RestoreWrongOwnerDraft {
            let mut next = s.clone();
            let prev_draft = next.drafts[cur].clone();
            next.drafts[cur] = saved;
            next.persisted = None;
            next.persisted_done = true;
            for t in &mut next.queue {
                if t.owner == next.owner {
                    t.boundary = t.boundary.min(next.drafts[cur].parts.len() as u8);
                }
            }
            let restores_extra_over_send = next.send.as_ref().is_some_and(|f| {
                f.owner == next.owner
                    && next.drafts[cur] != prev_draft
                    && next.drafts[cur]
                        .atts
                        .iter()
                        .any(|a| !f.snap.atts.contains(a))
            });
            if m != Mut::SkipRestoreDiverged
                && let Some(ref mut f) = next.send
                && f.owner == next.owner
            {
                f.diverged = true;
            }
            if saved_owner == s.owner
                && let Some(rc) = cfg.reach
            {
                rc.persist_restored.set(rc.persist_restored.get() + 1);
                if restores_extra_over_send {
                    rc.restore_diverged_send
                        .set(rc.restore_diverged_send.get() + 1);
                }
            }
            let target = if saved_owner != s.owner {
                Outcome::Viol("A4 persisted draft restored into wrong owner")
            } else {
                match check_life(&next) {
                    Some(v) => Outcome::Viol(v),
                    None => Outcome::State(next),
                }
            };
            out.push(Step {
                label: "restore".to_string(),
                kind: StepKind::Env,
                target,
            });
        } else if let Some(rc) = cfg.reach {
            rc.persist_cross_owner_blocked
                .set(rc.persist_cross_owner_blocked.get() + 1);
        }
    }

    if !s.drafts[cur].atts.is_empty() && s.undos[cur].len() < 2 && s.drafts[cur].rev < 2 {
        let mut next = s.clone();
        let prev = next.drafts[cur].clone();
        let removed = next.drafts[cur].atts.remove(0);
        let old_parts = next.drafts[cur].parts.clone();
        next.drafts[cur]
            .parts
            .retain(|p| !matches!(p, Part::Chip(id) if *id == removed.id));
        let new_len = next.drafts[cur].parts.len();
        for t in &mut next.queue {
            if t.owner == next.owner {
                let removed_before = old_parts
                    .iter()
                    .take(t.boundary as usize)
                    .filter(|p| matches!(p, Part::Chip(id) if *id == removed.id))
                    .count();
                t.boundary = t
                    .boundary
                    .saturating_sub(removed_before as u8)
                    .min(new_len as u8);
            }
        }
        next.drafts[cur].assigned_ranks = ranks_true(&next.drafts[cur].atts);
        next.drafts[cur].sel = next.drafts[cur].sel.min(new_len as u8);
        next.drafts[cur].rev = next.drafts[cur].rev.saturating_add(1).min(2);
        if let Some(ref mut f) = next.send
            && f.owner == next.owner
        {
            f.diverged = true;
        }
        next.undos[cur].push(prev);
        next.redos[cur].clear();
        let target = match check_life(&next) {
            Some(v) => Outcome::Viol(v),
            None => Outcome::State(next),
        };
        out.push(Step {
            label: "remove_head".to_string(),
            kind: StepKind::Env,
            target,
        });
    }

    if let Some(prev) = s.undos[cur].last().cloned() {
        let mut next = s.clone();
        let cur_snap = next.drafts[cur].clone();
        next.undos[cur].pop();
        if next.redos[cur].len() < 2 {
            next.redos[cur].push(cur_snap);
        }
        if m == Mut::UndoTextOnly {
            next.drafts[cur].parts = prev.parts;
            next.drafts[cur].sel = prev.sel;
        } else {
            next.drafts[cur].atts = prev.atts;
            next.drafts[cur].parts = prev.parts;
            next.drafts[cur].assigned_ranks = prev.assigned_ranks;
            next.drafts[cur].sel = prev.sel;
        }
        if let Some(ref mut f) = next.send
            && f.owner == next.owner
        {
            f.diverged = true;
        }
        next.drafts[cur].rev = next.drafts[cur].rev.saturating_add(1).min(2);
        for t in &mut next.queue {
            if t.owner == next.owner {
                t.cancelled = true;
                t.boundary = t.boundary.min(next.drafts[cur].parts.len() as u8);
            }
        }
        let target = match check_life(&next) {
            Some(v) => Outcome::Viol(v),
            None => Outcome::State(next),
        };
        out.push(Step {
            label: "undo".to_string(),
            kind: StepKind::Env,
            target,
        });
    }

    if let Some(redo_snap) = s.redos[cur].last().cloned() {
        let mut next = s.clone();
        let cur_snap = next.drafts[cur].clone();
        next.redos[cur].pop();
        if next.undos[cur].len() < 2 {
            next.undos[cur].push(cur_snap);
        }
        next.drafts[cur].atts = redo_snap.atts;
        next.drafts[cur].parts = redo_snap.parts;
        next.drafts[cur].assigned_ranks = redo_snap.assigned_ranks;
        next.drafts[cur].sel = redo_snap.sel;
        for t in &mut next.queue {
            if t.owner == next.owner {
                t.boundary = t.boundary.min(next.drafts[cur].parts.len() as u8);
            }
        }
        if let Some(ref mut f) = next.send
            && f.owner == next.owner
        {
            f.diverged = true;
        }
        next.drafts[cur].rev = next.drafts[cur].rev.saturating_add(1).min(2);
        let target = match check_life(&next) {
            Some(v) => Outcome::Viol(v),
            None => Outcome::State(next),
        };
        out.push(Step {
            label: "redo".to_string(),
            kind: StepKind::Env,
            target,
        });
    }

    let other_owner = 1 - s.owner;
    if s.queue.iter().any(|t| t.owner == s.owner && !t.cancelled) {
        let mut next = s.clone();
        for t in &mut next.queue {
            if t.owner == next.owner {
                t.cancelled = true;
                t.boundary = t.boundary.min(next.drafts[cur].parts.len() as u8);
            }
        }
        next.owner = other_owner;
        out.push(Step {
            label: "switch_owner".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    }

    if s.send.is_none()
        && !s.send_done
        && s.queue.iter().all(|t| t.owner != s.owner || t.cancelled)
        && !s.drafts[cur].atts.is_empty()
    {
        let mut next = s.clone();
        next.send = Some(SendFlight {
            owner: next.owner,
            diverged: false,
            snap: next.drafts[cur].clone(),
        });
        out.push(Step {
            label: "submit".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    }

    if let Some(ref f) = s.send {
        let mut ack = s.clone();
        let f_owner = f.owner as usize;
        let diverged_from_snap = s.drafts[f_owner] != f.snap;
        if !f.diverged {
            ack.drafts[f_owner].atts.clear();
            ack.drafts[f_owner].parts.clear();
            ack.drafts[f_owner].assigned_ranks.clear();
            ack.drafts[f_owner].sel = 0;
            ack.undos[f_owner].clear();
            ack.redos[f_owner].clear();
            for t in &mut ack.queue {
                if t.owner == f.owner {
                    t.cancelled = true;
                    t.boundary = 0;
                }
            }
        }
        ack.send = None;
        ack.send_done = true;
        let ack_target = if !f.diverged && diverged_from_snap {
            Outcome::Viol("A4 ack cleared draft that diverged from submitted snapshot")
        } else {
            Outcome::State(ack)
        };
        out.push(Step {
            label: "ack".to_string(),
            kind: StepKind::Prog,
            target: ack_target,
        });

        let mut nack = s.clone();
        if f.diverged && m == Mut::MergeLateFailedDraft {
            for a in &f.snap.atts {
                if nack.drafts[f_owner].atts.len() < MAX_ATTS {
                    nack.drafts[f_owner].atts.push(*a);
                }
            }
            nack.drafts[f_owner].assigned_ranks = ranks_true(&nack.drafts[f_owner].atts);
            nack.send = None;
            nack.send_done = true;
        } else if f.diverged {
            nack.failed[f_owner] = Some(f.snap.clone());
            nack.send = None;
            nack.send_done = true;
        } else {
            nack.drafts[f_owner] = f.snap.clone();
            nack.send = None;
            nack.send_done = true;
        }
        let target = if f.diverged && nack.drafts != s.drafts {
            if let Some(v) = check_life(&nack) {
                Outcome::Viol(v)
            } else {
                Outcome::Viol("A2 late failed draft merged into edited draft")
            }
        } else {
            match check_life(&nack) {
                Some(v) => Outcome::Viol(v),
                None => Outcome::State(nack),
            }
        };
        out.push(Step {
            label: "nack".to_string(),
            kind: StepKind::Prog,
            target,
        });
    }

    out
}

fn life_sinks(s: &LifeState) -> Vec<&'static str> {
    let mut bad = Vec::new();
    if s.queue.iter().any(|t| !t.cancelled) {
        bad.push("L_TICKET");
    }
    if s.send.is_some() {
        bad.push("L_SEND");
    }
    bad
}

fn check_size_limits(m: Mut) -> Result<(usize, usize), &'static str> {
    let vals: [u64; 8] = [
        0,
        1,
        4 * MIB - 1,
        4 * MIB,
        4 * MIB + 1,
        8 * MIB - 1,
        8 * MIB,
        8 * MIB + 1,
    ];
    let mut cases = 0usize;
    let mut rejected = 0usize;

    let mut accept_batch = |batch: &[u64]| -> Result<(), &'static str> {
        cases += 1;
        let max_len = if m == Mut::AllowFifthAttachment {
            MAX_ATTS + 1
        } else {
            MAX_ATTS
        };
        let mut accepted: Vec<u64> = Vec::new();
        let mut total = 0u64;
        for &sz in batch {
            if sz == 0 || sz > MAX_SINGLE {
                continue;
            }
            if accepted.len() >= max_len {
                break;
            }
            if m != Mut::SkipTotalSizeLimit && total.saturating_add(sz) > MAX_TOTAL {
                continue;
            }
            accepted.push(sz);
            total = total.saturating_add(sz);
        }
        if accepted.len() > MAX_ATTS {
            return Err("A1 accepted more than 4 attachments");
        }
        let sum: u64 = accepted.iter().sum();
        if sum > MAX_TOTAL {
            return Err("A1 accepted total size over 12 MiB");
        }
        if accepted.iter().any(|&s| s == 0 || s > MAX_SINGLE) {
            return Err("A1 accepted invalid single attachment size");
        }
        if batch.len() > MAX_ATTS && accepted.len() < batch.len() {
            rejected += 1;
        }
        Ok(())
    };

    for &a in &vals {
        accept_batch(&[a])?;
        for &b in &vals {
            accept_batch(&[a, b])?;
            for &c in &vals {
                accept_batch(&[a, b, c])?;
                for &d in &vals {
                    accept_batch(&[a, b, c, d])?;
                    for &e in &vals {
                        accept_batch(&[a, b, c, d, e])?;
                    }
                }
            }
        }
    }
    Ok((cases, rejected))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Os {
    Mac,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Focus {
    Editor,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Owner {
    None,
    Modal,
    Picker,
    Suggest,
    Question,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    ArrowUp,
    ArrowDown,
    Tab,
    Enter,
    KeyZ,
}

const LEVELS: [u8; 6] = [0, 1, 2, 3, 4, 5];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyInput {
    os: Os,
    focus: Focus,
    owner: Owner,
    ime: bool,
    locked: bool,
    empty: bool,
    pending: bool,
    held: bool,
    levels_mask: u8,
    current: Option<u8>,
    key: Key,
    shift: bool,
    ctrl: bool,
    meta: bool,
    alt: bool,
    alt_graph: bool,
    repeat: bool,
    handled: bool,
    comp_signal: bool,
    text_has_ws_only: bool,
}

fn supported_levels(mask: u8) -> Vec<u8> {
    LEVELS
        .iter()
        .copied()
        .filter(|lvl| (mask & (1 << lvl)) != 0)
        .collect()
}

fn eval_key_impl(inp: KeyInput, m: Mut) -> (bool, Option<u8>, &'static str) {
    let levels = if m == Mut::DropLevelFilter {
        LEVELS.to_vec()
    } else {
        supported_levels(inp.levels_mask)
    };
    let effective_empty = if m == Mut::TrimEmptyCheck && inp.text_has_ws_only {
        true
    } else {
        inp.empty
    };
    let ime_ok = m == Mut::DropImeGuard || (!inp.ime && !inp.comp_signal);
    let owner_ok = m == Mut::DropOwnerGuard || inp.owner == Owner::None;
    let ready = inp.focus == Focus::Editor
        && owner_ok
        && ime_ok
        && !inp.locked
        && effective_empty
        && !inp.pending
        && levels.len() >= 2
        && inp.current.is_some_and(|c| levels.contains(&c));
    let exact = if m == Mut::ShiftIncludedOnly {
        inp.key == Key::ArrowUp && inp.shift
    } else {
        inp.key == Key::ArrowUp && inp.shift && !(inp.ctrl || inp.meta || inp.alt || inp.alt_graph)
    };
    let repeat_ok = m == Mut::AllowKeyRepeat || !inp.repeat;
    let fire = ready && exact && !inp.held && repeat_ok && !inp.handled;
    let next = if fire {
        let cur = inp.current.unwrap_or(0);
        let idx = levels.iter().position(|&v| v == cur).unwrap_or(0);
        Some(levels[(idx + 1) % levels.len()])
    } else {
        None
    };
    let label = match (inp.os, m == Mut::SwapOsLabels) {
        (Os::Mac, false) | (Os::Windows, true) => "⇧↑",
        (Os::Windows, false) | (Os::Mac, true) => "Shift+↑",
    };
    (fire, next, label)
}

fn check_key_table(m: Mut, reach: Option<&Reach>) -> Result<(usize, usize), &'static str> {
    let mut checked = 0usize;
    let mut fired_both_os = 0usize;
    for mask in 0u8..64u8 {
        let levels = supported_levels(mask);
        for cur in [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)] {
            for key in [
                Key::ArrowUp,
                Key::ArrowDown,
                Key::Tab,
                Key::Enter,
                Key::KeyZ,
            ] {
                for mods in 0u8..32u8 {
                    let shift = (mods & 1) != 0;
                    let ctrl = (mods & 2) != 0;
                    let meta = (mods & 4) != 0;
                    let alt = (mods & 8) != 0;
                    let alt_graph = (mods & 16) != 0;
                    let base = |os: Os,
                                focus: Focus,
                                owner: Owner,
                                ime: bool,
                                empty: bool,
                                repeat: bool,
                                ws_only: bool| KeyInput {
                        os,
                        focus,
                        owner,
                        ime,
                        locked: false,
                        empty,
                        pending: false,
                        held: false,
                        levels_mask: mask,
                        current: cur,
                        key,
                        shift,
                        ctrl,
                        meta,
                        alt,
                        alt_graph,
                        repeat,
                        handled: false,
                        comp_signal: false,
                        text_has_ws_only: ws_only,
                    };

                    let scenarios = [
                        (Focus::Editor, Owner::None, false, true, false, false),
                        (Focus::Editor, Owner::None, false, false, false, true),
                        (Focus::Editor, Owner::None, true, true, false, false),
                        (Focus::Editor, Owner::Suggest, false, true, false, false),
                        (Focus::Editor, Owner::Picker, false, true, false, false),
                        (Focus::Editor, Owner::Modal, false, true, false, false),
                        (Focus::Editor, Owner::Question, false, true, false, false),
                        (Focus::Editor, Owner::None, false, true, true, false),
                        (Focus::Other, Owner::None, false, true, false, false),
                    ];
                    for (focus, owner, ime, empty, repeat, ws_only) in scenarios {
                        let mac_in = base(Os::Mac, focus, owner, ime, empty, repeat, ws_only);
                        let win_in = base(Os::Windows, focus, owner, ime, empty, repeat, ws_only);
                        let (mac_fire, mac_next, mac_lbl) = eval_key_impl(mac_in, m);
                        let (win_fire, win_next, win_lbl) = eval_key_impl(win_in, m);
                        checked += 2;
                        if mac_fire != win_fire || mac_next != win_next {
                            return Err("K5 Mac/Windows divergence on matching input");
                        }
                        if mac_lbl != "⇧↑" || win_lbl != "Shift+↑" {
                            return Err("K5 OS shortcut label mismatch");
                        }
                        let exact_mod =
                            key == Key::ArrowUp && shift && !(ctrl || meta || alt || alt_graph);
                        let want_fire = focus == Focus::Editor
                            && owner == Owner::None
                            && !ime
                            && empty
                            && !repeat
                            && exact_mod
                            && levels.len() >= 2
                            && cur.is_some_and(|c| levels.contains(&c));
                        if let Some(n) = mac_next
                            && !levels.contains(&n)
                        {
                            return Err("K3 transitioned to unsupported level");
                        }
                        if mac_fire != want_fire {
                            if !empty || ime || owner != Owner::None || !exact_mod {
                                return Err("K2 fired under protected condition");
                            }
                            return Err("K1 fire condition mismatch");
                        }
                        if mac_next.is_some() {
                            fired_both_os += 1;
                            if let Some(r) = reach {
                                r.mac_fired.set(r.mac_fired.get() + 1);
                                r.win_fired.set(r.win_fired.get() + 1);
                            }
                        }
                    }
                }
            }
        }
    }
    Ok((checked, fired_both_os))
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct KeyState {
    os: Os,
    target: u8,
    levels_mask: u8,
    current: [u8; 2],
    held: bool,
    ime: bool,
    pending_target: Option<u8>,
    pending_gen: u8,
    cur_gen: u8,
    reconcile_left: u8,
    error_locked: bool,
    recovered_once: bool,
}

fn check_key_sm(s: &KeyState) -> Option<&'static str> {
    let levels = supported_levels(s.levels_mask);
    if !levels.is_empty() {
        for c in s.current {
            if !levels.contains(&c) {
                return Some("K3 invalid effort level");
            }
        }
    }
    None
}

fn key_sm_steps(s: &KeyState, cfg: &CoreCfg<'_>) -> Vec<Step<KeyState>> {
    let m = cfg.m;
    let mut out = Vec::new();
    let levels = supported_levels(s.levels_mask);

    if s.reconcile_left > 0 {
        let mut next = s.clone();
        if m == Mut::InfiniteReconcileLoop {
            next.reconcile_left = if s.reconcile_left == 2 { 1 } else { 2 };
        } else {
            next.reconcile_left -= 1;
            if next.reconcile_left == 0 {
                let stale =
                    next.pending_target != Some(next.target) || next.pending_gen != next.cur_gen;
                next.pending_target = None;
                if !stale || m == Mut::StaleTimeoutLocksNewTarget {
                    next.error_locked = true;
                }
                if stale && next.error_locked {
                    out.push(Step {
                        label: "stale_reconcile".to_string(),
                        kind: StepKind::Prog,
                        target: Outcome::Viol("K4 stale timeout locked new target"),
                    });
                    return out;
                }
            }
        }
        out.push(Step {
            label: "reconcile".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(next),
        });
        return out;
    }

    if s.pending_target.is_none()
        && !s.error_locked
        && !s.ime
        && !s.held
        && levels.len() >= 2
        && levels.contains(&s.current[s.target as usize])
    {
        let mut next = s.clone();
        next.held = true;
        next.cur_gen = next.cur_gen.saturating_add(1);
        next.pending_target = Some(next.target);
        next.pending_gen = next.cur_gen;
        if s.recovered_once
            && let Some(r) = cfg.reach
        {
            r.recovery.set(r.recovery.get() + 1);
        }
        out.push(Step {
            label: "keydown_shift_up".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(next),
        });
    }

    if s.held {
        let mut rel = s.clone();
        rel.held = false;
        out.push(Step {
            label: "keyup".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(rel),
        });
    }

    if s.cur_gen < 3 {
        let mut im = s.clone();
        im.ime = !im.ime;
        out.push(Step {
            label: "toggle_ime".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(im),
        });
    }

    if s.cur_gen < 3 {
        let mut sw = s.clone();
        sw.target = 1 - s.target;
        sw.cur_gen = sw.cur_gen.saturating_add(1);
        out.push(Step {
            label: "switch_target".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(sw),
        });
    }

    if let Some(pt) = s.pending_target {
        let stale = pt != s.target || s.pending_gen != s.cur_gen;
        if stale
            && pt == s.target
            && let Some(rc) = cfg.reach
        {
            rc.same_target_stale_gen
                .set(rc.same_target_stale_gen.get() + 1);
        }
        let mut saved = s.clone();
        let accept_stale = stale
            && (m == Mut::IgnoreResponseGeneration
                || (m == Mut::IgnoreGenerationSameTarget && pt == s.target));
        if accept_stale {
            if !levels.is_empty() {
                let idx = levels
                    .iter()
                    .position(|&v| v == saved.current[saved.target as usize])
                    .unwrap_or(0);
                saved.current[saved.target as usize] = levels[(idx + 1) % levels.len()];
            }
            saved.pending_target = None;
        } else {
            if !stale && !levels.is_empty() {
                let idx = levels
                    .iter()
                    .position(|&v| v == saved.current[pt as usize])
                    .unwrap_or(0);
                saved.current[pt as usize] = levels[(idx + 1) % levels.len()];
            }
            saved.pending_target = None;
        }
        let target = if stale && saved.current != s.current {
            Outcome::Viol("K4 stale response overwrote new target")
        } else {
            match check_key_sm(&saved) {
                Some(v) => Outcome::Viol(v),
                None => Outcome::State(saved),
            }
        };
        out.push(Step {
            label: if stale { "stale_saved" } else { "saved" }.to_string(),
            kind: StepKind::Prog,
            target,
        });

        let mut rej = s.clone();
        rej.pending_target = None;
        out.push(Step {
            label: "rejected".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(rej),
        });

        let mut to = s.clone();
        to.reconcile_left = 2;
        out.push(Step {
            label: "timeout".to_string(),
            kind: StepKind::Prog,
            target: Outcome::State(to),
        });
    }

    if s.error_locked {
        let mut clear = s.clone();
        clear.error_locked = false;
        clear.recovered_once = true;
        out.push(Step {
            label: "manual_retry".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(clear),
        });
    }

    out
}

fn key_sm_sinks(s: &KeyState) -> Vec<&'static str> {
    if s.pending_target.is_some() || s.reconcile_left > 0 {
        vec!["L_PENDING"]
    } else {
        Vec::new()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CombinedAkState {
    os: Os,
    atts: Vec<Att>,
    parts: Vec<Part>,
    assigned_ranks: Vec<(u8, u32)>,
    sel: u8,
    next_id: u16,
    ime: bool,
    held: bool,
    current: u8,
}

fn canonicalize_combined_ak(mut s: CombinedAkState) -> CombinedAkState {
    let mut map: Vec<(u8, u8)> = Vec::new();
    let mut nxt = 1u16;
    for a in &mut s.atts {
        if let Some((_, mapped)) = map.iter().find(|(old, _)| *old == a.id) {
            a.id = *mapped;
        } else if let Ok(mapped) = u8::try_from(nxt) {
            map.push((a.id, mapped));
            a.id = mapped;
            nxt = nxt.saturating_add(1);
        }
    }
    for p in &mut s.parts {
        if let Part::Chip(id) = p
            && let Some((_, mapped)) = map.iter().find(|(old, _)| *old == *id)
        {
            *id = *mapped;
        }
    }
    for (id, _) in &mut s.assigned_ranks {
        if let Some((_, mapped)) = map.iter().find(|(old, _)| *old == *id) {
            *id = *mapped;
        }
    }
    s.next_id = nxt;
    s
}

fn combined_ak_steps(s: &CombinedAkState, cfg: &CoreCfg<'_>) -> Vec<Step<CombinedAkState>> {
    let levels = [1u8, 2u8, 3u8];
    let mut out = Vec::new();
    let empty = s.atts.is_empty() && s.parts.is_empty() && s.sel == 0;

    if s.atts.len() < 2
        && let Ok(id) = u8::try_from(s.next_id)
    {
        for kind in [Kind::Img, Kind::File] {
            let mut next = s.clone();
            next.next_id = next.next_id.saturating_add(1);
            next.atts.push(Att {
                id,
                kind,
                size_mib: 1,
            });
            if kind == Kind::Img {
                let ins = (next.sel as usize).min(next.parts.len());
                next.parts.insert(ins, Part::Chip(id));
                next.sel = (ins + 1) as u8;
            }
            next.assigned_ranks = ranks_true(&next.atts);
            let target = match check_a1_a5(
                &next.atts,
                &next.parts,
                &next.assigned_ranks,
                (next.sel, next.sel),
            ) {
                Some(v) => Outcome::Viol(v),
                None => Outcome::State(canonicalize_combined_ak(next)),
            };
            out.push(Step {
                label: format!("ak_insert_{kind:?}"),
                kind: StepKind::Env,
                target,
            });
        }
    }

    if !s.atts.is_empty() {
        let mut next = s.clone();
        let rem = next.atts.remove(0);
        next.parts
            .retain(|p| !matches!(p, Part::Chip(id) if *id == rem.id));
        next.sel = next.sel.min(next.parts.len() as u8);
        next.assigned_ranks = ranks_true(&next.atts);
        let target = match check_a1_a5(
            &next.atts,
            &next.parts,
            &next.assigned_ranks,
            (next.sel, next.sel),
        ) {
            Some(v) => Outcome::Viol(v),
            None => Outcome::State(canonicalize_combined_ak(next)),
        };
        out.push(Step {
            label: "ak_remove_0".to_string(),
            kind: StepKind::Env,
            target,
        });
    }

    let mut next_ime = s.clone();
    next_ime.ime = !next_ime.ime;
    out.push(Step {
        label: "ak_toggle_ime".to_string(),
        kind: StepKind::Env,
        target: Outcome::State(next_ime),
    });

    let mut next_key = s.clone();
    let can_fire = empty && !s.ime && !s.held && cfg.m != Mut::TrimEmptyCheck;
    let may_fire_bug = cfg.m == Mut::TrimEmptyCheck && !s.ime && !s.held;
    if can_fire || may_fire_bug {
        let idx = levels.iter().position(|&v| v == s.current).unwrap_or(0);
        next_key.current = levels[(idx + 1) % levels.len()];
        next_key.held = true;
    }
    let target = if !empty && next_key.current != s.current {
        Outcome::Viol("K2 effort cycle fired while composer non-empty")
    } else if s.ime && next_key.current != s.current {
        Outcome::Viol("K2 effort cycle fired during IME")
    } else {
        Outcome::State(next_key)
    };
    out.push(Step {
        label: "ak_keydown_shift_up".to_string(),
        kind: StepKind::Env,
        target,
    });

    if s.held {
        let mut rel = s.clone();
        rel.held = false;
        out.push(Step {
            label: "ak_keyup".to_string(),
            kind: StepKind::Env,
            target: Outcome::State(rel),
        });
    }

    out
}

fn print_first_trace<S>(name: &str, res: &ExploreResult<S>) {
    if let Some((msg, sid, lab)) = res.viol.values().next() {
        println!("  trace[{name}]: {msg}");
        let mut steps = trace(&res.parent, *sid);
        steps.push(lab.clone());
        for (i, st) in steps.iter().enumerate() {
            println!("    {:>2}. {st}", i + 1);
        }
    }
}

fn run_core(
    m: Mut,
    reach: Option<&Reach>,
) -> (usize, usize, Vec<String>, ExploreResult<CoreState>) {
    let init = CoreState {
        atts: Vec::new(),
        parts: Vec::new(),
        assigned_ranks: Vec::new(),
        sel: (0, 0),
        drag: None,
        drag_must_clear: false,
        path_filtered: false,
        next_id: 1,
    };
    let res = explore(
        init,
        &CoreCfg { m, reach },
        false,
        core_steps,
        core_sinks,
        None::<fn(&CoreState) -> &'static str>,
        None::<fn(&CoreState) -> bool>,
    );
    (res.states, res.transitions, found(&res), res)
}

fn run_life(
    m: Mut,
    reach: Option<&Reach>,
) -> (usize, usize, Vec<String>, ExploreResult<LifeState>) {
    let init = LifeState {
        owner: 0,
        drafts: [
            DraftSnap {
                atts: Vec::new(),
                parts: Vec::new(),
                assigned_ranks: Vec::new(),
                sel: 0,
                rev: 0,
            },
            DraftSnap {
                atts: Vec::new(),
                parts: Vec::new(),
                assigned_ranks: Vec::new(),
                sel: 0,
                rev: 0,
            },
        ],
        undos: [Vec::new(), Vec::new()],
        redos: [Vec::new(), Vec::new()],
        failed: [None, None],
        persisted: None,
        persisted_done: false,
        queue: Vec::new(),
        completed_order: Vec::new(),
        next_id: 1,
        next_ticket: 0,
        send: None,
        send_done: false,
    };
    let res = explore(
        init,
        &CoreCfg { m, reach },
        false,
        life_steps,
        life_sinks,
        None::<fn(&LifeState) -> &'static str>,
        None::<fn(&LifeState) -> bool>,
    );
    (res.states, res.transitions, found(&res), res)
}

fn run_key_sm_case(
    m: Mut,
    os: Os,
    levels_mask: u8,
    reach: Option<&Reach>,
) -> (usize, usize, Vec<String>, ExploreResult<KeyState>) {
    let cur = supported_levels(levels_mask).first().copied().unwrap_or(0);
    let init = KeyState {
        os,
        target: 0,
        levels_mask,
        current: [cur, cur],
        held: false,
        ime: false,
        pending_target: None,
        pending_gen: 0,
        cur_gen: 0,
        reconcile_left: 0,
        error_locked: false,
        recovered_once: false,
    };
    let res = explore(
        init,
        &CoreCfg { m, reach },
        false,
        key_sm_steps,
        key_sm_sinks,
        Some(|_: &KeyState| "C_RECON"),
        None::<fn(&KeyState) -> bool>,
    );
    (res.states, res.transitions, found(&res), res)
}

fn run_key_sm_all(m: Mut, reach: Option<&Reach>) -> (usize, usize, Vec<String>) {
    let masks = [0b0000u8, 0b0010u8, 0b0110u8, 0b1110u8];
    let mut total_s = 0usize;
    let mut total_t = 0usize;
    let mut all_f = BTreeSet::new();
    for os in [Os::Mac, Os::Windows] {
        for mask in masks {
            let (s, t, f, res) = run_key_sm_case(m, os, mask, reach);
            total_s += s;
            total_t += t;
            if m == Mut::None && !f.is_empty() {
                print_first_trace(&format!("sm_K_{os:?}_{mask:04b}"), &res);
            }
            for item in f {
                all_f.insert(item);
            }
        }
    }
    (total_s, total_t, all_f.into_iter().collect())
}

fn run_combined_ak(m: Mut, os: Os) -> (usize, usize, Vec<String>, ExploreResult<CombinedAkState>) {
    let init = CombinedAkState {
        os,
        atts: Vec::new(),
        parts: Vec::new(),
        assigned_ranks: Vec::new(),
        sel: 0,
        next_id: 1,
        ime: false,
        held: false,
        current: 1,
    };
    let res = explore(
        init,
        &CoreCfg { m, reach: None },
        false,
        combined_ak_steps,
        |_| Vec::new(),
        None::<fn(&CombinedAkState) -> &'static str>,
        None::<fn(&CombinedAkState) -> bool>,
    );
    (res.states, res.transitions, found(&res), res)
}

fn main() -> ExitCode {
    let mut ok = true;
    let reach = Reach::default();

    let (cs, ct, cf, cres) = run_core(Mut::None, Some(&reach));
    println!("core_A        states={cs:>7}  transitions={ct:>8}  counterexamples={cf:?}");
    if !cf.is_empty() {
        print_first_trace("core_A", &cres);
        ok = false;
    }

    let (ls, lt, lf, lres) = run_life(Mut::None, Some(&reach));
    println!("life_A        states={ls:>7}  transitions={lt:>8}  counterexamples={lf:?}");
    if !lf.is_empty() {
        print_first_trace("life_A", &lres);
        ok = false;
    }

    let (sz_cases, sz_rej) = match check_size_limits(Mut::None) {
        Ok(v) => v,
        Err(e) => {
            println!("size_A        FAIL: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!("size_A        cases={sz_cases:>8}  fifth_rejected={sz_rej:>6}  counterexamples=[]");

    let (kt_checked, kt_fired) = match check_key_table(Mut::None, Some(&reach)) {
        Ok(v) => v,
        Err(e) => {
            println!("table_K       FAIL: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "table_K       checked={kt_checked:>7}  fired_both_os={kt_fired:>6}  counterexamples=[]"
    );

    let (ks, kt, kf) = run_key_sm_all(Mut::None, Some(&reach));
    println!("sm_K          states={ks:>7}  transitions={kt:>8}  counterexamples={kf:?}");
    if !kf.is_empty() {
        ok = false;
    }

    for os in [Os::Mac, Os::Windows] {
        let (as_, at, af, ares) = run_combined_ak(Mut::None, os);
        println!(
            "combined_AK   os={os:?}  states={as_:>6}  transitions={at:>7}  counterexamples={af:?}"
        );
        if !af.is_empty() {
            print_first_trace(&format!("combined_AK_{os:?}"), &ares);
            ok = false;
        }
    }

    let reach_checks = [
        ("mid_deleted", reach.mid_deleted.get()),
        ("fourth_added", reach.fourth_added.get()),
        ("fifth_rejected", reach.fifth_rejected.get()),
        ("mac_fired", reach.mac_fired.get()),
        ("win_fired", reach.win_fired.get()),
        ("recovery", reach.recovery.get()),
        ("non_collapsed_sel", reach.non_collapsed_sel.get()),
        (
            "replace_shifted_pending",
            reach.replace_shifted_pending.get(),
        ),
        ("replace_text_replaced", reach.replace_text_replaced.get()),
        ("persist_restored", reach.persist_restored.get()),
        (
            "persist_cross_owner_blocked",
            reach.persist_cross_owner_blocked.get(),
        ),
        ("restore_diverged_send", reach.restore_diverged_send.get()),
        ("same_target_stale_gen", reach.same_target_stale_gen.get()),
    ];
    for (name, val) in reach_checks {
        println!("reach {name:<24} = {val}");
        if val == 0 {
            ok = false;
        }
    }

    let core_muts = [
        (
            "IncludeNonImageInNumber",
            Mut::IncludeNonImageInNumber,
            "A3",
        ),
        ("NumberAfterPathFilter", Mut::NumberAfterPathFilter, "A3"),
        ("NumberAfterConvert", Mut::NumberAfterConvert, "A3"),
        ("RemoveArrayOnly", Mut::RemoveArrayOnly, "A2"),
        ("ReuseId", Mut::ReuseId, "A1"),
        ("DoubleInsertChip", Mut::DoubleInsertChip, "A2"),
        ("AutoLinkTypedMarker", Mut::AutoLinkTypedMarker, "A5"),
        ("AllowFifthAttachment", Mut::AllowFifthAttachment, "A1"),
        ("KeepDragLineOnLeave", Mut::KeepDragLineOnLeave, "L_DRAG"),
    ];
    let mut caught = 0usize;
    let mut total_muts = 0usize;
    for (name, m, expect) in core_muts {
        total_muts += 1;
        let (_, _, f, _) = run_core(m, None);
        let hit = f.iter().any(|x| x.contains(expect));
        println!("mut {name:<28} caught={hit} found={f:?}");
        if hit {
            caught += 1;
        } else {
            ok = false;
        }
    }

    let life_muts = [
        (
            "InsertByCompletionOrder",
            Mut::InsertByCompletionOrder,
            "A4",
        ),
        ("UndoTextOnly", Mut::UndoTextOnly, "A2"),
        ("ApplyCancelledTicket", Mut::ApplyCancelledTicket, "A4"),
        ("MergeLateFailedDraft", Mut::MergeLateFailedDraft, "A2"),
        (
            "SkipReplaceBoundaryShift",
            Mut::SkipReplaceBoundaryShift,
            "A4",
        ),
        (
            "BlockCompletionAndExpiry",
            Mut::BlockCompletionAndExpiry,
            "L_TICKET",
        ),
        ("RestoreWrongOwnerDraft", Mut::RestoreWrongOwnerDraft, "A4"),
        ("SkipRestoreDiverged", Mut::SkipRestoreDiverged, "A4"),
    ];
    for (name, m, expect) in life_muts {
        total_muts += 1;
        let (_, _, f, _) = run_life(m, None);
        let hit = f.iter().any(|x| x.contains(expect));
        println!("mut {name:<28} caught={hit} found={f:?}");
        if hit {
            caught += 1;
        } else {
            ok = false;
        }
    }

    let size_muts = [
        ("SizeAllowFifthAttachment", Mut::AllowFifthAttachment),
        ("SkipTotalSizeLimit", Mut::SkipTotalSizeLimit),
    ];
    for (name, m) in size_muts {
        total_muts += 1;
        let hit = check_size_limits(m).is_err();
        println!("mut {name:<28} caught={hit}");
        if hit {
            caught += 1;
        } else {
            ok = false;
        }
    }

    let key_table_muts = [
        ("TrimEmptyCheck", Mut::TrimEmptyCheck, "K2"),
        ("ShiftIncludedOnly", Mut::ShiftIncludedOnly, "K2"),
        ("DropImeGuard", Mut::DropImeGuard, "K2"),
        ("DropOwnerGuard", Mut::DropOwnerGuard, "K2"),
        ("AllowKeyRepeat", Mut::AllowKeyRepeat, "K1"),
        ("DropLevelFilter", Mut::DropLevelFilter, "K3"),
        ("SwapOsLabels", Mut::SwapOsLabels, "K5"),
    ];
    for (name, m, expect) in key_table_muts {
        total_muts += 1;
        let err = check_key_table(m, None).err().unwrap_or("");
        let hit = err.contains(expect);
        println!("mut {name:<28} caught={hit} err={err:?}");
        if hit {
            caught += 1;
        } else {
            ok = false;
        }
    }

    let key_sm_muts = [
        (
            "IgnoreResponseGeneration",
            Mut::IgnoreResponseGeneration,
            "K4",
        ),
        (
            "IgnoreGenerationSameTarget",
            Mut::IgnoreGenerationSameTarget,
            "K4",
        ),
        (
            "StaleTimeoutLocksNewTarget",
            Mut::StaleTimeoutLocksNewTarget,
            "K4",
        ),
        (
            "InfiniteReconcileLoop",
            Mut::InfiniteReconcileLoop,
            "C_RECON",
        ),
    ];
    for (name, m, expect) in key_sm_muts {
        total_muts += 1;
        let (_, _, f) = run_key_sm_all(m, None);
        let hit = f.iter().any(|x| x.contains(expect));
        println!("mut {name:<28} caught={hit} found={f:?}");
        if hit {
            caught += 1;
        } else {
            ok = false;
        }
    }

    println!("summary: mutations_caught={caught}/{total_muts}");
    if ok && caught == total_muts {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
