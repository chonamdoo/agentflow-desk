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
import { fakeEffects, snapshot } from "./attention-fixtures";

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

function toolEffects(canOffer = false) {
  return {
    ...fakeEffects(canOffer),
    setBadge: vi.fn(),
    notify: vi.fn(),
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
