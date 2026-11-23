import type { ConfirmTreeOptions, KillTreeOps, VerifyProcess } from "./kill-tree";
import {
  hasPending,
  type PosixProcessEntry,
  samePosixIdentity,
  sameProcessInstance,
  treeIn,
} from "./tree-inventory";

interface PosixKillOptions {
  ops: KillTreeOps;
  verify?: VerifyProcess;
  confirm?: ConfirmTreeOptions;
}

interface SignalTargets {
  ids: number[];
  group: boolean;
}

interface ProcessSnapshot {
  rows: PosixProcessEntry[];
  byPid: Map<number, PosixProcessEntry>;
  observedAt: number;
}

function snapshot(rows: PosixProcessEntry[], observedAt: number): ProcessSnapshot {
  return { rows, byPid: new Map(rows.map((row) => [row.pid, row])), observedAt };
}

export async function killPosixTree(
  pid: number,
  graceMs: number,
  ops: KillTreeOps,
  verify?: VerifyProcess,
  confirm?: ConfirmTreeOptions,
): Promise<false | undefined> {
  const beforeObservedAt = ops.now();
  const rows = await ops.posixTable().catch(() => null);
  if (!rows) return confirm ? false : undefined;
  const before = snapshot(rows, beforeObservedAt);
  const previous = confirm?.cleanup?.previous;
  const root = previous?.root ?? before.byPid.get(pid);
  if (!root || root.pid !== pid || root.startedAt === null) return confirm ? false : undefined;
  const ownership = new PosixTreeOwnership({ ...root, startedAt: root.startedAt }, before, {
    ops,
    verify,
    confirm,
  });

  let termDeadline = ops.now();
  if (!previous) {
    const term = await signalTerm(ownership);
    if (!term) return confirm ? false : undefined;
    termDeadline = ops.now() + graceMs;
    while (!confirm && ops.now() < termDeadline) {
      if (!term.ids.some(ops.isAlive) && (!term.group || !ops.isGroupAlive(pid))) return;
      await ops.sleep(50);
    }
  }

  return finishTree(ownership, termDeadline, previous ? before : undefined);
}

class PosixTreeOwnership {
  readonly known: Map<number, PosixProcessEntry>;
  readonly ownsGroup: boolean;
  rootObservedAt: number;
  private sessionObservedAt?: number;

  constructor(
    readonly root: PosixProcessEntry & { startedAt: number },
    readonly before: ProcessSnapshot,
    readonly options: PosixKillOptions,
  ) {
    const previous = options.confirm?.cleanup?.previous;
    this.rootObservedAt = previous?.rootObservedAt ?? before.observedAt;
    this.sessionObservedAt = previous?.sessionObservedAt;
    this.known = new Map(previous?.known.map((row) => [row.pid, row]));
    this.ownsGroup = root.pgid === root.pid && !!root.sessionLeader && root.sessionId != null;
  }

  inSession(row: PosixProcessEntry): boolean {
    return row.sessionId === this.root.sessionId;
  }

  matches(before?: PosixProcessEntry, after?: PosixProcessEntry): boolean {
    const { confirm, ops } = this.options;
    return confirm && (ops.platform !== "linux" || before?.processInstance)
      ? sameProcessInstance(before, after)
      : samePosixIdentity(before, after);
  }

  verifyRoot(alive: boolean, row?: PosixProcessEntry): boolean {
    return (
      this.options.verify?.(alive, row?.startedAt ?? null, row) !== false &&
      ((!alive && !row) || samePosixIdentity(this.root, row))
    );
  }

  save(): void {
    this.options.confirm?.cleanup?.save({
      root: this.root,
      known: [...this.known.values()],
      rootObservedAt: this.rootObservedAt,
      sessionObservedAt: this.sessionObservedAt,
    });
  }

  initialTargets(groupMembers: PosixProcessEntry[]): number[] {
    const { root, before } = this;
    const { confirm } = this.options;
    const eligible = confirm
      ? before.rows.filter(
          (row) =>
            row.pid === root.pid ||
            (row.startedAt !== null && row.startedAt <= this.rootObservedAt),
        )
      : before.rows;
    const descendants = treeIn(eligible, root.pid, {
      checkStarts: true,
      slackMs: 0,
      observedAt: confirm ? before.observedAt : undefined,
    });
    const candidates = confirm ? eligible.filter((row) => row.pid !== root.pid) : groupMembers;
    const knownMembers = this.ownsGroup
      ? candidates.filter(
          (row) => this.inSession(row) && row.startedAt !== null && row.startedAt >= root.startedAt,
        )
      : [];
    const targets = new Set(
      [root.pid, ...descendants, ...knownMembers.map((row) => row.pid)].filter((id) => id > 1),
    );
    for (const row of before.rows) if (targets.has(row.pid)) this.known.set(row.pid, row);
    return [...targets];
  }

