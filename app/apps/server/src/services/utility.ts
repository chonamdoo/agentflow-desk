import {
  type FollowupSuggestion,
  READ_ALOUD_FULL_MAX_CHARS,
  READ_ALOUD_SUMMARY_MAX_CHARS,
  type RunnerCommandOf,
  type Session,
  type Settings,
  type SpeechSummaryResponse,
  speechExcerpt,
} from "@codeden/contracts";
import { isUsageLimitError, type QuotaFailoverCoordinator } from "./routing/quota-failover";
import type { RunnerPort } from "./runner-port";

/** Context handed to utility jobs about a finished turn. */
export interface TurnContext {
  session: Session;
  /** The turn's final assistant message, if any. */
  finalMessage: string | null;
  /** The first user message of the session, when known. */
  firstMessage?: string | null;
  /** Files the turn changed, when known. */
  changedFiles?: string[];
}

/**
 * Small side jobs on the utility model (§7.4): session titles, follow-up suggestions when the
 * agent did not call `suggest_followups` (§7.5), and read-aloud summaries (§11.3). Jobs return
 * null for "nothing to add" and never throw: a failing side job must not break a session.
 */
export interface UtilityService {
  sessionTitle(ctx: TurnContext): Promise<string | null>;
  suggestFollowups(ctx: TurnContext): Promise<FollowupSuggestion[] | null>;
  /**
   * What read-aloud speaks for a final message (§11.3), following `voice.readAloud.content`:
   * a TL;DR of at most two short sentences, or the whole cleaned message. Never long in
   * summary mode: without a model answer it is the message's first sentence or two.
   */
  speechSummary(text: string): Promise<SpeechSummaryResponse>;
  /**
   * Where a session's work got to, for the brief of a handoff (§9), from a compact transcript
   * of it; null when the job is off or no model answered.
   */
  handoffSummary(transcript: string): Promise<string | null>;
  /**
   * A one-shot answer from the utility model for a server-side job, such as the software
   * factory's "Identify type" step; null when no model answered.
   */
  complete(job: string, system: string, prompt: string): Promise<string | null>;
}

/** A `UtilityService` that never calls a model (tests, no providers). */
export class NoopUtilityService implements UtilityService {
  async sessionTitle(): Promise<string | null> {
    return null;
  }
  async suggestFollowups(): Promise<FollowupSuggestion[] | null> {
    return null;
  }
  async speechSummary(text: string): Promise<SpeechSummaryResponse> {
    return { text: shortSpeech(plainSpeech(text)), source: "plain" };
  }
  async handoffSummary(): Promise<string | null> {
    return null;
  }
  async complete(): Promise<string | null> {
    return null;
  }
}

/** The summary-mode fallback: the first sentence or two, within the TL;DR cap. */
export function shortSpeech(plain: string): string {
  return speechExcerpt(plain, READ_ALOUD_SUMMARY_MAX_CHARS, 2);
}

