import { ensureHome, ensureInstallToken } from "@codeden/server";
import { findRunningServer } from "./running";

export const BOTS_HELP = `Usage:
  codeden bots status [--json]
  codeden bots list [--all] [--json]
  codeden bots inspect <botId> [--json]
  codeden bots packs [--json]
  codeden bots approvals [--bot <botId>] [--status <pending|all>] [--all] [--json]
  codeden bots estop <on|off> [--reason <text>] [--json]
  codeden bots workflows [--bot <botId>] [--status <status>] [--limit <n>] [--json]
  codeden bots watches [--bot <botId>] [--routine <routineId>] [--limit <n>] [--json]

Options:
  --json             Print raw JSON response
  --all              Include archived bots (list) or non-pending approvals (approvals)
  --bot <botId>      Filter by bot ID
  --status <status>  Filter by status
  --routine <id>     Filter watches by routine ID
  --limit <n>        Limit returned items
  --reason <text>    Reason for engaging or releasing E-Stop
  --url <baseUrl>    Override AgentFlow server base URL
`;

export interface BotsCommandOptions {
  readonly json?: boolean;
  readonly all?: boolean;
  readonly bot?: string;
  readonly status?: string;
  readonly routine?: string;
  readonly limit?: string;
  readonly reason?: string;
  readonly url?: string;
  readonly token?: string;
  readonly fetchImpl?: typeof fetch;
  readonly findServer?: typeof findRunningServer;
}

interface BotApiTarget {
  readonly baseUrl: string;
  readonly token: string;
}

interface BotApiResponse {
  readonly ok: boolean;
  readonly status: number;
  readonly body: unknown;
}

interface BotStatusResponse {
  readonly estop: boolean;
  readonly estopEpoch?: number;
  readonly runDriverRunning: boolean;
  readonly classBEnabled: boolean;
  readonly arbiterOwner: string | null;
  readonly takeoverState: string | null;
  readonly activeBrokerGrants: number;
  readonly afBridgeReady: boolean;
}

interface BotSummaryRecord {
  readonly botId: string;
  readonly slug: string;
  readonly displayName: string;
  readonly kind: string;
  readonly role: string;
  readonly autonomyLevel: number;
  readonly execTier: number;
  readonly policyEpoch: number;
  readonly state: string;
}

interface BotInspectResponse {
  readonly bot: BotSummaryRecord;
  readonly providerBinding?: { readonly bindingId?: string; readonly provider?: string } | null;
  readonly currentRunId?: string | null;
  readonly computerState?: string;
  readonly ephemeralSessions?: readonly unknown[];
  readonly memoryNotes?: readonly unknown[];
  readonly guards?: readonly { readonly guard?: string; readonly mode?: string }[];
  readonly capabilities?: readonly { readonly capability?: string }[];
  readonly connections?: readonly { readonly connectorId?: string }[];
  readonly routines?: readonly {
    readonly routineId?: string;
    readonly triggerKind?: string;
    readonly state?: string;
    readonly watchDisabled?: boolean;
  }[];
  readonly deliverables?: readonly unknown[];
  readonly vaultCredentialRefs?: readonly unknown[];
  readonly usageSummary?: {
    readonly windowHours: number;
    readonly tokens24h: number;
    readonly runCount24h: number;
    readonly activeRunCount: number;
    readonly failedRunCount24h: number;
    readonly costUsd24h: number;
  };
}

interface BotPackRecord {
  readonly packId: string;
  readonly packVersion?: number;
  readonly title: string;
  readonly summary?: string;
  readonly category?: string;
  readonly domain?: string;
  readonly executionProfile?: string;
  readonly autonomyLevel?: number;
  readonly execTier?: number;
}

interface BotApprovalRecord {
  readonly approvalId: string;
  readonly cardId?: string | null;
  readonly botId: string;
  readonly botName?: string;
  readonly runId?: string | null;
  readonly actionClass: string;
  readonly riskClass: string;
  readonly reversible?: boolean;
  readonly tainted?: boolean;
  readonly status: string;
  readonly expiresAtMs?: number;
  readonly expiresAt?: number;
}

interface BotApprovalsResponse {
  readonly estop: boolean;
  readonly approvals: readonly BotApprovalRecord[];
  readonly cards?: readonly unknown[];
}

