import type {
  EventEnvelope,
  InboxItem,
  SessionToolApprovalRecord,
  ToolApprovalStatus,
} from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { createAttention } from "@/lib/attention/attention";
import {
  attentionTarget,
  nativeNotificationContent,
  toolApprovalInboxId,
} from "@/lib/attention/blocking";
import { createChime } from "@/lib/attention/chime";
import { createWebPlatform } from "@/lib/platform";
import { created, fakeEffects, inboxItem, snapshot, updated } from "./attention-fixtures";

/**
 * Drive the attention logic the way the app does: apply each live event to the snapshot, hand
 * the event to `onEvent`, then `sync` with the new snapshot.
 */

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

function toolEffects(canOffer = false, notifyResult = true) {
  return {
    ...fakeEffects(canOffer),
    setBadge: vi.fn(),
    notify: vi.fn((_item: InboxItem) => notifyResult),
  };
}

describe("session tool approval attention", () => {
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
    expect(effects.showToast).not.toHaveBeenCalled();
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
    expect(nativeContent.title).toMatch(/^(Approval needed|승인 필요)$/);
    expect(nativeContent.body).toBe("Bash (high)");
    expect(nativeContent.body).not.toContain("TOP_SECRET_USER_PROMPT");
    expect(nativeContent.body).not.toContain("private-prompt.txt");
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
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 2, flashing: true });

    attention.onEvent(approvalRequested(11, missed), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).toHaveBeenCalledTimes(1);

    const f3 = attention.beginPendingFetch();
    attention.sync(snap, false, {
      pendingToolApprovals: [existing],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 3000,
      pendingToolApprovalsFetchSeq: f3,
    });
    expect(effects.dismissToast).not.toHaveBeenCalled();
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

  it("alerts for a new tool approval when the next turn repeats requestId in the same session", () => {
    const effects = toolEffects();
    const attention = createAttention(effects, { debounceMs: 0 });
    const snap = snapshot(10, [], { toasts: true, browser: true, sound: true });
    const turn1 = toolApprovalRecord("apr-turn-1", {
      sessionId: "s1",
      turnId: "t1",
      requestId: "req-1",
    });
    const turn2 = toolApprovalRecord("apr-turn-2", {
      sessionId: "s1",
      turnId: "t2",
      requestId: "req-1",
    });
    const turn3 = toolApprovalRecord("apr-turn-3", {
      sessionId: "s1",
      turnId: "t3",
      requestId: "req-1",
    });

    const f1 = attention.beginPendingFetch();
    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
      pendingToolApprovalsFetchSeq: f1,
    });

    attention.onEvent(approvalRequested(11, turn1), snap);
    attention.onEvent(
      {
        seq: 12,
        sessionId: turn1.sessionId,
        ts: approvalTs,
        type: "session.tool_approval.resolved",
        payload: {
          approvalId: turn1.approvalId,
          sessionId: turn1.sessionId,
          turnId: turn1.turnId,
          provider: turn1.provider,
          requestId: turn1.requestId,
          status: "approved",
          decision: "approve",
          decidedAt: approvalTs,
        },
      },
      snap,
    );
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(false);
    expect(effects.setBadge).toHaveBeenLastCalledWith(0);

    attention.onEvent(approvalRequested(13, turn2), snap);
    expect(effects.chime).toHaveBeenCalledTimes(2);
    expect(effects.showToast).toHaveBeenCalledTimes(2);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
    expect(effects.setTitle).toHaveBeenLastCalledWith({ count: 1, flashing: false });

    attention.reconcilePending();
    const f2 = attention.beginPendingFetch();
    attention.sync(snap, false, {
      pendingToolApprovals: [turn2, turn3],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 2000,
      pendingToolApprovalsFetchSeq: f2,
    });
    expect(effects.chime).toHaveBeenCalledTimes(3);
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.setBadge).toHaveBeenLastCalledWith(2);

    attention.onEvent(
      {
        seq: 14,
        sessionId: turn2.sessionId,
        ts: approvalTs,
        type: "session.tool_approval.resolved",
        payload: {
          approvalId: turn2.approvalId,
          sessionId: turn2.sessionId,
          turnId: turn2.turnId,
          provider: turn2.provider,
          requestId: turn2.requestId,
          status: "denied",
          decision: "deny",
          decidedAt: approvalTs,
        },
      },
      snap,
    );
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-turn-2"));
    expect(effects.dismissToast).not.toHaveBeenCalledWith(toolApprovalInboxId("apr-turn-3"));
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);
  });

  it("suppresses delayed inbox.created after uncached remote tool_approval.resolved and dismisses cross-id toasts", () => {
    const effects = toolEffects();
    const attention = createAttention(effects, { debounceMs: 0 });
    const snap = snapshot(10, [], { toasts: true, browser: true, sound: true });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });

    attention.onEvent(
      {
        seq: 11,
        sessionId: "s1",
        ts: approvalTs,
        type: "session.tool_approval.resolved",
        payload: {
          approvalId: "apr-1",
          sessionId: "s1",
          turnId: "t1",
          provider: "claude",
          requestId: "req-1",
          status: "approved",
          decision: "approve",
          decidedAt: approvalTs,
        },
      },
      snap,
    );

    const delayedInbox = inboxItem("inb-1", "approval", {
      sessionId: "s1",
      requestId: "req-1",
      status: "open",
    });
    attention.onEvent(
      created(12, delayedInbox),
      snapshot(12, [delayedInbox], snap.settings.notifications),
    );
    expect(effects.chime).not.toHaveBeenCalled();
    expect(effects.showToast).not.toHaveBeenCalled();
    expect(effects.notify).not.toHaveBeenCalled();

    const nextTurnApproval = toolApprovalRecord("apr-2", {
      sessionId: "s1",
      turnId: "t2",
      requestId: "req-1",
    });
    attention.onEvent(approvalRequested(13, nextTurnApproval), snap);
    expect(effects.chime).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    const openInbox = inboxItem("inb-open", "approval", {
      sessionId: "s2",
      requestId: "req-cross-1",
      status: "open",
    });
    attention.onEvent(
      created(14, openInbox),
      snapshot(14, [openInbox], snap.settings.notifications),
    );
    expect(effects.showToast).toHaveBeenCalledTimes(2);
    attention.onEvent(
      {
        seq: 15,
        sessionId: "s2",
        ts: approvalTs,
        type: "session.tool_approval.resolved",
        payload: {
          approvalId: "apr-cross-1",
          sessionId: "s2",
          requestId: "req-cross-1",
          status: "approved",
          decision: "approve",
          decidedAt: approvalTs,
        },
      },
      snapshot(15, [openInbox], snap.settings.notifications),
    );
    expect(effects.dismissToast).toHaveBeenCalledWith("inb-open");

    const openApproval = toolApprovalRecord("apr-cross-2", {
      sessionId: "s3",
      requestId: "req-cross-2",
    });
    attention.onEvent(approvalRequested(16, openApproval), snap);
    const resolvedInbox = inboxItem("inb-cross-2", "approval", {
      sessionId: "s3",
      requestId: "req-cross-2",
      status: "resolved",
    });
    attention.onEvent(
      updated(17, resolvedInbox),
      snapshot(17, [resolvedInbox], snap.settings.notifications),
    );
    expect(effects.dismissToast).toHaveBeenCalledWith(toolApprovalInboxId("apr-cross-2"));
  });
});

