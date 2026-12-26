import { describe, expect, it } from "vitest";
import {
  AnySecretKey,
  defaultSettings,
  HttpEndpointHostSchema,
  LANE_FOR_SLOT,
  ProviderSecretKey,
  RouteLane,
  RouteSlot,
  SecretKey,
  SecretsStatus,
  Settings,
} from "../src";
import {
  BotMediaStepParamsSchema,
  HarnessIdSchema,
  MEDIA_DOWNLOAD_MAX_BYTES,
  MEDIA_JOB_DEADLINE_MS,
  MediaAdapterKindSchema,
  ProviderAdapterIdSchema,
  ProviderBindingSchema,
  validateProviderEndpoint,
} from "../src/bots";

const VALID_SHA256 = "a".repeat(64);
const MAX_SLUG = `a${"b".repeat(62)}`;
const TOO_LONG_SLUG = `a${"b".repeat(63)}`;

describe("remote HTTP provider bindings (openai-compat & http-media)", () => {
  it("accepts openai-compat and http-media in HarnessIdSchema", () => {
    expect(HarnessIdSchema.parse("openai-compat")).toBe("openai-compat");
    expect(HarnessIdSchema.parse("http-media")).toBe("http-media");
  });

  it("accepts valid non-loopback HTTPS openai-compat and http-media bindings", () => {
    const compat = ProviderBindingSchema.parse({
      bindingId: "bind_venice_chat",
      harness: "openai-compat",
      model: "llama-3.3-70b",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: "https://api.venice.ai/api/v1",
    });
    expect(compat.harness).toBe("openai-compat");
    expect(compat.adapter).toBeUndefined();

    const compatMaxSlug = ProviderBindingSchema.parse({
      bindingId: "bind_max_slug",
      harness: "openai-compat",
      model: "m1",
      authMode: "vault_ref",
      vaultRef: `vault:provider.${MAX_SLUG}.apiKey`,
      endpoint: "https://api.example.com/v1",
      adapter: null,
    });
    expect(compatMaxSlug.adapter).toBeNull();

    const media = ProviderBindingSchema.parse({
      bindingId: "bind_venice_video",
      harness: "http-media",
      model: "wan-2.5",
      authMode: "vault_ref",
      vaultRef: "vault:provider.venice.apiKey",
      endpoint: "https://api.venice.ai/api/v1",
      adapter: "venice-video",
    });
    expect(media.adapter).toBe("venice-video");
  });

  it("accepts loopback http/https endpoints for openai-compat and http-media with none or valid vault_ref", () => {
    for (const endpoint of [
      "http://127.0.0.1:8080/v1",
      "http://localhost:8080/v1",
      "http://[::1]:8080/v1",
      "https://127.0.0.1:8443/v1",
    ]) {
      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "bind_local_compat",
          harness: "openai-compat",
          model: "local-model",
          authMode: "none",
          vaultRef: null,
          endpoint,
        }).success,
      ).toBe(true);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "bind_local_media",
          harness: "http-media",
          model: "local-img",
          authMode: "vault_ref",
          vaultRef: "vault:provider.local-mock.apiKey",
          endpoint,
          adapter: "mock-image",
        }).success,
      ).toBe(true);
    }
  });

  it("rejects null endpoint, host_cli_login, non-loopback http, and non-loopback none authMode", () => {
    for (const harness of ["openai-compat", "http-media"] as const) {
      const adapterField = harness === "http-media" ? { adapter: "venice-video" } : {};

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_null_ep",
          harness,
          model: "m",
          authMode: "vault_ref",
          vaultRef: "vault:provider.venice.apiKey",
          endpoint: null,
          ...adapterField,
        }).success,
      ).toBe(false);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_cli_login_remote",
          harness,
          model: "m",
          authMode: "host_cli_login",
          vaultRef: null,
          endpoint: "https://api.venice.ai/api/v1",
          ...adapterField,
        }).success,
      ).toBe(false);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_cli_login_loopback",
          harness,
          model: "m",
          authMode: "host_cli_login",
          vaultRef: null,
          endpoint: "http://127.0.0.1:8080/v1",
          ...adapterField,
        }).success,
      ).toBe(false);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_plain_http_remote",
          harness,
          model: "m",
          authMode: "vault_ref",
          vaultRef: "vault:provider.venice.apiKey",
          endpoint: "http://api.venice.ai/api/v1",
          ...adapterField,
        }).success,
      ).toBe(false);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_remote_none",
          harness,
          model: "m",
          authMode: "none",
          vaultRef: null,
          endpoint: "https://api.venice.ai/api/v1",
          ...adapterField,
        }).success,
      ).toBe(false);
    }
  });

  it("enforces vault:provider.<slug>.apiKey format for openai-compat and http-media", () => {
    const invalidVaultRefs = [
      "vault:venice-key",
      "vault:openai.apiKey",
      "vault:provider.Venice.apiKey",
      "vault:provider.-venice.apiKey",
      "vault:provider.venice_ai.apiKey",
      "vault:provider.venice.token",
      `vault:provider.${TOO_LONG_SLUG}.apiKey`,
    ];
    for (const vaultRef of invalidVaultRefs) {
      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_bad_vault",
          harness: "openai-compat",
          model: "m",
          authMode: "vault_ref",
          vaultRef,
          endpoint: "https://api.venice.ai/api/v1",
        }).success,
        vaultRef,
      ).toBe(false);

      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_bad_vault_local",
          harness: "http-media",
          model: "m",
          authMode: "vault_ref",
          vaultRef,
          endpoint: "http://127.0.0.1:9000",
          adapter: "venice-image",
        }).success,
        vaultRef,
      ).toBe(false);
    }
  });

  it("enforces adapter iff harness === http-media and validates adapter slug regex", () => {
    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "b_media_missing_adapter",
        harness: "http-media",
        model: "wan-2.5",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
      }).success,
    ).toBe(false);

    expect(
      ProviderBindingSchema.safeParse({
        bindingId: "b_media_null_adapter",
        harness: "http-media",
        model: "wan-2.5",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
        adapter: null,
      }).success,
    ).toBe(false);

    for (const badAdapter of ["", "-venice", "Venice", "venice_video", TOO_LONG_SLUG]) {
      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_media_bad_adapter",
          harness: "http-media",
          model: "wan-2.5",
          authMode: "vault_ref",
          vaultRef: "vault:provider.venice.apiKey",
          endpoint: "https://api.venice.ai/api/v1",
          adapter: badAdapter,
        }).success,
        badAdapter,
      ).toBe(false);
    }

    for (const nonMedia of [
      {
        harness: "openai-compat" as const,
        authMode: "vault_ref" as const,
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: "https://api.venice.ai/api/v1",
      },
      {
        harness: "ollama" as const,
        authMode: "none" as const,
        vaultRef: null,
        endpoint: "http://127.0.0.1:11434",
      },
      {
        harness: "claude-code" as const,
        authMode: "host_cli_login" as const,
        vaultRef: null,
        endpoint: null,
      },
    ]) {
      expect(
        ProviderBindingSchema.safeParse({
          bindingId: "b_non_media_with_adapter",
          model: "m",
          ...nonMedia,
          adapter: "venice-video",
        }).success,
        nonMedia.harness,
      ).toBe(false);
    }
  });

  it("validates exact allowedHosts match and https requirement in validateProviderEndpoint", () => {
    expect(validateProviderEndpoint("openai-compat", null)).toContain("required");
    expect(validateProviderEndpoint("http-media", null)).toContain("required");
    expect(validateProviderEndpoint("openai-compat", "http://api.venice.ai/v1")).toContain(
      "https://",
    );
    expect(
      validateProviderEndpoint("openai-compat", "https://api.venice.ai/v1", ["api.venice.ai"]),
    ).toBeNull();
    expect(
      validateProviderEndpoint("http-media", "https://sub.api.venice.ai/v1", ["api.venice.ai"]),
    ).toContain("loopback or owner-allowlisted");
    expect(
      validateProviderEndpoint("http-media", "https://api.venice.ai/v1", ["*.venice.ai"]),
    ).toContain("loopback or owner-allowlisted");
    expect(validateProviderEndpoint("http-media", "http://127.0.0.1:9000", [])).toBeNull();
  });
});

