import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotRecord } from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import {
  detectInternalDisclosureQuery,
  INTERNAL_DISCLOSURE_REFUSAL_KO,
} from "../../security/internal-disclosure-guard";
import { loadBotCapabilities } from "../core/bot-snapshot";
import { BotStore } from "../core/bot-store";
import { isEstopFlagActive } from "../core/bot-validation";
import { type ArtifactVault, MemoryArtifactVault } from "../receipts/receipt-validators";
import {
  buildPromptPreview,
  createBotRunRuntime,
  type ExecuteBotRunOptions,
  type ExecuteBotRunResult,
  hasSqliteTable,
  sha256Hex,
  startBotRunWithStep,
  storeDeliverableArtifact,
  validateRunnableBot,
} from "./bot-run-shared";
import { runInSavepointTx } from "./run-fsm";

export {
  abortActiveBotRuns,
  type BotMediaExecutionOptions,
  type BotModelBindingInfo,
  BotModelExecutionError,
  type BotModelExecutionRequest,
  type BotModelExecutor,
  type BotModelUtilityConfig,
  type CreateCompositeBotModelExecutorOptions,
  type CreateRunnerBotModelExecutorOptions,
  createCompositeBotModelExecutor,
  createRunnerBotModelExecutor,
  type ExecuteBotRunLiveOptions,
  type ExecuteBotRunLiveResult,
  executeBotRunLive,
  isHttpTextHarness,
} from "./bot-live-run";
export type {
  ArtifactPutVault,
  BotRunSummary,
  ExecuteBotRunError,
  ExecuteBotRunOptions,
  ExecuteBotRunResult,
} from "./bot-run-shared";
export { hasSqliteTable } from "./bot-run-shared";

export interface BotRoutineSummary {
  readonly routineId: string;
  readonly triggerKind: string;
  readonly state: "enabled" | "paused" | "needs_you";
  readonly watchDisabled: boolean;
  readonly consecutiveErrors: number;
  readonly lastTickResult: string | null;
  readonly lastTickAt: number | null;
  readonly needsYouCardId: string | null;
}

export interface LoadedBotInfo {
  readonly botId: string;
  readonly slug: string;
  readonly displayName: string;
  readonly kind: string;
  readonly role: string;
  readonly state: string;
  readonly autonomyLevel: number;
  readonly capabilities: readonly string[];
  readonly routines: readonly BotRoutineSummary[];
}

const ROLE_KEYWORD_GROUPS: ReadonlyArray<{
  readonly roles: readonly string[];
  readonly keywords: readonly string[];
}> = [
  {
    roles: ["research", "research_watch", "watch"],
    keywords: [
      "research",
      "feed",
      "feeds",
      "rss",
      "monitor",
      "watch",
      "news",
      "article",
      "cite",
      "citation",
      "summarize",
      "brief",
      "조사",
      "리서치",
      "모니터링",
      "피드",
      "요약",
      "보고서",
    ],
  },
  {
    roles: ["content", "content_studio", "studio"],
    keywords: [
      "content",
      "carousel",
      "slide",
      "slides",
      "deck",
      "pdf",
      "social",
      "post",
      "image",
      "design",
      "콘텐츠",
      "카드뉴스",
      "슬라이드",
      "이미지",
      "초안",
    ],
  },
  {
    roles: ["inbox", "inbox_calendar_draft", "inbox_triage", "calendar", "email"],
    keywords: [
      "inbox",
      "email",
      "mail",
      "reply",
      "calendar",
      "schedule",
      "meeting",
      "thread",
      "메일",
      "이메일",
      "답장",
      "일정",
      "캘린더",
      "받은편지함",
    ],
  },
  {
    roles: ["ops_incident", "incident", "ops"],
    keywords: [
      "incident",
      "alert",
      "alerts",
      "outage",
      "triage",
      "telemetry",
      "log",
      "logs",
      "error",
      "errors",
      "latency",
      "crash",
      "oncall",
      "장애",
      "알림",
      "인시던트",
      "로그",
      "오류",
      "트리아지",
    ],
  },
  {
    roles: ["data_analysis", "data_analyst", "finance", "data"],
    keywords: [
      "csv",
      "sql",
      "data",
      "analytics",
      "reconcile",
      "pos",
      "ledger",
      "kpi",
      "chart",
      "spreadsheet",
      "데이터",
      "분석",
      "정산",
      "매출",
      "표",
      "지표",
    ],
  },
  {
    roles: ["coding", "coding_coordinator"],
    keywords: [
      "code",
      "coding",
      "repo",
      "bug",
      "fix",
      "pr",
      "test",
      "refactor",
      "build",
      "implement",
      "af",
      "코드",
      "코딩",
      "버그",
      "수정",
      "테스트",
      "구현",
      "레포",
    ],
  },
  {
    roles: ["tool_builder", "tinkerbot"],
    keywords: [
      "tool",
      "http",
      "api",
      "openapi",
      "schema",
      "plugin",
      "skill",
      "patch",
      "도구",
      "스킬",
      "패치",
    ],
  },
  {
    roles: ["ops_doctor", "eggbot"],
    keywords: [
      "doctor",
      "health",
      "audit",
      "token",
      "tokens",
      "optimize",
      "routine",
      "routines",
      "bloat",
      "quiet",
      "진단",
      "최적화",
      "토큰",
      "루틴",
      "점검",
    ],
  },
];

