import { describe, expect, it, vi } from "vitest";
import {
  assertExternalProvenanceAllowsAction,
  EXTERNAL_ALLOWED_ACTIONS,
  EXTERNAL_FORBIDDEN_VERBS,
  type ExternalWebhookEvent,
  SignedWebhookIngress,
  signWebhookPayload,
} from "../src/channels/webhook-ingress";

const TEST_SECRET = "whsec_test_signing_key_32_bytes_ok";
const ROTATED_SECRET = "whsec_rotated_signing_key_32_bytes";

function buildSignedRequest(opts: {
  readonly provider?:
    | "github"
    | "linear"
    | "sentry"
    | "slack"
    | "calendar"
    | "mcp_event"
    | "custom";
  readonly secret?: string;
  readonly timestampSec: number;
  readonly deliveryId: string;
  readonly eventType: string;
  readonly rawBody: string;
  readonly signatureOverride?: string;
}) {
  const signature =
    opts.signatureOverride ??
    signWebhookPayload({
      secret: opts.secret ?? TEST_SECRET,
      timestampSec: opts.timestampSec,
      rawBody: opts.rawBody,
    });
  return {
    provider: opts.provider ?? "github",
    headers: {
      "X-Webhook-Timestamp": String(opts.timestampSec),
      "X-Webhook-Signature": signature,
      "X-Webhook-Delivery-Id": opts.deliveryId,
      "X-Webhook-Event": opts.eventType,
    },
    rawBody: opts.rawBody,
  };
}

describe("P2-B3 Signed External Webhook & Event Ingress (CONTRACTS §18.4)", () => {
  it("rejects missing, tampered, malformed, or wrong-secret HMAC signatures and tampered timestamps with 401 without poisoning dedup", async () => {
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

    const validSigForBody = signWebhookPayload({
      secret: TEST_SECRET,
      timestampSec: nowSec,
      rawBody,
    });
    await expect(
      ingress.ingest({
        provider: "github",
        headers: {
          "X-Webhook-Timestamp": String(nowSec),
          "X-Webhook-Signature": validSigForBody,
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
          "X-Webhook-Signature": validSigForBody,
          "X-Webhook-Delivery-Id": "del-unauth-1",
          "X-Webhook-Event": "issues",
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

  it("rejects stale and far-future timestamp replays, deduplicates duplicate delivery_id, and supports secret rotation", async () => {
    let nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = () => Math.floor(nowMs / 1_000);
    const received: ExternalWebhookEvent[] = [];
    const ingress = new SignedWebhookIngress({
      sources: [
        { provider: "github", signingSecrets: [TEST_SECRET, ROTATED_SECRET] },
        { provider: "linear", signingSecrets: [ROTATED_SECRET] },
      ],
      maxReplaySkewSeconds: 300,
      maxFutureSkewSeconds: 60,
      maxSeenDeliveries: 3,
      onAccepted: (event) => {
        received.push(event);
      },
      now: () => nowMs,
    });

    const rawBody = JSON.stringify({ action: "opened", id: "iss-1" });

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

    const first = await ingress.ingest(
      buildSignedRequest({
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-1",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(first.accepted).toBe(true);
    expect(first.dispatched).toBe(true);
    expect(received).toHaveLength(1);

    const dup = await ingress.ingest(
      buildSignedRequest({
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-1",
        eventType: "issues",
        rawBody,
      }),
    );
    expect(dup.accepted).toBe(false);
    expect(dup.outcome).toBe("duplicate");
    expect(dup.dispatched).toBe(false);
    expect(received).toHaveLength(1);

    const sameDeliveryOtherProvider = await ingress.ingest(
      buildSignedRequest({
        provider: "linear",
        secret: ROTATED_SECRET,
        timestampSec: nowSec(),
        deliveryId: "del-1",
        eventType: "Issue",
        rawBody,
      }),
    );
    expect(sameDeliveryOtherProvider.accepted).toBe(true);
    expect(received).toHaveLength(2);

    await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec(),
        deliveryId: "del-3",
        eventType: "issues",
        rawBody,
      }),
    );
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

  it("tags events with immutable source: external provenance and blocks start_session and all mutating af verbs (CONTRACTS §18.4)", async () => {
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
        rawBody: JSON.stringify({ level: "error", title: "Unhandled timeout" }),
      }),
    );
    expect(result.outcome).toBe("dispatched");
    if (result.outcome !== "dispatched") {
      throw new Error("Expected dispatched event");
    }

    const { provenance } = result.event;
    expect(provenance.source).toBe("external");
    expect(provenance.provider).toBe("sentry");
    expect(provenance.untrusted).toBe(true);
    expect(provenance.canInvokeStartSession).toBe(false);
    expect(provenance.canMutateAfLedger).toBe(false);
    expect(provenance.requiresHumanApprovalForMutation).toBe(true);

    for (const forbidden of EXTERNAL_FORBIDDEN_VERBS) {
      expect(() => assertExternalProvenanceAllowsAction(provenance, forbidden)).toThrowError(
        expect.objectContaining({ status: 403, code: "external_provenance_escalation_denied" }),
      );
    }

    for (const allowed of EXTERNAL_ALLOWED_ACTIONS) {
      expect(() => assertExternalProvenanceAllowsAction(provenance, allowed)).not.toThrow();
    }
  });

  it("drops noisy/no-op/bot events in deterministic Phase-Zero pre-filter with 0 downstream dispatches and rejects malformed or prototype-polluting payloads", async () => {
    const nowMs = Date.parse("2026-11-24T10:00:00.000Z");
    const nowSec = Math.floor(nowMs / 1_000);
    const onAccepted = vi.fn();
    const ingress = new SignedWebhookIngress({
      sources: [
        {
          provider: "github",
          signingSecrets: [TEST_SECRET],
          allowedEventTypes: ["issues", "pull_request"],
          ignoredActions: ["labeled", "edited", "synchronize"],
          ignoreBotSenders: true,
        },
      ],
      preFilter: (event) => {
        if (event.payload.draft === true) {
          return { accept: false, reason: "draft_pr_suppressed" };
        }
        return { accept: true };
      },
      onAccepted,
      now: () => nowMs,
    });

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

    expect(
      () =>
        new SignedWebhookIngress({
          sources: [{ provider: "github", signingSecrets: ["too-short"] }],
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "weak_signing_secret" }));

    const actionable = await ingress.ingest(
      buildSignedRequest({
        timestampSec: nowSec,
        deliveryId: "pf-ok",
        eventType: "issues",
        rawBody: JSON.stringify({ action: "opened", issue: { number: 77 } }),
      }),
    );
    expect(actionable.accepted).toBe(true);
    expect(actionable.outcome).toBe("dispatched");
    expect(onAccepted).toHaveBeenCalledTimes(1);
  });
});