interface BotEstopResponse {
  readonly estop: boolean;
  readonly estopEpoch?: number;
  readonly bumpedBots?: number;
  readonly voidedApprovals?: number;
  readonly voidedInstallApprovals?: number;
  readonly estoppedRuns?: number;
  readonly updatedSteps?: number;
  readonly pausedBots?: number;
  readonly clearedBy?: string;
  readonly channel?: string;
  readonly actorKind?: string;
}

interface BotWorkflowRecord {
  readonly workflowRunId: string;
  readonly workflowId: string;
  readonly botId: string;
  readonly status: string;
  readonly completedSteps: number;
  readonly stepCount: number;
}

interface BotWatchRecord {
  readonly watchId: string;
  readonly botId: string;
  readonly routineId: string;
  readonly baselineRecorded: boolean;
  readonly changeSeq: number;
  readonly consecutiveErrors: number;
  readonly watchDisabled?: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validateBaseUrl(rawUrl: string): string | null {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    return parsed.origin + parsed.pathname.replace(/\/+$/, "");
  } catch {
    return null;
  }
}

function parsePositiveInt(raw: string): number | null {
  if (!/^[1-9]\d*$/.test(raw)) return null;
  const value = Number(raw);
  return Number.isSafeInteger(value) && value > 0 ? value : null;
}

function extractApiError(status: number, body: unknown): { code?: string; message: string } {
  if (isRecord(body)) {
    const err = body.error;
    if (isRecord(err)) {
      const code = typeof err.code === "string" ? err.code : undefined;
      const message =
        typeof err.message === "string" && err.message.length > 0
          ? err.message
          : `Request failed with HTTP ${status}.`;
      return { ...(code ? { code } : {}), message };
    }
    if (typeof err === "string" && err.length > 0) {
      const message =
        typeof body.message === "string" && body.message.length > 0 ? body.message : err;
      return { code: err, message };
    }
    if (typeof body.message === "string" && body.message.length > 0) {
      return { message: body.message };
    }
  }
  return { message: `Request failed with HTTP ${status}.` };
}

function reportError(
  message: string,
  opts: { json?: boolean; body?: unknown; status?: number },
): void {
  if (opts.json) {
    const payload =
      opts.body !== undefined && opts.body !== null
        ? opts.body
        : { error: { ...(opts.status !== undefined ? { status: opts.status } : {}), message } };
    console.error(JSON.stringify(payload, null, 2));
    return;
  }
  console.error(message);
}

async function resolveApiTarget(
  home: string,
  opts: BotsCommandOptions,
): Promise<{ target: BotApiTarget } | { error: string; exitCode: number }> {
  if (opts.url !== undefined) {
    const validated = validateBaseUrl(opts.url);
    if (!validated) {
      return { error: `Invalid server URL "${opts.url}".`, exitCode: 2 };
    }
    const token = opts.token ?? ensureInstallToken(ensureHome(home).token);
    return { target: { baseUrl: validated, token } };
  }
  const paths = ensureHome(home);
  const findServer = opts.findServer ?? findRunningServer;
  const running = await findServer(paths.serverLock);
  if (!running) {
    return {
      error: "AgentFlow server is not running. Start it first or pass --url <baseUrl>.",
      exitCode: 1,
    };
  }
  const token = opts.token ?? ensureInstallToken(paths.token);
  return { target: { baseUrl: `http://127.0.0.1:${running.port}`, token } };
}

async function requestBotApi(
  target: BotApiTarget,
  path: string,
  init: { method: "GET" | "POST"; body?: unknown },
  fetchImpl: typeof fetch,
): Promise<{ response: BotApiResponse } | { error: string }> {
  const headers: Record<string, string> = {
    authorization: `Bearer ${target.token}`,
    accept: "application/json",
  };
  if (init.body !== undefined) {
    headers["content-type"] = "application/json";
  }
  try {
    const res = await fetchImpl(`${target.baseUrl}${path}`, {
      method: init.method,
      headers,
      body: init.body === undefined ? undefined : JSON.stringify(init.body),
      signal: AbortSignal.timeout(10_000),
    });
    const body = await res.json().catch(() => null);
    return { response: { ok: res.ok, status: res.status, body } };
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    return { error: `Failed to reach AgentFlow server: ${detail}` };
  }
}

function buildQuery(params: Record<string, string | undefined>): string {
  const query = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined && value.length > 0) {
      query.set(key, value);
    }
  }
  const encoded = query.toString();
  return encoded.length > 0 ? `?${encoded}` : "";
}

