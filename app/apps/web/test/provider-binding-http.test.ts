import { ProviderBindingRequestSchema } from "@codeden/contracts/bots";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createHttpClient } from "@/lib/api/http-client";

afterEach(() => {
  vi.unstubAllGlobals();
});

function stubPut(reply: unknown) {
  const calls: { url: string; body: Record<string, unknown> }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      calls.push({
        url: String(input),
        body: JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>,
      });
      return Response.json(reply);
    }),
  );
  return calls;
}

describe("provider binding list over HTTP", () => {
  it("reads every binding when one name is unknown to this web build", async () => {
    const binding = (bindingId: string, harness: string) => ({
      bindingId,
      harness,
      model: "default",
      authMode: "none",
      vaultRef: null,
      endpoint: null,
      adapter: null,
      accountId: null,
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        Response.json({
          bindings: [binding("b-known", "codex"), binding("b-unknown", "never-heard-of")],
        }),
      ),
    );
    const listed = await createHttpClient("http://desk").listProviderBindings();
    expect(listed.map((item) => [item.bindingId, item.harness])).toEqual([
      ["b-known", "codex"],
      ["b-unknown", "never-heard-of"],
    ]);
  });
});

describe("asking which bots answer with another model", () => {
  const answeredBy = {
    source: "binding",
    provider: "never-heard-of",
    providerLabel: "Never Heard Of",
    model: null,
    accountId: null,
  };
  const change = {
    botId: "bot-a",
    displayName: "Bot A",
    before: null,
    after: answeredBy,
    blocked: { code: "read_only_unsupported", message: "no read-only run" },
  };

  it("asks the preview paths, not the save paths, and sends the same body as the save", async () => {
    const calls = stubPut({ answerChanges: [change] });
    const client = createHttpClient("http://desk");
    const body = { harness: "codex", model: "gpt-6.3", authMode: "host_cli_login" } as const;
    expect(await client.previewProviderBinding("team codex", body)).toEqual([change]);
    const attach = { bindingId: "b1", expectedBindingGeneration: 2, clearBotModel: true };
    expect(await client.previewBotBinding("bot-a", attach)).toEqual([change]);
    await client.switchBotBinding("bot-a", attach);
    expect(calls.map((call) => new URL(call.url).pathname)).toEqual([
      "/api/bots/provider-bindings/team%20codex/preview",
      "/api/bots/bot-a/binding/preview",
      "/api/bots/bot-a/binding",
    ]);
    expect(calls[0]?.body).toEqual({
      ...body,
      bindingId: "team codex",
      vaultRef: null,
      endpoint: null,
    });
    expect(calls.slice(1).map((call) => call.body)).toEqual([attach, attach]);
  });
});

describe("provider binding save over HTTP", () => {
  it("parses the server's flat save response and drops affectedBots", async () => {
    stubPut({
      bindingId: "linked-codex",
      harness: "codex",
      model: "gpt-6.3",
      authMode: "host_cli_login",
      vaultRef: null,
      endpoint: null,
      adapter: null,
      accountId: "acc-linked",
      affectedBots: ["bot-a"],
    });
    const saved = await createHttpClient("http://desk").upsertProviderBinding("linked-codex", {
      harness: "codex",
      model: "gpt-6.3",
      authMode: "host_cli_login",
      accountId: "acc-linked",
    });
    expect(saved.bindingId).toBe("linked-codex");
    expect(saved.accountId).toBe("acc-linked");
    expect(saved).not.toHaveProperty("affectedBots");
  });

  it("sends the ten existing harness bodies with the null defaults", async () => {
    const calls = stubPut({
      bindingId: "b1",
      harness: "ollama",
      model: "m",
      authMode: "none",
      vaultRef: null,
      endpoint: "http://127.0.0.1:11434",
      adapter: null,
      accountId: null,
      affectedBots: [],
    });
    await createHttpClient("http://desk").upsertProviderBinding("b1", {
      harness: "ollama",
      model: "m",
      authMode: "none",
      endpoint: "http://127.0.0.1:11434",
    });
    const body = calls[0]?.body ?? {};
    expect(body).not.toHaveProperty("accountId");
    expect(body.vaultRef).toBeNull();
    expect(body.endpoint).toBe("http://127.0.0.1:11434");
    expect(ProviderBindingRequestSchema.safeParse(body).success).toBe(true);
  });

  it("preserves an explicit null when clearing an existing account link", async () => {
    const update = {
      harness: "codex",
      model: "gpt-6.3",
      authMode: "host_cli_login",
      accountId: null,
    } as const;
    const calls = stubPut({
      ...update,
      bindingId: "linked-codex",
      vaultRef: null,
      endpoint: null,
      adapter: null,
      affectedBots: [],
    });
    await createHttpClient("http://desk").upsertProviderBinding("linked-codex", update);
    expect(calls[0]?.body).toHaveProperty("accountId", null);
  });

  it("omits vaultRef, endpoint and adapter for direct API harness requests", async () => {
    const calls = stubPut({
      bindingId: "b-direct",
      harness: "openai-responses",
      model: "explicit-model",
      authMode: "vault_ref",
      vaultRef: "vault:provider.direct.apiKey",
      endpoint: null,
      adapter: null,
      accountId: "acc-direct",
      affectedBots: [],
    });
    await createHttpClient("http://desk").upsertProviderBinding("b-direct", {
      harness: "openai-responses",
      model: "explicit-model",
      authMode: "vault_ref",
      accountId: "acc-direct",
      vaultRef: null,
      endpoint: null,
    });
    const body = calls[0]?.body ?? {};
    expect(Object.keys(body).sort()).toEqual(
      ["accountId", "authMode", "bindingId", "harness", "model"].sort(),
    );
    expect(ProviderBindingRequestSchema.safeParse(body).success).toBe(true);
  });
});
