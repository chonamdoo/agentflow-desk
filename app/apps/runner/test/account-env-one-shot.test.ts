import type { AgentEvent, ProviderId, SessionOptions } from "@codeden/contracts";
import {
  FakeProvider,
  type ProviderAdapter,
  ProviderRegistry,
  ProviderSessionError,
  type UtilityModel,
} from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import { buildAccountCallEnv } from "../src/account-env";
import { executeCommand, type RunnerCore } from "../src/commands";
import { CommandError } from "../src/errors";
import { SessionHost } from "../src/session-host";

function makeFakeAdapter(id: ProviderId, overrides: Partial<ProviderAdapter>): ProviderAdapter {
  const base = new FakeProvider();
  return {
    id,
    displayName: base.displayName,
    detect: () => base.detect(),
    capabilities: () => base.capabilities(),
    models: () => base.models(),
    openSession: (opts: SessionOptions) => base.openSession(opts),
    ...overrides,
  };
}

describe("runner per-account env isolation & usage_limit propagation", () => {
  it("forwards only allowlisted profile/secret keys without mutating process.env and scrubs secrets", async () => {
    const seenEnv: Array<Record<string, string> | undefined> = [];
    const secretVal = "sk-ant-super-secret-value-123456";

    const adapter = makeFakeAdapter("claude", {
      utilityModel: (): UtilityModel => ({
        providerId: "claude",
        defaultModel: "haiku",
        runOneShot: async (req) => {
          seenEnv.push(req.env);
          throw new ProviderSessionError(
            "rate_limit",
            `usage limit hit for key=${secretVal}`,
            "usage_limit",
            "2026-11-27T09:00:00.000Z",
          );
        },
      }),
    });
    const registry = new ProviderRegistry([adapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    await expect(
      executeCommand(core, {
        name: "provider.oneShot",
        providerId: "claude",
        accountId: "acct_work01",
        profileEnv: {
          CLAUDE_CONFIG_DIR: "/tmp/codeden/provider-profiles/acct_work01",
          EVIL_CROSS_KEY: "should-be-dropped",
        },
        secretEnv: {
          ANTHROPIC_API_KEY: secretVal,
          OPENAI_API_KEY: "wrong-provider-key",
        },
        prompt: "hello",
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(CommandError);
      const cmdErr = err as CommandError;
      expect(cmdErr.kind).toBe("usage_limit");
      expect(cmdErr.retryAt).toBe("2026-11-27T09:00:00.000Z");
      expect(cmdErr.message).not.toContain(secretVal);
      expect(cmdErr.message).toContain("[redacted]");
      return true;
    });

    expect(seenEnv[0]).toEqual({
      CLAUDE_CONFIG_DIR: "/tmp/codeden/provider-profiles/acct_work01",
      ANTHROPIC_API_KEY: secretVal,
    });
    expect(process.env.CLAUDE_CONFIG_DIR).toBeUndefined();
    expect(process.env.ANTHROPIC_API_KEY).toBeUndefined();
  });

  it("propagates turn.failed ErrorKind=usage_limit and retryAt through ephemeral session oneShot", async () => {
    const adapter = makeFakeAdapter("agy", {
      openSession: async (_opts: SessionOptions) => {
        const events: AgentEvent[] = [
          {
            type: "turn.failed",
            threadId: "th-1",
            turnId: "t-1",
            error: {
              code: "usage_limit_exceeded",
              message: "Quota exhausted",
              kind: "usage_limit",
              retryAt: "2026-11-27T11:30:00.000Z",
            },
          },
        ];
        return {
          events: (async function* () {
            for (const e of events) yield e;
          })(),
          send: vi.fn(async () => {}),
          steer: vi.fn(async () => {}),
          interrupt: vi.fn(async () => {}),
          respond: vi.fn(async () => {}),
          close: vi.fn(async () => {}),
          resumeToken: () => undefined,
        };
      },
    });
    const registry = new ProviderRegistry([adapter]);
    const host = new SessionHost(registry, () => {});
    const core = { host, registry } as unknown as RunnerCore;

    await expect(
      executeCommand(core, {
        name: "provider.oneShot",
        providerId: "agy",
        stream: true,
        prompt: "hi",
      }),
    ).rejects.toSatisfy((err: unknown) => {
      expect(err).toBeInstanceOf(CommandError);
      const cmdErr = err as CommandError;
      expect(cmdErr.kind).toBe("usage_limit");
      expect(cmdErr.retryAt).toBe("2026-11-27T11:30:00.000Z");
      return true;
    });
  });

  it("drops disallowed cross-provider secret env vars in buildAccountCallEnv", () => {
    const bundle = buildAccountCallEnv(
      "codex",
      { CODEX_HOME: "/tmp/p", CLAUDE_CONFIG_DIR: "/tmp/c" },
      { OPENAI_API_KEY: "sk-openai-1234", ANTHROPIC_API_KEY: "sk-ant-9999" },
    );
    expect(bundle.env).toEqual({
      CODEX_HOME: "/tmp/p",
      CLAUDE_CONFIG_DIR: "/tmp/c",
      OPENAI_API_KEY: "sk-openai-1234",
    });
    expect(bundle.secretValues).toEqual(["sk-openai-1234"]);
  });
});