describe("visible question toast suppression", () => {
  it("suppresses and dismisses only the matching sessionId and requestId", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const matching = inboxItem("inb-q-match", "question", {
      sessionId: "s1",
      requestId: "req-1",
    });
    const pmWorkQuestion = inboxItem("inb-q-wreq", "question", {
      sessionId: "s1",
      requestId: "wreq-1",
    });
    const otherSession = inboxItem("inb-q-other", "question", {
      sessionId: "s2",
      requestId: "req-1",
    });

    attention.sync(snapshot(1, []), true);
    attention.onEvent(created(2, pmWorkQuestion), snapshot(2, [pmWorkQuestion]));
    attention.onEvent(created(3, otherSession), snapshot(3, [pmWorkQuestion, otherSession]));
    attention.onEvent(created(4, matching), snapshot(4, [pmWorkQuestion, otherSession, matching]));
    expect(effects.showToast).toHaveBeenCalledTimes(3);

    attention.setVisibleQuestion({ sessionId: "s1", requestId: "req-1" });
    expect(effects.dismissToast).toHaveBeenCalledTimes(1);
    expect(effects.dismissToast).toHaveBeenCalledWith("inb-q-match");

    const laterMatching = inboxItem("inb-q-match-2", "question", {
      sessionId: "s1",
      requestId: "req-1",
    });
    attention.onEvent(
      created(5, laterMatching),
      snapshot(5, [pmWorkQuestion, otherSession, matching, laterMatching]),
    );
    expect(effects.showToast).toHaveBeenCalledTimes(3);

    const laterPm = inboxItem("inb-q-wreq-2", "question", {
      sessionId: "s1",
      requestId: "wreq-2",
    });
    attention.onEvent(
      created(6, laterPm),
      snapshot(6, [pmWorkQuestion, otherSession, matching, laterMatching, laterPm]),
    );
    expect(effects.showToast).toHaveBeenCalledTimes(4);
    expect(effects.showToast).toHaveBeenLastCalledWith(laterPm, { offerNotifications: false });
  });

  it("keeps question toast when no question card is rendered on the session", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const historyHidden = inboxItem("inb-q-history", "question", {
      sessionId: "s1",
      requestId: "req-1",
    });

    attention.sync(snapshot(1, []), true);
    attention.setVisibleQuestion(null);
    attention.onEvent(created(2, historyHidden), snapshot(2, [historyHidden]));
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledWith(historyHidden, { offerNotifications: false });
    expect(effects.dismissToast).not.toHaveBeenCalled();
  });

  it("preserves question toast for a different session even with the same requestId", () => {
    const effects = toolEffects();
    const attention = createAttention(effects);
    const other = inboxItem("inb-q-s2", "question", {
      sessionId: "s2",
      requestId: "req-shared",
    });

    attention.sync(snapshot(1, []), true);
    attention.setVisibleQuestion({ sessionId: "s1", requestId: "req-shared" });
    attention.onEvent(created(2, other), snapshot(2, [other]));
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledWith(other, { offerNotifications: false });
    expect(effects.dismissToast).not.toHaveBeenCalled();
  });
});

