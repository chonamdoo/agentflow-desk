import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  buildOutboundSendPreview,
  type OutboundSendPreview,
  type OutboundSendPreviewInput,
} from "@codeden/contracts";
import { computeExternalEffectId, MediaSlotLedger } from "../bots/content/media-slot-ledger";
import { writeApprovalSummary } from "../bots/core/bot-approval-summary";
import {
  consumeApprovalRecord,
  createApprovalRequestRecord,
} from "../bots/core/bot-approvals-store";
import { decide as evaluateBotPolicy } from "../bots/policy/policy-engine";
import { ConnectorStore } from "../channels/connector-store";
import type { ConnectorRuntimeGate } from "../channels/runtime-gate";

export class OutboundSendGateError extends Error {
  constructor(
    readonly status: 400 | 403 | 404 | 409 | 502,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "OutboundSendGateError";
  }
}

export interface RequestSendApprovalInput {
  readonly botId: string;
  readonly runId: string;
  readonly actionId: string;
  readonly actionClass?: "send" | "write_external";
  readonly tainted?: boolean;
  readonly preview: OutboundSendPreviewInput;
  readonly ttlSec?: number;
}

export interface RequestSendApprovalResult {
  readonly status: "pending_approval";
  readonly approvalId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly preview: OutboundSendPreview;
}

export interface ExecuteApprovedSendInput {
  readonly approvalId: string;
  readonly botId: string;
  readonly runId: string;
  readonly actionId?: string;
  readonly actionClass?: "send" | "write_external";
  readonly policyEpoch: number;
  readonly preview: OutboundSendPreviewInput;
  readonly slotIndex?: number;
  readonly disableCasShaCheckForTests?: boolean;
}

export interface ExecuteApprovedSendResult<TDelivery> {
  readonly ok: true;
  readonly approvalId: string;
  readonly payloadSha256: string;
  readonly effectId: string;
  readonly delivery: TDelivery;
}

export class OutboundSendGate {
  private readonly db: DatabaseSync;
  private readonly runtimeGate: ConnectorRuntimeGate;
  private readonly connectorStore: ConnectorStore;
  private readonly ledger: MediaSlotLedger;
  private readonly now: () => number;

  constructor(opts: {
    readonly db: DatabaseSync;
    readonly runtimeGate: ConnectorRuntimeGate;
    readonly connectorStore?: ConnectorStore;
    readonly ledger?: MediaSlotLedger;
    readonly now?: () => number;
  }) {
    this.db = opts.db;
    this.runtimeGate = opts.runtimeGate;
    this.now = opts.now ?? Date.now;
    this.connectorStore = opts.connectorStore ?? new ConnectorStore(this.db, { now: this.now });
    this.ledger = opts.ledger ?? new MediaSlotLedger({ db: this.db, nowMs: this.now });
  }

  requestApproval(input: RequestSendApprovalInput): RequestSendApprovalResult {
    this.runtimeGate.assertAllowed("request outbound send approval");

    const preview = buildOutboundSendPreview(input.preview);
    const actionClass = input.actionClass ?? "send";
    const tainted = input.tainted ?? true;

    const botRow = this.db
      .prepare(
        "SELECT bot_id, autonomy_level, exec_tier, policy_epoch, state FROM bots WHERE bot_id = ?",
      )
      .get(input.botId) as
      | {
          readonly bot_id: string;
          readonly autonomy_level: number;
          readonly exec_tier: number;
          readonly policy_epoch: number;
          readonly state: string;
        }
      | undefined;
    if (!botRow) {
      throw new OutboundSendGateError(404, "bot_not_found", `Bot '${input.botId}' not found`);
    }

    const decision = evaluateBotPolicy(
      {
        actionId: input.actionId,
        botId: botRow.bot_id,
        runId: input.runId,
        chainId: input.runId,
        tool: input.actionId,
        class: actionClass,
        reversible: false,
        target: { kind: "recipient", value: preview.recipientsOrTarget.join(",") },
        payloadSha256: preview.payloadSha256,
        taint: tainted,
        policyEpoch: botRow.policy_epoch,
      },
      {
        botId: botRow.bot_id,
        botState: botRow.state as "active" | "paused" | "estopped" | "archived",
        autonomyLevel: botRow.autonomy_level as 0 | 1 | 2 | 3,
        policyEpoch: botRow.policy_epoch,
        estop: false,
        chainAuthorityCeiling: (tainted ? 1 : 3) as 0 | 1 | 2 | 3,
        capabilities: [],
        guards: [
          {
            botId: botRow.bot_id,
            guard: actionClass,
            mode: "ask_every_time",
            dailyCap: null,
            perActionCapMinor: null,
            tz: "UTC",
          },
        ],
        guardRemainingByKey: {},
        connections: [],
        registeredTools: [
          {
            tool: input.actionId,
            class: actionClass,
            reversible: false,
            guardKey: actionClass,
          },
        ],
        knownRecipients: [],
        scopedWriteExternalTargets: [],
        allowedRepos: [],
        credentialGrants: [],
      },
    );

    if (decision.kind === "deny") {
      throw new OutboundSendGateError(
        403,
        "outbound_send_denied_by_policy",
        `Outbound send blocked by policy: ${decision.rule}`,
      );
    }

    const approval = createApprovalRequestRecord(
      this.db,
      {
        botId: input.botId,
        runId: input.runId,
        actionId: input.actionId,
        actionClass,
        reversible: false,
        tainted,
        payloadSha256: preview.payloadSha256,
        ttlSec: input.ttlSec ?? 600,
        summary: {
          tool: `${preview.kind}.${input.actionId}`,
          target: preview.recipientsOrTarget.join(", ").slice(0, 200),
        },
      },
      this.now(),
    );

    this.connectorStore.insertSendApprovalPreview({
      approvalId: approval.approvalId,
      preview,
    });
    void writeApprovalSummary;

    return {
      status: "pending_approval",
      approvalId: approval.approvalId,
      payloadSha256: preview.payloadSha256,
      policyEpoch: approval.policyEpoch,
      preview,
    };
  }

