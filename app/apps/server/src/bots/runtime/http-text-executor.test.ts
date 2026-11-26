import {
  createServer,
  request as httpRequest,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import type { BotRecord } from "@codeden/contracts/bots";
import { describe, expect, it } from "vitest";
import type {
  PinnedHttpTransport,
  PinnedTransportRequest,
} from "../../security/pinned-https-stream";
import type { DnsResolveAll } from "../../security/ssrf-policy";
import { MemorySecretStore, type SecretStore } from "../../services/secrets";
import { ProviderSecretError } from "../media/provider-secret";
import { createHttpTextBotModelExecutor, HttpTextExecutionError } from "./http-text-executor";

const PUBLIC_DNS: DnsResolveAll = async () => [{ address: "93.184.216.34", family: 4 }];

const TEST_BOT: BotRecord = {
  botId: "bot_http_text_1",
  slug: "writer-bot",
  displayName: "Writer Bot",
  kind: "specialist",
  role: "You are a concise technical writer.",
  soulSha256: "a".repeat(64),
  autonomyLevel: 1,
  execTier: 1,
  bindingId: "bind_http_text_1",
  policyEpoch: 1,
  state: "active",
  parentBotId: null,
  expiresAt: null,
  createdAt: 1_700_000_000_000,
  updatedAt: 1_700_000_000_000,
};

interface LoopbackFixture {
  readonly server: Server;
  readonly port: number;
  readonly baseUrl: string;
  readonly close: () => Promise<void>;
}

async function startLoopbackServer(
  handler: (req: IncomingMessage, res: ServerResponse) => void,
): Promise<LoopbackFixture> {
  const server = createServer(handler);
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    server,
    port,
    baseUrl: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
      }),
  };
}

