import { describe, expect, it } from "vitest";
import {
  isEncryptedRemoteExposureAllowed,
  REMOTE_ENCRYPTED_CAPABILITY_ID,
  RemoteContinuityLifecycle,
} from "../src/lib/remote/remote-continuity-lifecycle";

describe("RemoteContinuityLifecycle", () => {
  it("keeps encrypted-remote hidden unless opt-in, server capability, and verification all pass", () => {
    const availableCaps = {
      schema: 1,
      items: { [REMOTE_ENCRYPTED_CAPABILITY_ID]: { state: "available" } },
    };
    expect(
      isEncryptedRemoteExposureAllowed({
        optInEnabled: false,
        capabilities: availableCaps,
        requiredVerificationPassed: true,
      }),
    ).toBe(false);
    expect(
      isEncryptedRemoteExposureAllowed({
        optInEnabled: true,
        capabilities: {
          schema: 1,
          items: { [REMOTE_ENCRYPTED_CAPABILITY_ID]: { state: "unavailable", reason: "disabled" } },
        },
        requiredVerificationPassed: true,
      }),
    ).toBe(false);
    expect(
      isEncryptedRemoteExposureAllowed({
        optInEnabled: true,
        capabilities: { schema: 2, items: availableCaps.items },
        requiredVerificationPassed: true,
      }),
    ).toBe(false);
    expect(
      isEncryptedRemoteExposureAllowed({
        optInEnabled: true,
        capabilities: availableCaps,
        requiredVerificationPassed: false,
      }),
    ).toBe(false);
    expect(
      isEncryptedRemoteExposureAllowed({
        optInEnabled: true,
        capabilities: availableCaps,
        requiredVerificationPassed: true,
      }),
    ).toBe(true);

    const lifecycle = new RemoteContinuityLifecycle({ hostId: "https://host-a.example" });
    expect(lifecycle.canExposeEncryptedRemote()).toBe(false);
    expect(lifecycle.getAdapter().isEnabled()).toBe(false);
  });

  it("separates network change from relay disconnect and blocks auto-resend on background return", () => {
    const lifecycle = new RemoteContinuityLifecycle({ hostId: "https://host-a.example" });
    lifecycle.onRelayConnected();
    lifecycle.recordReadCursor({ wsSeq: 42, agUiLastEventId: "r:1,g:10", uiApplied: true });
    const reqToken = lifecycle.captureRequestToken();

    const netOutcome = lifecycle.onNetworkChanged("cellular");
    expect(netOutcome.treatedAsRevocation).toBe(false);
    expect(netOutcome.treatedAsUserAbort).toBe(false);
    expect(netOutcome.autoResendMutations).toEqual([]);
    expect(lifecycle.shouldAcceptResponse(reqToken)).toEqual({ accept: true });

    const dropOutcome = lifecycle.onRelayDisconnected(1000);
    expect(dropOutcome.readRecoveryPending).toBe(true);
    expect(dropOutcome.calledAbort).toBe(false);
    expect(dropOutcome.calledHoldDisconnect).toBe(false);
    expect(dropOutcome.autoResendMutations).toEqual([]);
    expect(lifecycle.shouldAcceptResponse(reqToken)).toEqual({
      accept: false,
      reason: "stale_epoch",
    });

    const bgOutcome = lifecycle.onBackgroundReturn();
    expect(bgOutcome.shouldRecoverReads).toBe(true);
    expect(bgOutcome.autoResendMutations).toEqual([]);
    expect(bgOutcome.readPlan?.wsFromSeq).toBe(42);
    expect(bgOutcome.readPlan?.agUiLastEventId).toBe("r:1,g:10");
  });

  it("discards late responses after host switch and resets verification and cursors", () => {
    const lifecycle = new RemoteContinuityLifecycle({
      hostId: "https://host-a.example",
      optInEnabled: true,
      requiredVerificationPassed: true,
    });
    lifecycle.updateAvailability({
      capabilities: {
        schema: 1,
        items: { [REMOTE_ENCRYPTED_CAPABILITY_ID]: { state: "available" } },
      },
    });
    expect(lifecycle.canExposeEncryptedRemote()).toBe(true);
    lifecycle.updateAvailability({ capabilities: undefined });
    expect(lifecycle.canExposeEncryptedRemote()).toBe(false);
    lifecycle.updateAvailability({
      capabilities: {
        schema: 1,
        items: { [REMOTE_ENCRYPTED_CAPABILITY_ID]: { state: "available" } },
      },
    });
    expect(lifecycle.canExposeEncryptedRemote()).toBe(true);
    lifecycle.recordReadCursor({ wsSeq: 500, uiApplied: true });
    expect(lifecycle.resetReadCursorOnResync(3)).toBe(true);
    expect(lifecycle.snapshot().lastWsSeq).toBe(3);
    lifecycle.recordReadCursor({ wsSeq: 12, uiApplied: true });
    const hostAToken = lifecycle.captureRequestToken();
    expect(lifecycle.registerMutation("send_message", "msg-1", hostAToken).accepted).toBe(true);

    const switched = lifecycle.onHostSwitched("https://host-b.example", 2000);
    expect(switched.encryptedRemoteExposed).toBe(false);
    expect(switched.serverCapabilityAvailable).toBe(false);
    expect(switched.requiredVerificationPassed).toBe(false);
    expect(switched.lastWsSeq).toBe(0);
    expect(switched.inFlightMutationCount).toBe(0);
    expect(lifecycle.shouldAcceptResponse(hostAToken)).toEqual({
      accept: false,
      reason: "stale_host",
    });
    expect(lifecycle.settleMutation("send_message", "msg-1", hostAToken)).toBe(false);
  });

  it("deduplicates mutations without allowing auto-retry and clears state on revocation", () => {
    const lifecycle = new RemoteContinuityLifecycle({ hostId: "https://host-a.example" });
    const token = lifecycle.captureRequestToken();

    const first = lifecycle.registerMutation("send_message", "cmsg-1", token);
    expect(first.accepted).toBe(true);
    expect(first.autoRetryAllowed).toBe(false);
    expect(first.idempotencyContractExists).toBe(true);

    const duplicateInFlight = lifecycle.registerMutation("send_message", "cmsg-1", token);
    expect(duplicateInFlight.accepted).toBe(false);
    expect(duplicateInFlight.reason).toBe("duplicate_in_flight");

    expect(lifecycle.settleMutation("send_message", "cmsg-1", token)).toBe(true);
    const duplicateSettled = lifecycle.registerMutation("send_message", "cmsg-1", token);
    expect(duplicateSettled.accepted).toBe(false);
    expect(duplicateSettled.reason).toBe("duplicate_settled");

    const approveA = lifecycle.registerMutation("approve", undefined, token);
    const approveB = lifecycle.registerMutation("approve", undefined, token);
    expect(approveA.accepted).toBe(true);
    expect(approveB.accepted).toBe(true);
    expect(approveA.mutationKey).not.toBe(approveB.mutationKey);
    expect(approveA.idempotencyContractExists).toBe(false);
    expect(approveA.autoRetryAllowed).toBe(false);

    lifecycle.onRelayDisconnected(2500);
    expect(lifecycle.snapshot().inFlightMutationCount).toBe(0);
    expect(lifecycle.snapshot().unknownOutcomeMutationCount).toBe(2);
    const retryAfterDisconnect = lifecycle.registerMutation(
      "approve",
      undefined,
      undefined,
      "req-1",
    );
    expect(retryAfterDisconnect.accepted).toBe(true);
    expect(lifecycle.markMutationUnknown(retryAfterDisconnect.mutationKey)).toBe(true);
    expect(lifecycle.snapshot().unknownOutcomeMutationCount).toBe(3);

    lifecycle.recordReadCursor({ wsSeq: 7, uiApplied: true });
    const revoked = lifecycle.onPermissionRevoked(3000);
    expect(revoked.revoked).toBe(true);
    expect(revoked.clearedReadState).toBe(true);
    expect(revoked.clearedMutations).toBe(true);
    expect(lifecycle.shouldAcceptResponse(token)).toEqual({ accept: false, reason: "revoked" });
    expect(lifecycle.onBackgroundReturn().shouldRecoverReads).toBe(false);
    expect(lifecycle.getAdapter().isRevoked()).toBe(true);
  });
});
