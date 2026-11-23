import { type ProcessEntry, sameProcessStart } from "./tree-inventory";
import { windowsStartTime } from "./windows-process";

export function possibleWindowsSurvivors(
  current: ReadonlyMap<number, ProcessEntry>,
  root: ProcessEntry,
  known: Iterable<ProcessEntry>,
  rootEndedAt: number | undefined,
): Set<number> {
  const rootStart = windowsStartTime(root);
  const verified = new Set<number>();
  for (const row of known) {
    if (sameProcessStart(row, current.get(row.pid))) verified.add(row.pid);
  }

  const ordered = [...current.values()].map((row) => ({ row, start: windowsStartTime(row) }));
  ordered.sort((a, b) => (a.start ?? Infinity) - (b.start ?? Infinity));
  const unrelated = new Map<number, number>();
  const possible = new Set<number>();
  // A CIM census has no record of a parent that started and exited between reads.
  // A Windows session ID is also insufficient to exclude cross-session creation.
  for (const { row, start } of ordered) {
    if (verified.has(row.pid)) continue;
    const parentStart = unrelated.get(row.ppid);
    if (
      row.pid <= 1 ||
      row.ppid <= 1 ||
      (start !== null &&
        ((rootStart !== null && start < rootStart) ||
          (parentStart !== undefined && start > parentStart) ||
          (row.ppid === root.pid &&
            !current.has(root.pid) &&
            rootEndedAt !== undefined &&
            start > rootEndedAt)))
    ) {
      if (start !== null) unrelated.set(row.pid, start);
      continue;
    }
    possible.add(row.pid);
  }
  return possible;
}
