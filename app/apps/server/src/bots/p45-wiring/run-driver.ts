import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { PROGRESSIVE_SKILL_META_TOOLS, stableStringify } from "@codeden/contracts/bots";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import type { ArtifactVault } from "../receipts/receipt-validators";
import { BotRunRuntime } from "../runtime/run-fsm";
import { ProgressiveSkillLoader } from "../scenarios/progressive-skill-loader";
import type {
  ApprovalsPort,
  ClockPort,
  EstopPort,
  PolicyPort,
  SecretScanPort,
  SkillTreeFsPort,
} from "../scenarios/scenario-ports";
import { SkillCatalogStore } from "../scenarios/skill-catalog-store";
import { LazyToolCatalog, type RegisteredCatalogTool } from "../tool-catalog/lazy-tool-catalog";
import { type ClaimedOutboxItem, OccurrenceOutbox } from "../watches/occurrence-outbox";
import { HandoffDispatch } from "../workflows/handoff-dispatch";

export type OccurrenceDispatchOutcome = "completed" | "retry" | "failed";

export interface RunDriverTurnContext {
  readonly runId: string;
  readonly botId: string;
  readonly systemPrompt: string;
  readonly discoveryIndexText: string;
  readonly discoveryIndexBytes: number;
  readonly discoveryIndexSha256: string;
  readonly tools: readonly string[];
  readonly prefixSha256: string;
  readonly classBEnabled: boolean;
}

export interface P45RunDriverOptions {
  readonly db: DatabaseSync;
  readonly estop?: EstopPort;
  readonly clock?: ClockPort;
  readonly approvals?: ApprovalsPort;
  readonly policy?: PolicyPort;
  readonly secrets?: SecretScanPort;
  readonly vault?: ArtifactVault;
  readonly skillTreeFs?: SkillTreeFsPort;
  readonly scratchRoot?: string;
  readonly catalogTools?: readonly RegisteredCatalogTool[];
  readonly pollIntervalMs?: number;
  readonly consumerOwnerId?: string;
  readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  readonly onRunQueued?: (runId: string) => void | Promise<void>;
}

export class P45RunDriver {
  private readonly db: DatabaseSync;
  private readonly outbox: OccurrenceOutbox;
  private readonly handoffDispatch: HandoffDispatch;
  private readonly skillStore: SkillCatalogStore;
  private readonly skillLoader: ProgressiveSkillLoader;
  private readonly toolCatalog: LazyToolCatalog;
  private readonly runRuntime: BotRunRuntime;
  private readonly estop: EstopPort;
  private readonly clock: ClockPort;
  private readonly pollIntervalMs: number;
  private readonly consumerOwnerId: string;
  private readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  private readonly onRunQueued?: (runId: string) => void | Promise<void>;
  private readonly runPrefixes = new Map<string, RunDriverTurnContext>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private started = false;
  private draining = false;