function printStatus(data: BotStatusResponse): void {
  const epochSuffix = data.estopEpoch !== undefined ? ` (epoch ${data.estopEpoch})` : "";
  console.log(`E-Stop:         ${data.estop ? "ACTIVE" : "OFF"}${epochSuffix}`);
  console.log(`Run driver:     ${data.runDriverRunning ? "running" : "stopped"}`);
  console.log(`Class B:        ${data.classBEnabled ? "enabled" : "disabled"}`);
  console.log(`Arbiter owner:  ${data.arbiterOwner ?? "none"}`);
  console.log(`Takeover state: ${data.takeoverState ?? "none"}`);
  console.log(`Broker grants:  ${data.activeBrokerGrants}`);
  console.log(`af bridge:      ${data.afBridgeReady ? "ready" : "not ready"}`);
}

function printBotsList(bots: readonly BotSummaryRecord[]): void {
  if (bots.length === 0) {
    console.log("No bots found.");
    return;
  }
  for (const bot of bots) {
    console.log(
      `${bot.botId}\t${bot.state}\tL${bot.autonomyLevel}/T${bot.execTier}\t${bot.kind}\t${bot.displayName} (${bot.slug})`,
    );
  }
}

function printBotInspection(data: BotInspectResponse): void {
  const { bot } = data;
  console.log(`Bot:            ${bot.displayName} (${bot.botId})`);
  console.log(`Slug:           ${bot.slug}`);
  console.log(`Kind / Role:    ${bot.kind} / ${bot.role}`);
  console.log(`State:          ${bot.state}`);
  console.log(`Autonomy / Tier:L${bot.autonomyLevel} / T${bot.execTier}`);
  console.log(`Policy epoch:   ${bot.policyEpoch}`);
  if (data.computerState !== undefined) {
    console.log(`Computer state: ${data.computerState}`);
  }
  if (data.currentRunId !== undefined) {
    console.log(`Current run:    ${data.currentRunId ?? "none"}`);
  }
  if (data.providerBinding !== undefined) {
    const bindingLabel = data.providerBinding
      ? (data.providerBinding.bindingId ?? data.providerBinding.provider ?? "bound")
      : "none";
    console.log(`Provider:       ${bindingLabel}`);
  }
  if (data.capabilities) {
    const names = data.capabilities.map((c) => c.capability).filter(Boolean);
    console.log(
      `Capabilities:   ${names.length > 0 ? names.join(", ") : "none"} (${data.capabilities.length})`,
    );
  }
  if (data.guards) {
    console.log(`Guards:         ${data.guards.length}`);
  }
  if (data.connections) {
    console.log(`Connections:    ${data.connections.length}`);
  }
  if (data.routines) {
    console.log(`Routines:       ${data.routines.length}`);
  }
  if (data.deliverables) {
    console.log(`Deliverables:   ${data.deliverables.length}`);
  }
  if (data.memoryNotes) {
    console.log(`Memory notes:   ${data.memoryNotes.length}`);
  }
  if (data.ephemeralSessions) {
    console.log(`Ephemeral:      ${data.ephemeralSessions.length}`);
  }
  if (data.vaultCredentialRefs) {
    console.log(`Vault refs:     ${data.vaultCredentialRefs.length}`);
  }
  if (data.usageSummary) {
    const u = data.usageSummary;
    console.log(
      `Usage (${u.windowHours}h):    runs=${u.runCount24h} active=${u.activeRunCount} failed=${u.failedRunCount24h} tokens=${u.tokens24h} cost=$${u.costUsd24h.toFixed(4)}`,
    );
  }
}

function printPacks(packs: readonly BotPackRecord[]): void {
  if (packs.length === 0) {
    console.log("No scenario packs available.");
    return;
  }
  for (const pack of packs) {
    const level = pack.autonomyLevel !== undefined ? `L${pack.autonomyLevel}` : "L?";
    const tier = pack.execTier !== undefined ? `T${pack.execTier}` : "T?";
    const category = pack.category ?? pack.domain ?? "general";
    console.log(`${pack.packId}\t${category}\t${level}/${tier}\t${pack.title}`);
  }
}

function printApprovals(data: BotApprovalsResponse): void {
  if (data.estop) {
    console.log("WARNING: Bot E-Stop is ACTIVE.");
  }
  if (data.approvals.length === 0) {
    console.log("No approvals found.");
    return;
  }
  for (const item of data.approvals) {
    const botLabel = item.botName ? `${item.botName} (${item.botId})` : item.botId;
    const flags: string[] = [];
    if (item.tainted) flags.push("tainted");
    if (item.reversible === false) flags.push("irreversible");
    const suffix = flags.length > 0 ? ` [${flags.join(",")}]` : "";
    console.log(
      `${item.approvalId}\t${item.status}\t${item.riskClass}\t${item.actionClass}\t${botLabel}${suffix}`,
    );
  }
}

