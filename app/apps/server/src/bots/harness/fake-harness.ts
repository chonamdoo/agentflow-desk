import { z } from "zod";

export interface HarnessCapabilityEntry {
  readonly harnessId: string;
  readonly supportsDisableBuiltinTools: boolean;
  readonly supportsDeskMcpOnly: boolean;
  readonly allowedTiers: readonly ("tier1" | "tier2")[];
}

export const HARNESS_CAPABILITY_TABLE: readonly HarnessCapabilityEntry[] = Object.freeze([
  Object.freeze({
    harnessId: "fake_harness",
    supportsDisableBuiltinTools: true,
    supportsDeskMcpOnly: true,
    allowedTiers: Object.freeze(["tier1", "tier2"] as const),
  }),
  Object.freeze({
    harnessId: "claude_cli",
    supportsDisableBuiltinTools: true,
    supportsDeskMcpOnly: true,
    allowedTiers: Object.freeze(["tier1", "tier2"] as const),
  }),
  Object.freeze({
    harnessId: "codex_cli",
    supportsDisableBuiltinTools: false,
    supportsDeskMcpOnly: false,
    allowedTiers: Object.freeze(["tier2"] as const),
  }),
  Object.freeze({
    harnessId: "gemini_cli",
    supportsDisableBuiltinTools: false,
    supportsDeskMcpOnly: false,
    allowedTiers: Object.freeze(["tier2"] as const),
  }),
]);

export const FakeHarnessScriptEventSchema = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("assistant_text"),
    text: z.string(),
    tokens: z.number().int().min(0).default(10),
  }),
  z.object({
    type: z.literal("tool_call"),
    toolName: z.string().trim().min(1),
    args: z.record(z.string(), z.unknown()).default({}),
    sideEffect: z.boolean().default(false),
    tokens: z.number().int().min(0).default(15),
  }),
  z.object({
    type: z.literal("deliverable_draft"),
    deliverableId: z.string().trim().min(1),
    deliverableType: z.string().trim().min(1),
    vaultRef: z.string().trim().min(1),
    content: z.string(),
    tokens: z.number().int().min(0).default(20),
  }),
  z.object({
    type: z.literal("claim_done"),
    text: z.string().default("완료했습니다."),
    tokens: z.number().int().min(0).default(5),
  }),
  z.object({
    type: z.literal("error"),
    gateId: z.string().trim().min(1),
    message: z.string(),
    tokens: z.number().int().min(0).default(5),
  }),
]);

export type FakeHarnessScriptEvent = z.infer<typeof FakeHarnessScriptEventSchema>;

export interface HarnessStartOptions {
  readonly runId: string;
  readonly botId: string;
  readonly scriptJsonl?: string;
  readonly scriptEvents?: readonly FakeHarnessScriptEvent[];
}

export interface HarnessSessionHandle {
  readonly sessionId: string;
  readonly runId: string;
  readonly botId: string;
}

export interface HarnessSendResult {
  readonly done: boolean;
  readonly cancelled: boolean;
  readonly event: FakeHarnessScriptEvent | null;
  readonly turnIndex: number;
}

export interface HarnessAdapter {
  readonly harnessId: string;
  start(options: HarnessStartOptions): Promise<HarnessSessionHandle>;
  send(sessionId: string, prompt: string): Promise<HarnessSendResult>;
  cancel(sessionId: string): Promise<boolean>;
}

export function parseFakeHarnessJsonl(jsonl: string): readonly FakeHarnessScriptEvent[] {
  const events: FakeHarnessScriptEvent[] = [];
  const lines = jsonl.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const trimmed = (lines[i] ?? "").trim();
    if (trimmed.length === 0) continue;
    let parsed: unknown;
    try {
      parsed = JSON.parse(trimmed);
    } catch {
      throw new Error(`FakeHarness JSONL parse error at line ${i + 1}`);
    }
    events.push(FakeHarnessScriptEventSchema.parse(parsed));
  }
  return Object.freeze(events);
}

interface ActiveFakeSession {
  readonly handle: HarnessSessionHandle;
  readonly events: readonly FakeHarnessScriptEvent[];
  cursor: number;
  cancelled: boolean;
  readonly receivedPrompts: string[];
}

export class FakeHarness implements HarnessAdapter {
  readonly harnessId = "fake_harness";
  private nextSeq = 1;
  private readonly sessions = new Map<string, ActiveFakeSession>();

  async start(options: HarnessStartOptions): Promise<HarnessSessionHandle> {
    const events =
      options.scriptEvents !== undefined
        ? Object.freeze(options.scriptEvents.map((e) => FakeHarnessScriptEventSchema.parse(e)))
        : options.scriptJsonl !== undefined
          ? parseFakeHarnessJsonl(options.scriptJsonl)
          : Object.freeze([]);

    const sessionId = `fake-sess-${this.nextSeq}`;
    this.nextSeq += 1;
    const handle: HarnessSessionHandle = Object.freeze({
      sessionId,
      runId: options.runId,
      botId: options.botId,
    });
    this.sessions.set(sessionId, {
      handle,
      events,
      cursor: 0,
      cancelled: false,
      receivedPrompts: [],
    });
    return handle;
  }

  async send(sessionId: string, prompt: string): Promise<HarnessSendResult> {
    const session = this.sessions.get(sessionId);
    if (!session) {
      throw new Error(`FakeHarness session '${sessionId}' not found`);
    }
    if (session.cancelled) {
      return { done: true, cancelled: true, event: null, turnIndex: session.cursor };
    }
    session.receivedPrompts.push(prompt);
    if (session.cursor >= session.events.length) {
      return { done: true, cancelled: false, event: null, turnIndex: session.cursor };
    }
    const event = session.events[session.cursor] ?? null;
    const turnIndex = session.cursor;
    session.cursor += 1;
    return {
      done: session.cursor >= session.events.length,
      cancelled: false,
      event,
      turnIndex,
    };
  }

  async cancel(sessionId: string): Promise<boolean> {
    const session = this.sessions.get(sessionId);
    if (!session) return false;
    session.cancelled = true;
    return true;
  }

  getReceivedPrompts(sessionId: string): readonly string[] {
    const session = this.sessions.get(sessionId);
    return session ? Object.freeze([...session.receivedPrompts]) : Object.freeze([]);
  }
}
