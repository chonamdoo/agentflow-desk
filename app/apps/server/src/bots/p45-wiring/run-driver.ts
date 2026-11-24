import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { PROGRESSIVE_SKILL_META_TOOLS, stableStringify } from "@codeden/contracts/bots";
import { ProgressiveSkillLoader } from "../scenarios/progressive-skill-loader";
import type { ClockPort, EstopPort, SkillTreeFsPort } from "../scenarios/scenario-ports";
import { SkillCatalogStore } from "../scenarios/skill-catalog-store";
import { LazyToolCatalog, type RegisteredCatalogTool } from "../tool-catalog/lazy-tool-catalog";
import { OccurrenceOutbox } from "../watches/occurrence-outbox";
import { HandoffDispatch } from "../workflows/handoff-dispatch";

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
  readonly skillTreeFs?: SkillTreeFsPort;
  readonly scratchRoot?: string;
  readonly catalogTools?: readonly RegisteredCatalogTool[];
  readonly pollIntervalMs?: number;
  readonly consumerOwnerId?: string;
}

export class P45RunDriver {
  private readonly db: DatabaseSync;
  private readonly outbox: OccurrenceOutbox;
  private readonly handoffDispatch: HandoffDispatch;
  private readonly skillStore: SkillCatalogStore;
  private readonly skillLoader: ProgressiveSkillLoader;
  private readonly toolCatalog: LazyToolCatalog;
  private readonly estop: EstopPort;
  private readonly clock: ClockPort;
  private readonly pollIntervalMs: number;
  private readonly consumerOwnerId: string;
  private readonly runPrefixes = new Map<string, RunDriverTurnContext>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private started = false;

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
    const fallbackFs: SkillTreeFsPort = {
      resolveSkillRoot: () => null,
      verifyTree: () => ({ ok: false, reason: "skill_fs_unconfigured" }),
      readFileNoFollow: () => ({ ok: false, code: "not_found" }),
    };
    this.skillLoader = new ProgressiveSkillLoader({
      store: this.skillStore,
      fs: opts.skillTreeFs ?? fallbackFs,
      scratchRoot: opts.scratchRoot ?? join(tmpdir(), "afdesk-skill-scratch"),
      approvals: { consume: () => ({ ok: false, code: "approval_unconfigured" }) },
      policy: {
        decide: (req) => ({
          verdict: "deny",
          policyEpoch: req.policyEpoch,
          reason: "unconfigured",
        }),
      },
      jail: {
        run: async () => ({ exitCode: 1, stdoutRef: "", closed: true, timedOut: false }),
      },
      estop: this.estop,
      clock: this.clock,
    });
    this.toolCatalog = new LazyToolCatalog({
      grants: { isToolGranted: () => false },
      policy: { decide: () => ({ kind: "deny", rule: "unconfigured" }) },
      securityContext: {
        getRunSecurityContext: () => ({
          taint: 1,
          authorityCeiling: 0,
          policyEpoch: 1,
        }),
      },
    });
    for (const tool of opts.catalogTools ?? []) {
      this.toolCatalog.registerTool(tool);
    }
    this.pollIntervalMs = opts.pollIntervalMs ?? 5_000;
    this.consumerOwnerId = opts.consumerOwnerId ?? "desk-run-driver";
  }

  isClassBEnabled(): boolean {
    return process.env.AFDESK_B_OFF !== "1";
  }

  start(): void {
    if (this.started) return;
    this.started = true;
    this.timer = setInterval(() => {
      this.drainOnce();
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

  drainOnce(): { readonly claimedDeliveries: number; readonly expiredHandoffs: number } {
    if (this.estop.isEstopped()) {
      return { claimedDeliveries: 0, expiredHandoffs: 0 };
    }
    const nowMs = this.clock.nowMs();
    const delivery = this.outbox.claimNextDue({
      consumerId: this.consumerOwnerId,
      leaseMs: 30_000,
      nowMs,
    });
    let expiredCount = 0;
    this.handoffDispatch.sweepExpiredHandoffs(nowMs, () => {
      expiredCount += 1;
    });
    return {
      claimedDeliveries: delivery ? 1 : 0,
      expiredHandoffs: expiredCount,
    };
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
