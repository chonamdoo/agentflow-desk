use std::collections::BTreeSet;

use af_desk_db::session_cli_processes::{CliFamilyProcess, FamilyTie, SessionCliProcessRecord};

use crate::process_group::ProcessRow;

const CORE_COMMAND: &str = "af";
const LSTART_COLUMNS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Same,
    Different,
    Gone,
    Unsure,
}

fn normalized(start: &str) -> String {
    start
        .split_whitespace()
        .take(LSTART_COLUMNS)
        .collect::<Vec<_>>()
        .join(" ")
}

fn seen(rows: &[ProcessRow], pid: i64, start: Option<&str>) -> Seen {
    let Some(row) = rows
        .iter()
        .find(|row| i64::from(row.pid) == pid && !row.ended)
    else {
        return Seen::Gone;
    };
    match start.map(normalized).filter(|start| !start.is_empty()) {
        Some(start) if start == row.started => Seen::Same,
        Some(_) => Seen::Different,
        None => Seen::Unsure,
    }
}

fn below(rows: &[ProcessRow], roots: BTreeSet<u32>, skipped: &BTreeSet<u32>) -> BTreeSet<u32> {
    let mut family = roots;
    loop {
        let before = family.len();
        let children: Vec<u32> = rows
            .iter()
            .filter(|row| family.contains(&row.parent) && !skipped.contains(&row.pid))
            .map(|row| row.pid)
            .collect();
        family.extend(children);
        if family.len() == before {
            return family;
        }
    }
}

fn program(row: &ProcessRow) -> &str {
    let name = row.command.rsplit('/').next().unwrap_or_default();
    if name.is_empty() { "unknown" } else { name }
}

pub fn read(record: &SessionCliProcessRecord, rows: &[ProcessRow]) -> Vec<CliFamilyProcess> {
    let own_pid = std::process::id();
    let core_roots: BTreeSet<u32> = rows
        .iter()
        .filter(|row| program(row) == CORE_COMMAND)
        .map(|row| row.pid)
        .collect();
    let mut skipped = below(rows, core_roots, &BTreeSet::from([own_pid]));
    skipped.insert(own_pid);

    let cli = seen(rows, record.cli_pid, record.cli_start_time.as_deref());
    let still: Vec<&CliFamilyProcess> = record
        .family
        .iter()
        .filter(|known| seen(rows, i64::from(known.pid), Some(&known.start_time)) == Seen::Same)
        .collect();
    let mut roots: BTreeSet<u32> = still
        .iter()
        .filter(|known| known.tie == FamilyTie::Descendant)
        .map(|known| known.pid)
        .collect();
    let cli_pid = u32::try_from(record.cli_pid).unwrap_or_default();
    if cli == Seen::Same {
        roots.insert(cli_pid);
    }
    let proven = below(rows, roots, &skipped);

    let taken_by_stranger = |group: u32| {
        !still.iter().any(|known| known.pgid == group)
            && rows.iter().any(|row| row.pid == group && !row.ended)
    };
    let mut groups: BTreeSet<u32> = record
        .family
        .iter()
        .map(|known| known.pgid)
        .filter(|group| *group != cli_pid && !taken_by_stranger(*group))
        .collect();
    groups.extend(
        rows.iter()
            .filter(|row| proven.contains(&row.pid) && !row.ended)
            .map(|row| row.group),
    );
    if cli != Seen::Different {
        groups.extend(u32::try_from(record.cli_pgid).ok());
    }
    groups.retain(|group| *group > 1);
    for row in rows.iter().filter(|row| row.pid == own_pid) {
        groups.remove(&row.group);
    }

    let mut family: Vec<CliFamilyProcess> = rows
        .iter()
        .filter(|row| !row.ended && !skipped.contains(&row.pid))
        .filter_map(|row| {
            let tie = if row.pid == cli_pid {
                match cli {
                    Seen::Same | Seen::Unsure => FamilyTie::Cli,
                    Seen::Different | Seen::Gone => return None,
                }
            } else if proven.contains(&row.pid) {
                FamilyTie::Descendant
            } else if groups.contains(&row.group) {
                FamilyTie::SameGroup
            } else {
                return None;
            };
            Some(CliFamilyProcess {
                pid: row.pid,
                pgid: row.group,
                start_time: row.started.clone(),
                name: program(row).to_string(),
                tie,
            })
        })
        .collect();
    family.sort();
    family
}