describe("bot media contracts (src/bots/media.ts)", () => {
  it("exports canonical byte and deadline constants", () => {
    expect(MEDIA_DOWNLOAD_MAX_BYTES).toBe(268_435_456);
    expect(MEDIA_JOB_DEADLINE_MS).toBe(1_800_000);
  });

  it("validates MediaAdapterKindSchema and ProviderAdapterIdSchema", () => {
    expect(MediaAdapterKindSchema.options).toEqual(["image", "video"]);
    expect(MediaAdapterKindSchema.safeParse("audio").success).toBe(false);

    expect(ProviderAdapterIdSchema.safeParse("a").success).toBe(true);
    expect(ProviderAdapterIdSchema.safeParse("venice-video-v1").success).toBe(true);
    expect(ProviderAdapterIdSchema.safeParse(MAX_SLUG).success).toBe(true);
    expect(ProviderAdapterIdSchema.safeParse("").success).toBe(false);
    expect(ProviderAdapterIdSchema.safeParse("-lead").success).toBe(false);
    expect(ProviderAdapterIdSchema.safeParse("Upper").success).toBe(false);
    expect(ProviderAdapterIdSchema.safeParse("under_score").success).toBe(false);
    expect(ProviderAdapterIdSchema.safeParse(TOO_LONG_SLUG).success).toBe(false);
  });

  it("validates BotMediaStepParamsSchema and rejects malformed or unknown fields", () => {
    expect(BotMediaStepParamsSchema.parse({ kind: "image" })).toEqual({ kind: "image" });

    const full = BotMediaStepParamsSchema.parse({
      kind: "video",
      duration: "5s",
      resolution: "720p",
      aspectRatio: "16:9",
      audio: true,
      referenceImageSha256: VALID_SHA256,
      budgetCeilingMicros: 5_000_000,
      estimatedCostMicros: 750_000,
    });
    expect(full).toEqual({
      kind: "video",
      duration: "5s",
      resolution: "720p",
      aspectRatio: "16:9",
      audio: true,
      referenceImageSha256: VALID_SHA256,
      budgetCeilingMicros: 5_000_000,
      estimatedCostMicros: 750_000,
    });

    expect(
      BotMediaStepParamsSchema.parse({
        kind: "image",
        aspectRatio: "4/5",
        budgetCeilingMicros: 0,
        estimatedCostMicros: 0,
      }).aspectRatio,
    ).toBe("4/5");

    expect(BotMediaStepParamsSchema.safeParse({ kind: "gif" }).success).toBe(false);
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", extra: 1 }).success).toBe(false);
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", duration: "   " }).success).toBe(
      false,
    );
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", resolution: "" }).success).toBe(
      false,
    );
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", aspectRatio: "0:0" }).success).toBe(
      false,
    );
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", aspectRatio: "wide" }).success).toBe(
      false,
    );
    expect(BotMediaStepParamsSchema.safeParse({ kind: "video", audio: "yes" }).success).toBe(false);
    expect(
      BotMediaStepParamsSchema.safeParse({ kind: "video", referenceImageSha256: "abc" }).success,
    ).toBe(false);
    expect(
      BotMediaStepParamsSchema.safeParse({ kind: "video", budgetCeilingMicros: -1 }).success,
    ).toBe(false);
    expect(
      BotMediaStepParamsSchema.safeParse({ kind: "video", estimatedCostMicros: 1.5 }).success,
    ).toBe(false);
  });
});