function loadPackRoutineKinds(db: DatabaseSync, botId: string): Map<string, string> {
  const kinds = new Map<string, string>();
  if (!hasSqliteTable(db, "p45_install_intents")) return kinds;
  const rows = db
    .prepare(
      "SELECT pack_json FROM p45_install_intents WHERE provisioned_bot_id = ? AND state = 'committed' AND pack_json IS NOT NULL",
    )
    .all(botId) as Array<{ readonly pack_json?: string }>;
  for (const row of rows) {
    if (!row.pack_json) continue;
    try {
      const parsed = JSON.parse(row.pack_json) as {
        routines?: Array<{ routineId?: string; triggerKind?: string }>;
      };
      for (const r of parsed.routines ?? []) {
        if (typeof r.routineId === "string" && typeof r.triggerKind === "string") {
          kinds.set(r.routineId, r.triggerKind);
        }
      }
    } catch (err) {
      console.error("Failed to parse pack_json for routine kinds", err);
    }
  }
  return kinds;
}

export function loadBotRoutinesSummary(db: DatabaseSync, botId: string): BotRoutineSummary[] {
  const routineMap = new Map<string, BotRoutineSummary>();
  const packKinds = loadPackRoutineKinds(db, botId);

  if (hasSqliteTable(db, "bot_watch_cursors")) {
    const watchRows = db
      .prepare(
        `SELECT routine_id, consecutive_errors, needs_you_card_id, watch_disabled
           FROM bot_watch_cursors
          WHERE bot_id = ?
          ORDER BY updated_at DESC
          LIMIT 100`,
      )
      .all(botId) as unknown as Array<{
      readonly routine_id: string;
      readonly consecutive_errors: number;
      readonly needs_you_card_id: string | null;
      readonly watch_disabled: number;
    }>;
    for (const row of watchRows) {
      routineMap.set(row.routine_id, {
        routineId: row.routine_id,
        triggerKind: packKinds.get(row.routine_id) ?? "watch",
        state:
          row.watch_disabled === 1 ? "paused" : row.needs_you_card_id ? "needs_you" : "enabled",
        watchDisabled: row.watch_disabled === 1,
        consecutiveErrors: Number(row.consecutive_errors),
        lastTickResult: null,
        lastTickAt: null,
        needsYouCardId: row.needs_you_card_id,
      });
    }
  }

  if (hasSqliteTable(db, "bot_occurrences")) {
    const occRows = db
      .prepare(
        `SELECT routine_id, source
           FROM bot_occurrences
          WHERE bot_id = ?
          GROUP BY routine_id, source
          LIMIT 100`,
      )
      .all(botId) as unknown as Array<{
      readonly routine_id: string;
      readonly source: string;
    }>;
    for (const row of occRows) {
      if (!routineMap.has(row.routine_id)) {
        routineMap.set(row.routine_id, {
          routineId: row.routine_id,
          triggerKind: row.source,
          state: "enabled",
          watchDisabled: false,
          consecutiveErrors: 0,
          lastTickResult: null,
          lastTickAt: null,
          needsYouCardId: null,
        });
      }
    }
  }

  if (hasSqliteTable(db, "bot_routines")) {
    const routineRows = db
      .prepare(
        "SELECT routine_id, trigger_kind, state, watch_disabled FROM bot_routines WHERE bot_id = ? LIMIT 100",
      )
      .all(botId) as unknown as Array<{
      readonly routine_id: string;
      readonly trigger_kind?: string;
      readonly state: string;
      readonly watch_disabled?: number;
    }>;
    for (const row of routineRows) {
      const disabled = row.watch_disabled === 1 || row.state === "paused";
      routineMap.set(row.routine_id, {
        routineId: row.routine_id,
        triggerKind: row.trigger_kind ?? packKinds.get(row.routine_id) ?? "cron",
        state: disabled ? "paused" : row.state === "needs_you" ? "needs_you" : "enabled",
        watchDisabled: disabled,
        consecutiveErrors: 0,
        lastTickResult: null,
        lastTickAt: null,
        needsYouCardId: null,
      });
    }
  }

  if (hasSqliteTable(db, "trigger_routine_state")) {
    const stateStmt = db.prepare(
      "SELECT state, consecutive_precheck_failures FROM trigger_routine_state WHERE routine_id = ?",
    );
    for (const [routineId, entry] of routineMap.entries()) {
      const stateRow = stateStmt.get(routineId) as
        | {
            readonly state: "enabled" | "paused" | "needs_you";
            readonly consecutive_precheck_failures: number;
          }
        | undefined;
      if (stateRow) {
        routineMap.set(routineId, {
          ...entry,
          state: entry.watchDisabled ? "paused" : stateRow.state,
          consecutiveErrors: Math.max(
            entry.consecutiveErrors,
            Number(stateRow.consecutive_precheck_failures),
          ),
        });
      }
    }
  }

  if (hasSqliteTable(db, "bot_occurrence_ticks")) {
    const tickStmt = db.prepare(
      `SELECT result, at
         FROM bot_occurrence_ticks
        WHERE bot_id = ? AND routine_id = ?
        ORDER BY at DESC
        LIMIT 1`,
    );
    for (const [routineId, entry] of routineMap.entries()) {
      const tick = tickStmt.get(botId, routineId) as
        | { readonly result: string; readonly at: number }
        | undefined;
      if (tick) {
        routineMap.set(routineId, {
          ...entry,
          lastTickResult: tick.result,
          lastTickAt: Number(tick.at),
        });
      }
    }
  }

  return Array.from(routineMap.values());
}