/** Strip code blocks and markdown so text reads naturally aloud (§11.3). */
export function plainSpeech(text: string): string {
  return text
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
    .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/^#{1,6}\s+/gm, "")
    .replace(/^\s*[-*+]\s+/gm, "")
    .replace(/[*_~>|]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

/** Utility-model calls through the runner (`provider.oneShot`), so the server spawns nothing. */
export interface OneShotHistoryMessage {
  readonly role: "user" | "assistant" | "system";
  readonly content: string;
}

export interface OneShotPort {
  oneShot(
    providerId: string,
    req: {
      prompt: string;
      system?: string;
      messages?: readonly OneShotHistoryMessage[];
      stream?: boolean;
      model?: string;
      timeoutMs?: number;
      sessionId?: string;
      oneShotRequestId?: string;
      allowedMcpTools?: readonly string[];
      mcpToken?: string;
      accountId?: string;
      profileEnv?: Record<string, string>;
      secretEnv?: Record<string, string>;
    },
  ): Promise<string>;
  abort?(oneShotRequestId: string): Promise<void>;
  /** Providers that can run one-shots, in preference order. */
  available(): string[];
}

export function runnerOneShot(runner: RunnerPort): OneShotPort {
  return {
    oneShot: async (providerId, req) => {
      const { allowedMcpTools, mcpToken, messages, ...rest } = req;
      const command = {
        name: "provider.oneShot" as const,
        providerId,
        ...rest,
        ...(messages && messages.length > 0
          ? { messages: messages.map((m) => ({ role: m.role, content: m.content })) }
          : {}),
        ...(allowedMcpTools !== undefined ? { allowedMcpTools: [...allowedMcpTools] } : {}),
        ...(mcpToken ? { mcpToken } : {}),
      } as RunnerCommandOf<"provider.oneShot">;
      return (await runner.request(command, (req.timeoutMs ?? 60_000) + 5_000)).text;
    },
    abort: async (oneShotRequestId) => {
      await runner.request({ name: "provider.oneShot.abort", oneShotRequestId }, 5_000);
    },
    available: () =>
      runner
        .providers()
        .filter((p) => (p.capabilities.oneShot !== undefined ? p.capabilities.oneShot : true))
        .map((p) => p.id),
  };
}

const PREFERENCE = ["claude", "codex", "opencode"];
const TIMEOUT_MS = 60_000;
/** Read-aloud waits on the summary, so it gets less time than the other jobs. */
const SPEECH_TIMEOUT_MS = 30_000;

const TLDR_SYSTEM = [
  "You write the spoken TL;DR of a coding agent's final message. It is read aloud by a text-to-speech voice, so the listener cannot skim.",
  "Reply with at most two short sentences, under 200 characters in total.",
  "Say what was done and whether anything needs the user (a decision, a review, a failure). If nothing needs them, don't mention it.",
  "Plain spoken English only: no markdown, code, file paths, lists, numbers of lines or preamble such as 'Summary:'.",
].join(" ");

/** A handoff waits on its brief, so the summary gets less time than the other jobs. */
const HANDOFF_TIMEOUT_MS = 45_000;

const HANDOFF_SYSTEM = [
  "You brief a coding agent that takes over another agent's unfinished work in the same repository. It can't see the transcript below, only your summary and the code.",
  "Reply with at most 12 short Markdown bullet lines: what the task is, what was done (and how), decisions and constraints that came up, what remains, and known problems or failing checks.",
  "Be concrete: name files, commands and errors. Don't invent anything the transcript doesn't show. No preamble and no closing remarks.",
].join(" ");

/** Server-side warnings for utility jobs, shown whatever the debug setting (stderr). */
function defaultWarn(message: string): void {
  console.warn(`[codeden] ${new Date().toISOString()} ${message}`);
}

/**
 * The real `UtilityService`: a one-shot, tool-less call on a small model (§7.4). The provider
 * comes from settings (`auto` = Claude, then Codex, then OpenCode); when the chosen provider
 * fails, the others are tried. Each job can be switched off in settings.
 */
export class ProviderUtilityService implements UtilityService {
  constructor(
    private readonly deps: {
      settings: () => Settings;
      oneShot: OneShotPort;
      quotaFailover?: QuotaFailoverCoordinator;
      resolveAccountEnv?: (accountId: string) => Promise<{
        readonly profileEnv: Record<string, string>;
        readonly secretEnv: Record<string, string>;
      } | null>;
      /** Utility failures: always visible (the server log), since they change what users get. */
      warn?: (message: string) => void;
    },
  ) {}

  /** Set while no provider can run one-shots, so that is reported once, not on every job. */
  private reportedNoProvider = false;

  private warn(message: string): void {
    (this.deps.warn ?? defaultWarn)(message);
  }

  async sessionTitle(ctx: TurnContext): Promise<string | null> {
    if (isAfSession(ctx.session)) return null;
    if (!this.deps.settings().utilityModel.jobs.sessionTitles) return null;
    const source = ctx.firstMessage ?? ctx.finalMessage;
    if (!source) return null;
    const out = await this.run(
      "session title",
      [
        "Write a concise title (3 to 6 words) for a coding session that starts with the request below.",
        "Write the title strictly in the same language as the user's request (for example, write in Korean when the request is in Korean).",
        "If the request is gibberish, random keystrokes, or too short to summarize, reply with a brief neutral phrase in that same language (such as '새 대화' for Korean) instead of English meta-descriptions like 'Keyboard mash in Korean'.",
        "Reply with the title only: no quotes, no trailing punctuation.",
      ].join(" "),
      `Request:\n${clip(source, 4_000)}`,
      { sessionId: ctx.session.id },
    );
    const title = out
      ?.split("\n")[0]
      ?.replace(/^["'#\s]+|["'.\s]+$/g, "")
      .slice(0, 80);
    return title ? title : null;
  }

  async suggestFollowups(ctx: TurnContext): Promise<FollowupSuggestion[] | null> {
    if (isAfSession(ctx.session)) return null;
    if (!this.deps.settings().utilityModel.jobs.followups || !ctx.finalMessage) return null;
    const files = ctx.changedFiles?.length ? `\nFiles changed: ${ctx.changedFiles.join(", ")}` : "";
    const out = await this.run(
      "follow-ups",
      "You suggest what a developer might ask a coding agent next. Reply with 2 to 4 short prompts, one per line, written as the developer would type them. No numbering, no quotes, nothing else.",
      `The agent's final message:\n${clip(ctx.finalMessage, 6_000)}${files}`,
      { sessionId: ctx.session.id },
    );
    const lines = (out ?? "")
      .split("\n")
      .map((l) =>
        l
          .replace(/^\s*(?:[-*\d.)]+\s*)?/, "")
          .replace(/^["']|["']$/g, "")
          .trim(),
      )
      .filter((l) => l.length > 0 && l.length <= 300)
      .slice(0, 4);
    return lines.length >= 2 ? lines.map((prompt) => ({ prompt })) : null;
  }

  async speechSummary(text: string): Promise<SpeechSummaryResponse> {
    const plain = plainSpeech(text);
    if (this.deps.settings().voice.readAloud.content === "full") {
      return { text: speechExcerpt(plain, READ_ALOUD_FULL_MAX_CHARS), source: "plain" };
    }
    if (plain.length <= READ_ALOUD_SUMMARY_MAX_CHARS) return { text: plain, source: "plain" };
    const out = await this.run("read-aloud TL;DR", TLDR_SYSTEM, clip(plain, 12_000), {
      timeoutMs: SPEECH_TIMEOUT_MS,
    });
    const tldr = out ? plainSpeech(out) : "";
    if (tldr) return { text: shortSpeech(tldr), source: "utility" };
    this.warn("utility: read-aloud TL;DR unavailable, speaking the message's first sentences");
    return { text: shortSpeech(plain), source: "plain" };
  }

  async handoffSummary(transcript: string): Promise<string | null> {
    if (!this.deps.settings().utilityModel.jobs.handoffSummaries || !transcript.trim()) return null;
    const prompt = `Transcript:\n${transcript}`;
    const out = await this.run("handoff summary", HANDOFF_SYSTEM, prompt, {
      timeoutMs: HANDOFF_TIMEOUT_MS,
    });
    return out ? out.slice(0, 4_000) : null;
  }

  complete(job: string, system: string, prompt: string): Promise<string | null> {
    return this.run(job, system, prompt);
  }

  /** One-shot on the configured provider, falling back to the next; null on failure. */
  private async run(
    job: string,
    system: string,
    prompt: string,
    opts: { timeoutMs?: number; sessionId?: string } = {},
  ): Promise<string | null> {
    const { utilityModel, providers } = this.deps.settings();
    const disabled = new Set(providers.disabled);
    const available = this.deps.oneShot.available().filter((id) => !disabled.has(id));
    const chosen = utilityModel.provider === "auto" ? null : utilityModel.provider;
    const order = [chosen, ...PREFERENCE].filter(
      (id, i, all): id is string => !!id && available.includes(id) && all.indexOf(id) === i,
    );
    if (order.length === 0) {
      if (!this.reportedNoProvider) {
        this.warn(
          `utility: no provider can run the utility model (runner lists: ${available.join(", ") || "none"})`,
        );
      }
      this.reportedNoProvider = true;
      return null;
    }
    this.reportedNoProvider = false;
    for (const providerId of order) {
      const candidates = this.deps.quotaFailover
        ? this.deps.quotaFailover
            .orderedCandidates({
              scope: "bot",
              preferredPrimary: {
                providerId,
                model: providerId === chosen ? (utilityModel.model ?? undefined) : undefined,
              },
              requireOneShot: true,
            })
            .filter(
              (c) =>
                c.providerId === providerId &&
                this.deps.quotaFailover?.isCandidateHealthy(c.accountId, c.providerId),
            )
        : [
            {
              providerId,
              accountId: `default:${providerId}`,
              model: providerId === chosen ? (utilityModel.model ?? undefined) : undefined,
            },
          ];
      for (const candidate of candidates) {
        try {
          const acctEnv = candidate.accountId.startsWith("default:")
            ? null
            : await this.deps.resolveAccountEnv?.(candidate.accountId);
          const model =
            candidate.model ??
            (providerId === chosen ? (utilityModel.model ?? undefined) : undefined);
          const text = await this.deps.oneShot.oneShot(providerId, {
            prompt,
            system,
            model,
            timeoutMs: opts.timeoutMs ?? TIMEOUT_MS,
            ...(opts.sessionId ? { sessionId: opts.sessionId } : {}),
            ...(acctEnv
              ? {
                  accountId: candidate.accountId,
                  profileEnv: acctEnv.profileEnv,
                  secretEnv: acctEnv.secretEnv,
                }
              : {}),
          });
          if (text.trim()) return text.trim();
          this.warn(`utility: ${job} on ${providerId} returned nothing`);
        } catch (error) {
          const limit = isUsageLimitError(error);
          if (limit.isLimit && this.deps.quotaFailover) {
            this.deps.quotaFailover.recordExhausted(candidate.accountId, providerId, limit.retryAt);
          }
          this.warn(
            `utility: ${job} on ${providerId} failed: ${error instanceof Error ? error.message : String(error)}`,
          );
        }
      }
    }
    return null;
  }
}

function isAfSession(session: Session): boolean {
  return Boolean(session.af_run || session.afScope);
}

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}...` : text;
}