  constructor(opts: P45RunDriverOptions) {
    this.db = opts.db;
    this.clock = opts.clock ?? { nowMs: () => Date.now() };
    this.estop = opts.estop ?? {
      isEstopped: () => {
        try {
          const row = this.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
            | { value?: string }
            | undefined;
          return row?.value === "1";
        } catch {
          return true;
        }
      },
    };
    this.outbox = new OccurrenceOutbox(this.db);
    this.handoffDispatch = new HandoffDispatch(this.db);
    this.skillStore = new SkillCatalogStore(this.db, { skipSchemaInit: true });
    this.runRuntime = new BotRunRuntime(this.db, {
      vault: opts.vault ?? { get: () => null },
      now: () => this.clock.nowMs(),
      skipSchemaInit: true,
      approvalConsumer: {
        consume(req) {
          const res = consumeApprovalRecord(opts.db, {
            approvalId: req.approvalId,
            botId: req.botId,
            payloadSha256: req.payloadSha256,
            policyEpoch: req.policyEpoch,
            nowMs: req.nowMs,
          });
          return res.consumed ? { consumed: true } : { consumed: false, reason: res.reason };
        },
      },
    });
    const fallbackFs: SkillTreeFsPort = {
      resolveSkillRoot: () => null,
      verifyTree: () => ({ ok: false, reason: "skill_fs_unconfigured" }),
      readFileNoFollow: () => ({ ok: false, code: "not_found" }),
    };
    const approvalsPort: ApprovalsPort = opts.approvals ?? {
      consume(req) {
        const res = consumeApprovalRecord(opts.db, {
          approvalId: req.approvalId,
          botId: req.botId,
          payloadSha256: req.payloadSha256,
          policyEpoch: req.policyEpoch,
          nowMs: req.nowMs,
        });
        return res.consumed ? { ok: true } : { ok: false, code: res.reason };
      },
    };
    const policyPort: PolicyPort = opts.policy ?? {
      decide: (req) => ({
        verdict: "deny",
        policyEpoch: req.policyEpoch,
        reason: "policy_unconfigured",
      }),
    };
    this.skillLoader = new ProgressiveSkillLoader({
      store: this.skillStore,
      fs: opts.skillTreeFs ?? fallbackFs,
      scratchRoot: opts.scratchRoot ?? join(tmpdir(), "afdesk-skill-scratch"),
      approvals: approvalsPort,
      policy: policyPort,
      jail: {
        run: async () => ({ exitCode: 1, stdoutRef: "", closed: true, timedOut: false }),
      },
      estop: this.estop,
      clock: this.clock,
      secretScanner: opts.secrets,
    });
    this.toolCatalog = new LazyToolCatalog({
      grants: { isToolGranted: () => false },
      policy: {
        decide: (req) => {
          const res = policyPort.decide({
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
            target: req.toolName,
            taint: req.taint,
            policyEpoch: req.policyEpoch,
            payloadSha256: createHash("sha256").update(req.toolName, "utf8").digest("hex"),
          });
          if (res.verdict === "allow") return { kind: "allow", rule: "p45_policy_allow" };
          if (res.verdict === "ask") return { kind: "ask", rule: res.reason ?? "p45_policy_ask" };
          return { kind: "deny", rule: res.reason ?? "p45_policy_deny" };
        },
      },
      securityContext: {
        getRunSecurityContext: (runId) => {
          const run = this.runRuntime.getRun(runId);
          return run
            ? {
                taint: run.taint ? 1 : 0,
                authorityCeiling: run.authorityCeiling,
                policyEpoch: run.policyEpoch,
              }
            : { taint: 1, authorityCeiling: 0, policyEpoch: 1 };
        },
      },
    });
    for (const tool of opts.catalogTools ?? []) {
      this.toolCatalog.registerTool(tool);
    }
    this.pollIntervalMs = opts.pollIntervalMs ?? 5_000;
    this.consumerOwnerId = opts.consumerOwnerId ?? "desk-run-driver";
    this.onOccurrenceClaimed = opts.onOccurrenceClaimed;
    this.onRunQueued = opts.onRunQueued;
  }

  getSkillLoader(): ProgressiveSkillLoader {
    return this.skillLoader;
  }

  getToolCatalog(): LazyToolCatalog {
    return this.toolCatalog;
  }

  listQueuedRuns(limit = 50): readonly string[] {
    const rows = this.db
      .prepare("SELECT run_id FROM bot_runs WHERE state = 'QUEUED' ORDER BY created_at ASC LIMIT ?")
      .all(limit) as unknown as Array<{ readonly run_id: string }>;
    return rows.map((row) => row.run_id);
  }

  advanceQueuedRunToPrecheck(runId: string): boolean {
    if (this.estop.isEstopped()) return false;
    const run = this.runRuntime.getRun(runId);
    if (run?.state !== "QUEUED") return false;
    this.runRuntime.transitionRun(runId, "PRECHECK", { reasonCode: "outbox_dispatched" });
    return true;
  }

  isClassBEnabled(): boolean {
    return process.env.AFDESK_B_OFF !== "1";
  }

  start(): void {
    if (this.started) return;
    this.started = true;
    this.timer = setInterval(() => {
      void this.drainOnce();
    }, this.pollIntervalMs);
    this.timer.unref?.();
  }

  stop(): void {
    if (!this.started) return;
    this.started = false;
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
    this.runPrefixes.clear();
  }

  isRunning(): boolean {
    return this.started;
  }