export function listLoadedBots(db: DatabaseSync): LoadedBotInfo[] {
  if (!hasSqliteTable(db, "bots")) return [];
  const store = new BotStore(db, { skipSchemaInit: true });
  const bots = store.listBots(false);
  const hasCaps = hasSqliteTable(db, "bot_capabilities");
  return bots.map((bot) => ({
    botId: bot.botId,
    slug: bot.slug,
    displayName: bot.displayName,
    kind: bot.kind,
    role: bot.role,
    state: bot.state,
    autonomyLevel: bot.autonomyLevel,
    capabilities: hasCaps ? loadBotCapabilities(db, bot.botId).map((c) => c.capability) : [],
    routines: loadBotRoutinesSummary(db, bot.botId),
  }));
}

export function listBotRuns(
  db: DatabaseSync,
  botId: string,
  limit = 50,
): Array<{
  readonly runId: string;
  readonly botId: string;
  readonly state: string;
  readonly prompt: string;
  readonly summary: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}> {
  if (!hasSqliteTable(db, "bot_runs")) return [];
  const capped = Math.max(1, Math.min(limit, 50));
  const rows = db
    .prepare(
      `SELECT run_id, bot_id, state, created_at, updated_at
         FROM bot_runs
        WHERE bot_id = ?
        ORDER BY created_at DESC, rowid DESC
        LIMIT ?`,
    )
    .all(botId, capped) as unknown as Array<{
    readonly run_id: string;
    readonly bot_id: string;
    readonly state: string;
    readonly created_at: number;
    readonly updated_at: number;
  }>;
  if (rows.length === 0) return [];

  const promptByRun = new Map<string, string[]>();
  const summaryByRun = new Map<string, string | null>();
  if (hasSqliteTable(db, "bot_run_events")) {
    const placeholders = rows.map(() => "?").join(", ");
    const eventRows = db
      .prepare(
        `SELECT run_id, type, payload_json
           FROM bot_run_events
          WHERE run_id IN (${placeholders})
            AND type IN ('run.prompt', 'run.prompt_chunk', 'run.outcome', 'run.state_changed')
          ORDER BY seq ASC`,
      )
      .all(...rows.map((r) => r.run_id)) as unknown as Array<{
      readonly run_id: string;
      readonly type: string;
      readonly payload_json: string;
    }>;
    for (const ev of eventRows) {
      let parsed: Record<string, unknown> | null = null;
      try {
        parsed = JSON.parse(ev.payload_json) as Record<string, unknown>;
      } catch {
        continue;
      }
      if (!parsed) continue;
      if (ev.type === "run.prompt" || ev.type === "run.prompt_chunk") {
        if (typeof parsed.prompt === "string") {
          const list = promptByRun.get(ev.run_id) ?? [];
          list.push(parsed.prompt);
          promptByRun.set(ev.run_id, list);
        }
      } else if (ev.type === "run.outcome") {
        if (typeof parsed.summary === "string") {
          summaryByRun.set(ev.run_id, parsed.summary);
        }
      } else if (ev.type === "run.state_changed" && !summaryByRun.has(ev.run_id)) {
        const meta = parsed.metadata as Record<string, unknown> | undefined;
        if (typeof meta?.summary === "string") {
          summaryByRun.set(ev.run_id, meta.summary);
        }
      }
    }
  }

  return rows.map((row) => ({
    runId: row.run_id,
    botId: row.bot_id,
    state: row.state,
    prompt: (promptByRun.get(row.run_id) ?? []).join(""),
    summary: summaryByRun.get(row.run_id) ?? null,
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  }));
}

