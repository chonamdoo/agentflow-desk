import { createHash } from "node:crypto";
import type { z } from "zod";
import {
  type CatalogExecuteRequest,
  CatalogExecuteRequestSchema,
  type CatalogLoadRequest,
  CatalogLoadRequestSchema,
  type CatalogSearchRequest,
  CatalogSearchRequestSchema,
  P45_WORKFLOW_LIMITS,
  type P45ActionClass,
  P45ActionClassSchema,
  STATIC_CATALOG_META_TOOLS,
  type StaticMetaTool,
} from "../../../../../packages/contracts/src/p45-workflows.js";

const ELEVATED_CLASSES_BLOCKED_ON_LOW_CEILING = new Set<P45ActionClass>([
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
]);

function deepFreezeClone<T>(value: T): T {
  const cloned = structuredClone(value);
  const stack: unknown[] = [cloned];
  while (stack.length > 0) {
    const curr = stack.pop();
    if (curr !== null && typeof curr === "object" && !Object.isFrozen(curr)) {
      Object.freeze(curr);
      for (const prop of Object.values(curr as Record<string, unknown>)) {
        if (prop !== null && typeof prop === "object") {
          stack.push(prop);
        }
      }
    }
  }
  return cloned;
}

export interface CatalogToolGrantPort {
  isToolGranted: (botId: string, toolName: string) => boolean;
}

export interface CatalogPolicyPort {
  decide: (input: {
    readonly botId: string;
    readonly runId: string;
    readonly toolName: string;
    readonly actionClass: P45ActionClass;
    readonly reversible: boolean;
    readonly payloadSha256: string;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
  }) => { readonly kind: "allow" | "ask" | "deny"; readonly rule: string };
}

export interface CatalogSecurityContextPort {
  getRunSecurityContext: (
    botId: string,
    runId: string,
  ) => {
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
  } | null;
}

export interface RegisteredCatalogTool<
  TInput extends Record<string, unknown> = Record<string, unknown>,
> {
  readonly toolName: string;
  readonly group: string;
  readonly description: string;
  readonly actionClass: P45ActionClass;
  readonly reversible: boolean;
  readonly inputZodSchema: z.ZodType<TInput>;
  readonly inputJsonSchema: Record<string, unknown>;
  readonly execute: (args: TInput) => Promise<unknown> | unknown;
}

export interface CatalogSearchHit {
  readonly toolName: string;
  readonly group: string;
  readonly description: string;
  readonly actionClass: P45ActionClass;
  readonly score: number;
}

export interface CatalogSearchResponse {
  readonly query: string;
  readonly totalRegistered: number;
  readonly lazyModeActive: boolean;
  readonly hits: CatalogSearchHit[];
}

export interface CatalogLoadedSchemaEntry {
  readonly toolName: string;
  readonly group: string;
  readonly description: string;
  readonly actionClass: P45ActionClass;
  readonly inputJsonSchema: Readonly<Record<string, unknown>> | null;
  readonly schemaBytes: number;
  readonly alreadyLoaded: boolean;
}

export interface CatalogLoadResponse {
  readonly loaded: CatalogLoadedSchemaEntry[];
  readonly rejected: Array<{
    readonly toolName: string;
    readonly reason: "not_found" | "budget_exceeded";
  }>;
  readonly activeBytesUsed: number;
  readonly activeBytesBudget: number;
}

export type CatalogExecuteResponse =
  | {
      readonly status: "executed";
      readonly toolName: string;
      readonly output: unknown;
    }
  | {
      readonly status: "refused";
      readonly code:
        | "E_TOOL_NOT_FOUND"
        | "E_TOOL_NOT_LOADED"
        | "E_TOOL_GRANT_REVOKED"
        | "E_TOOL_ARGS_INVALID"
        | "E_POLICY_DENIED"
        | "E_APPROVAL_REQUIRED"
        | "E_SECURITY_CONTEXT_MISMATCH";
      readonly detail: string;
    };

export function computePromptToolsDigest(
  systemPrompt: string,
  tools: ReadonlyArray<StaticMetaTool | Record<string, unknown>>,
): string {
  return createHash("sha256").update(JSON.stringify({ systemPrompt, tools }), "utf8").digest("hex");
}

function tokenizeQuery(text: string): string[] {
  return text
    .toLowerCase()
    .split(/[^a-z0-9_.-]+/)
    .filter((token) => token.length > 0);
}

export class LazyToolCatalog {
  private readonly tools = new Map<string, RegisteredCatalogTool>();
  private readonly frozenSchemasByTool = new Map<string, Readonly<Record<string, unknown>>>();
  private readonly schemaBytesByTool = new Map<string, number>();
  private readonly loadedByRun = new Map<
    string,
    { readonly order: string[]; readonly set: Set<string>; bytesUsed: number }
  >();
  private readonly grants: CatalogToolGrantPort;
  private readonly policy: CatalogPolicyPort;
  private readonly securityContext: CatalogSecurityContextPort;
  private readonly maxActiveBytes: number;
  private readonly maxTrackedRuns: number;

