import { describe, expect, it, vi } from "vitest";
import { WakeProvenanceRecorder } from "../src/af/wake-provenance";
import {
  assertExternalProvenanceAllowsAction,
  EXTERNAL_ALLOWED_ACTIONS,
  EXTERNAL_FORBIDDEN_VERBS,
  type ExternalWebhookEvent,
  SignedWebhookIngress,
  signWebhookPayload,
  type WebhookPreFilterResult,
  type WebhookProvider,
} from "../src/channels/webhook-ingress";

const TEST_SECRET = "whsec_test_signing_key_32_bytes_ok";
const ROTATED_SECRET = "whsec_rotated_signing_key_32_bytes";

function buildSignedRequest(opts: {
  readonly provider?: WebhookProvider;
  readonly secret?: string;
  readonly timestampSec: number;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly rawBody: string | Buffer;
  readonly signatureOverride?: string;
}) {
  const provider = opts.provider ?? "github";
  const signature =
    opts.signatureOverride ??
    signWebhookPayload({
      secret: opts.secret ?? TEST_SECRET,
      provider,
      timestampSec: opts.timestampSec,
      deliveryId: opts.deliveryId,
      eventType: opts.eventType,
      rawBody: opts.rawBody,
    });
  return {
    provider,
    headers: {
      "X-Webhook-Timestamp": String(opts.timestampSec),
      "X-Webhook-Signature": signature,
      "X-Webhook-Delivery-Id": opts.deliveryId,
      "X-Webhook-Event": opts.eventType,
    },
    rawBody: opts.rawBody,
  };
}

