import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import { openDatabase } from "../../db/client";
import { SOUL_HASH } from "../policy/test-fixtures";
import { BotStore, BotStoreError, listProviderVaultRefs } from "./bot-store";

const REMOTE_VENICE_ENDPOINT = "https://api.venice.ai/api/v1";
const LOOPBACK_HTTP_ENDPOINT = "http://127.0.0.1:8080/v1";
const LOOPBACK_OLLAMA_ENDPOINT = "http://127.0.0.1:11434";
const LOOPBACK_LMSTUDIO_ENDPOINT = "http://127.0.0.1:1234";
const MAX_SLUG = `a${"b".repeat(62)}`;
const TOO_LONG_SLUG = `a${"b".repeat(63)}`;

function seedBot(store: BotStore, botId = "bot_media_test", slug = "media-test-bot") {
  return store.createBot({
    botId,
    slug,
    displayName: "Media Test Bot",
    kind: "specialist",
    role: "studio",
    soulSha256: SOUL_HASH,
    autonomyLevel: 2,
    execTier: 1,
  }).bot;
}

function seedBindings(store: BotStore): void {
  store.upsertProviderBinding({
    bindingId: "bind_cli",
    harness: "claude-code",
    model: "claude-sonnet-4-6",
    authMode: "host_cli_login",
    vaultRef: null,
    endpoint: null,
  });
  store.upsertProviderBinding({
    bindingId: "bind_compat",
    harness: "openai-compat",
    model: "llama-3.3-70b",
    authMode: "vault_ref",
    vaultRef: "vault:provider.venice.apiKey",
    endpoint: REMOTE_VENICE_ENDPOINT,
  });
  store.upsertProviderBinding({
    bindingId: "bind_ollama",
    harness: "ollama",
    model: "qwen3:14b",
    authMode: "none",
    vaultRef: null,
    endpoint: LOOPBACK_OLLAMA_ENDPOINT,
  });
  store.upsertProviderBinding({
    bindingId: "bind_lmstudio",
    harness: "lmstudio",
    model: "qwen3:14b",
    authMode: "none",
    vaultRef: null,
    endpoint: LOOPBACK_LMSTUDIO_ENDPOINT,
  });
  store.upsertProviderBinding({
    bindingId: "bind_media",
    harness: "http-media",
    model: "wan-2.5",
    authMode: "vault_ref",
    vaultRef: "vault:provider.venice.apiKey",
    endpoint: REMOTE_VENICE_ENDPOINT,
    adapter: "venice",
  });
}

function assertBotStoreError(fn: () => unknown, expectedCode: string): void {
  let caught: unknown;
  try {
    fn();
  } catch (err) {
    caught = err;
  }
  expect(caught).toBeInstanceOf(BotStoreError);
  expect((caught as BotStoreError).code).toBe(expectedCode);
}