describe("provider secret keys and SecretsStatus", () => {
  it("keeps SecretKey unchanged and validates ProviderSecretKey and AnySecretKey", () => {
    expect(SecretKey.options).toEqual([
      "elevenlabs.apiKey",
      "openai.apiKey",
      "gemini.apiKey",
      "anthropic.apiKey",
      "github.token",
    ]);

    expect(ProviderSecretKey.safeParse("provider.venice.apiKey").success).toBe(true);
    expect(ProviderSecretKey.safeParse(`provider.${MAX_SLUG}.apiKey`).success).toBe(true);
    expect(ProviderSecretKey.safeParse("provider.a.apiKey").success).toBe(true);

    for (const bad of [
      "openai.apiKey",
      "provider..apiKey",
      "provider.-venice.apiKey",
      "provider.Venice.apiKey",
      "provider.venice_ai.apiKey",
      "provider.venice.token",
      "vault:provider.venice.apiKey",
      `provider.${TOO_LONG_SLUG}.apiKey`,
    ]) {
      expect(ProviderSecretKey.safeParse(bad).success, bad).toBe(false);
    }

    expect(AnySecretKey.safeParse("openai.apiKey").success).toBe(true);
    expect(AnySecretKey.safeParse("github.token").success).toBe(true);
    expect(AnySecretKey.safeParse("provider.venice.apiKey").success).toBe(true);
    expect(AnySecretKey.safeParse("provider.Bad.apiKey").success).toBe(false);
    expect(AnySecretKey.safeParse("random.key").success).toBe(false);
  });

  it("supports optional providerKeys on SecretsStatus without breaking legacy payloads", () => {
    const legacy = SecretsStatus.parse({
      backend: "keyring",
      keys: [{ key: "openai.apiKey", set: true }],
    });
    expect(legacy.providerKeys).toBeUndefined();

    const extended = SecretsStatus.parse({
      backend: "keyring",
      keys: [{ key: "openai.apiKey", set: false }],
      providerKeys: [{ key: "provider.venice.apiKey", set: true }],
    });
    expect(extended.providerKeys).toEqual([{ key: "provider.venice.apiKey", set: true }]);

    expect(
      SecretsStatus.safeParse({
        backend: "memory",
        keys: [],
        providerKeys: [{ key: "openai.apiKey", set: true }],
      }).success,
    ).toBe(false);

    expect(SecretsStatus.parse({ backend: "file", keys: [] }).backend).toBe("file");
    expect(SecretsStatus.parse({ backend: "future-vault", keys: [] }).backend).toBe("future-vault");
  });
});