  constructor(options: {
    readonly grants: CatalogToolGrantPort;
    readonly policy: CatalogPolicyPort;
    readonly securityContext: CatalogSecurityContextPort;
    readonly maxActiveBytes?: number;
    readonly maxTrackedRuns?: number;
  }) {
    this.grants = options.grants;
    this.policy = options.policy;
    this.securityContext = options.securityContext;
    this.maxActiveBytes = Math.min(
      Math.max(1_024, options.maxActiveBytes ?? P45_WORKFLOW_LIMITS.maxCatalogActiveBytes),
      P45_WORKFLOW_LIMITS.maxCatalogActiveBytes,
    );
    this.maxTrackedRuns = Math.min(
      Math.max(1, options.maxTrackedRuns ?? P45_WORKFLOW_LIMITS.maxCatalogTrackedRuns),
      1_024,
    );
  }

  registerTool<TInput extends Record<string, unknown>>(tool: RegisteredCatalogTool<TInput>): void {
    P45ActionClassSchema.parse(tool.actionClass);
    if (tool.group.trim().length < 2) {
      throw new Error("E_TOOL_GROUP_INVALID");
    }
    if (this.tools.has(tool.toolName)) {
      throw new Error(`E_TOOL_ALREADY_REGISTERED:${tool.toolName}`);
    }
    const frozenInputSchema = deepFreezeClone(tool.inputJsonSchema);
    const descriptorPayload = JSON.stringify({
      toolName: tool.toolName,
      group: tool.group,
      description: tool.description,
      actionClass: tool.actionClass,
      inputJsonSchema: frozenInputSchema,
    });
    const bytes = Buffer.byteLength(descriptorPayload, "utf8");
    this.tools.set(tool.toolName, tool as unknown as RegisteredCatalogTool);
    this.frozenSchemasByTool.set(tool.toolName, frozenInputSchema);
    this.schemaBytesByTool.set(tool.toolName, bytes);
  }

  isLazyModeActive(): boolean {
    return this.tools.size > P45_WORKFLOW_LIMITS.maxCatalogAutoLoadTools;
  }

  getStaticMetaTools(): ReadonlyArray<StaticMetaTool> {
    return STATIC_CATALOG_META_TOOLS;
  }

  getLoadedToolNames(runId: string): ReadonlyArray<string> {
    const state = this.loadedByRun.get(runId);
    return state ? [...state.order] : [];
  }

  clearRun(runId: string): void {
    this.loadedByRun.delete(runId);
  }

  search(rawReq: CatalogSearchRequest): CatalogSearchResponse {
    const req = CatalogSearchRequestSchema.parse(rawReq);
    const tokens = tokenizeQuery(req.query);
    const tokenSet = new Set(tokens);

    const scored: CatalogSearchHit[] = [];
    for (const tool of this.tools.values()) {
      const nameLower = tool.toolName.toLowerCase();
      const groupLower = tool.group.toLowerCase();
      const descLower = tool.description.toLowerCase();
      let score = 0;
      for (const token of tokens) {
        if (nameLower.includes(token)) score += 4;
        if (groupLower === token) score += 5;
        else if (groupLower.includes(token)) score += 2;
        if (descLower.includes(token)) score += 1;
      }
      if (score > 0 || tokens.length === 0) {
        scored.push({
          toolName: tool.toolName,
          group: tool.group,
          description: tool.description,
          actionClass: tool.actionClass,
          score,
        });
      }
    }

    scored.sort((a, b) => {
      if (b.score !== a.score) return b.score - a.score;
      return a.toolName < b.toolName ? -1 : a.toolName > b.toolName ? 1 : 0;
    });

    const hits: CatalogSearchHit[] = [];
    const perGroupCount = new Map<string, number>();

    for (const hit of scored) {
      if (hits.length >= req.topK) {
        break;
      }
      const groupLower = hit.group.toLowerCase();
      const explicitlyNamedGroup = tokenSet.has(groupLower);
      if (!explicitlyNamedGroup) {
        const currentCount = perGroupCount.get(hit.group) ?? 0;
        if (currentCount >= req.maxPerGroup) {
          continue;
        }
        perGroupCount.set(hit.group, currentCount + 1);
      }
      hits.push(hit);
    }

    return {
      query: req.query,
      totalRegistered: this.tools.size,
      lazyModeActive: this.isLazyModeActive(),
      hits,
    };
  }