  private async dispatchClaimedOccurrenceDefault(
    item: ClaimedOutboxItem,
  ): Promise<OccurrenceDispatchOutcome> {
    const occ = item.occurrence;
    if (this.runRuntime.getRun(occ.runId)) {
      return "completed";
    }
    const botRow = this.db
      .prepare("SELECT policy_epoch, state FROM bots WHERE bot_id = ?")
      .get(occ.botId) as { policy_epoch?: number; state?: string } | undefined;
    if (botRow?.state !== "active") {
      return "failed";
    }
    this.runRuntime.createRun({
      runId: occ.runId,
      botId: occ.botId,
      domain: "custom",
      chainId: occ.occurrenceId,
      routineId: occ.routineId,
      rootPrincipal: occ.source,
      taint: occ.taint === 1,
      authorityCeiling: occ.authorityCeiling,
      policyEpoch: typeof botRow.policy_epoch === "number" ? botRow.policy_epoch : 1,
    });
    if (this.onRunQueued) {
      await this.onRunQueued(occ.runId);
    }
    return "completed";
  }

  async drainOnce(): Promise<{
    readonly claimedDeliveries: number;
    readonly completedDeliveries: number;
    readonly expiredHandoffs: number;
  }> {
    if (this.draining || this.estop.isEstopped()) {
      return { claimedDeliveries: 0, completedDeliveries: 0, expiredHandoffs: 0 };
    }
    this.draining = true;
    try {
      const nowMs = this.clock.nowMs();
      let expiredCount = 0;
      this.handoffDispatch.sweepExpiredHandoffs(nowMs, () => {
        expiredCount += 1;
      });

      const claimed = this.outbox.claimNextDue({
        consumerId: this.consumerOwnerId,
        leaseMs: 30_000,
        nowMs,
      });
      if (!claimed) {
        return {
          claimedDeliveries: 0,
          completedDeliveries: 0,
          expiredHandoffs: expiredCount,
        };
      }

      let outcome: OccurrenceDispatchOutcome;
      try {
        outcome = this.onOccurrenceClaimed
          ? await this.onOccurrenceClaimed(claimed)
          : await this.dispatchClaimedOccurrenceDefault(claimed);
      } catch {
        outcome = "retry";
      }

      let completedDeliveries = 0;
      if (outcome === "completed") {
        const acked = this.outbox.completeDelivery({
          deliveryId: claimed.delivery.deliveryId,
          consumerId: this.consumerOwnerId,
          nowMs: this.clock.nowMs(),
        });
        if (acked) completedDeliveries = 1;
      } else {
        this.outbox.failDelivery({
          deliveryId: claimed.delivery.deliveryId,
          consumerId: this.consumerOwnerId,
          nowMs: this.clock.nowMs(),
          retryable: outcome === "retry",
        });
      }

      return {
        claimedDeliveries: 1,
        completedDeliveries,
        expiredHandoffs: expiredCount,
      };
    } finally {
      this.draining = false;
    }
  }

  assembleTurnContext(opts: {
    readonly runId: string;
    readonly botId: string;
    readonly baseSystemPrompt: string;
  }): RunDriverTurnContext {
    const existing = this.runPrefixes.get(opts.runId);
    if (existing) {
      return existing;
    }
    const classBEnabled = this.isClassBEnabled();
    const discovery = this.skillLoader.buildDiscoveryIndex(opts.botId);
    const metaToolDefs = this.toolCatalog.getStaticMetaTools();
    const tools = [...PROGRESSIVE_SKILL_META_TOOLS, ...metaToolDefs.map((def) => def.name)];
    const systemPrompt = `${opts.baseSystemPrompt}\n\n${discovery.formattedIndex}`;
    const prefixSha256 = createHash("sha256")
      .update(
        stableStringify({
          systemPrompt,
          discoveryIndexSha256: discovery.indexSha256,
          tools,
        }),
        "utf8",
      )
      .digest("hex");
    const frozen: RunDriverTurnContext = Object.freeze({
      runId: opts.runId,
      botId: opts.botId,
      systemPrompt,
      discoveryIndexText: discovery.formattedIndex,
      discoveryIndexBytes: discovery.indexBytes,
      discoveryIndexSha256: discovery.indexSha256,
      tools,
      prefixSha256,
      classBEnabled,
    });
    this.runPrefixes.set(opts.runId, frozen);
    return frozen;
  }

  closeRun(runId: string): void {
    this.runPrefixes.delete(runId);
    this.toolCatalog.clearRun(runId);
  }
}