describe("Settings.providers.httpEndpointHosts", () => {
  it("defaults to empty array and accepts strict lowercase public DNS hostnames", () => {
    expect(defaultSettings().providers.httpEndpointHosts).toEqual([]);
    expect(Settings.parse({}).providers.httpEndpointHosts).toEqual([]);

    const validHosts = [
      "api.venice.ai",
      "openrouter.ai",
      "us-east-1.api.example.co.uk",
      "sub.xn--p1ai",
    ];
    for (const host of validHosts) {
      expect(HttpEndpointHostSchema.safeParse(host).success, host).toBe(true);
    }

    const parsed = Settings.parse({ providers: { httpEndpointHosts: validHosts } });
    expect(parsed.providers.httpEndpointHosts).toEqual(validHosts);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
  });

  it("rejects wildcards, schemes, ports, paths, uppercase, IPs, LAN, mDNS, and Tailscale hosts", () => {
    const invalidHosts = [
      "*.venice.ai",
      "api.*.ai",
      "API.venice.ai",
      "https://api.venice.ai",
      "http://api.venice.ai",
      "api.venice.ai:443",
      "api.venice.ai/v1",
      "api.venice.ai?k=1",
      "user@api.venice.ai",
      "api.venice.ai.",
      ".api.venice.ai",
      "api..venice.ai",
      "-api.venice.ai",
      "api-.venice.ai",
      "localhost",
      "intranet",
      "127.0.0.1",
      "192.168.1.10",
      "100.64.0.1",
      "::1",
      "[::1]",
      "printer.local",
      "app.localhost",
      "box.tail1234.ts.net",
      "router.home.arpa",
      "service.internal",
      "nas.lan",
      "",
      `${"a".repeat(64)}.example.com`,
    ];
    for (const host of invalidHosts) {
      expect(HttpEndpointHostSchema.safeParse(host).success, host).toBe(false);
    }
    expect(Settings.safeParse({ providers: { httpEndpointHosts: ["*.venice.ai"] } }).success).toBe(
      false,
    );
  });
});

describe("RouteLane bot_media extension with unchanged RouteSlot", () => {
  it("adds bot_media to RouteLane while keeping RouteSlot and LANE_FOR_SLOT unchanged", () => {
    expect(RouteSlot.options).toEqual([
      "orchestrator",
      "pm",
      "code_implement",
      "code_review",
      "code_propose",
      "bot_turn",
      "bot_draft",
      "bot_polish",
    ]);
    expect(RouteLane.options).toEqual([
      "af_scoped",
      "session_unscoped",
      "bot_oneshot",
      "bot_media",
    ]);
    expect(Object.keys(LANE_FOR_SLOT)).toEqual(RouteSlot.options);
  });
});