describe("web delivery channel coordination (#4743)", () => {
  it("prioritizes in-app on active window and avoids overlap on inactive window when system request succeeds", () => {
    const effects = toolEffects(false, true);
    const attention = createAttention(effects, { debounceMs: 0 });
    const snap = snapshot(10, [], { toasts: true, browser: true, sound: true });
    const activeRec = toolApprovalRecord("apr-active", { sessionId: "s1" });
    const bgRec = toolApprovalRecord("apr-bg", { sessionId: "s2" });

    attention.sync(snap, true, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, activeRec), snap);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(0);
    expect(effects.chime).toHaveBeenCalledTimes(1);

    attention.sync(snap, false);
    attention.onEvent(approvalRequested(12, bgRec), snap);
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.chime).toHaveBeenCalledTimes(2);
  });

  it("falls back to in-app on inactive window only when in-app is allowed and system request fails", () => {
    const allowedEffects = toolEffects(false, false);
    const allowed = createAttention(allowedEffects, { debounceMs: 0 });
    const allowedSnap = snapshot(10, [], { toasts: true, browser: true, sound: true });
    const rec1 = toolApprovalRecord("apr-fallback-allowed", { sessionId: "s1" });

    allowed.sync(allowedSnap, false);
    allowed.onEvent(approvalRequested(11, rec1), allowedSnap);
    expect(allowedEffects.notify).toHaveBeenCalledTimes(1);
    expect(allowedEffects.showToast).toHaveBeenCalledTimes(1);
    expect(allowedEffects.chime).toHaveBeenCalledTimes(1);

    const blockedEffects = toolEffects(false, false);
    const blocked = createAttention(blockedEffects, { debounceMs: 0 });
    const blockedSnap = snapshot(10, [], { toasts: false, browser: true, sound: false });
    const rec2 = toolApprovalRecord("apr-fallback-disallowed", { sessionId: "s2" });

    blocked.sync(blockedSnap, false);
    blocked.onEvent(approvalRequested(12, rec2), blockedSnap);
    expect(blockedEffects.notify).toHaveBeenCalledTimes(1);
    expect(blockedEffects.showToast).toHaveBeenCalledTimes(0);
    expect(blockedEffects.chime).toHaveBeenCalledTimes(0);
  });

  it("applies the same delivery rules to blocking inbox.created items and deduplicates matching approval events", () => {
    let clock = 1_000;
    const effects = toolEffects(false, true);
    const attention = createAttention(effects, { debounceMs: 3_000, now: () => clock });
    const snap = snapshot(10, [], { toasts: true, browser: true, sound: true });
    const question = inboxItem("inb-q-bg", "question", { sessionId: "s1", requestId: "req-q1" });

    attention.sync(snap, false);
    attention.onEvent(
      created(11, question),
      snapshot(11, [question], { toasts: true, browser: true, sound: true }),
    );
    expect(effects.notify).toHaveBeenCalledTimes(1);
    expect(effects.showToast).toHaveBeenCalledTimes(0);
    expect(effects.chime).toHaveBeenCalledTimes(1);

    clock += 5_000;
    const rec = toolApprovalRecord("apr-dedup", { sessionId: "s2", requestId: "req-shared-1" });
    attention.sync(snap, true);
    attention.onEvent(approvalRequested(12, rec), snap);
    expect(effects.chime).toHaveBeenCalledTimes(2);
    expect(effects.showToast).toHaveBeenCalledTimes(1);

    clock += 5_000;
    const matchingInbox = inboxItem("inbox:apr-dedup", "approval", {
      sessionId: "s2",
      requestId: "req-shared-1",
    });
    attention.onEvent(
      created(13, matchingInbox),
      snapshot(13, [matchingInbox], { toasts: true, browser: true, sound: true }),
    );
    expect(effects.chime).toHaveBeenCalledTimes(2);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(1);
  });

  it("suppresses sound when off, preserves waiting cues when all channels are off, and never replays after remote resolution", () => {
    const effects = toolEffects(false, true);
    const attention = createAttention(effects, { debounceMs: 0 });
    const allOff = snapshot(10, [], { toasts: false, browser: false, sound: false });
    const rec = toolApprovalRecord("apr-silent", { sessionId: "s1", requestId: "req-silent" });

    attention.sync(allOff, false, {
      pendingToolApprovals: [],
      pendingToolApprovalsLoaded: true,
      pendingToolApprovalsUpdatedAt: 1000,
    });
    attention.onEvent(approvalRequested(11, rec), allOff);
    expect(effects.chime).toHaveBeenCalledTimes(0);
    expect(effects.showToast).toHaveBeenCalledTimes(0);
    expect(effects.notify).toHaveBeenCalledTimes(0);
    expect(effects.setFavicon).toHaveBeenLastCalledWith(true);
    expect(effects.setBadge).toHaveBeenLastCalledWith(1);

    const freshDefault = snapshot(12, [], { toasts: true, browser: false, sound: false });
    const recFresh = toolApprovalRecord("apr-fresh-install", {
      sessionId: "s2",
      requestId: "req-fresh",
    });
    attention.onEvent(approvalRequested(13, recFresh), freshDefault);
    expect(effects.chime).toHaveBeenCalledTimes(0);
    expect(effects.notify).toHaveBeenCalledTimes(0);
    expect(effects.showToast).toHaveBeenCalledTimes(1);

    const remoteResolved = inboxItem("inb-remote", "approval", {
      status: "resolved",
      sessionId: "s3",
      requestId: "req-remote",
    });
    const soundOn = snapshot(14, [remoteResolved], { toasts: true, browser: true, sound: true });
    attention.onEvent(updated(14, remoteResolved), soundOn);
    attention.onEvent(
      approvalRequested(
        15,
        toolApprovalRecord("apr-remote", { sessionId: "s3", requestId: "req-remote" }),
      ),
      soundOn,
    );
    expect(effects.chime).toHaveBeenCalledTimes(0);
    expect(effects.showToast).toHaveBeenCalledTimes(1);
    expect(effects.notify).toHaveBeenCalledTimes(0);
  });

  it("counts a two-note chime as one signal and deduplicates concurrent suspended resume plays", async () => {
    let masterConnections = 0;
    let oscillatorStarts = 0;
    const pending: { resume?: () => void } = {};
    class FakeAudioContext {
      state: AudioContextState = "suspended";
      currentTime = 0;
      destination = { isDestination: true };
      resume() {
        return new Promise<void>((resolve) => {
          pending.resume = () => {
            this.state = "running";
            resolve();
          };
        });
      }
      createGain() {
        return {
          gain: { value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} },
          connect(node: unknown) {
            if (node && typeof node === "object" && "isDestination" in node) {
              masterConnections += 1;
            }
            return node;
          },
        };
      }
      createOscillator() {
        return {
          type: "sine",
          frequency: { setValueAtTime() {} },
          connect(node: unknown) {
            return node;
          },
          start() {
            oscillatorStarts += 1;
          },
          stop() {},
        };
      }
    }

    const chime = createChime(
      () => FakeAudioContext as unknown as new () => AudioContext,
      () => 100,
    );
    chime.unlock();
    chime.play();
    chime.play();
    expect(pending.resume).toBeDefined();
    pending.resume?.();
    await Promise.resolve();
    await Promise.resolve();

    expect(masterConnections).toBe(1);
    expect(oscillatorStarts).toBe(2);
  });

  it("refreshes the pending resume deadline when a newer chime arrives during a slow resume", async () => {
    let clock = 0;
    let masterConnections = 0;
    let oscillatorStarts = 0;
    const pending: { resume?: () => void } = {};
    class FakeAudioContext {
      state: AudioContextState = "suspended";
      currentTime = 0;
      destination = { isDestination: true };
      resume() {
        return new Promise<void>((resolve) => {
          pending.resume = () => {
            this.state = "running";
            resolve();
          };
        });
      }
      createGain() {
        return {
          gain: { value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} },
          connect(node: unknown) {
            if (node && typeof node === "object" && "isDestination" in node) {
              masterConnections += 1;
            }
            return node;
          },
        };
      }
      createOscillator() {
        return {
          type: "sine",
          frequency: { setValueAtTime() {} },
          connect(node: unknown) {
            return node;
          },
          start() {
            oscillatorStarts += 1;
          },
          stop() {},
        };
      }
    }

    const chime = createChime(
      () => FakeAudioContext as unknown as new () => AudioContext,
      () => clock,
    );
    chime.unlock();
    chime.play();
    clock = 5000;
    chime.play();
    clock = 5200;
    pending.resume?.();
    await Promise.resolve();
    await Promise.resolve();

    expect(masterConnections).toBe(1);
    expect(oscillatorStarts).toBe(2);

    const stalePending: { resume?: () => void } = {};
    let stalePlays = 0;
    let staleClock = 0;
    class StaleAudioContext extends FakeAudioContext {
      override resume() {
        return new Promise<void>((resolve) => {
          stalePending.resume = () => {
            this.state = "running";
            resolve();
          };
        });
      }
      override createGain() {
        return {
          gain: { value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} },
          connect(node: unknown) {
            if (node && typeof node === "object" && "isDestination" in node) {
              stalePlays += 1;
            }
            return node;
          },
        };
      }
    }

    const staleChime = createChime(
      () => StaleAudioContext as unknown as new () => AudioContext,
      () => staleClock,
    );
    staleChime.unlock();
    staleChime.play();
    staleClock = 5200;
    stalePending.resume?.();
    await Promise.resolve();
    await Promise.resolve();

    expect(stalePlays).toBe(0);
  });

  it("returns whether createWebPlatform().notify succeeded across granted, denied, unsupported, and throwing Notification", () => {
    const previous = globalThis.Notification;
    try {
      class GrantedNotification {
        static permission: NotificationPermission = "granted";
        onclick: (() => void) | null = null;
        close() {}
      }
      vi.stubGlobal("Notification", GrantedNotification);
      expect(createWebPlatform().notify("Title", { body: "Body" })).toBe(true);

      const DeniedNotification = Object.assign(vi.fn(), { permission: "denied" });
      vi.stubGlobal("Notification", DeniedNotification);
      expect(createWebPlatform().notify("Title", { body: "Body" })).toBe(false);

      class ThrowingNotification {
        static permission: NotificationPermission = "granted";
        constructor() {
          throw new TypeError("Illegal constructor");
        }
      }
      vi.stubGlobal("Notification", ThrowingNotification);
      expect(createWebPlatform().notify("Title", { body: "Body" })).toBe(false);

      vi.stubGlobal("Notification", undefined);
      expect(createWebPlatform().notificationPermission()).toBe("unsupported");
      expect(createWebPlatform().notify("Title", { body: "Body" })).toBe(false);
    } finally {
      vi.stubGlobal("Notification", previous);
    }
  });
});