describe("P3 Signed External Webhook & Event Ingress (P2-B3, CONTRACTS §18.4)", () => {
  it("binds provider, timestamp, deliveryId, eventType, and raw bytes in HMAC-SHA256 and rejects missing/tampered/swapped headers with 401 without poisoning dedup", async () => {
    const nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = Math.floor(nowMs / 1_000);
    const onAccepted = vi.fn();
    const ingress = new SignedWebhookIngress({
      sources: [{ provider: "github", signingSecrets: [TEST_SECRET] }],
      onAccepted,
      now: () => nowMs,
    });

    const rawBody = JSON.stringify({ action: "opened", issue: { number: 42 } });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec),
          "X-Webhook-Delivery-Id": "del-unauth-1",
          "X-Webhook-Event": "issues",
        },
        rawBody,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec,
          deliveryId: "del-unauth-1",
          eventType: "issues",
          rawBody,
          signatureOverride: "sha256=deadbeef",
        }),
      ),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest(
        buildSignedRequest({
          secret: ROTATED_SECRET,
          timestampSec: nowSec,
          deliveryId: "del-unauth-1",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    const validSig = signWebhookPayload({
      secret: TEST_SECRET,
      provider: "github",
      timestampSec: nowSec,
      deliveryId: "del-unauth-1",
      eventType: "issues",
      rawBody,
    });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec),
          "X-Webhook-Signature": validSig,
          "X-Webhook-Delivery-Id": "del-unauth-1",
          "X-Webhook-Event": "issues",
        },
        rawBody: `${rawBody} `,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec + 1),
          "X-Webhook-Signature": validSig,
          "X-Webhook-Delivery-Id": "del-unauth-1",
          "X-Webhook-Event": "issues",
        },
        rawBody,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec),
          "X-Webhook-Signature": validSig,
          "X-Webhook-Delivery-Id": "del-swapped-replay",
          "X-Webhook-Event": "issues",
        },
        rawBody,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec),
          "X-Webhook-Signature": validSig,
          "X-Webhook-Delivery-Id": "del-unauth-1",
          "X-Webhook-Event": "pull_request",
        },
        rawBody,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    const validAfterFailedProbes = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "del-unauth-1",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(validAfterFailedProbes.accepted).toBe(true);
    expect(validAfterFailedProbes.outcome).toBe("dispatched");
    expect(onAccepted).toHaveBeenCalledTimes(1);
  });

  it("rejects stale/future replays, rejects cross-provider signature replay with shared secret, deduplicates completed deliveries, returns 409 on concurrent in-flight retry, allows retry after transient error, and supports secret rotation", async () => {
    let nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = () => Math.floor(nowMs / 1_000);
    const received: ExternalWebhookEvent[] = [];
    let failOnce = true;
    const concurrentGate = Promise.withResolvers<void>();

    const ingress = new SignedWebhookIngress({
      sources: [
        { provider: "github", signingSecrets: [TEST_SECRET, ROTATED_SECRET] },
        { provider: "linear", signingSecrets: [ROTATED_SECRET] },
      ],
      maxReplaySkewSeconds: 300,
      maxFutureSkewSeconds: 60,
      maxSeenDeliveries: 3,
      onAccepted: async (event) => {
        if (event.deliveryId === "del-transient" && failOnce) {
          failOnce = false;
          throw new Error("transient_downstream_failure");
        }
        if (event.deliveryId === "del-concurrent") {
          await concurrentGate.promise;
        }
        received.push(event);
      },
      now: () => nowMs,
    });

    const rawBody = JSON.stringify({ action: "opened", id: "iss-1" });

    const githubSignedWithSharedSecret = signWebhookPayload({
      secret: ROTATED_SECRET,
      provider: "github",
      timestampSec: nowSec(),
      deliveryId: "del-cross-provider",
      eventType: "issues",
      rawBody,
    });
    await expect(
      ingress.ingest({
        provider: "linear",
        headers: {
          "X-Webhook-Timestamp": String(nowSec()),
          "X-Webhook-Signature": githubSignedWithSharedSecret,
          "X-Webhook-Delivery-Id": "del-cross-provider",
          "X-Webhook-Event": "issues",
        },
        rawBody,
      }),
    ).rejects.toMatchObject({ status: 401, code: "invalid_webhook_signature" });

    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec() - 301,
          deliveryId: "del-stale",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toMatchObject({ status: 401, code: "webhook_timestamp_out_of_window" });

    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec() + 61,
          deliveryId: "del-future",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toMatchObject({ status: 401, code: "webhook_timestamp_out_of_window" });

    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec(),
          deliveryId: "del-transient",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toThrowError("transient_downstream_failure");

    const retryAfterFailure = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec(),
        deliveryId: "del-transient",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(retryAfterFailure.accepted).toBe(true);
    expect(retryAfterFailure.outcome).toBe("dispatched");

    const firstConcurrentPromise = ingress.ingest(
      buildSignedRequest({
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-concurrent",
        eventType: "issues",
        rawBody,
      }),
    );
    await expect(
      ingress.ingest(
        buildSignedRequest({
          secret: ROTATED_SECRET,
          timestampSec: nowSec(),
          deliveryId: "del-concurrent",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toMatchObject({ status: 409, code: "webhook_delivery_in_flight" });

    concurrentGate.resolve();
    const firstConcurrentResult = await firstConcurrentPromise;
    expect(firstConcurrentResult.outcome).toBe("dispatched");

    const dupAfterDone = await ingress.ingest(
      buildSignedRequest({
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-concurrent",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(dupAfterDone.outcome).toBe("duplicate");
    expect(dupAfterDone.dispatched).toBe(false);

    const sameDeliveryOtherProvider = await ingress.ingest(
      buildSignedRequest({
        provider: "linear",
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-concurrent",
        eventType: "Issue",
        rawBody,
      }),
    );
    expect(sameDeliveryOtherProvider.accepted).toBe(true);
    expect(received).toHaveLength(3);

    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec(),
          deliveryId: "del-4-overflow",
          eventType: "issues",
          rawBody,
        }),
      ),
    ).rejects.toMatchObject({ status: 429, code: "webhook_dedup_capacity_exceeded" });

    nowMs += 10 * 60_000;
    const afterWindowPrune = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec(),
        deliveryId: "del-after-prune",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(afterWindowPrune.accepted).toBe(true);
  });

  it("deep-freezes events, tags them with WakeProvenance external, and proves WakeProvenanceRecorder blocks start_session while allowing read/proposal actions (CONTRACTS §18.4)", async () => {
    const nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = Math.floor(nowMs / 1_000);
    const ingress = new SignedWebhookIngress({
      sources: [{ provider: "sentry", signingSecrets: [TEST_SECRET] }],
      now: () => nowMs,
    });

    const result = await ingress.ingest(
      buildSignedRequest({
        provider: "sentry",
        timestampSec: nowSec,
        deliveryId: "sentry-evt-99",
        eventType: "issue.created",
        rawBody: JSON.stringify({ level: "error", issue: { number: 7, tags: ["prod"] } }),
      }),
    );
    expect(result.outcome).toBe("dispatched");
    if (result.outcome !== "dispatched") {
      throw new Error("Expected dispatched event");
    }

    const { provenance, wakeContext, payload } = result.event;
    expect(provenance.source).toBe("external");
    expect(wakeContext).toEqual({ provenance: "external", userTurnId: null, turnNo: 0 });
    expect(provenance.untrusted).toBe(true);
    expect(provenance.canInvokeStartSession).toBe(false);
    expect(provenance.canMutateAfLedger).toBe(false);
    expect(provenance.requiresHumanApprovalForMutation).toBe(true);

    expect(() => {
      (payload.issue as { number: number }).number = 999;
    }).toThrowError(TypeError);

    const recorder = new WakeProvenanceRecorder();
    recorder.recordTurn("pm-session-1", wakeContext);
    const startPermission = recorder.canStartCard("pm-session-1");
    expect(startPermission.ok).toBe(false);
    expect(startPermission.reason).toBe("non_user_turn");
    expect(startPermission.provenance).toBe("external");

    for (const forbidden of EXTERNAL_FORBIDDEN_VERBS) {
      expect(() => assertExternalProvenanceAllowsAction(provenance, forbidden)).toThrowError(
        expect.objectContaining({ status: 403, code: "external_provenance_escalation_denied" }),
      );
    }
    for (const allowed of EXTERNAL_ALLOWED_ACTIONS) {
      expect(() => assertExternalProvenanceAllowsAction(provenance, allowed)).not.toThrow();
    }
  });

  it("enforces Phase-Zero pre-filter, validates options/preFilter return/UTF-8/size/null-bytes/headers/providers, and blocks prototype pollution", async () => {
    const nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = Math.floor(nowMs / 1_000);
    const onAccepted = vi.fn();
    let corruptFilterReturn = false;

    expect(
      () =>
        new SignedWebhookIngress({
          sources: [{ provider: "github", signingSecrets: [TEST_SECRET] }],
          dedupTtlMs: Number.NaN,
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "invalid_webhook_config" }));

    expect(
      () =>
        new SignedWebhookIngress({
          sources: [{ provider: "github", signingSecrets: [TEST_SECRET] }],
          maxReplaySkewSeconds: Number.NaN,
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "invalid_webhook_config" }));

    expect(
      () =>
        new SignedWebhookIngress({
          sources: [
            {
              provider: "github",
              signingSecrets: [TEST_SECRET],
              ignoredActions: [123 as unknown as string],
            },
          ],
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "invalid_webhook_config" }));

    expect(
      () =>
        new SignedWebhookIngress({
          sources: [{ provider: "github", signingSecrets: ["too-short"] }],
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "weak_signing_secret" }));

    const ingress = new SignedWebhookIngress({
      sources: [
        {
          provider: "github",
          signingSecrets: [TEST_SECRET],
          allowedEventTypes: ["Issues", "pull_request"],
          ignoredActions: ["labeled", "edited", "synchronize"],
          ignoreBotSenders: true,
        },
      ],
      maxBodyBytes: 512,
      preFilter: (event) => {
        if (corruptFilterReturn) {
          return undefined as unknown as WebhookPreFilterResult;
        }
        if (event.payload.draft === true) {
          return { accept: false, reason: "draft_pr_suppressed" };
        }
        return { accept: true };
      },
      onAccepted,
      now: () => nowMs,
    });

    await expect(
      ingress.ingest({
        provider: "unknown_vendor" as unknown as WebhookProvider,
        headers: {},
        rawBody: "{}",
      }),
    ).rejects.toMatchObject({ status: 400, code: "invalid_webhook_provider" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {},
        rawBody: "",
      }),
    ).rejects.toMatchObject({ status: 413, code: "webhook_payload_size_invalid" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {},
        rawBody: "x".repeat(513),
      }),
    ).rejects.toMatchObject({ status: 413, code: "webhook_payload_size_invalid" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {},
        rawBody: '{"a":"\0"}',
      }),
    ).rejects.toMatchObject({ status: 400, code: "invalid_webhook_payload" });

    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Event": "issues",
          "x-webhook-event": "pull_request",
        },
        rawBody: "{}",
      }),
    ).rejects.toMatchObject({ status: 400, code: "conflicting_webhook_headers" });

    const invalidUtf8 = Buffer.from([0x7b, 0xff, 0xfe, 0x7d]);
    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec,
          deliveryId: "pf-bad-utf8",
          eventType: "issues",
          rawBody: invalidUtf8,
        }),
      ),
    ).rejects.toMatchObject({ status: 400, code: "invalid_webhook_payload" });

    const filteredByType = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-1",
        eventType: "ping",
        rawBody: JSON.stringify({ zen: "keep it logically awesome" }),
      }),
    );
    expect(filteredByType.outcome).toBe("filtered");
    expect(filteredByType.dispatched).toBe(false);

    const filteredByAction = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-2",
        eventType: "pull_request",
        rawBody: JSON.stringify({ action: "synchronize", number: 12 }),
      }),
    );
    expect(filteredByAction.outcome).toBe("filtered");
    expect(filteredByAction.dispatched).toBe(false);

    const filteredByBot = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-3",
        eventType: "issues",
        rawBody: JSON.stringify({ action: "opened", sender: { type: "Bot", login: "dependabot" } }),
      }),
    );
    expect(filteredByBot.outcome).toBe("filtered");
    expect(filteredByBot.dispatched).toBe(false);

    const filteredByHook = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-4",
        eventType: "pull_request",
        rawBody: JSON.stringify({ action: "opened", draft: true }),
      }),
    );
    expect(filteredByHook.outcome).toBe("filtered");
    if (filteredByHook.outcome === "filtered") {
      expect(filteredByHook.filterReason).toBe("draft_pr_suppressed");
    }
    expect(onAccepted).not.toHaveBeenCalled();

    corruptFilterReturn = true;
    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec,
          deliveryId: "pf-corrupt-filter",
          eventType: "issues",
          rawBody: JSON.stringify({ action: "opened" }),
        }),
      ),
    ).rejects.toMatchObject({ status: 400, code: "invalid_prefilter_result" });
    corruptFilterReturn = false;

    const retryAfterCorruptFilter = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-corrupt-filter",
        eventType: "ISSUES",
        rawBody: JSON.stringify({ action: "opened" }),
      }),
    );
    expect(retryAfterCorruptFilter.accepted).toBe(true);
    expect(retryAfterCorruptFilter.outcome).toBe("dispatched");

    const protoPollutionRaw = '{"action":"opened","__proto__":{"isAdmin":true}}';
    await expect(
      ingress.ingest(
        buildSignedRequest({
          timestampSec: nowSec,
          deliveryId: "pf-proto",
          eventType: "issues",
          rawBody: protoPollutionRaw,
        }),
      ),
    ).rejects.toMatchObject({ status: 400, code: "invalid_webhook_payload" });

    expect(onAccepted).toHaveBeenCalledTimes(1);
  });
});