function tokenizeLower(text: string): Set<string> {
  const tokens = new Set<string>();
  for (const part of text.toLowerCase().split(/[\s,.;:!?()[\]{}"'`/\\_-]+/)) {
    if (part.length >= 2) tokens.add(part);
  }
  return tokens;
}

function scoreBotForPrompt(
  bot: BotRecord,
  capabilities: readonly string[],
  prompt: string,
  projectId?: string,
): number {
  const lowerPrompt = prompt.toLowerCase();
  const promptTokens = tokenizeLower(prompt);
  let score = 0;

  if (lowerPrompt.includes(bot.displayName.toLowerCase())) score += 50;
  if (lowerPrompt.includes(bot.slug.toLowerCase())) score += 50;

  for (const roleToken of tokenizeLower(bot.role)) {
    if (promptTokens.has(roleToken) || lowerPrompt.includes(roleToken)) {
      score += 20;
    }
  }

  for (const cap of capabilities) {
    for (const capToken of tokenizeLower(cap)) {
      if (promptTokens.has(capToken)) score += 10;
    }
  }

  const normalizedRole = bot.role.toLowerCase();
  const normalizedSlug = bot.slug.toLowerCase();
  for (const group of ROLE_KEYWORD_GROUPS) {
    const roleMatches = group.roles.some(
      (r) => normalizedRole.includes(r) || normalizedSlug.includes(r),
    );
    if (!roleMatches) continue;
    for (const kw of group.keywords) {
      if (kw.length <= 2 ? promptTokens.has(kw) : lowerPrompt.includes(kw)) {
        score += 15;
      }
    }
  }

  if (projectId && (normalizedRole.includes("coding") || normalizedSlug.includes("coding"))) {
    score += 10;
  }
  return score;
}

export function resolveTargetBot(
  db: DatabaseSync,
  opts: { readonly bot?: string; readonly prompt: string; readonly projectId?: string },
):
  | { readonly ok: true; readonly bot: BotRecord; readonly matchedBy: "explicit" | "auto" }
  | {
      readonly ok: false;
      readonly status: 404 | 409;
      readonly code: string;
      readonly message: string;
    } {
  if (!hasSqliteTable(db, "bots")) {
    return { ok: false, status: 404, code: "bot_not_found", message: "No bots table available" };
  }
  if (hasSqliteTable(db, "desk_flags") && isEstopFlagActive(db)) {
    return {
      ok: false,
      status: 409,
      code: "E_ESTOP",
      message: "Bot execution blocked while E-Stop is active",
    };
  }
  const store = new BotStore(db, { skipSchemaInit: true });
  const nonArchived = store.listBots(false);

  const explicit = opts.bot?.trim();
  if (explicit && explicit.length > 0) {
    const needle = explicit.toLowerCase();
    const activeNonArchived = nonArchived.filter((b) => b.state === "active");
    const fuzzyMatch = (pool: readonly BotRecord[]) =>
      pool.find(
        (b) =>
          b.slug.toLowerCase().includes(needle) ||
          b.displayName.toLowerCase().includes(needle) ||
          b.role.toLowerCase() === needle,
      );
    const matched =
      nonArchived.find((b) => b.botId.toLowerCase() === needle) ??
      nonArchived.find((b) => b.slug.toLowerCase() === needle) ??
      nonArchived.find((b) => b.displayName.toLowerCase() === needle) ??
      fuzzyMatch(activeNonArchived) ??
      fuzzyMatch(nonArchived);
    if (!matched) {
      return {
        ok: false,
        status: 404,
        code: "bot_not_found",
        message: `Bot '${explicit}' not found`,
      };
    }
    return { ok: true, bot: matched, matchedBy: "explicit" };
  }

  if (nonArchived.length === 0) {
    return {
      ok: false,
      status: 404,
      code: "bot_not_found",
      message: "No loaded bots available",
    };
  }
  const activeBots = nonArchived.filter((b) => b.state === "active");
  if (activeBots.length === 0) {
    return {
      ok: false,
      status: 409,
      code: "bot_paused",
      message: "All loaded bots are paused or estopped",
    };
  }

  const hasCaps = hasSqliteTable(db, "bot_capabilities");
  const ranked = activeBots
    .map((bot) => {
      const caps = hasCaps ? loadBotCapabilities(db, bot.botId).map((c) => c.capability) : [];
      return {
        bot,
        score: scoreBotForPrompt(bot, caps, opts.prompt, opts.projectId),
      };
    })
    .sort((a, b) => {
      if (b.score !== a.score) return b.score - a.score;
      const aPrimary = a.bot.kind === "primary" ? 1 : 0;
      const bPrimary = b.bot.kind === "primary" ? 1 : 0;
      if (bPrimary !== aPrimary) return bPrimary - aPrimary;
      if (b.bot.autonomyLevel !== a.bot.autonomyLevel) {
        return b.bot.autonomyLevel - a.bot.autonomyLevel;
      }
      if (a.bot.createdAt !== b.bot.createdAt) return a.bot.createdAt - b.bot.createdAt;
      return a.bot.botId.localeCompare(b.bot.botId);
    });

  const best = ranked[0];
  if (!best) {
    return { ok: false, status: 404, code: "bot_not_found", message: "No active bot found" };
  }
  return { ok: true, bot: best.bot, matchedBy: "auto" };
}

export function executeBotRun(opts: ExecuteBotRunOptions): ExecuteBotRunResult {
  const { db, botId, actorId } = opts;
  const prompt = opts.prompt.trim();
  const projectId = opts.projectId?.trim() || undefined;
  const nowMs = (opts.now ?? Date.now)();

  const validated = validateRunnableBot(db, botId, nowMs);
  if (!validated.ok) return validated;
  const { bot } = validated;

  const vault: ArtifactVault = opts.vault ?? new MemoryArtifactVault();
  const runtime = createBotRunRuntime(db, vault, () => nowMs);

  const runId = `run_${randomUUID().replaceAll("-", "")}`;
  const chainId = `chain_${randomUUID().replaceAll("-", "")}`;
  const preview = buildPromptPreview(prompt);

  const disclosureRefused = detectInternalDisclosureQuery(prompt, { context: "bot" }).blocked;
  const stepId = `step_${randomUUID().replaceAll("-", "")}`;
  const outcome = runInSavepointTx(db, () => {
    startBotRunWithStep({
      db,
      runtime,
      bot,
      runId,
      chainId,
      stepId,
      stepKind: "tool",
      actorId,
      prompt,
      projectId,
      reasonCode: disclosureRefused ? "internal_disclosure_blocked" : "direct_run_started",
    });

    const summary = disclosureRefused
      ? INTERNAL_DISCLOSURE_REFUSAL_KO
      : `Completed (${bot.displayName}): ${preview}${projectId ? ` [project: ${projectId}]` : ""}`;
    const sourceText = disclosureRefused ? summary : prompt;
    const sourceSha256 = sha256Hex(sourceText);
    const quote = sourceText.slice(0, Math.min(sourceText.length, 160));
    const reportPayload = JSON.stringify({
      title: `Run report for ${bot.displayName}`,
      summary,
      citations: [{ sourceSha256, quote }],
    });
    const deliverableId = `deliv_${randomUUID().replaceAll("-", "")}`;
    const stored = storeDeliverableArtifact(vault, deliverableId, reportPayload);
    runtime.completeStep(stepId, {
      outputSha256: stored.sha256,
      outputRef: stored.vaultRef,
    });
    runtime.registerDeliverableDraft({
      deliverableId,
      runId,
      type: "research_report",
      vaultRef: stored.vaultRef,
      artifactSha256: stored.sha256,
      required: true,
      signoffRequired: false,
    });
    runtime.validateDeliverable(deliverableId, {
      minSources: 1,
      sourceLedger: { [sourceSha256]: sourceText },
    });
    runtime.sealDeliverable(deliverableId);
    runtime.transitionRun(runId, "VERIFYING", { reasonCode: "direct_run_verifying" });
    const doneRun = runtime.transitionRun(runId, "DONE", {
      reasonCode: "direct_run_completed",
      metadata: { projectId: projectId ?? null, summary },
    });
    runtime.appendEvent(runId, "run.outcome", {
      state: doneRun.state,
      summary,
      projectId: projectId ?? null,
    });
    return { run: doneRun, summary };
  });

  opts.broadcaster?.emitBotStatusChanged({
    botId: bot.botId,
    runId: outcome.run.runId,
    previousState: bot.state,
    state: outcome.run.state,
    reason: "direct_run_completed",
  });

  return {
    ok: true,
    bot,
    run: {
      runId: outcome.run.runId,
      botId: outcome.run.botId,
      state: outcome.run.state,
      prompt,
      summary: outcome.summary,
      createdAt: outcome.run.createdAt,
      updatedAt: outcome.run.updatedAt,
    },
  };
}

export function toggleBotRoutine(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly routineId: string;
  readonly paused: boolean;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly now?: () => number;
}):
  | {
      readonly ok: true;
      readonly routineId: string;
      readonly state: "paused" | "active";
      readonly paused: boolean;
    }
  | {
      readonly ok: false;
      readonly status: 404 | 409;
      readonly code: string;
      readonly message: string;
    } {
  const { db, botId, routineId, paused } = opts;
  const nowMs = (opts.now ?? Date.now)();

  if (!paused && isEstopFlagActive(db)) {
    return {
      ok: false,
      status: 409,
      code: "E_ESTOP",
      message: "Cannot unpause routine while E-Stop is active",
    };
  }

  const botStore = new BotStore(db, { skipSchemaInit: true, now: () => nowMs });
  const bot = botStore.getBot(botId);
  if (!bot) {
    return { ok: false, status: 404, code: "bot_not_found", message: "Bot not found" };
  }
  if (bot.state === "archived") {
    return {
      ok: false,
      status: 409,
      code: "bot_archived",
      message: "Archived bot routines cannot be modified",
    };
  }

  const found = runInSavepointTx(db, () => {
    let matched = false;
    const watchDisabled = paused ? 1 : 0;
    const triggerState = paused ? "paused" : "enabled";

    if (hasSqliteTable(db, "bot_watch_cursors")) {
      const upd = db
        .prepare(
          "UPDATE bot_watch_cursors SET watch_disabled = ?, updated_at = ? WHERE bot_id = ? AND routine_id = ?",
        )
        .run(watchDisabled, nowMs, botId, routineId);
      if (Number(upd.changes) > 0) matched = true;
    }

    if (hasSqliteTable(db, "bot_routines")) {
      const upd = db
        .prepare(
          "UPDATE bot_routines SET state = ?, watch_disabled = ? WHERE bot_id = ? AND routine_id = ?",
        )
        .run(paused ? "paused" : "active", watchDisabled, botId, routineId);
      if (Number(upd.changes) > 0) matched = true;
    }

    if (!matched && hasSqliteTable(db, "bot_occurrences")) {
      const occ = db
        .prepare("SELECT 1 AS hit FROM bot_occurrences WHERE bot_id = ? AND routine_id = ? LIMIT 1")
        .get(botId, routineId);
      if (occ) matched = true;
    }

    if (matched && hasSqliteTable(db, "trigger_routine_state")) {
      const cols = db.prepare("PRAGMA table_info(trigger_routine_state)").all() as Array<{
        readonly name?: string;
      }>;
      const hasBotIdCol = cols.some((col) => col.name === "bot_id");
      if (hasBotIdCol) {
        db.prepare(
          `INSERT INTO trigger_routine_state (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state)
           VALUES (?, ?, NULL, 0, ?)
           ON CONFLICT(routine_id) DO UPDATE SET
             state = excluded.state,
             bot_id = COALESCE(trigger_routine_state.bot_id, excluded.bot_id)`,
        ).run(routineId, botId, triggerState);
      } else {
        db.prepare(
          `INSERT INTO trigger_routine_state (routine_id, last_precheck_sha256, consecutive_precheck_failures, state)
           VALUES (?, NULL, 0, ?)
           ON CONFLICT(routine_id) DO UPDATE SET state = excluded.state`,
        ).run(routineId, triggerState);
      }
    }

    return matched;
  });

  if (!found) {
    return {
      ok: false,
      status: 404,
      code: "routine_not_found",
      message: `Routine '${routineId}' not found for bot '${botId}'`,
    };
  }

  opts.broadcaster?.emitBotUpdated({
    botId: bot.botId,
    slug: bot.slug,
    displayName: bot.displayName,
    state: bot.state,
    policyEpoch: bot.policyEpoch,
    action: "updated",
  });

  return {
    ok: true,
    routineId,
    state: paused ? "paused" : "active",
    paused,
  };
}
