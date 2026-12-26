import { describe, expect, it } from "vitest";
import { HarnessIdSchema, ProviderBindingRequestSchema, ProviderBindingSchema } from "../src/bots";

const DIRECT = ["anthropic-messages", "openai-responses", "google-generate-content"] as const;
const LEGACY = [
  "claude-code",
  "codex",
  "agy",
  "gemini",
  "grok",
  "ollama",
  "lmstudio",
  "acp",
  "openai-compat",
  "http-media",
] as const;

const directRequest = (harness: string, extra: Record<string, unknown> = {}) => ({
  bindingId: "bind_direct",
  harness,
  accountId: "acc-direct",
  model: "explicit-model-1",
  authMode: "vault_ref",
  ...extra,
});

const directResponse = (harness: string, extra: Record<string, unknown> = {}) => ({
  ...directRequest(harness),
  vaultRef: "vault:provider.direct-key.apiKey",
  endpoint: null,
  adapter: null,
  ...extra,
});

describe("direct API runtime bindings", () => {
  it("accepts every fixed name and any other well-formed name, and leaves the list to the server", () => {
    for (const harness of [...LEGACY, ...DIRECT, "new-cli", "a".repeat(63)]) {
      expect(HarnessIdSchema.safeParse(harness).success, harness).toBe(true);
    }
    const malformedNames = ["OpenAI-Responses", "", "-codex", "code x", "codex_2", "a".repeat(64)];
    for (const malformed of malformedNames) {
      expect(HarnessIdSchema.safeParse(malformed).success, malformed).toBe(false);
    }
  });

  it("accepts the documented request shape for each direct harness", () => {
    for (const harness of DIRECT) {
      const parsed = ProviderBindingRequestSchema.safeParse(directRequest(harness));
      expect(parsed.success, harness).toBe(true);
      if (parsed.success) {
        expect(parsed.data.accountId).toBe("acc-direct");
        expect(parsed.data.vaultRef).toBeUndefined();
      }
    }
  });

  it("rejects direct requests that carry vaultRef, endpoint, adapter or a default model", () => {
    for (const harness of DIRECT) {
      const bad: Record<string, unknown>[] = [
        { vaultRef: "vault:provider.direct-key.apiKey" },
        { vaultRef: null },
        { endpoint: "https://api.example.test/v1" },
        { endpoint: null },
        { adapter: "some-adapter" },
        { adapter: null },
        { model: "default" },
        { model: "" },
        { model: "   " },
        { accountId: undefined },
        { accountId: null },
        { accountId: "" },
        { accountId: "   " },
        { authMode: "none" },
        { authMode: "host_cli_login" },
      ];
      for (const extra of bad) {
        expect(
          ProviderBindingRequestSchema.safeParse(directRequest(harness, extra)).success,
          `${harness} ${JSON.stringify(extra)}`,
        ).toBe(false);
      }
    }
  });

  it("accepts the four-field direct request body without a bindingId and adds no default keys", () => {
    for (const harness of DIRECT) {
      const body = {
        harness,
        accountId: "acc-direct",
        model: "explicit-model-1",
        authMode: "vault_ref",
      };
      const parsed = ProviderBindingRequestSchema.safeParse(body);
      expect(parsed.success, harness).toBe(true);
      if (parsed.success) {
        expect(Object.keys(parsed.data).sort()).toEqual(Object.keys(body).sort());
      }
    }
  });

  it("accepts direct responses with the server-filled vaultRef and accountId", () => {
    for (const harness of DIRECT) {
      const parsed = ProviderBindingSchema.safeParse(directResponse(harness));
      expect(parsed.success, harness).toBe(true);
      if (parsed.success) {
        expect(parsed.data.vaultRef).toBe("vault:provider.direct-key.apiKey");
        expect(parsed.data.accountId).toBe("acc-direct");
      }
    }
  });

  it("rejects direct responses that break the binding rules", () => {
    for (const harness of DIRECT) {
      const bad: Record<string, unknown>[] = [
        { vaultRef: null },
        { vaultRef: "vault:provider_account_abc" },
        { accountId: null },
        { endpoint: "https://api.example.test/v1" },
        { adapter: "some-adapter" },
        { model: "default" },
        { model: "  " },
        { accountId: "  " },
        { authMode: "none", vaultRef: null },
        { authMode: "host_cli_login", vaultRef: null },
      ];
      for (const extra of bad) {
        expect(
          ProviderBindingSchema.safeParse(directResponse(harness, extra)).success,
          `${harness} ${JSON.stringify(extra)}`,
        ).toBe(false);
      }
    }
  });

  it("rejects malformed harness names and unknown keys", () => {
    expect(ProviderBindingRequestSchema.safeParse(directRequest("Open Code")).success).toBe(false);
    expect(
      ProviderBindingRequestSchema.safeParse(directRequest("openai-responses", { extra: 1 }))
        .success,
    ).toBe(false);
  });

  it("keeps the ten existing harness shapes unchanged for requests and responses", () => {
    const shapes: Record<string, unknown>[] = [
      { harness: "claude-code", authMode: "host_cli_login" },
      { harness: "codex", authMode: "host_cli_login" },
      { harness: "agy", authMode: "host_cli_login" },
      { harness: "gemini", authMode: "host_cli_login" },
      { harness: "grok", authMode: "host_cli_login" },
      { harness: "ollama", authMode: "none", endpoint: "http://127.0.0.1:11434" },
      { harness: "lmstudio", authMode: "none", endpoint: "http://127.0.0.1:1234" },
      { harness: "acp", authMode: "none", endpoint: "http://127.0.0.1:9000" },
      {
        harness: "openai-compat",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
      },
      {
        harness: "http-media",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
        adapter: "venice-video",
      },
    ];
    expect(shapes.map((s) => s.harness)).toEqual([...LEGACY]);
    for (const shape of shapes) {
      const candidate = { bindingId: "bind_legacy", model: "m1", ...shape };
      expect(ProviderBindingRequestSchema.safeParse(candidate).success, String(shape.harness)).toBe(
        true,
      );
      expect(ProviderBindingSchema.safeParse(candidate).success, String(shape.harness)).toBe(true);
      for (const accountId of ["acc-1", null, undefined]) {
        expect(
          ProviderBindingRequestSchema.safeParse({ ...candidate, accountId }).success,
          `${String(shape.harness)} request accountId ${String(accountId)}`,
        ).toBe(true);
      }
      const { bindingId: _omitted, ...withoutBindingId } = candidate;
      const parsedRequest = ProviderBindingRequestSchema.parse(withoutBindingId);
      expect(parsedRequest.vaultRef ?? null).toBe(shape.vaultRef ?? null);
      expect(parsedRequest.endpoint ?? null).toBe(shape.endpoint ?? null);
      expect("vaultRef" in parsedRequest && "endpoint" in parsedRequest).toBe(true);
      expect(
        ProviderBindingSchema.safeParse({ ...candidate, accountId: null }).success,
        `${String(shape.harness)} response accountId null`,
      ).toBe(true);
      expect(
        ProviderBindingSchema.safeParse({ ...candidate, accountId: "acc-1" }).success,
        `${String(shape.harness)} response accountId`,
      ).toBe(true);
    }
  });

  it("keeps the model default for legacy harnesses", () => {
    expect(
      ProviderBindingRequestSchema.safeParse({
        bindingId: "bind_default_model",
        harness: "codex",
        model: "default",
        authMode: "host_cli_login",
      }).success,
    ).toBe(true);
  });
});
