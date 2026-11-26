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
import { ServerConnection } from "../src/connection";
import { handleMcpRequest } from "../src/mcp/proxy";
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
    expect(agy.capabilities().oneShot).toBe(true);
    expect(() => new ProviderRegistry([agy])).not.toThrow();

    const noOneShotAdapter: ProviderAdapter = {
      ...grokLikeAdapter,
      id: "no-oneshot",
      capabilities: () => ({ ...grokLikeAdapter.capabilities(), oneShot: false }),
    };

    const registry = new ProviderRegistry([grokLikeAdapter, noOneShotAdapter]);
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

    await expect(
      executeCommand(core, {
        name: "provider.oneShot",
        providerId: "no-oneshot",
        prompt: "Should be refused",
      }),
    ).rejects.toThrow(/does not support one-shot execution/);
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
    let scopedSessionOpts: SessionOptions | undefined;
    class ScopedUtilityProvider extends FakeProvider {
      utilityModel(): UtilityModel {
        return trackingUtility;
      }
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        scopedSessionOpts = opts;
        return {
          resumeToken: () => undefined,
          events: (async function* () {
            yield { type: "turn.started", threadId: "t-util", turnId: "turn-util" };
            yield {
              type: "item.completed",
              threadId: "t-util",
              turnId: "turn-util",
              item: {
                id: "m-util",
                kind: "assistant_message",
                status: "completed",
                text: "scoped-ok",
              },
            };
            yield { type: "turn.completed", threadId: "t-util", turnId: "turn-util" };
          })(),
          send: async () => {},
          interrupt: async () => {},
          respond: async () => {},
          close: async () => {},
        };
      }
    }
    const utilRegistry = new ProviderRegistry([new ScopedUtilityProvider()]);
    const utilHost = new SessionHost(utilRegistry, () => {});
    const utilCore = {
      host: utilHost,
      registry: utilRegistry,
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
    } as unknown as RunnerCore;

    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "no tools",
      allowedMcpTools: [],
    });
    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "unrestricted",
    });
    expect(receivedAllowed).toEqual([[], undefined]);
    expect(scopedSessionOpts).toBeUndefined();

    await executeCommand(utilCore, {
      name: "provider.oneShot",
      providerId: "fake",
      prompt: "scoped tools",
      allowedMcpTools: ["docs.read"],
    });
    expect(receivedAllowed).toEqual([[], undefined]);
    expect(scopedSessionOpts?.mcpServers).toEqual([
      {
        transport: "http",
        name: "codeden",
        url: "http://127.0.0.1:4555/mcp",
        trusted: false,
      },
    ]);
    expect(scopedSessionOpts?.autonomy).toBe("supervised");
    expect(scopedSessionOpts?.readOnly).toBe(true);

    let capturedOpts: SessionOptions | undefined;
    let interrupted = false;
    let closed = false;
    const recordedResponses: Array<{ requestId: string; response: unknown }> = [];
    const makeToolEmittingAdapter = (
      toolName: string,
      opts: { emitApproval?: boolean } = {},
    ): ProviderAdapter => ({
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
      openSession: async (sessionOpts): Promise<ProviderSession> => {
        capturedOpts = sessionOpts;
        const events: AgentEvent[] = [
          { type: "turn.started", threadId: "t1", turnId: "turn1" },
          ...(opts.emitApproval
            ? [
                {
                  type: "item.started" as const,
                  threadId: "t1",
                  turnId: "turn1",
                  item: {
                    id: "approval-req-1",
                    kind: "approval_request" as const,
                    requestId: "req-1",
                    action: "tool" as const,
                    title: `Run ${toolName}`,
                    toolName,
                    status: "in_progress" as const,
                    options: ["allow_once" as const, "deny" as const],
                  },
                },
              ]
            : []),
          {
            type: "item.started",
            threadId: "t1",
            turnId: "turn1",
            item: {
              id: "tc1",
              kind: "tool_call",
              toolKind: "mcp",
              toolName,
              server: "codeden",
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
          respond: async (requestId, response) => {
            recordedResponses.push({ requestId, response });
          },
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
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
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
    recordedResponses.length = 0;
    const allowRegistry = new ProviderRegistry([
      makeToolEmittingAdapter("mcp__codeden__docs.read", { emitApproval: true }),
    ]);
    const allowCore = {
      host: new SessionHost(allowRegistry, () => {}),
      registry: allowRegistry,
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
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
    expect(recordedResponses).toEqual([
      {
        requestId: "req-1",
        response: { kind: "approval", decision: "allow_once", decidedBy: "policy" },
      },
    ]);

    recordedResponses.length = 0;
    const denyRegistry = new ProviderRegistry([
      makeToolEmittingAdapter("shell.exec", { emitApproval: true }),
    ]);
    const denyCore = {
      host: new SessionHost(denyRegistry, () => {}),
      registry: denyRegistry,
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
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
    expect(recordedResponses[0]?.requestId).toBe("req-1");
    expect(recordedResponses[0]?.response).toMatchObject({
      kind: "approval",
      decision: "deny",
      decidedBy: "policy",
    });
  });

  it("forwards scoped mcpToken as Authorization Bearer through ServerConnection so handleMcpRequest succeeds", async () => {
    let capturedOpts: SessionOptions | undefined;
    const mcpAdapter: ProviderAdapter = {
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
      openSession: async (sessionOpts): Promise<ProviderSession> => {
        capturedOpts = sessionOpts;
        return {
          resumeToken: () => undefined,
          events: (async function* () {
            yield { type: "turn.started", threadId: "t-mcp", turnId: "turn-mcp" };
            yield {
              type: "item.completed",
              threadId: "t-mcp",
              turnId: "turn-mcp",
              item: {
                id: "m-mcp",
                kind: "assistant_message",
                status: "completed",
                text: "mcp-auth-ok",
              },
            };
            yield { type: "turn.completed", threadId: "t-mcp", turnId: "turn-mcp" };
          })(),
          send: async () => {},
          interrupt: async () => {},
          respond: async () => {},
          close: async () => {},
        };
      },
    };

    const registry = new ProviderRegistry([mcpAdapter]);
    const host = new SessionHost(registry, () => {});
    const core = {
      host,
      registry,
      mcpProxyUrl: () => "http://127.0.0.1:4555/mcp",
    } as unknown as RunnerCore;

    const sent: unknown[] = [];
    const conn = new ServerConnection(
      {
        readyState: 1,
        send: (data: string) => {
          sent.push(JSON.parse(data));
        },
        close: () => {},
      } as never,
      core,
      () => {},
    );

    await conn.handle({
      type: "command",
      id: "req-mcp-tok-1",
      command: {
        name: "provider.oneShot",
        providerId: "grok",
        prompt: "call desk mcp",
        allowedMcpTools: ["docs.read"],
        mcpToken: "cdm_scoped_bot_token_1234567890",
      },
    });

    expect(sent).toEqual([
      {
        type: "result",
        id: "req-mcp-tok-1",
        ok: true,
        result: { text: "mcp-auth-ok", model: "grok-3" },
      },
    ]);

    const serverEntry = capturedOpts?.mcpServers?.[0];
    expect(serverEntry).toEqual({
      transport: "http",
      name: "codeden",
      url: "http://127.0.0.1:4555/mcp",
      headers: { Authorization: "Bearer cdm_scoped_bot_token_1234567890" },
      trusted: false,
    });

    let forwardedAuth: string | null = null;
    const proxyRes = await handleMcpRequest(
      new Request("http://127.0.0.1:4555/mcp", {
        method: "POST",
        headers: serverEntry?.transport === "http" ? serverEntry.headers : undefined,
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list", params: {} }),
      }),
      {
        forward: async (req) => {
          forwardedAuth = req.headers.get("authorization");
          return new Response(JSON.stringify({ jsonrpc: "2.0", id: 1, result: { tools: [] } }), {
            status: 200,
            headers: { "content-type": "application/json" },
          });
        },
      },
    );
    expect(proxyRes.status).toBe(200);
    expect(forwardedAuth).toBe("Bearer cdm_scoped_bot_token_1234567890");
  });
});