  load(rawReq: CatalogLoadRequest): CatalogLoadResponse {
    const req = CatalogLoadRequestSchema.parse(rawReq);
    let runState = this.loadedByRun.get(req.runId);
    if (!runState) {
      if (this.loadedByRun.size >= this.maxTrackedRuns) {
        const oldestKey = this.loadedByRun.keys().next().value;
        if (oldestKey !== undefined) {
          this.loadedByRun.delete(oldestKey);
        }
      }
      runState = { order: [], set: new Set<string>(), bytesUsed: 0 };
      this.loadedByRun.set(req.runId, runState);
    } else {
      this.loadedByRun.delete(req.runId);
      this.loadedByRun.set(req.runId, runState);
    }

    const loaded: CatalogLoadedSchemaEntry[] = [];
    const rejected: Array<{
      readonly toolName: string;
      readonly reason: "not_found" | "budget_exceeded";
    }> = [];

    for (const toolName of req.toolNames) {
      const tool = this.tools.get(toolName);
      const schemaBytes = this.schemaBytesByTool.get(toolName);
      const frozenSchema = this.frozenSchemasByTool.get(toolName);
      if (!tool || schemaBytes === undefined || !frozenSchema) {
        rejected.push({ toolName, reason: "not_found" });
        continue;
      }
      if (runState.set.has(toolName)) {
        loaded.push({
          toolName: tool.toolName,
          group: tool.group,
          description: tool.description,
          actionClass: tool.actionClass,
          inputJsonSchema: null,
          schemaBytes: 0,
          alreadyLoaded: true,
        });
        continue;
      }
      if (runState.bytesUsed + schemaBytes > this.maxActiveBytes) {
        rejected.push({ toolName, reason: "budget_exceeded" });
        continue;
      }
      runState.set.add(toolName);
      runState.order.push(toolName);
      runState.bytesUsed += schemaBytes;
      loaded.push({
        toolName: tool.toolName,
        group: tool.group,
        description: tool.description,
        actionClass: tool.actionClass,
        inputJsonSchema: frozenSchema,
        schemaBytes,
        alreadyLoaded: false,
      });
    }

    return {
      loaded,
      rejected,
      activeBytesUsed: runState.bytesUsed,
      activeBytesBudget: this.maxActiveBytes,
    };
  }

  async execute(rawReq: CatalogExecuteRequest): Promise<CatalogExecuteResponse> {
    const req = CatalogExecuteRequestSchema.parse(rawReq);
    const tool = this.tools.get(req.toolName);
    if (!tool) {
      return {
        status: "refused",
        code: "E_TOOL_NOT_FOUND",
        detail: `Tool ${req.toolName} is not registered`,
      };
    }

    if (this.isLazyModeActive()) {
      const runState = this.loadedByRun.get(req.runId);
      if (!runState?.set.has(req.toolName)) {
        return {
          status: "refused",
          code: "E_TOOL_NOT_LOADED",
          detail: `Tool ${req.toolName} must be loaded via catalog_load before execution`,
        };
      }
    }

    if (!this.grants.isToolGranted(req.botId, req.toolName)) {
      return {
        status: "refused",
        code: "E_TOOL_GRANT_REVOKED",
        detail: `Tool ${req.toolName} is not granted for bot ${req.botId}`,
      };
    }

    const parsedArgs = tool.inputZodSchema.safeParse(req.args);
    if (!parsedArgs.success) {
      return {
        status: "refused",
        code: "E_TOOL_ARGS_INVALID",
        detail: parsedArgs.error.message,
      };
    }

    const serverCtx = this.securityContext.getRunSecurityContext(req.botId, req.runId);
    if (!serverCtx) {
      return {
        status: "refused",
        code: "E_SECURITY_CONTEXT_MISMATCH",
        detail: "Server security context missing for run",
      };
    }
    const effectiveTaint: 0 | 1 = serverCtx.taint === 1 || req.taint === 1 ? 1 : 0;
    const effectiveCeiling =
      effectiveTaint === 1 ? Math.min(serverCtx.authorityCeiling, 1) : serverCtx.authorityCeiling;
    if (req.policyEpoch !== serverCtx.policyEpoch) {
      return {
        status: "refused",
        code: "E_SECURITY_CONTEXT_MISMATCH",
        detail: "Stale policyEpoch does not match server security context",
      };
    }

    if (
      (effectiveTaint === 1 || effectiveCeiling <= 1) &&
      ELEVATED_CLASSES_BLOCKED_ON_LOW_CEILING.has(tool.actionClass)
    ) {
      return {
        status: "refused",
        code: "E_APPROVAL_REQUIRED",
        detail:
          effectiveTaint === 1
            ? "tainted_chain_ceiling_ask"
            : "authority_ceiling_requires_approval",
      };
    }

    const payloadSha256 = createHash("sha256")
      .update(JSON.stringify(parsedArgs.data), "utf8")
      .digest("hex");
    const decision = this.policy.decide({
      botId: req.botId,
      runId: req.runId,
      toolName: req.toolName,
      actionClass: tool.actionClass,
      reversible: tool.reversible,
      payloadSha256,
      taint: effectiveTaint,
      authorityCeiling: effectiveCeiling,
      policyEpoch: serverCtx.policyEpoch,
    });
    if (decision.kind === "deny") {
      return {
        status: "refused",
        code: "E_POLICY_DENIED",
        detail: decision.rule,
      };
    }
    if (decision.kind === "ask") {
      return {
        status: "refused",
        code: "E_APPROVAL_REQUIRED",
        detail: decision.rule,
      };
    }

    const output = await tool.execute(parsedArgs.data);
    return {
      status: "executed",
      toolName: req.toolName,
      output,
    };
  }
}