function printEstop(data: BotEstopResponse): void {
  const epochSuffix = data.estopEpoch !== undefined ? ` (epoch ${data.estopEpoch})` : "";
  if (data.estop) {
    console.log(`Bot E-Stop ENGAGED${epochSuffix}.`);
    console.log(
      `Bumped bots: ${data.bumpedBots ?? 0}, voided approvals: ${data.voidedApprovals ?? 0}, estopped runs: ${data.estoppedRuns ?? 0}, updated steps: ${data.updatedSteps ?? 0}.`,
    );
    return;
  }
  console.log(`Bot E-Stop RELEASED${epochSuffix}.`);
  const actor = data.clearedBy ?? data.actorKind ?? "desktop_owner";
  console.log(`Paused bots: ${data.pausedBots ?? 0}, cleared by: ${actor}.`);
}

function printWorkflows(workflows: readonly BotWorkflowRecord[]): void {
  if (workflows.length === 0) {
    console.log("No workflow runs found.");
    return;
  }
  for (const run of workflows) {
    console.log(
      `${run.workflowRunId}\t${run.status}\t${run.completedSteps}/${run.stepCount}\t${run.workflowId}\t${run.botId}`,
    );
  }
}

function printWatches(watches: readonly BotWatchRecord[]): void {
  if (watches.length === 0) {
    console.log("No watches found.");
    return;
  }
  for (const watch of watches) {
    const state = watch.watchDisabled ? "disabled" : "active";
    const baseline = watch.baselineRecorded ? "baseline" : "init";
    console.log(
      `${watch.watchId}\t${state}\t${baseline}\tseq=${watch.changeSeq}\terrors=${watch.consecutiveErrors}\t${watch.botId}/${watch.routineId}`,
    );
  }
}

async function executeApiCall(
  home: string,
  opts: BotsCommandOptions,
  path: string,
  init: { method: "GET" | "POST"; body?: unknown },
  onSuccess: (body: unknown) => void,
): Promise<number> {
  const resolved = await resolveApiTarget(home, opts);
  if ("error" in resolved) {
    reportError(resolved.error, { json: opts.json });
    return resolved.exitCode;
  }
  const fetchImpl = opts.fetchImpl ?? fetch;
  const result = await requestBotApi(resolved.target, path, init, fetchImpl);
  if ("error" in result) {
    reportError(result.error, { json: opts.json });
    return 1;
  }
  const { response } = result;
  if (!response.ok) {
    const parsedErr = extractApiError(response.status, response.body);
    const prefix = parsedErr.code ? `[${parsedErr.code}] ` : "";
    reportError(`Error (${response.status}): ${prefix}${parsedErr.message}`, {
      json: opts.json,
      body: response.body,
      status: response.status,
    });
    return 1;
  }
  if (opts.json) {
    console.log(JSON.stringify(response.body, null, 2));
    return 0;
  }
  onSuccess(response.body);
  return 0;
}

