import type {
  EventEnvelope,
  InboxItem,
  SessionToolApprovalRecord,
  Settings,
  Snapshot,
  ToolApprovalStatus,
} from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { type AttentionEffects, createAttention } from "@/lib/attention/attention";
import {
  attentionTarget,
  isOpenBlocking,
  nativeNotificationContent,
  toolApprovalInboxId,
} from "@/lib/attention/blocking";
import { applyDomainEvent } from "@/lib/snapshot-reducer";
import { created, fakeEffects, inboxItem, snapshot, updated } from "./attention-fixtures";

/**
 * Drive the attention logic the way the app does: apply each live event to the snapshot, hand
 * the event to `onEvent`, then `sync` with the new snapshot.
 */
function harness(
  initial: InboxItem[] = [],
  opts: {
    notifications?: Partial<Settings["notifications"]>;
    effects?: AttentionEffects;
    focused?: boolean;
  } = {},
) {
  const effects = opts.effects ?? fakeEffects();
  let clock = 1_000_000;
  let focused = opts.focused ?? true;
  let snap: Snapshot = snapshot(10, initial, opts.notifications);
  const attention = createAttention(effects, { now: () => clock });
  attention.sync(snap, focused);
  let seq = snap.seq;
  return {
    effects,
    attention,
    get snap() {
      return snap;
    },
    advance(ms: number) {
      clock += ms;
    },
    focus(next: boolean) {
      focused = next;
      attention.sync(snap, focused);
    },
    emit(make: (seq: number) => EventEnvelope) {
      seq += 1;
      const env = make(seq);
      snap = applyDomainEvent(snap, env);
      attention.onEvent(env, snap);
      attention.sync(snap, focused);
      return env;
    },
    arrive(item: InboxItem) {
      this.emit((s) => created(s, item));
    },
    close(item: InboxItem, status: "resolved" | "dismissed" = "resolved") {
      this.emit((s) => updated(s, { ...item, status }));
    },
  };
}

describe("blocking items", () => {
  it("are open approvals and questions only", () => {
    expect(isOpenBlocking(inboxItem("a", "approval"))).toBe(true);
    expect(isOpenBlocking(inboxItem("q", "question"))).toBe(true);
    expect(isOpenBlocking(inboxItem("a", "approval", { status: "resolved" }))).toBe(false);
    for (const kind of [
      "pr_review",
      "run_failed",
      "triage",
      "automation_result",
      "message",
      "conflict",
    ] as const) {
      expect(isOpenBlocking(inboxItem("x", kind))).toBe(false);
    }
  });

  it("open on their session, or the inbox without one", () => {
    expect(attentionTarget(inboxItem("a", "approval", { sessionId: "s9" }))).toEqual({
      to: "/sessions/$sessionId",
      params: { sessionId: "s9" },
    });
    expect(attentionTarget(inboxItem("a", "question", { sessionId: null }))).toEqual({
      to: "/inbox",
    });
  });
});

