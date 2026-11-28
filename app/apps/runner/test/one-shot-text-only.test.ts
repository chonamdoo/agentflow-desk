import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, ProviderCapabilities, SessionOptions } from "@codeden/contracts";
import {
  AgyAdapter,
  CLAUDE_SDK_VERSION,
  ClaudeAdapter,
  CodexAdapter,
  configureClaudeSdk,
  FakeProvider,
  OpenCodeAdapter,
  type ProviderAdapter,
  ProviderRegistry,
  type ProviderSession,
  type UtilityModel,
} from "@codeden/providers";
import { afterEach, describe, expect, it, vi } from "vitest";
import { executeCommand, type RunnerCore } from "../src/commands";
import { CommandError } from "../src/errors";
import { SessionHost } from "../src/session-host";

const tempDirs: string[] = [];
const originalClaudeSdkEnv = process.env.CODEDEN_CLAUDE_SDK;

afterEach(() => {
  if (originalClaudeSdkEnv === undefined) {
    delete process.env.CODEDEN_CLAUDE_SDK;
  } else {
    process.env.CODEDEN_CLAUDE_SDK = originalClaudeSdkEnv;
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function makeFakeEphemeralSession(text = "ephemeral-ok"): ProviderSession {
  const events: AgentEvent[] = [
    { type: "turn.started", threadId: "t1", turnId: "turn1" },
    {
      type: "item.completed",
      threadId: "t1",
      turnId: "turn1",
      item: {
        id: "m1",
        kind: "assistant_message",
        status: "completed",
        text,
      },
    },
    { type: "turn.completed", threadId: "t1", turnId: "turn1" },
  ];
  return {
    events: (async function* () {
      for (const ev of events) yield ev;
    })(),
    send: async () => {},
    interrupt: async () => {},
    respond: async () => {},
    close: async () => {},
    resumeToken: () => undefined,
  };
}

function makeAdapter(opts: {
  readonly id?: string;
  readonly textOnlyOneShot?: boolean;
  readonly utilityModel?: UtilityModel;
  readonly onOpenSession: (sessionOpts: SessionOptions) => void;
}): ProviderAdapter {
  const base = new FakeProvider();
  const baseCaps = base.capabilities();
  return {
    id: opts.id ?? "fake",
    displayName: "Fake",
    detect: () => base.detect(),
    capabilities: (): ProviderCapabilities => ({
      ...baseCaps,
      ...(opts.textOnlyOneShot !== undefined ? { textOnlyOneShot: opts.textOnlyOneShot } : {}),
    }),
    models: () => base.models(),
    openSession: async (sessionOpts) => {
      opts.onOpenSession(sessionOpts);
      return makeFakeEphemeralSession();
    },
    ...(opts.utilityModel ? { utilityModel: () => opts.utilityModel as UtilityModel } : {}),
  };
}

describe("runner provider.oneShot toolMode='none' & textOnlyOneShot guards (X9, X11)", () => {
  it("X9: rejects toolMode='none' with capability_unavailable and 0 openSession calls when textOnlyOneShot is false/unset or utilityModel is absent, even with stream=true", async () => {
    const openSessionSpy = vi.fn();
    const utilitySpy = vi.fn(async () => "should-not-run");

    const falseCapAdapter = makeAdapter({
      id: "fake",
      textOnlyOneShot: false,
      utilityModel: { providerId: "fake", defaultModel: "small", runOneShot: utilitySpy },
      onOpenSession: openSessionSpy,
    });
    const unsetCapAdapter = makeAdapter({
      id: "codex",
      utilityModel: { providerId: "codex", defaultModel: "mini", runOneShot: utilitySpy },
      onOpenSession: openSessionSpy,
    });
    const noUtilityAdapter = makeAdapter({
      id: "agy",
      textOnlyOneShot: true,
      onOpenSession: openSessionSpy,
    });

    const registry = new ProviderRegistry([falseCapAdapter, unsetCapAdapter, noUtilityAdapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    for (const providerId of ["fake", "codex", "agy"] as const) {
      await expect(
        executeCommand(core, {
          name: "provider.oneShot",
          providerId,
          prompt: "Summarize QA",
          messages: [{ role: "user", content: "Prior message" }],
          stream: true,
          toolMode: "none",
          allowedMcpTools: [],
        }),
      ).rejects.toSatisfy((err: unknown) => {
        expect(err).toBeInstanceOf(CommandError);
        expect((err as CommandError).code).toBe("capability_unavailable");
        return true;
      });
    }

    expect(openSessionSpy).not.toHaveBeenCalled();
    expect(utilitySpy).not.toHaveBeenCalled();
  });

  it("X9: rejects toolMode='none' when non-empty allowedMcpTools is supplied", async () => {
    const openSessionSpy = vi.fn();
    const utilitySpy = vi.fn(async () => "should-not-run");
    const adapter = makeAdapter({
      id: "claude",
      textOnlyOneShot: true,
      utilityModel: { providerId: "claude", defaultModel: "haiku", runOneShot: utilitySpy },
      onOpenSession: openSessionSpy,
    });

    const registry = new ProviderRegistry([adapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    await expect(
      executeCommand(core, {
        name: "provider.oneShot",
        providerId: "claude",
        prompt: "Use forbidden tool",
        toolMode: "none",
        allowedMcpTools: ["docs.read"],
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(CommandError);
      expect((err as CommandError).code).toBe("capability_unavailable");
      return true;
    });

    expect(openSessionSpy).not.toHaveBeenCalled();
    expect(utilitySpy).not.toHaveBeenCalled();
  });

  it("routes toolMode='none' through non-streaming utilityModel even when stream=true and messages are present, while preserving normal oneShot behavior", async () => {
    const openSessionSpy = vi.fn();
    const utilityCalls: Array<{ prompt: string; allowedMcpTools?: readonly string[] }> = [];
    const adapter = makeAdapter({
      id: "claude",
      textOnlyOneShot: true,
      utilityModel: {
        providerId: "claude",
        defaultModel: "haiku",
        runOneShot: async (req) => {
          utilityCalls.push({ prompt: req.prompt, allowedMcpTools: req.allowedMcpTools });
          return "text-only-ok";
        },
      },
      onOpenSession: openSessionSpy,
    });

    const registry = new ProviderRegistry([adapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    const textOnlyRes = await executeCommand(core, {
      name: "provider.oneShot",
      providerId: "claude",
      prompt: "Latest question",
      messages: [
        { role: "user", content: "First question" },
        { role: "assistant", content: "First answer" },
      ],
      stream: true,
      toolMode: "none",
      allowedMcpTools: [],
    });

    expect(textOnlyRes).toEqual({ text: "text-only-ok", model: "haiku" });
    expect(openSessionSpy).not.toHaveBeenCalled();
    expect(utilityCalls).toHaveLength(1);
    expect(utilityCalls[0]?.prompt).toContain("First question");
    expect(utilityCalls[0]?.prompt).toContain("Latest question");
    expect(utilityCalls[0]?.allowedMcpTools).toEqual([]);

    const normalStreamRes = await executeCommand(core, {
      name: "provider.oneShot",
      providerId: "claude",
      prompt: "Normal streaming call",
      stream: true,
    });
    expect(normalStreamRes).toEqual({ text: "ephemeral-ok", model: "haiku" });
    expect(openSessionSpy).toHaveBeenCalledTimes(1);
  });

  it("X11: sets textOnlyOneShot=true only on ClaudeAdapter in P0 and verifies Claude utility SDK options", async () => {
    const depsDir = mkdtempSync(join(tmpdir(), "codeden-claude-sdk-deps-"));
    tempDirs.push(depsDir);
    const sdkPkgDir = join(depsDir, "node_modules", "@anthropic-ai", "claude-agent-sdk");
    mkdirSync(sdkPkgDir, { recursive: true });
    writeFileSync(join(depsDir, "package.json"), JSON.stringify({ name: "deps", private: true }));
    writeFileSync(
      join(sdkPkgDir, "package.json"),
      JSON.stringify({
        name: "@anthropic-ai/claude-agent-sdk",
        version: CLAUDE_SDK_VERSION,
        type: "module",
        main: "index.mjs",
      }),
    );
    const capturedKey = "__CODEDEN_TEST_CLAUDE_QUERY_CALLS__";
    (globalThis as Record<string, unknown>)[capturedKey] = [];
    writeFileSync(
      join(sdkPkgDir, "index.mjs"),
      `export function query(input) {
  globalThis[${JSON.stringify(capturedKey)}].push(input);
  return (async function* () {
    yield { type: "result", subtype: "success", is_error: false, result: "claude-utility-ok" };
  })();
}
`,
    );
    process.env.CODEDEN_CLAUDE_SDK = "deps";
    configureClaudeSdk({ depsDir });

    const claude = new ClaudeAdapter({
      executable: { kind: "native", path: "/fake/claude" },
    });
    expect(claude.capabilities().textOnlyOneShot).toBe(true);
    expect(new CodexAdapter().capabilities().textOnlyOneShot).not.toBe(true);
    expect(new OpenCodeAdapter().capabilities().textOnlyOneShot).not.toBe(true);
    expect(new AgyAdapter().capabilities().textOnlyOneShot).not.toBe(true);

    const registry = new ProviderRegistry([claude]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    const result = await executeCommand(core, {
      name: "provider.oneShot",
      providerId: "claude",
      prompt: "Summarize QA",
      system: "QA instructions",
      stream: true,
      toolMode: "none",
      allowedMcpTools: [],
    });

    const globalStore = globalThis as Record<string, unknown>;
    const recordedCalls = globalStore[capturedKey] as Array<{
      prompt: unknown;
      options: Record<string, unknown>;
    }>;
    delete globalStore[capturedKey];
    expect(result).toEqual({ text: "claude-utility-ok", model: "haiku" });
    expect(recordedCalls).toHaveLength(1);
    const sdkOpts = recordedCalls?.[0]?.options;
    expect(sdkOpts).toMatchObject({
      cwd: tmpdir(),
      maxTurns: 1,
      tools: [],
      mcpServers: {},
      strictMcpConfig: true,
      settingSources: [],
      persistSession: false,
      permissionMode: "dontAsk",
      systemPrompt: "QA instructions",
    });
  });
});