describe("provider_bindings adapter, bot_route_steps bot_media/paramsJson & coexistence rules", () => {
  for (const mode of ["drizzle", "bootstrap"] as const) {
    it(`enforces raw SQLite CHECK constraints on provider_bindings.adapter and bot_route_steps.params_json (${mode})`, () => {
      const opened = mode === "drizzle" ? openDatabase(":memory:") : null;
      const store = opened
        ? new BotStore(opened.client, {
            skipSchemaInit: true,
            allowedEndpointHosts: ["api.venice.ai"],
          })
        : new BotStore(":memory:", { allowedEndpointHosts: ["api.venice.ai"] });

      try {
        const db = store.db;

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_compat_ok', 'openai-compat', 'm1', 'vault_ref', 'vault:provider.venice.apiKey', ?, NULL)",
            )
            .run(REMOTE_VENICE_ENDPOINT),
        ).not.toThrow();

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_media_ok', 'http-media', 'wan-2.5', 'vault_ref', 'vault:provider.venice.apiKey', ?, 'future-vendor-v2')",
            )
            .run(REMOTE_VENICE_ENDPOINT),
        ).not.toThrow();

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_media_max_slug', 'http-media', 'wan-2.5', 'none', NULL, ?, ?)",
            )
            .run(LOOPBACK_HTTP_ENDPOINT, MAX_SLUG),
        ).not.toThrow();

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_compat_no_ep', 'openai-compat', 'm1', 'none', NULL, NULL, NULL)",
            )
            .run(),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_media_no_ep', 'http-media', 'm1', 'none', NULL, NULL, 'venice')",
            )
            .run(),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_compat_cli_auth', 'openai-compat', 'm1', 'host_cli_login', NULL, ?, NULL)",
            )
            .run(LOOPBACK_HTTP_ENDPOINT),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_media_cli_auth', 'http-media', 'm1', 'host_cli_login', NULL, ?, 'venice')",
            )
            .run(LOOPBACK_HTTP_ENDPOINT),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_media_null_adapter', 'http-media', 'm1', 'none', NULL, ?, NULL)",
            )
            .run(LOOPBACK_HTTP_ENDPOINT),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_compat_with_adapter', 'openai-compat', 'm1', 'none', NULL, ?, 'venice')",
            )
            .run(LOOPBACK_HTTP_ENDPOINT),
        ).toThrow(/CHECK constraint failed/);

        expect(() =>
          db
            .prepare(
              "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES ('b_cli_with_adapter', 'claude-code', 'm1', 'host_cli_login', NULL, NULL, 'venice')",
            )
            .run(),
        ).toThrow(/CHECK constraint failed/);

        for (const badSlug of ["", "-leading", "Upper", "bad_under", "bad.dot", TOO_LONG_SLUG]) {
          expect(
            () =>
              db
                .prepare(
                  "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) VALUES (?, 'http-media', 'm1', 'none', NULL, ?, ?)",
                )
                .run(`b_slug_${badSlug.length}_${badSlug}`, LOOPBACK_HTTP_ENDPOINT, badSlug),
            `slug '${badSlug}' must fail CHECK`,
          ).toThrow(/CHECK constraint failed/);
        }

        const bot = seedBot(store);

        expect(() =>
          db
            .prepare(
              "INSERT INTO bot_route_steps (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at) VALUES (?, '', 1, 'media', 'bot_media', 'b_media_ok', '[]', '{\"kind\":\"image\"}', 1000, 1000)",
            )
            .run(bot.botId),
        ).not.toThrow();

        expect(() =>
          db
            .prepare(
              "INSERT INTO bot_route_steps (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, created_at, updated_at) VALUES (?, '', 2, 'draft', 'bot_draft', 'b_compat_ok', '[]', 1000, 1000)",
            )
            .run(bot.botId),
        ).not.toThrow();

        const defaultRow = db
          .prepare("SELECT params_json FROM bot_route_steps WHERE bot_id = ? AND seq = 2")
          .get(bot.botId) as { params_json: string };
        expect(defaultRow.params_json).toBe("{}");

        expect(() =>
          db
            .prepare(
              "INSERT INTO bot_route_steps (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at) VALUES (?, '', 3, 'bad', 'bot_media', 'b_media_ok', '[]', '{not-json', 1000, 1000)",
            )
            .run(bot.botId),
        ).toThrow(/CHECK constraint failed/);
      } finally {
        if (opened) {
          opened.close();
        } else {
          store.close();
        }
      }
    });
  }

  it("threads adapter through upsertProviderBinding, getProviderBinding, listProviderBindings, and lists distinct provider vaultRefs", () => {
    const opened = openDatabase(":memory:");
    const store = new BotStore(opened.client, {
      skipSchemaInit: true,
      allowedEndpointHosts: ["api.venice.ai", "api.example.com"],
    });
    try {
      const savedMedia = store.upsertProviderBinding({
        bindingId: "bind_b_media",
        harness: "http-media",
        model: "wan-2.5",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: REMOTE_VENICE_ENDPOINT,
        adapter: "venice",
      });
      expect(savedMedia.adapter).toBe("venice");
      expect(store.getProviderBinding("bind_b_media")).toEqual(savedMedia);

      const savedCompat = store.upsertProviderBinding({
        bindingId: "bind_a_compat",
        harness: "openai-compat",
        model: "llama-3.3-70b",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: REMOTE_VENICE_ENDPOINT,
      });
      expect(savedCompat.adapter).toBeNull();
      expect(store.getProviderBinding("bind_a_compat")).toEqual(savedCompat);

      store.upsertProviderBinding({
        bindingId: "bind_c_other",
        harness: "http-media",
        model: "flux-pro",
        authMode: "vault_ref",
        vaultRef: "vault:provider.other.apiKey",
        endpoint: "https://api.example.com/v1",
        adapter: "future-adapter",
      });
      store.upsertProviderBinding({
        bindingId: "bind_d_local",
        harness: "ollama",
        model: "qwen3:14b",
        authMode: "none",
        vaultRef: null,
        endpoint: LOOPBACK_OLLAMA_ENDPOINT,
      });

      const all = store.listProviderBindings();
      expect(all.map((b) => [b.bindingId, b.harness, b.adapter])).toEqual([
        ["bind_a_compat", "openai-compat", null],
        ["bind_b_media", "http-media", "venice"],
        ["bind_c_other", "http-media", "future-adapter"],
        ["bind_d_local", "ollama", null],
      ]);

      expect(listProviderVaultRefs(opened.client)).toEqual([
        "vault:provider.other.apiKey",
        "vault:provider.venice.apiKey",
      ]);
      expect(store.listProviderVaultRefs()).toEqual([
        "vault:provider.other.apiKey",
        "vault:provider.venice.apiKey",
      ]);

      const updatedMedia = store.upsertProviderBinding({
        bindingId: "bind_b_media",
        harness: "http-media",
        model: "wan-2.6",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: REMOTE_VENICE_ENDPOINT,
        adapter: "venice-v2",
      });
      expect(updatedMedia.adapter).toBe("venice-v2");
      expect(store.getProviderBinding("bind_b_media")?.adapter).toBe("venice-v2");
    } finally {
      opened.close();
    }

    const emptyDb = new DatabaseSync(":memory:");
    try {
      expect(listProviderVaultRefs(emptyDb)).toEqual([]);
    } finally {
      emptyDb.close();
    }
  });

  it("enforces Fable 5.2 MCP/HTTP coexistence and bot_media params/tail rules in setBotRouteSteps", () => {
    const opened = openDatabase(":memory:");
    const store = new BotStore(opened.client, {
      skipSchemaInit: true,
      allowedEndpointHosts: ["api.venice.ai"],
    });
    try {
      seedBindings(store);
      const bot = seedBot(store);

      const cliWithMcp = store.setBotRouteSteps(bot.botId, [
        {
          seq: 1,
          stepKey: "research",
          slot: "bot_turn",
          bindingId: "bind_cli",
          requiredCaps: ["mcp"],
        },
      ]);
      expect(cliWithMcp).toHaveLength(1);
      expect(cliWithMcp[0]?.requiredCaps).toEqual(["mcp"]);
      expect(cliWithMcp[0]?.paramsJson).toBe("{}");

      for (const slot of ["bot_turn", "bot_draft", "bot_polish"] as const) {
        for (const bindingId of ["bind_compat", "bind_ollama", "bind_lmstudio"] as const) {
          assertBotStoreError(
            () =>
              store.setBotRouteSteps(bot.botId, [
                {
                  seq: 1,
                  stepKey: "http-mcp",
                  slot,
                  bindingId,
                  requiredCaps: ["mcp"],
                },
              ]),
            "mcp_unsupported_for_harness",
          );
        }

        assertBotStoreError(
          () =>
            store.setBotRouteSteps(bot.botId, [
              {
                seq: 1,
                stepKey: "text-on-media",
                slot,
                bindingId: "bind_media",
              },
            ]),
          "invalid_route_step_harness",
        );
      }

      for (const nonMediaBinding of [
        "bind_cli",
        "bind_compat",
        "bind_ollama",
        "bind_lmstudio",
      ] as const) {
        assertBotStoreError(
          () =>
            store.setBotRouteSteps(bot.botId, [
              {
                seq: 1,
                stepKey: "bad-media-harness",
                slot: "bot_media",
                bindingId: nonMediaBinding,
                paramsJson: JSON.stringify({ kind: "image" }),
              },
            ]),
          "invalid_route_step_harness",
        );
      }

      assertBotStoreError(
        () =>
          store.setBotRouteSteps(bot.botId, [
            {
              seq: 1,
              stepKey: "media-with-mcp",
              slot: "bot_media",
              bindingId: "bind_media",
              requiredCaps: ["mcp"],
              paramsJson: JSON.stringify({ kind: "image" }),
            },
          ]),
        "mcp_unsupported_for_harness",
      );

      for (const badParams of [
        undefined,
        "{}",
        "{bad",
        "[]",
        JSON.stringify({ kind: "audio" }),
        JSON.stringify({ kind: "image", aspectRatio: "wide" }),
        JSON.stringify({ kind: "image", unexpected: true }),
      ]) {
        assertBotStoreError(
          () =>
            store.setBotRouteSteps(bot.botId, [
              {
                seq: 1,
                stepKey: "bad-params",
                slot: "bot_media",
                bindingId: "bind_media",
                ...(badParams !== undefined ? { paramsJson: badParams } : {}),
              },
            ]),
          "invalid_route_step_params",
        );
      }

      assertBotStoreError(
        () =>
          store.setBotRouteSteps(bot.botId, [
            {
              seq: 1,
              stepKey: "mid-video",
              slot: "bot_media",
              bindingId: "bind_media",
              paramsJson: JSON.stringify({ kind: "video", duration: "5s" }),
            },
            {
              seq: 2,
              stepKey: "polish",
              slot: "bot_polish",
              bindingId: "bind_cli",
            },
          ]),
        "queued_media_must_be_last_step",
      );

      assertBotStoreError(
        () =>
          store.setBotRouteSteps(bot.botId, [
            {
              seq: 1,
              stepKey: "video-1",
              slot: "bot_media",
              bindingId: "bind_media",
              paramsJson: JSON.stringify({ kind: "video" }),
            },
            {
              seq: 2,
              stepKey: "video-2",
              slot: "bot_media",
              bindingId: "bind_media",
              paramsJson: JSON.stringify({ kind: "video" }),
            },
          ]),
        "queued_media_must_be_last_step",
      );

      const syncImageMidPipeline = store.setBotRouteSteps(bot.botId, [
        {
          seq: 1,
          stepKey: "draft",
          slot: "bot_draft",
          bindingId: "bind_compat",
        },
        {
          seq: 2,
          stepKey: "hero-image",
          slot: "bot_media",
          bindingId: "bind_media",
          paramsJson: JSON.stringify({
            kind: "image",
            aspectRatio: "16:9",
            budgetCeilingMicros: 500_000,
          }),
        },
        {
          seq: 3,
          stepKey: "polish",
          slot: "bot_polish",
          bindingId: "bind_cli",
          requiredCaps: ["mcp"],
        },
      ]);
      expect(syncImageMidPipeline).toHaveLength(3);
      expect(syncImageMidPipeline[1]?.slot).toBe("bot_media");
      expect(JSON.parse(syncImageMidPipeline[1]?.paramsJson ?? "{}")).toEqual({
        kind: "image",
        aspectRatio: "16:9",
        budgetCeilingMicros: 500_000,
      });

      const queuedVideoLastOutOfOrder = store.setBotRouteSteps(
        bot.botId,
        [
          {
            seq: 3,
            stepKey: "render-video",
            slot: "bot_media",
            bindingId: "bind_media",
            paramsJson: JSON.stringify({
              kind: "video",
              duration: "5s",
              resolution: "720p",
              audio: true,
              estimatedCostMicros: 250_000,
            }),
          },
          {
            seq: 1,
            stepKey: "script",
            slot: "bot_draft",
            bindingId: "bind_ollama",
          },
          {
            seq: 2,
            stepKey: "storyboard",
            slot: "bot_media",
            bindingId: "bind_media",
            paramsJson: JSON.stringify({ kind: "image", aspectRatio: "16:9" }),
          },
        ],
        "routine_video",
      );
      expect(queuedVideoLastOutOfOrder.map((s) => [s.seq, s.slot, s.stepKey])).toEqual([
        [1, "bot_draft", "script"],
        [2, "bot_media", "storyboard"],
        [3, "bot_media", "render-video"],
      ]);
      expect(JSON.parse(queuedVideoLastOutOfOrder[2]?.paramsJson ?? "{}")).toEqual({
        kind: "video",
        duration: "5s",
        resolution: "720p",
        audio: true,
        estimatedCostMicros: 250_000,
      });
      expect(store.listBotRouteSteps(bot.botId, "routine_video")).toEqual(
        queuedVideoLastOutOfOrder,
      );
      expect(store.resolveBotRouteSteps(bot.botId, "routine_video")).toEqual(
        queuedVideoLastOutOfOrder,
      );

      const singleVideoStep = store.setBotRouteSteps(
        bot.botId,
        [
          {
            seq: 1,
            stepKey: "only-video",
            slot: "bot_media",
            bindingId: "bind_media",
            paramsJson: JSON.stringify({ kind: "video" }),
          },
        ],
        "routine_single_video",
      );
      expect(singleVideoStep).toHaveLength(1);
      expect(singleVideoStep[0]?.slot).toBe("bot_media");
    } finally {
      opened.close();
    }
  });

  it("rejects updating a provider binding harness when referenced by incompatible bot_route_steps", () => {
    const opened = openDatabase(":memory:");
    const store = new BotStore(opened.client, {
      skipSchemaInit: true,
      allowedEndpointHosts: ["api.venice.ai"],
    });
    try {
      seedBindings(store);
      const bot = seedBot(store);

      store.setBotRouteSteps(bot.botId, [
        {
          seq: 1,
          stepKey: "research",
          slot: "bot_turn",
          bindingId: "bind_cli",
          requiredCaps: ["mcp"],
        },
        {
          seq: 2,
          stepKey: "draft",
          slot: "bot_draft",
          bindingId: "bind_compat",
        },
        {
          seq: 3,
          stepKey: "hero-image",
          slot: "bot_media",
          bindingId: "bind_media",
          paramsJson: JSON.stringify({ kind: "image" }),
        },
      ]);

      const epochBefore = store.getBot(bot.botId)?.policyEpoch;
      const mediaBefore = store.getProviderBinding("bind_media");
      const compatBefore = store.getProviderBinding("bind_compat");
      const cliBefore = store.getProviderBinding("bind_cli");

      assertBotStoreError(
        () =>
          store.upsertProviderBinding({
            bindingId: "bind_media",
            harness: "openai-compat",
            model: "llama-3.3-70b",
            authMode: "vault_ref",
            vaultRef: "vault:provider.venice.apiKey",
            endpoint: REMOTE_VENICE_ENDPOINT,
            adapter: null,
          }),
        "invalid_route_step_harness",
      );
      expect(store.getProviderBinding("bind_media")).toEqual(mediaBefore);
      expect(store.getBot(bot.botId)?.policyEpoch).toBe(epochBefore);

      assertBotStoreError(
        () =>
          store.upsertProviderBinding({
            bindingId: "bind_compat",
            harness: "http-media",
            model: "wan-2.5",
            authMode: "vault_ref",
            vaultRef: "vault:provider.venice.apiKey",
            endpoint: REMOTE_VENICE_ENDPOINT,
            adapter: "venice",
          }),
        "invalid_route_step_harness",
      );
      expect(store.getProviderBinding("bind_compat")).toEqual(compatBefore);
      expect(store.getBot(bot.botId)?.policyEpoch).toBe(epochBefore);

      assertBotStoreError(
        () =>
          store.upsertProviderBinding({
            bindingId: "bind_cli",
            harness: "openai-compat",
            model: "llama-3.3-70b",
            authMode: "vault_ref",
            vaultRef: "vault:provider.venice.apiKey",
            endpoint: REMOTE_VENICE_ENDPOINT,
            adapter: null,
          }),
        "mcp_unsupported_for_harness",
      );
      expect(store.getProviderBinding("bind_cli")).toEqual(cliBefore);
      expect(store.getBot(bot.botId)?.policyEpoch).toBe(epochBefore);

      const updatedMedia = store.upsertProviderBinding({
        bindingId: "bind_media",
        harness: "http-media",
        model: "wan-2.6",
        authMode: "vault_ref",
        vaultRef: "vault:provider.venice.apiKey",
        endpoint: REMOTE_VENICE_ENDPOINT,
        adapter: "venice-v2",
      });
      expect(updatedMedia.model).toBe("wan-2.6");
      expect(store.getProviderBinding("bind_media")).toEqual(updatedMedia);
      expect(store.getBot(bot.botId)?.policyEpoch).toBe((epochBefore ?? 0) + 1);
    } finally {
      opened.close();
    }
  });
});