  async preserveSessionAnchors(): Promise<void> {
    const { ops, confirm } = this.options;
    if (!confirm || !this.ownsGroup || !ops.signalTable) return;
    const checkedAt = ops.now();
    const anchors = await ops.signalTable([...this.known.keys()]).catch(() => []);
    for (const row of anchors) {
      if (
        this.inSession(row) &&
        this.matches(this.known.get(row.pid), row) &&
        ops.isAlive(row.pid)
      ) {
        this.sessionObservedAt = Math.max(
          this.sessionObservedAt ?? this.rootObservedAt,
          row.observedAt ?? checkedAt,
        );
      }
    }
    this.save();
  }

  collectVerified(current: ProcessSnapshot, rootAlive: boolean): Set<number> {
    const { ops, confirm } = this.options;
    const { root, known } = this;
    const verified = new Set(
      [...known]
        .filter(
          ([id, row]) => this.matches(row, current.byPid.get(id)) && (!confirm || ops.isAlive(id)),
        )
        .map(([id]) => id),
    );
    if (!rootAlive) verified.delete(root.pid);
    const add = (id: number) => {
      if (id <= 1) return;
      const observed = known.get(id) ?? this.before.byPid.get(id);
      const row = current.byPid.get(id);
      if (row && (!observed || this.matches(observed, row)) && (!confirm || ops.isAlive(id))) {
        verified.add(id);
      }
    };
    const previousObservation = this.sessionObservedAt ?? this.rootObservedAt;
    let latestSessionObservation = previousObservation;
    const observe = (id: number) => {
      const row = current.byPid.get(id);
      if (row && this.inSession(row))
        latestSessionObservation = Math.max(
          latestSessionObservation,
          row.observedAt ?? current.observedAt,
        );
    };
    for (const id of verified) observe(id);
    if (confirm) {
      const ownedInstances = new Set(
        [...known.values()].map((row) => row.processInstance).filter((key) => key !== undefined),
      );
      for (const row of current.rows) {
        if (
          row.startedAt !== null &&
          row.parentInstance &&
          ownedInstances.has(row.parentInstance)
        ) {
          add(row.pid);
          if (verified.has(row.pid)) observe(row.pid);
        }
      }
    }
    const sessionObservationAdvanced =
      this.ownsGroup && latestSessionObservation > previousObservation;
    if (sessionObservationAdvanced) this.sessionObservedAt = latestSessionObservation;
    if (confirm && this.ownsGroup) {
      for (const row of current.rows) {
        if (
          row.pid !== root.pid &&
          this.inSession(row) &&
          row.startedAt !== null &&
          row.startedAt >= root.startedAt &&
          row.startedAt <= latestSessionObservation
        ) {
          add(row.pid);
        }
      }
    }
    const parents = confirm ? [...verified] : rootAlive ? [root.pid] : [];
    for (const parent of parents) {
      for (const child of treeIn(current.rows, parent, {
        checkStarts: true,
        slackMs: 0,
        observedAt: confirm ? current.observedAt : undefined,
      }))
        add(child);
    }
    const size = known.size;
    for (const id of verified) {
      const row = current.byPid.get(id);
      if (row) known.set(id, row);
    }
    if (sessionObservationAdvanced || known.size !== size) this.save();
    return verified;
  }

  confirmation(current: ProcessSnapshot, rootAlive: boolean, verified: Set<number>) {
    const { ops } = this.options;
    const { root } = this;
    const pending = hasPending(this.known.values(), current.byPid, ops.isAlive);
    const sessionMembers = this.ownsGroup
      ? current.rows.filter(
          (row) =>
            row.pid !== root.pid &&
            this.inSession(row) &&
            (row.startedAt === null || row.startedAt >= root.startedAt),
        )
      : [];
    const sessionPresent =
      this.ownsGroup && (sessionMembers.length > 0 || ops.isGroupAlive(root.pid));
    if (!pending && !sessionPresent) return "finished";
    if (
      !rootAlive &&
      sessionMembers.some((row) => ops.isAlive(row.pid) && !verified.has(row.pid)) &&
      !sessionMembers.some((row) => verified.has(row.pid))
    ) {
      for (const id of verified) if (!this.known.get(id)?.processInstance) verified.delete(id);
      if (verified.size === 0) return "refused";
    }
    return "pending";
  }
}