export async function botsCommand(
  home: string,
  subArgs: readonly string[],
  opts: BotsCommandOptions = {},
): Promise<number> {
  const subcommand = subArgs[0];
  if (subcommand === "help") {
    console.log(BOTS_HELP);
    return 0;
  }
  if (!subcommand) {
    console.error(`Missing bots subcommand.\n\n${BOTS_HELP}`);
    return 2;
  }

  switch (subcommand) {
    case "status": {
      if (subArgs.length > 1) {
        console.error("Usage: codeden bots status [--json]");
        return 2;
      }
      return executeApiCall(home, opts, "/api/bots/status", { method: "GET" }, (body) => {
        printStatus(body as BotStatusResponse);
      });
    }
    case "list": {
      if (subArgs.length > 1) {
        console.error("Usage: codeden bots list [--all] [--json]");
        return 2;
      }
      const query = buildQuery({ includeArchived: opts.all ? "true" : undefined });
      return executeApiCall(home, opts, `/api/bots${query}`, { method: "GET" }, (body) => {
        const data = body as { bots?: BotSummaryRecord[] };
        printBotsList(Array.isArray(data?.bots) ? data.bots : []);
      });
    }
    case "inspect": {
      const botId = subArgs[1]?.trim();
      if (!botId || subArgs.length > 2) {
        console.error("Usage: codeden bots inspect <botId> [--json]");
        return 2;
      }
      return executeApiCall(
        home,
        opts,
        `/api/bots/${encodeURIComponent(botId)}`,
        { method: "GET" },
        (body) => {
          printBotInspection(body as BotInspectResponse);
        },
      );
    }
    case "packs": {
      if (subArgs.length > 1) {
        console.error("Usage: codeden bots packs [--json]");
        return 2;
      }
      return executeApiCall(home, opts, "/api/bots/packs", { method: "GET" }, (body) => {
        const data = body as { packs?: BotPackRecord[] };
        printPacks(Array.isArray(data?.packs) ? data.packs : []);
      });
    }
    case "approvals": {
      if (subArgs.length > 1) {
        console.error(
          "Usage: codeden bots approvals [--bot <botId>] [--status <pending|all>] [--all] [--json]",
        );
        return 2;
      }
      const status = opts.status ?? (opts.all ? "all" : undefined);
      if (status !== undefined && status !== "pending" && status !== "all") {
        console.error(`Invalid approvals status "${status}". Expected "pending" or "all".`);
        return 2;
      }
      const query = buildQuery({ botId: opts.bot, status });
      return executeApiCall(
        home,
        opts,
        `/api/bots/approvals${query}`,
        { method: "GET" },
        (body) => {
          const data = body as Partial<BotApprovalsResponse>;
          printApprovals({
            estop: Boolean(data?.estop),
            approvals: Array.isArray(data?.approvals) ? data.approvals : [],
            cards: Array.isArray(data?.cards) ? data.cards : undefined,
          });
        },
      );
    }
    case "estop": {
      const action = subArgs[1];
      if ((action !== "on" && action !== "off") || subArgs.length > 2) {
        console.error("Usage: codeden bots estop <on|off> [--reason <text>] [--json]");
        return 2;
      }
      const payload: { active: boolean; reason?: string } = {
        active: action === "on",
        ...(opts.reason !== undefined && opts.reason.trim().length > 0
          ? { reason: opts.reason.trim() }
          : {}),
      };
      return executeApiCall(
        home,
        opts,
        "/api/bots/estop",
        { method: "POST", body: payload },
        (body) => {
          printEstop(body as BotEstopResponse);
        },
      );
    }
    case "workflows": {
      if (subArgs.length > 1) {
        console.error(
          "Usage: codeden bots workflows [--bot <botId>] [--status <status>] [--limit <n>] [--json]",
        );
        return 2;
      }
      let limitValue: string | undefined;
      if (opts.limit !== undefined) {
        const parsedLimit = parsePositiveInt(opts.limit);
        if (parsedLimit === null) {
          console.error(`Invalid --limit "${opts.limit}". Expected a positive integer.`);
          return 2;
        }
        limitValue = String(parsedLimit);
      }
      const query = buildQuery({ botId: opts.bot, status: opts.status, limit: limitValue });
      return executeApiCall(
        home,
        opts,
        `/api/bots/workflows${query}`,
        { method: "GET" },
        (body) => {
          const data = body as { workflows?: BotWorkflowRecord[] };
          printWorkflows(Array.isArray(data?.workflows) ? data.workflows : []);
        },
      );
    }
    case "watches": {
      if (subArgs.length > 1) {
        console.error(
          "Usage: codeden bots watches [--bot <botId>] [--routine <routineId>] [--limit <n>] [--json]",
        );
        return 2;
      }
      let limitValue: string | undefined;
      if (opts.limit !== undefined) {
        const parsedLimit = parsePositiveInt(opts.limit);
        if (parsedLimit === null) {
          console.error(`Invalid --limit "${opts.limit}". Expected a positive integer.`);
          return 2;
        }
        limitValue = String(parsedLimit);
      }
      const query = buildQuery({ botId: opts.bot, routineId: opts.routine, limit: limitValue });
      return executeApiCall(home, opts, `/api/bots/watches${query}`, { method: "GET" }, (body) => {
        const data = body as { watches?: BotWatchRecord[] };
        printWatches(Array.isArray(data?.watches) ? data.watches : []);
      });
    }
    default: {
      console.error(`Unknown bots subcommand "${subcommand}".\n\n${BOTS_HELP}`);
      return 2;
    }
  }
}