function readRequestBody(req: IncomingMessage): Promise<string> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    req.on("data", (chunk: Buffer | string) => {
      chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk, "utf8"));
    });
    req.on("end", () => resolve(Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

function createLoopbackProxyTransport(
  localPort: number,
  recorded: PinnedTransportRequest[],
): PinnedHttpTransport {
  return (reqInput) => {
    recorded.push(reqInput);
    const localUrl = new URL(
      `${reqInput.url.pathname}${reqInput.url.search}`,
      `http://127.0.0.1:${localPort}`,
    );
    let clientReq: ReturnType<typeof httpRequest> | null = null;
    const response = new Promise<IncomingMessage>((resolvePromise, rejectPromise) => {
      const req = httpRequest(
        localUrl,
        {
          method: reqInput.method,
          headers: { ...reqInput.headers },
          agent: false,
        },
        (res) => resolvePromise(res),
      );
      clientReq = req;
      req.on("error", rejectPromise);
      if (reqInput.body !== undefined) {
        req.write(reqInput.body);
      }
      req.end();
    });
    return {
      response,
      destroy: () => clientReq?.destroy(),
    };
  };
}

describe("http-text-executor", () => {
  it("executes chat completions against a loopback OpenAI-compat server and normalizes trailing slashes", async () => {
    let receivedPath = "";
    let receivedAuth: string | undefined;
    let receivedBody: Record<string, unknown> | null = null;

    const fixture = await startLoopbackServer(async (req, res) => {
      receivedPath = req.url ?? "";
      receivedAuth = req.headers.authorization;
      receivedBody = JSON.parse(await readRequestBody(req)) as Record<string, unknown>;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          id: "chatcmpl-loopback-1",
          model: "qwen2.5:14b",
          choices: [
            {
              index: 0,
              message: { role: "assistant", content: "  Summary ready.  " },
              finish_reason: "stop",
            },
          ],
          usage: {
            prompt_tokens: 18,
            completion_tokens: 4,
            total_tokens: 22,
          },
        }),
      );
    });

    try {
      const secrets = new MemorySecretStore();
      const executor = createHttpTextBotModelExecutor({
        secrets,
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      const detailed = await executor.executeDetailed({
        bot: TEST_BOT,
        binding: {
          harness: "openai-compat",
          model: "qwen2.5:14b",
          authMode: "none",
          endpoint: `${fixture.baseUrl}/v1/`,
          vaultRef: null,
        },
        prompt: "Draft a short summary.",
        ownerMessages: ["Keep it under two sentences."],
        instructionsMd: "Respond concisely.",
        allowedMcpTools: [],
      });

      expect(receivedPath).toBe("/v1/chat/completions");
      expect(receivedAuth).toBeUndefined();
      expect(receivedBody).toEqual({
        model: "qwen2.5:14b",
        messages: [
          { role: "system", content: "Respond concisely." },
          {
            role: "user",
            content: "Draft a short summary.\n\n---\nKeep it under two sentences.",
          },
        ],
      });
      expect(detailed).toEqual({
        output: "Summary ready.",
        model: "qwen2.5:14b",
        usage: {
          promptTokens: 18,
          completionTokens: 4,
          totalTokens: 22,
        },
      });

      const plainOutput = await executor.execute({
        bot: TEST_BOT,
        binding: {
          harness: "ollama",
          model: "qwen2.5:14b",
          authMode: "none",
          endpoint: `${fixture.baseUrl}/v1`,
        },
        prompt: "Ping",
      });
      expect(plainOutput).toBe("Summary ready.");
    } finally {
      await fixture.close();
    }
  });

  it("extracts text from structured content parts and applies default loopback endpoints for ollama/lmstudio", async () => {
    const recorded: PinnedTransportRequest[] = [];
    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          model: "local-llama",
          choices: [
            {
              message: {
                role: "assistant",
                content: [
                  { type: "text", text: "Hello " },
                  { type: "text", text: "from parts" },
                ],
              },
            },
          ],
        }),
      );
    });

    try {
      const executor = createHttpTextBotModelExecutor({
        secrets: new MemorySecretStore(),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
        transport: createLoopbackProxyTransport(fixture.port, recorded),
      });

      const ollamaResult = await executor.executeDetailed({
        bot: TEST_BOT,
        binding: {
          harness: "ollama",
          model: "local-llama",
          authMode: "none",
          endpoint: null,
        },
        prompt: "Hi",
      });
      expect(ollamaResult.output).toBe("Hello from parts");
      expect(recorded[0]?.url.toString()).toBe("http://127.0.0.1:11434/v1/chat/completions");

      await executor.execute({
        bot: TEST_BOT,
        binding: {
          harness: "lmstudio",
          model: "local-llama",
          authMode: "none",
          endpoint: null,
        },
        prompt: "Hi again",
      });
      expect(recorded[1]?.url.toString()).toBe("http://127.0.0.1:1234/v1/chat/completions");
    } finally {
      await fixture.close();
    }
  });

  it("executes against an allowlisted remote HTTPS host with injected resolveAll and scoped Bearer token", async () => {
    const apiKey = "sk-venice-live-token-0123456789abcdef";
    const recorded: PinnedTransportRequest[] = [];
    let receivedAuth: string | undefined;

    const fixture = await startLoopbackServer((req, res) => {
      receivedAuth = req.headers.authorization;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          model: "llama-3.3-70b",
          choices: [{ message: { role: "assistant", content: "Remote reply" } }],
          usage: { prompt_tokens: 10, completion_tokens: 2, total_tokens: 12 },
        }),
      );
    });

    try {
      const secrets = new MemorySecretStore();
      await secrets.set("provider.venice.apiKey", apiKey);

      const executor = createHttpTextBotModelExecutor({
        secrets,
        settings: () => ({ providers: { httpEndpointHosts: ["api.venice.ai"] } }),
        getBinding: (bindingId) =>
          bindingId === TEST_BOT.bindingId ? { vaultRef: "vault:provider.venice.apiKey" } : null,
        ssrfOptions: { resolveAll: PUBLIC_DNS },
        transport: createLoopbackProxyTransport(fixture.port, recorded),
      });

      const result = await executor.executeDetailed({
        bot: TEST_BOT,
        binding: {
          harness: "openai-compat",
          model: "llama-3.3-70b",
          authMode: "vault_ref",
          endpoint: "https://api.venice.ai/api/v1",
        },
        prompt: "Hello remote",
      });

      expect(result).toEqual({
        output: "Remote reply",
        model: "llama-3.3-70b",
        usage: { promptTokens: 10, completionTokens: 2, totalTokens: 12 },
      });
      expect(recorded).toHaveLength(1);
      expect(recorded[0]?.url.toString()).toBe("https://api.venice.ai/api/v1/chat/completions");
      expect(recorded[0]?.servername).toBe("api.venice.ai");
      expect(recorded[0]?.agent).toBe(false);
      expect(recorded[0]?.headers.authorization).toBe(`Bearer ${apiKey}`);
      expect(receivedAuth).toBe(`Bearer ${apiKey}`);
    } finally {
      await fixture.close();
    }
  });

  it("denies non-allowlisted remote hosts and missing remote secrets without making network calls", async () => {
    const recorded: PinnedTransportRequest[] = [];
    const secrets = new MemorySecretStore();
    await secrets.set("provider.venice.apiKey", "sk-venice-test-secret-abcdef123456");

    const executor = createHttpTextBotModelExecutor({
      secrets,
      settings: () => ({ providers: { httpEndpointHosts: ["api.venice.ai"] } }),
      ssrfOptions: { resolveAll: PUBLIC_DNS },
      transport: createLoopbackProxyTransport(1, recorded),
    });

    let caughtHostErr: unknown;
    try {
      await executor.execute({
        bot: TEST_BOT,
        binding: {
          harness: "openai-compat",
          model: "gpt-4o-mini",
          authMode: "vault_ref",
          endpoint: "https://untrusted.example.com/v1",
          vaultRef: "vault:provider.venice.apiKey",
        },
        prompt: "Should be denied",
      });
    } catch (err) {
      caughtHostErr = err;
    }

    expect(caughtHostErr).toBeInstanceOf(HttpTextExecutionError);
    const hostErr = caughtHostErr as HttpTextExecutionError;
    expect(hostErr.code).toBe("host_not_allowed");
    expect(hostErr.message).not.toContain("https://untrusted.example.com");
    expect("cause" in hostErr).toBe(false);
    expect(recorded).toHaveLength(0);

    await expect(
      executor.execute({
        bot: TEST_BOT,
        binding: {
          harness: "openai-compat",
          model: "llama-3.3-70b",
          authMode: "none",
          endpoint: "https://api.venice.ai/api/v1",
          vaultRef: null,
        },
        prompt: "Missing key on remote host",
      }),
    ).rejects.toSatisfy(
      (err: unknown) => err instanceof ProviderSecretError && err.code === "missing_secret_ref",
    );
    expect(recorded).toHaveLength(0);
  });

  it("scrubs secrets and URLs leaked in HTTP 500 error bodies without attaching cause", async () => {
    const customSecret = "venice-secret-token-zyx9876543210";
    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(500, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          error: {
            message: `Upstream failure for token ${customSecret} at https://api.venice.ai/api/v1/chat/completions?key=${customSecret}`,
          },
        }),
      );
    });

    try {
      const secrets = new MemorySecretStore();
      await secrets.set("provider.venice.apiKey", customSecret);

      const executor = createHttpTextBotModelExecutor({
        secrets,
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      let caught: unknown;
      try {
        await executor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "llama-3.3-70b",
            authMode: "vault_ref",
            endpoint: `${fixture.baseUrl}/v1`,
            vaultRef: "vault:provider.venice.apiKey",
          },
          prompt: "Trigger 500",
        });
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(HttpTextExecutionError);
      const err = caught as HttpTextExecutionError;
      expect(err.code).toBe("upstream_http_error");
      expect(err.upstreamStatus).toBe(500);
      expect(err.message).not.toContain(customSecret);
      expect(err.message).not.toContain("https://api.venice.ai");
      expect("cause" in err).toBe(false);
    } finally {
      await fixture.close();
    }
  });

  it("cancels in-flight and pre-aborted requests via AbortSignal", async () => {
    const timers: NodeJS.Timeout[] = [];
    let requestsReceived = 0;

    const fixture = await startLoopbackServer((_req, res) => {
      requestsReceived += 1;
      const timer = setTimeout(() => {
        if (!res.destroyed) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(
            JSON.stringify({
              model: "slow-model",
              choices: [{ message: { role: "assistant", content: "too late" } }],
            }),
          );
        }
      }, 5_000);
      timer.unref();
      timers.push(timer);
    });

    try {
      const executor = createHttpTextBotModelExecutor({
        secrets: new MemorySecretStore(),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      const preAborted = new AbortController();
      preAborted.abort();
      await expect(
        executor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "slow-model",
            authMode: "none",
            endpoint: `${fixture.baseUrl}/v1`,
          },
          prompt: "Already aborted",
          signal: preAborted.signal,
        }),
      ).rejects.toMatchObject({ code: "transfer_aborted" });
      expect(requestsReceived).toBe(0);

      const inFlight = new AbortController();
      const abortTimer = setTimeout(() => inFlight.abort(), 40);
      timers.push(abortTimer);

      let caught: unknown;
      try {
        await executor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "slow-model",
            authMode: "none",
            endpoint: `${fixture.baseUrl}/v1`,
          },
          prompt: "Cancel in flight",
          signal: inFlight.signal,
          timeoutMs: 5_000,
        });
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(HttpTextExecutionError);
      const err = caught as HttpTextExecutionError;
      expect(err.code).toBe("transfer_aborted");
      expect("cause" in err).toBe(false);
      expect(requestsReceived).toBe(1);
    } finally {
      for (const t of timers) clearTimeout(t);
      await fixture.close();
    }
  });

  it("rejects non-empty allowedMcpTools with capability_unavailable before any HTTP call", async () => {
    let calls = 0;
    const fixture = await startLoopbackServer((_req, res) => {
      calls += 1;
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(
        JSON.stringify({
          model: "local",
          choices: [{ message: { role: "assistant", content: "ok" } }],
        }),
      );
    });

    try {
      const executor = createHttpTextBotModelExecutor({
        secrets: new MemorySecretStore(),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      let caught: unknown;
      try {
        await executor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "local",
            authMode: "none",
            endpoint: `${fixture.baseUrl}/v1`,
          },
          prompt: "Use tools",
          allowedMcpTools: ["browser.open"],
        });
      } catch (err) {
        caught = err;
      }

      expect(caught).toBeInstanceOf(HttpTextExecutionError);
      const err = caught as HttpTextExecutionError;
      expect(err.code).toBe("capability_unavailable");
      expect("cause" in err).toBe(false);
      expect(calls).toBe(0);
    } finally {
      await fixture.close();
    }
  });

  it("caps non-JSON responses at maxJsonBytes so oversized non-JSON fails early", async () => {
    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(200, { "Content-Type": "text/html" });
      res.end("x".repeat(80 * 1024));
    });

    try {
      const executor = createHttpTextBotModelExecutor({
        secrets: new MemorySecretStore(),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
        maxJsonBytes: 64 * 1024,
      });

      await expect(
        executor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "local",
            authMode: "none",
            endpoint: `${fixture.baseUrl}/v1`,
          },
          prompt: "Expect JSON only",
        }),
      ).rejects.toMatchObject({
        code: "size_limit_exceeded",
      });
    } finally {
      await fixture.close();
    }
  });

  it("refuses successful completions that echo the resolved API key", async () => {
    const apiKey = "sk-venice-echo-check-secret-99887766";
    let mode: "content" | "parts" | "metadata" = "content";

    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      if (mode === "content") {
        res.end(
          JSON.stringify({
            model: "llama-3.3-70b",
            choices: [
              {
                message: {
                  role: "assistant",
                  content: `Debug dump leaked key: ${apiKey}`,
                },
              },
            ],
          }),
        );
        return;
      }
      if (mode === "parts") {
        res.end(
          JSON.stringify({
            model: "llama-3.3-70b",
            choices: [
              {
                message: {
                  role: "assistant",
                  content: [
                    { type: "text", text: `Prefix ${apiKey.slice(0, 12)}` },
                    { type: "text", text: `${apiKey.slice(12)} suffix` },
                  ],
                },
              },
            ],
          }),
        );
        return;
      }
      res.end(
        JSON.stringify({
          model: "llama-3.3-70b",
          debug_auth: apiKey,
          choices: [
            {
              message: {
                role: "assistant",
                content: "Normal looking answer",
              },
            },
          ],
        }),
      );
    });

    try {
      const secrets = new MemorySecretStore();
      await secrets.set("provider.venice.apiKey", apiKey);

      const executor = createHttpTextBotModelExecutor({
        secrets,
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      for (const nextMode of ["content", "parts", "metadata"] as const) {
        mode = nextMode;
        let caught: unknown;
        try {
          await executor.execute({
            bot: TEST_BOT,
            binding: {
              harness: "openai-compat",
              model: "llama-3.3-70b",
              authMode: "vault_ref",
              endpoint: `${fixture.baseUrl}/v1`,
              vaultRef: "vault:provider.venice.apiKey",
            },
            prompt: "Return text",
          });
        } catch (err) {
          caught = err;
        }
        expect(caught).toBeInstanceOf(HttpTextExecutionError);
        const err = caught as HttpTextExecutionError;
        expect(err.code).toBe("provider_secret_echoed_in_response");
        expect(err.message).not.toContain(apiKey);
        expect(err.message).not.toContain("Debug dump");
        expect(err.message).not.toContain("Normal looking answer");
      }
    } finally {
      await fixture.close();
    }
  });

  it("refuses echoed short 1-7 char API keys in completion content and JSON metadata", async () => {
    const shortKey = "k123";
    let mode: "content" | "metadata" = "content";

    const fixture = await startLoopbackServer((_req, res) => {
      res.writeHead(200, { "Content-Type": "application/json" });
      if (mode === "content") {
        res.end(
          JSON.stringify({
            model: "llama-3.3-70b",
            choices: [
              {
                message: {
                  role: "assistant",
                  content: `Echoed short key: ${shortKey}`,
                },
              },
            ],
          }),
        );
        return;
      }
      res.end(
        JSON.stringify({
          model: "llama-3.3-70b",
          meta: { token: shortKey },
          choices: [
            {
              message: {
                role: "assistant",
                content: "Clean reply",
              },
            },
          ],
        }),
      );
    });

    try {
      const secrets = new MemorySecretStore();
      await secrets.set("provider.venice.apiKey", shortKey);

      const executor = createHttpTextBotModelExecutor({
        secrets,
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      for (const nextMode of ["content", "metadata"] as const) {
        mode = nextMode;
        let caught: unknown;
        try {
          await executor.execute({
            bot: TEST_BOT,
            binding: {
              harness: "openai-compat",
              model: "llama-3.3-70b",
              authMode: "vault_ref",
              endpoint: `${fixture.baseUrl}/v1`,
              vaultRef: "vault:provider.venice.apiKey",
            },
            prompt: "Return text",
          });
        } catch (err) {
          caught = err;
        }
        expect(caught).toBeInstanceOf(HttpTextExecutionError);
        const err = caught as HttpTextExecutionError;
        expect(err.code).toBe("provider_secret_echoed_in_response");
        expect(err.message).not.toContain(shortKey);
      }
    } finally {
      await fixture.close();
    }
  });

  it("bounds slow SecretStore.get by AbortSignal and single request timeoutMs deadline", async () => {
    const timers: NodeJS.Timeout[] = [];
    let requestsReceived = 0;

    const fixture = await startLoopbackServer((_req, res) => {
      requestsReceived += 1;
      const timer = setTimeout(() => {
        if (!res.destroyed) {
          res.writeHead(200, { "Content-Type": "application/json" });
          res.end(
            JSON.stringify({
              model: "slow-model",
              choices: [{ message: { role: "assistant", content: "too late" } }],
            }),
          );
        }
      }, 5_000);
      timer.unref();
      timers.push(timer);
    });

    const createSlowSecrets = (delayMs: number, value: string): SecretStore => ({
      backend: "keyring",
      async get() {
        return await new Promise<string | null>((resolve) => {
          const timer = setTimeout(() => resolve(value), delayMs);
          timer.unref();
          timers.push(timer);
        });
      },
      async set() {
        return;
      },
      async delete() {
        return;
      },
    });

    try {
      const stalledExecutor = createHttpTextBotModelExecutor({
        secrets: createSlowSecrets(5_000, "sk-slow-keychain-secret-1234"),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });

      const controller = new AbortController();
      const abortTimer = setTimeout(() => controller.abort(), 30);
      timers.push(abortTimer);
      const abortStartedAt = Date.now();

      let abortErr: unknown;
      try {
        await stalledExecutor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "slow-model",
            authMode: "vault_ref",
            endpoint: `${fixture.baseUrl}/v1`,
            vaultRef: "vault:provider.venice.apiKey",
          },
          prompt: "Abort during keychain lookup",
          timeoutMs: 5_000,
          signal: controller.signal,
        });
      } catch (err) {
        abortErr = err;
      }

      const abortElapsedMs = Date.now() - abortStartedAt;
      expect(abortErr).toBeInstanceOf(HttpTextExecutionError);
      expect((abortErr as HttpTextExecutionError).code).toBe("transfer_aborted");
      expect(abortElapsedMs).toBeLessThan(1_000);
      expect(requestsReceived).toBe(0);

      const timeoutStartedAt = Date.now();
      let timeoutErr: unknown;
      try {
        await stalledExecutor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "slow-model",
            authMode: "vault_ref",
            endpoint: `${fixture.baseUrl}/v1`,
            vaultRef: "vault:provider.venice.apiKey",
          },
          prompt: "Timeout during keychain lookup",
          timeoutMs: 60,
        });
      } catch (err) {
        timeoutErr = err;
      }

      const timeoutElapsedMs = Date.now() - timeoutStartedAt;
      expect(timeoutErr).toBeInstanceOf(HttpTextExecutionError);
      expect((timeoutErr as HttpTextExecutionError).code).toBe("transfer_timeout");
      expect(timeoutElapsedMs).toBeLessThan(1_000);
      expect(requestsReceived).toBe(0);

      const partialSlowExecutor = createHttpTextBotModelExecutor({
        secrets: createSlowSecrets(60, "sk-partial-slow-secret-1234"),
        settings: () => ({ providers: { httpEndpointHosts: [] } }),
      });
      const sharedDeadlineStart = Date.now();
      let sharedDeadlineErr: unknown;
      try {
        await partialSlowExecutor.execute({
          bot: TEST_BOT,
          binding: {
            harness: "openai-compat",
            model: "slow-model",
            authMode: "vault_ref",
            endpoint: `${fixture.baseUrl}/v1`,
            vaultRef: "vault:provider.venice.apiKey",
          },
          prompt: "Keychain consumes part of budget before stalled HTTP call",
          timeoutMs: 120,
        });
      } catch (err) {
        sharedDeadlineErr = err;
      }

      const sharedDeadlineElapsedMs = Date.now() - sharedDeadlineStart;
      expect(sharedDeadlineErr).toBeInstanceOf(HttpTextExecutionError);
      expect((sharedDeadlineErr as HttpTextExecutionError).code).toBe("transfer_timeout");
      expect(sharedDeadlineElapsedMs).toBeLessThan(1_000);
      expect(requestsReceived).toBe(1);
    } finally {
      for (const t of timers) clearTimeout(t);
      await fixture.close();
    }
  });
});