async function signalTerm(ownership: PosixTreeOwnership): Promise<SignalTargets | undefined> {
  const {
    root,
    before,
    options: { ops, verify, confirm },
  } = ownership;
  if (!ops.isAlive(root.pid) || verify?.(true, root.startedAt, root) === false) return;
  ownership.rootObservedAt = root.observedAt ?? before.observedAt;
  const groupMembers = before.rows.filter((row) => row.pid !== root.pid && row.pgid === root.pid);
  const targets = ownership.initialTargets(groupMembers);
  let signalRows = before.byPid;
  if (confirm && ops.signalTable) {
    const checkedAt = ops.now();
    const checked = await ops.signalTable(targets).catch(() => null);
    signalRows = new Map(checked?.map((row) => [row.pid, row]));
    const freshRoot = signalRows.get(root.pid);
    if (
      !samePosixIdentity(root, freshRoot) ||
      !ops.isAlive(root.pid) ||
      verify?.(true, root.startedAt, freshRoot) === false
    ) {
      ownership.save();
      return;
    }
    ownership.rootObservedAt = Math.max(
      ownership.rootObservedAt,
      freshRoot?.observedAt ?? checkedAt,
    );
  }
  ownership.save();
  const ids = targets.filter(
    (id) =>
      !confirm || (ownership.matches(before.byPid.get(id), signalRows.get(id)) && ops.isAlive(id)),
  );
  const group =
    ownership.ownsGroup &&
    signalRows.get(root.pid)?.pgid === root.pid &&
    groupMembers.every(
      (row) =>
        ownership.inSession(row) &&
        ids.includes(row.pid) &&
        signalRows.get(row.pid)?.sessionId === root.sessionId,
    );
  signalTargets(ops, root.pid, { ids, group }, signalRows, "SIGTERM");
  return { ids, group };
}

async function finishTree(
  ownership: PosixTreeOwnership,
  termDeadline: number,
  first?: ProcessSnapshot,
): Promise<false | undefined> {
  const { ops, confirm } = ownership.options;
  const pid = ownership.root.pid;
  const killed = new Set<number>();
  let confirmationDeadline: number | undefined;
  for (;;) {
    let current = first;
    first = undefined;
    if (!current) {
      const observedAt = ops.now();
      const rows = await ops.posixTable().catch(() => null);
      if (!rows) {
        await ownership.preserveSessionAnchors();
        return confirm ? false : undefined;
      }
      current = snapshot(rows, observedAt);
    }
    const rootAlive = ops.isAlive(pid);
    if (!ownership.verifyRoot(rootAlive, current.byPid.get(pid)))
      return confirm ? false : undefined;
    const verified = ownership.collectVerified(current, rootAlive);
    if (confirm) {
      const result = ownership.confirmation(current, rootAlive, verified);
      if (result === "finished") return;
      if (result === "refused") return false;
    }
    if (confirmationDeadline !== undefined && ops.now() >= confirmationDeadline) return false;
    if (ops.now() >= termDeadline || !confirm) {
      const fresh = await signalKill(ownership, current, rootAlive, verified, killed);
      if (!fresh) return false;
      if (!confirm) return;
      for (const id of fresh) killed.add(id);
      confirmationDeadline ??= ops.now() + confirm.waitForTreeMs;
      if (ops.now() >= confirmationDeadline) return false;
    }
    await ops.sleep(250);
  }
}

async function signalKill(
  ownership: PosixTreeOwnership,
  current: ProcessSnapshot,
  rootAlive: boolean,
  verified: Set<number>,
  killed: Set<number>,
): Promise<number[] | undefined> {
  const {
    root,
    options: { ops, confirm },
  } = ownership;
  const pid = root.pid;
  const sameGroup =
    rootAlive &&
    ownership.ownsGroup &&
    samePosixIdentity(root, current.byPid.get(pid)) &&
    current.rows.every(
      (row) => row.pgid !== pid || (row.sessionId === root.sessionId && verified.has(row.pid)),
    );
  let ids = [...verified].filter((id) => !killed.has(id));
  let signalRows = current.byPid;
  if (confirm && ops.signalTable && ids.length > 0) {
    const checked = await ops
      .signalTable(ids.includes(pid) ? ids : [pid, ...ids])
      .catch(() => null);
    if (!checked) return;
    signalRows = new Map(checked.map((row) => [row.pid, row]));
    if (!ownership.verifyRoot(ops.isAlive(pid), signalRows.get(pid))) return;
    ids = ids.filter(
      (id) => ownership.matches(current.byPid.get(id), signalRows.get(id)) && ops.isAlive(id),
    );
  }
  const group =
    sameGroup &&
    ids.includes(pid) &&
    signalRows.get(pid)?.pgid === pid &&
    current.rows.every(
      (row) =>
        row.pgid !== pid ||
        (ids.includes(row.pid) && signalRows.get(row.pid)?.sessionId === root.sessionId),
    );
  signalTargets(ops, pid, { ids, group }, signalRows, "SIGKILL");
  return ids;
}

function signalTargets(
  ops: KillTreeOps,
  pid: number,
  { ids, group }: SignalTargets,
  rows: ReadonlyMap<number, PosixProcessEntry>,
  signal: NodeJS.Signals,
): void {
  for (const target of group ? [-pid, ...ids.filter((id) => rows.get(id)?.pgid !== pid)] : ids) {
    ops.signal(target, signal);
  }
}
