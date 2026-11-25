import type { AgentEvent, ProviderCapabilities, SessionOptions } from "@codeden/contracts";
import {
  AgyAdapter,
  FakeProvider,
  type ProviderAdapter,
  ProviderRegistry,
  type ProviderSession,
  type UtilityModel,
} from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import { executeCommand, type RunnerCore } from "../src/commands";
import { SessionHost } from "../src/session-host";

describe("provider.oneShot for af sessions, ephemeral ACP/Grok fallback, and abort propagation", () => {
  const runOneShot = vi.fn(async () => "a title");

  class UtilityProvider extends FakeProvider {
    utilityModel(): UtilityModel {
      return { providerId: "fake", defaultModel: "small", runOneShot };
    }
  }

  const setup = () => {
    runOneShot.mockClear();
    const registry = new ProviderRegistry([new UtilityProvider()]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;
    return { host, core };
  };

  const oneShot = (core: RunnerCore, sessionId?: string) =>
    executeCommand(core, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "name this",
      ...(sessionId ? { sessionId } : {}),
    });

  it("answers an af session's utility call with nothing and never starts the provider", async () => {
    const { host, core } = setup();
    host.registerAfSession("s-af");

    await expect(oneShot(core, "s-af")).resolves.toEqual({ text: "", model: "small" });
    expect(runOneShot).not.toHaveBeenCalled();
  });

  it("disable proof: a regular session and an unscoped call still reach the utility model", async () => {
    const { core } = setup();

    await expect(oneShot(core, "s-regular")).resolves.toEqual({ text: "a title", model: "small" });
    await expect(oneShot(core)).resolves.toEqual({ text: "a title", model: "small" });
    expect(runOneShot).toHaveBeenCalledTimes(2);
  });

  it("runs one-shot through an ephemeral session for ACP/Grok adapters without utilityModel and refuses agy", async () => {
    let closed = false;
    let capturedOpts: SessionOptions | undefined;
    const grokLikeAdapter: ProviderAdapter = {
      id: "grok",
      displayName: "Grok",
      detect: async () => {
        throw new Error("unused");
      },
      capabilities: (): ProviderCapabilities => ({
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: true,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: true,
        reasoningEffort: false,
        mcp: true,
        skills: false,
        oneShot: true,
      }),
      models: () => [{ id: "grok-3", label: "Grok 3", efforts: [], isDefault: true }],
      openSession: async (opts): Promise<ProviderSession> => {
        capturedOpts = opts;
        const events: AgentEvent[] = [
          { type: "turn.started", threadId: "t1", turnId: "turn1" },
          {
            type: "item.started",
            threadId: "t1",
            turnId: "turn1",
            item: { id: "m1", kind: "assistant_message", status: "in_progress", text: "Hello " },
          },
          {
            type: "item.delta",
            threadId: "t1",
            turnId: "turn1",
            itemId: "m1",
            delta: { type: "text", text: "from Grok" },
          },
          {
            type: "item.completed",
            threadId: "t1",
            turnId: "turn1",
            item: {
              id: "m1",
              kind: "assistant_message",
              status: "completed",
              text: "Hello from Grok",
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
          close: async () => {
            closed = true;
          },
          resumeToken: () => undefined,
        };
      },
    };

    const agy = new AgyAdapter();
    expect(agy.capabilities().oneShot).toBe(false);
    expect(() => new ProviderRegistry([agy])).toThrow(/external-only/);

    const registry = new ProviderRegistry([grokLikeAdapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    const result = await executeCommand(core, {
      name: "provider.oneShot",
      providerId: "grok",
      prompt: "Summarize status",
      system: "ops_role",
      model: "grok-3",
    });
    expect(result).toEqual({ text: "Hello from Grok", model: "grok-3" });
    expect(capturedOpts?.readOnly).toBe(true);
    expect(capturedOpts?.autonomy).toBe("read_only");
    expect(capturedOpts?.systemPrompt).toBe("ops_role");
    expect(closed).toBe(true);

    const agyCore = {
      host,
      registry: { get: (id: string) => (id === "agy" ? agy : undefined) },
    } as unknown as RunnerCore;
    await expect(
      executeCommand(agyCore, {
        name: "provider.oneShot",
        providerId: "agy",
        prompt: "Should be refused",
      }),
    ).rejects.toThrow(/external_only_policy/);
  });

  it("cancels an in-flight ephemeral session one-shot when provider.oneShot.abort arrives", async () => {
    let interrupted = false;
    let closed = false;
    let releaseStream: (() => void) | undefined;
    const hangingAdapter: ProviderAdapter = {
      id: "cursor",
      displayName: "Cursor",
      detect: async () => {
        throw new Error("unused");
      },
      capabilities: (): ProviderCapabilities => ({
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: true,
        skills: false,
        oneShot: true,
      }),
      models: () => [{ id: "cursor-fast", label: "Cursor Fast", efforts: [], isDefault: true }],
      openSession: async (): Promise<ProviderSession> => ({
        events: (async function* () {
          yield { type: "turn.started", threadId: "t1", turnId: "turn1" };
          await new Promise<void>((resolve) => {
            releaseStream = resolve;
          });
        })(),
        send: async () => {},
        interrupt: async () => {
          interrupted = true;
        },
        respond: async () => {},
        close: async () => {
          closed = true;
          releaseStream?.();
        },
        resumeToken: () => undefined,
      }),
    };

    const registry = new ProviderRegistry([hangingAdapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    const pending = executeCommand(core, {
      name: "provider.oneShot",
      providerId: "cursor",
      prompt: "Slow ACP turn",
      oneShotRequestId: "req-acp-abort-1",
    });

    await vi.waitFor(() => expect(releaseStream).toBeDefined());
    const abortRes = await executeCommand(core, {
      name: "provider.oneShot.abort",
      oneShotRequestId: "req-acp-abort-1",
    });
    expect(abortRes).toEqual({ aborted: true });
    await expect(pending).rejects.toThrow(/aborted/i);
    expect(interrupted).toBe(true);
    expect(closed).toBe(true);
  });

  it("cancels an in-flight runner one-shot when provider.oneShot.abort arrives", async () => {
    let signalObserved: AbortSignal | undefined;
    const slowUtility: UtilityModel = {
      providerId: "fake",
      defaultModel: "small",
      runOneShot: (req) => {
        signalObserved = req.signal;
        return new Promise((_resolve, reject) => {
          req.signal?.addEventListener("abort", () => reject(new Error("cancelled by abort")), {
            once: true,
          });
        });
      },
    };
    class SlowUtilityProvider extends FakeProvider {
      utilityModel(): UtilityModel {
        return slowUtility;
      }
    }

    const registry = new ProviderRegistry([new SlowUtilityProvider()]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    const pending = executeCommand(core, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "Long running turn",
      oneShotRequestId: "req-abort-1",
    });

    await vi.waitFor(() => expect(signalObserved).toBeDefined());
    const abortRes = await executeCommand(core, {
      name: "provider.oneShot.abort",
      oneShotRequestId: "req-abort-1",
    });
    expect(abortRes).toEqual({ aborted: true });
    expect(signalObserved?.aborted).toBe(true);
    await expect(pending).rejects.toThrow(/cancelled by abort/);

    const secondAbort = await executeCommand(core, {
      name: "provider.oneShot.abort",
      oneShotRequestId: "req-abort-1",
    });
    expect(secondAbort).toEqual({ aborted: false });
  });

  it("enforces allowedMcpTools strictly in ephemeral one-shot and forwards [] vs list to utilityModel", async () => {
    const receivedAllowed: Array<readonly string[] | undefined> = [];
    const trackingUtility: UtilityModel = {
      providerId: "fake",
      defaultModel: "small",
      runOneShot: async (req) => {
        receivedAllowed.push(req.allowedMcpTools);
        return "ok";
      },
    };
    class TrackingUtilityProvider extends FakeProvider {
      utilityModel(): UtilityModel {
        return trackingUtility;
      }
    }
    const utilRegistry = new ProviderRegistry([new TrackingUtilityProvider()]);
    const utilHost = new SessionHost(utilRegistry, () => {});
    const utilCore = { host: utilHost, registry: utilRegistry } as unknown as RunnerCore;

    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "no tools",
      allowedMcpTools: [],
    });
    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "scoped tools",
      allowedMcpTools: ["docs.read"],
    });
    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "unrestricted",
    });
    expect(receivedAllowed).toEqual([[], ["docs.read"], undefined]);

    let capturedOpts: SessionOptions | undefined;
    let interrupted = false;
    let closed = false;
    const makeToolEmittingAdapter = (toolName: string): ProviderAdapter => ({
      id: "grok",
      displayName: "Grok",
      detect: async () => {
        throw new Error("unused");
      },
      capabilities: (): ProviderCapabilities => ({
        resume: true,
        steer: false,
        interrupt: true,
        approvals: true,
        userQuestions: false,
        subagents: false,
        rollback: false,
        fork: false,
        images: false,
        planMode: false,
        reasoningEffort: false,
        mcp: true,
        skills: false,
        oneShot: true,
      }),
      models: () => [{ id: "grok-3", label: "Grok 3", efforts: [], isDefault: true }],
      openSession: async (opts): Promise<ProviderSession> => {
        capturedOpts = opts;
        const events: AgentEvent[] = [
          { type: "turn.started", threadId: "t1", turnId: "turn1" },
          {
            type: "item.started",
            threadId: "t1",
            turnId: "turn1",
            item: {
              id: "tc1",
              kind: "tool_call",
              toolKind: "mcp",
              toolName,
              server: "srv",
              tool: toolName,
              status: "in_progress",
            },
          },
          {
            type: "item.completed",
            threadId: "t1",
            turnId: "turn1",
            item: {
              id: "m1",
              kind: "assistant_message",
              status: "completed",
              text: "Done",
            },
          },
          { type: "turn.completed", threadId: "t1", turnId: "turn1" },
        ];
        return {
          events: (async function* () {
            for (const ev of events) yield ev;
          })(),
          send: async () => {},
          interrupt: async () => {
            interrupted = true;
          },
          respond: async () => {},
          close: async () => {
            closed = true;
          },
          resumeToken: () => undefined,
        };
      },
    });

    const emptyRegistry = new ProviderRegistry([makeToolEmittingAdapter("docs.read")]);
    const emptyCore = {
      host: new SessionHost(emptyRegistry, () => {}),
      registry: emptyRegistry,
    } as unknown as RunnerCore;
    await expect(
      executeCommand(emptyCore, {
        name: "provider.oneShot",
        providerId: "grok",
        prompt: "try tool with empty allowlist",
        allowedMcpTools: [],
      }),
    ).rejects.toThrow(/capability_unavailable/);
    expect(capturedOpts?.mcpServers).toEqual([]);
    expect(interrupted).toBe(true);
    expect(closed).toBe(true);

    interrupted = false;
    closed = false;
    const allowRegistry = new ProviderRegistry([makeToolEmittingAdapter("docs.read")]);
    const allowCore = {
      host: new SessionHost(allowRegistry, () => {}),
      registry: allowRegistry,
    } as unknown as RunnerCore;
    await expect(
      executeCommand(allowCore, {
        name: "provider.oneShot",
        providerId: "grok",
        prompt: "permitted tool",
        allowedMcpTools: ["docs.read"],
      }),
    ).resolves.toEqual({ text: "Done", model: "grok-3" });
    expect(interrupted).toBe(false);

    const denyRegistry = new ProviderRegistry([makeToolEmittingAdapter("shell.exec")]);
    const denyCore = {
      host: new SessionHost(denyRegistry, () => {}),
      registry: denyRegistry,
    } as unknown as RunnerCore;
    await expect(
      executeCommand(denyCore, {
        name: "provider.oneShot",
        providerId: "grok",
        prompt: "disallowed tool",
        allowedMcpTools: ["docs.read"],
      }),
    ).rejects.toThrow(/capability_unavailable/);
    expect(interrupted).toBe(true);
  });
});