  async executeApprovedSend<TDelivery extends { readonly externalId?: string | null }>(
    input: ExecuteApprovedSendInput,
    deliver: (preview: OutboundSendPreview, effectId: string) => Promise<TDelivery>,
  ): Promise<ExecuteApprovedSendResult<TDelivery>> {
    if (input.disableCasShaCheckForTests && process.env.VITEST !== "true") {
      throw new Error("disableCasShaCheckForTests is forbidden outside VITEST");
    }

    this.runtimeGate.assertAllowed("execute outbound send");

    const preview = buildOutboundSendPreview(input.preview);
    const stored = this.connectorStore.getSendApprovalPreview(input.approvalId);
    if (!stored) {
      throw new OutboundSendGateError(
        403,
        "send_approval_required",
        "Outbound send requires a recorded owner approval preview",
      );
    }

    if (
      !input.disableCasShaCheckForTests &&
      stored.preview.payloadSha256 !== preview.payloadSha256
    ) {
      throw new OutboundSendGateError(
        403,
        "approval_payload_mismatch",
        "Outbound send payload does not match owner-approved preview digest",
      );
    }

    const actionClass = input.actionClass ?? "send";
    const consumed = consumeApprovalRecord(this.db, {
      approvalId: input.approvalId,
      botId: input.botId,
      runId: input.runId,
      ...(input.actionId ? { actionId: input.actionId } : {}),
      actionClass,
      payloadSha256: input.disableCasShaCheckForTests
        ? stored.preview.payloadSha256
        : preview.payloadSha256,
      policyEpoch: input.policyEpoch,
      nowMs: this.now(),
    });

    if (!consumed.consumed) {
      const status =
        consumed.reason === "estop_active" ? 409 : consumed.reason === "epoch_mismatch" ? 409 : 403;
      throw new OutboundSendGateError(
        status,
        consumed.reason === "not_consumable"
          ? "approval_not_approved_or_consumed"
          : consumed.reason,
        `Cannot execute outbound send: ${consumed.reason}`,
      );
    }

    const artifactSha256 = createHash("sha256").update(preview.bodyPreview, "utf8").digest("hex");
    const target = `${preview.kind}:${preview.recipientsOrTarget.join(",")}`.slice(0, 256);
    const effectId = computeExternalEffectId({
      accountId: preview.accountLabel,
      targetChannelOrRecipient: target,
      approvedIntentSha256: stored.preview.payloadSha256,
      artifactSha256,
    });

    const slotIndex = input.slotIndex ?? Math.min(7, this.ledger.listByRun(input.runId).length);
    const reserveRes = this.ledger.reserveEffect({
      botId: input.botId,
      runId: input.runId,
      slotIndex,
      kind: "post",
      accountId: preview.accountLabel,
      targetChannelOrRecipient: target,
      approvedIntentSha256: stored.preview.payloadSha256,
      artifactSha256,
      estimatedCostMicros: 0,
      budgetCeilingMicros: 1_000_000,
    });

    if (reserveRes.status === "already_committed") {
      throw new OutboundSendGateError(
        409,
        "external_effect_already_committed",
        "Outbound send was already committed for this approved intent",
      );
    }
    if (reserveRes.status === "blocked_uncertain") {
      throw new OutboundSendGateError(
        409,
        "external_effect_uncertain",
        "Previous outbound send attempt is in uncertain state; owner reconciliation required",
      );
    }
    if (reserveRes.status === "reserved") {
      this.ledger.markSubmitted(effectId, { remoteJobId: `send_${randomUUID().slice(0, 12)}` });
    }

    try {
      const delivery = await deliver(preview, effectId);
      const receiptId = delivery.externalId ?? `ok_${Date.now()}`;
      this.ledger.markCommitted(effectId, {
        remoteReceiptId: receiptId,
        confirmedCostMicros: 0,
      });
      this.connectorStore.markSendApprovalStatus(input.approvalId, "executed", { effectId });
      this.connectorStore.recordOutbound(preview.connectorId);
      return {
        ok: true,
        approvalId: input.approvalId,
        payloadSha256: stored.preview.payloadSha256,
        effectId,
        delivery,
      };
    } catch (err) {
      this.ledger.markUncertain(effectId);
      throw err;
    }
  }
}