describe("attention chime", () => {
  it("plays for approvals and questions, never for informational items", () => {
    const h = harness();
    for (const kind of [
      "pr_review",
      "run_failed",
      "triage",
      "automation_result",
      "message",
      "conflict",
    ] as const) {
      h.arrive(inboxItem(`i-${kind}`, kind));
      h.advance(10_000);
    }
    expect(h.effects.chime).not.toHaveBeenCalled();
    expect(h.effects.showToast).not.toHaveBeenCalled();

    h.arrive(inboxItem("a1", "approval"));
    expect(h.effects.chime).toHaveBeenCalledTimes(1);
    h.advance(10_000);
    h.arrive(inboxItem("q1", "question"));
    expect(h.effects.chime).toHaveBeenCalledTimes(2);
  });

  it("plays once for a burst within about 3 seconds", () => {
    const h = harness();
    h.arrive(inboxItem("a1", "approval"));
    h.advance(500);
    h.arrive(inboxItem("a2", "approval"));
    h.advance(1500);
    h.arrive(inboxItem("q1", "question"));
    expect(h.effects.chime).toHaveBeenCalledTimes(1);
    // Every item still gets its own sticky toast.
    expect(h.effects.showToast).toHaveBeenCalledTimes(3);
    h.advance(3000);
    h.arrive(inboxItem("a3", "approval"));
    expect(h.effects.chime).toHaveBeenCalledTimes(2);
  });

  it("never plays for items that were open when the page loaded", () => {
    const existing = inboxItem("old", "approval");
    const h = harness([existing]);
    // A duplicate created event for a known item (e.g. replayed) stays silent.
    h.emit((s) => created(s, existing));
    expect(h.effects.chime).not.toHaveBeenCalled();
    expect(h.effects.showToast).not.toHaveBeenCalled();
    h.arrive(inboxItem("new", "approval"));
    expect(h.effects.chime).toHaveBeenCalledTimes(1);
  });

  it("knows the load-time items even when an event comes before the first sync", () => {
    const effects = fakeEffects();
    const attention = createAttention(effects);
    const existing = inboxItem("old", "question");
    const fresh = inboxItem("new", "approval");
    // The cache already holds the new item when its event is handed over.
    const snap = snapshot(11, [existing, fresh]);
    attention.onEvent(created(11, fresh), snap);
    attention.onEvent(created(12, existing), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledWith(fresh, { offerNotifications: false });
  });

  it("stays quiet with the sound setting off, but still shows the toast", () => {
    const h = harness([], { notifications: { sound: false } });
    h.arrive(inboxItem("a1", "approval"));
    expect(h.effects.chime).not.toHaveBeenCalled();
    expect(h.effects.showToast).toHaveBeenCalledTimes(1);
  });

  it("still chimes with toasts off, without a toast", () => {
    const h = harness([], { notifications: { toasts: false } });
    h.arrive(inboxItem("a1", "approval"));
    expect(h.effects.chime).toHaveBeenCalledTimes(1);
    expect(h.effects.showToast).not.toHaveBeenCalled();
  });
});

describe("sticky toast", () => {
  it("is dismissed when its item is resolved elsewhere", () => {
    const a1 = inboxItem("a1", "approval");
    const q1 = inboxItem("q1", "question");
    const h = harness();
    h.arrive(a1);
    h.arrive(q1);
    expect(h.effects.dismissToast).not.toHaveBeenCalled();
    h.close(a1);
    expect(h.effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(h.effects.dismissToast).toHaveBeenCalledWith("a1");
    h.close(q1, "dismissed");
    expect(h.effects.dismissToast).toHaveBeenLastCalledWith("q1");
    // Later snapshots don't dismiss again.
    h.arrive(inboxItem("p", "pr_review"));
    expect(h.effects.dismissToast).toHaveBeenCalledTimes(2);
  });

  it("survives a stale snapshot but not a newer one that dropped the item", () => {
    const effects = fakeEffects();
    const attention = createAttention(effects);
    const a1 = inboxItem("a1", "approval");
    attention.sync(snapshot(10, []), true);
    attention.onEvent(created(11, a1), snapshot(11, [a1]));
    attention.sync(snapshot(10, []), true);
    expect(effects.dismissToast).not.toHaveBeenCalled();
    // A reloaded snapshot (resync) that only lists open items.
    attention.sync(snapshot(20, []), true);
    expect(effects.dismissToast).toHaveBeenCalledWith("a1");
  });

  it("offers desktop notifications in one toast at a time", () => {
    const effects = fakeEffects(true);
    const h = harness([], { effects });
    const a1 = inboxItem("a1", "approval");
    h.arrive(a1);
    h.arrive(inboxItem("a2", "approval"));
    expect(effects.showToast).toHaveBeenNthCalledWith(1, a1, { offerNotifications: true });
    expect(effects.showToast.mock.calls[1]?.[1]).toEqual({ offerNotifications: false });
    // Once that toast closes unanswered, the next blocking item may carry the offer.
    h.close(a1);
    h.arrive(inboxItem("a3", "approval"));
    expect(effects.showToast.mock.calls[2]?.[1]).toEqual({ offerNotifications: true });
  });

  it("makes no offer when it may not", () => {
    const h = harness();
    h.arrive(inboxItem("a1", "approval"));
    expect(h.effects.showToast).toHaveBeenCalledWith(expect.anything(), {
      offerNotifications: false,
    });
  });
});

describe("favicon and title cues", () => {
  it("badge the favicon while any blocking item is open", () => {
    const a1 = inboxItem("a1", "approval");
    const h = harness();
    expect(h.effects.setFavicon).toHaveBeenLastCalledWith(false);
    h.arrive(inboxItem("p", "pr_review"));
    expect(h.effects.setFavicon).toHaveBeenLastCalledWith(false);
    h.arrive(a1);
    expect(h.effects.setFavicon).toHaveBeenLastCalledWith(true);
    h.close(a1);
    expect(h.effects.setFavicon).toHaveBeenLastCalledWith(false);
  });

  it("badge items already open at load, without a chime", () => {
    const h = harness([inboxItem("old", "question")]);
    expect(h.effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(h.effects.chime).not.toHaveBeenCalled();
  });

  it("flash the title only while unfocused, keeping the open count", () => {
    const a1 = inboxItem("a1", "approval");
    const h = harness([inboxItem("p", "pr_review")]);
    h.arrive(a1);
    expect(h.effects.setTitle).toHaveBeenLastCalledWith({ count: 2, flashing: false });
    h.focus(false);
    expect(h.effects.setTitle).toHaveBeenLastCalledWith({ count: 2, flashing: true });
    h.close(a1);
    expect(h.effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: false });
  });
});

const approvalTs = "2026-11-08T10:00:00.000Z";
const approvalExpiresTs = "2026-11-08T10:05:00.000Z";
const validHash = "a".repeat(64);

function toolApprovalRecord(
  approvalId: string,
  over: Partial<SessionToolApprovalRecord> = {},
): SessionToolApprovalRecord {
  return {
    approvalId,
    sessionId: "s1",
    turnId: "turn-1",
    provider: "claude",
    requestId: `req-${approvalId}`,
    toolName: "Bash",
    toolInput: {
      command: "echo SECRET_PROMPT_VALUE",
      file_path: "/private/prompt.txt",
    },
    riskLevel: "high",
    mobileApprovable: true,
    actionHash: validHash,
    status: "pending",
    createdAt: approvalTs,
    expiresAt: approvalExpiresTs,
    ...over,
  };
}

function approvalRequested(seq: number, rec: SessionToolApprovalRecord): EventEnvelope {
  return {
    seq,
    sessionId: rec.sessionId,
    ts: approvalTs,
    type: "session.tool_approval.requested",
    payload: {
      approvalId: rec.approvalId,
      sessionId: rec.sessionId,
      turnId: rec.turnId,
      provider: rec.provider,
      requestId: rec.requestId,
      toolName: rec.toolName,
      toolInput: rec.toolInput,
      riskLevel: rec.riskLevel,
      mobileApprovable: rec.mobileApprovable,
      actionHash: rec.actionHash,
      status: rec.status,
      createdAt: rec.createdAt,
      expiresAt: rec.expiresAt,
    },
  };
}

function approvalResolved(
  seq: number,
  rec: Pick<SessionToolApprovalRecord, "approvalId" | "sessionId">,
  status: ToolApprovalStatus = "approved",
): EventEnvelope {
  return {
    seq,
    sessionId: rec.sessionId,
    ts: approvalTs,
    type: "session.tool_approval.resolved",
    payload: {
      approvalId: rec.approvalId,
      sessionId: rec.sessionId,
      status,
      decision: status === "approved" ? "approve" : status === "denied" ? "deny" : null,
      decidedAt: approvalTs,
    },
  };
}

function toolEffects(canOffer = false) {
  return {
    ...fakeEffects(canOffer),
    setBadge: vi.fn(),
    notify: vi.fn(),
  };
}

describe("session tool approval attention", () => {
  it("badges initial pending approvals without chiming or toasting, and ignores replayed requested events", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const existing = toolApprovalRecord("apr-existing", { sessionId: "s-init" });
    const snap = snapshot(10, []);

    attention.sync(snap, true, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: false });
    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).not.toHaveBeenCalled();

    attention.onEvent(approvalRequested(11, existing), snap);
    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).not.toHaveBeenCalled();

    attention.sync(snap, false, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: true });
  });

  it("chimes once on live requested event, deduplicates duplicates, and keeps native notification free of private prompt info", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, [], { browser: true });
    const rec = toolApprovalRecord("apr-live", {
      sessionId: "s-target",
      toolName: "Bash",
      riskLevel: "high",
      toolInput: {
        command: "cat /secret/private-prompt.txt",
        prompt: "TOP_SECRET_USER_PROMPT",
      },
    });

    attention.sync(snap, false, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(approvalRequested(11, rec), snap);
    attention.onEvent(approvalRequested(12, rec), snap);

    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: true });

    const notifiedItem = effects.notify.mock.calls[0]?.[0] as InboxItem;
    expect(notifiedItem.id).toBe(toolApprovalInboxId("apr-live"));
    expect(attentionTarget(notifiedItem)).toEqual({
      to: "/sessions/$sessionId",
      params: { sessionId: "s-target" },
    });

    const nativeContent = nativeNotificationContent(notifiedItem);
    expect(nativeContent.title).toBe("Approval needed");
    expect(nativeContent.body).toBe("Bash (high)");
    expect(nativeContent.body).not.toContain("TOP_SECRET_USER_PROMPT");
    expect(nativeContent.body).not.toContain("private-prompt.txt");
  });

  it("preserves a live-requested approval across a late stale empty cache without losing badge or toast", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const rec = toolApprovalRecord("apr-late-empty", { sessionId: "s1" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(approvalRequested(11, rec), snap);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.dismissToast).not.toHaveBeenCalled();

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1001,
    });
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.dismissToast).not.toHaveBeenCalled();

    attention.sync(snap, true, {
      pendingToolApprovals: [rec],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1100,
    });
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 900,
    });
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.dismissToast).not.toHaveBeenCalled();
  });

  it("cleans up on resolution and prevents resurrection from a late stale cache", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const rec = toolApprovalRecord("apr-res", { sessionId: "s1" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, rec), snap);
    attention.onEvent(approvalResolved(12, rec, "approved"), snap);

    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-res"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 0, flashing: false });

    attention.sync(snap, true, {
      pendingToolApprovals: [rec],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1200,
    });
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 0, flashing: false });
  });

  it("ignores out-of-order requested and late cache after prior resolution with no ghost cues", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, [], { browser: true });
    const rec = toolApprovalRecord("apr-ooo", { sessionId: "s1" });

    attention.sync(snap, false, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(approvalResolved(12, rec, "denied"), snap);
    attention.onEvent(approvalRequested(11, rec), snap);
    attention.sync(snap, false, {
      pendingToolApprovals: [rec],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1300,
    });

    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 0, flashing: false });
  });

  it("rejects non-pending requested events and non-terminal resolved events", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const nonPending = toolApprovalRecord("apr-non-pending", { status: "approved" });
    const active = toolApprovalRecord("apr-active", { sessionId: "s1" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(approvalRequested(11, nonPending), snap);
    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);

    attention.onEvent(approvalRequested(12, active), snap);
    attention.onEvent(approvalResolved(13, active, "pending"), snap);
    expect(effects.dismissToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
  });

  it("isolates approvals across sessions and preserves existing inbox items", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const existingInbox = inboxItem("p-review", "pr_review", { sessionId: "s0" });
    const snap = snapshot(10, [existingInbox]);
    const a1 = toolApprovalRecord("apr-s1", { sessionId: "s1" });
    const a2 = toolApprovalRecord("apr-s2", { sessionId: "s2" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(approvalRequested(11, a1), snap);
    attention.onEvent(approvalRequested(12, a2), snap);
    expect(effects.setBadge).toHaveBeenLastCalledWith(3);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);

    attention.onEvent(approvalResolved(13, a1, "approved"), snap);
    expect(effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-s1"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);

    attention.onEvent(approvalResolved(14, a2, "expired"), snap);
    expect(effects.dismissToast).toHaveBeenLastCalledWith(toolApprovalInboxId("apr-s2"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: false });
  });

  it("reconciles stale live approvals after reconnect and clears everything on auth reset", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const missed = toolApprovalRecord("apr-missed", { sessionId: "s1" });
    const kept = toolApprovalRecord("apr-kept", { sessionId: "s2" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, missed), snap);
    attention.onEvent(approvalRequested(12, kept), snap);

    attention.reconcilePending();

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    expect(effects.dismissToast).not.toHaveBeenCalled();

    attention.sync(snap, true, {
      pendingToolApprovals: [kept],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
    });
    expect(effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-missed"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    attention.reset();
    expect(effects.dismissToast).toHaveBeenLastCalledWith(toolApprovalInboxId("apr-kept"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 0, flashing: false });
  });

  it("does not treat a failed pending-approvals fetch as resolution", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const cached = toolApprovalRecord("apr-cached", { sessionId: "s1" });
    const live = toolApprovalRecord("apr-live-err", { sessionId: "s2" });

    attention.sync(snap, true, {
      pendingToolApprovals: [cached],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, live), snap);
    attention.reconcilePending();

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: false,
      pendingToolApprovalsUpdatedAt: 2000,
    });

    expect(effects.dismissToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 2, flashing: false });
  });

  it("ignores pre-reconnect cache on reconcile and keeps post-reconnect live items", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const stale = toolApprovalRecord("apr-stale", { sessionId: "s1" });
    const freshLive = toolApprovalRecord("apr-after-reconnect", { sessionId: "s2" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, stale), snap);
    attention.reconcilePending();

    attention.sync(snap, true, {
      pendingToolApprovals: [stale],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(12, freshLive), snap);

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
    });

    expect(effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-stale"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
  });

  it("handles a live tool approval arriving before first sync and initial pending cache", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const existing = toolApprovalRecord("apr-preexisting", { sessionId: "s1" });
    const live = toolApprovalRecord("apr-early-live", { sessionId: "s2" });

    attention.onEvent(approvalRequested(11, live), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);

    attention.sync(snap, true, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);

    attention.onEvent(approvalRequested(12, existing), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
  });

  it("alerts once for a new approval discovered on reconnect refetch and ignores replayed requested events", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, [], { browser: true });
    const existing = toolApprovalRecord("apr-seed", { sessionId: "s1" });
    const missed = toolApprovalRecord("apr-during-disconnect", { sessionId: "s2" });

    const f1 = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
      pendingToolApprovalsFetchSeq: f1,
    });
    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).not.toHaveBeenCalled();
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    attention.reconcilePending();
    const f2 = attention.beginPendingFetch();
    attention.sync(snap, false, {
      pendingToolApprovals: [existing, missed],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
      pendingToolApprovalsFetchSeq: f2,
    });
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 2, flashing: true });

    attention.onEvent(approvalRequested(11, missed), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(1);

    const f3 = attention.beginPendingFetch();
    attention.sync(snap, false, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 3000,
      pendingToolApprovalsFetchSeq: f3,
    });
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-during-disconnect"));
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
  });

  it("keeps a live approval across an in-flight empty fetch started earlier, then clears it on a fresh fetch started after the event", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const rec = toolApprovalRecord("apr-lost-resolved", { sessionId: "s1" });

    const f1 = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
      pendingToolApprovalsFetchSeq: f1,
    });

    const inFlightFetch = attention.beginPendingFetch();
    attention.onEvent(approvalRequested(11, rec), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1500,
      pendingToolApprovalsFetchSeq: inFlightFetch,
    });
    expect(effects.dismissToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    const failedFreshFetch = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: false,
      pendingToolApprovalsUpdatedAt: 1900,
      pendingToolApprovalsFetchSeq: failedFreshFetch,
    });
    expect(effects.dismissToast).not.toHaveBeenCalled();
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    const afterResolveFetch = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
      pendingToolApprovalsFetchSeq: afterResolveFetch,
    });
    expect(effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-lost-resolved"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 0, flashing: false });

    attention.onEvent(approvalRequested(12, rec), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
  });

  it("ignores pre-reconnect and pre-reset in-flight fetches even when they finish with a newer timestamp", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const snap = snapshot(10, []);
    const preReconnect = toolApprovalRecord("apr-pre-reconnect", { sessionId: "s1" });
    const accountA = toolApprovalRecord("apr-account-a", { sessionId: "s2" });

    const f1 = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
      pendingToolApprovalsFetchSeq: f1,
    });
    attention.onEvent(approvalRequested(11, preReconnect), snap);

    const staleBeforeReconnect = attention.beginPendingFetch();
    attention.reconcilePending();

    attention.sync(snap, true, {
      pendingToolApprovals: [preReconnect],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
      pendingToolApprovalsFetchSeq: staleBeforeReconnect,
    });
    expect(effects.dismissToast).not.toHaveBeenCalled();

    const postReconnect = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
      pendingToolApprovalsFetchSeq: postReconnect,
    });
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-pre-reconnect"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);

    const inFlightBeforeReset = attention.beginPendingFetch();
    attention.reset();

    attention.sync(snap, true, {
      pendingToolApprovals: [accountA],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 3000,
      pendingToolApprovalsFetchSeq: inFlightBeforeReset,
    });
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);
  });
});
