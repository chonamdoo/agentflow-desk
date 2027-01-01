import { describe, expect, it } from "vitest";
import {
  AfWorkflowModelDefault,
  CustomModel,
  defaultSettings,
  ModelRef,
  normalizeWorkflowDefaultKey,
  RESPONSE_STYLE_MAX_CUSTOM_CHARS,
  RESPONSE_STYLE_PRESETS,
  ResponseStylePreset,
  Settings,
  Snapshot,
  speechExcerpt,
  UiLanguage,
} from "../src";

describe("Settings.appearance.language", () => {
  it("defaults to en so older settings files still parse", () => {
    expect(defaultSettings().appearance.language).toBe("en");
    expect(Settings.parse({ appearance: { theme: "light" } }).appearance.language).toBe("en");
  });

  it("round-trips en and ko and rejects invalid values", () => {
    for (const language of ["en", "ko"] as const) {
      expect(UiLanguage.parse(language)).toBe(language);
      const parsed = Settings.parse({ appearance: { language } });
      expect(parsed.appearance.language).toBe(language);
      expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
    }
    expect(UiLanguage.safeParse("fr").success).toBe(false);
    expect(Settings.safeParse({ appearance: { language: "ja" } }).success).toBe(false);
  });
});

describe("Settings.models", () => {
  it("defaults to no favourites or hidden models, so older settings files still parse", () => {
    expect(defaultSettings().models).toEqual({ favorites: [], hidden: {}, custom: {} });
    const older = { providers: { agent: { provider: "codex", model: "default" } } };
    expect(Settings.parse(older).models).toEqual({ favorites: [], hidden: {}, custom: {} });
    // Saved with favourites only, before hidden models existed.
    const withFavorites = { models: { favorites: [{ provider: "claude", model: "opus" }] } };
    expect(Settings.parse(withFavorites).models.hidden).toEqual({});
    // Saved before custom models existed.
    const withHidden = { models: { favorites: [], hidden: { codex: ["gpt-5.5-terra"] } } };
    expect(Settings.parse(withHidden).models.custom).toEqual({});
  });

  it("round-trips custom model ids by provider, with optional labels", () => {
    const custom = {
      claude: [{ id: "claude-opus-6-preview", label: "Opus 6 preview" }, { id: "my-proxy-model" }],
      codex: [],
    };
    const parsed = Settings.parse({ models: { custom } });
    expect(parsed.models.custom).toEqual(custom);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
    // Ids and labels are trimmed.
    expect(CustomModel.parse({ id: "  x-1 ", label: " X " })).toEqual({ id: "x-1", label: "X" });
  });

  it("rejects empty, duplicate and malformed custom models", () => {
    expect(CustomModel.safeParse({ id: "   " }).success).toBe(false);
    expect(CustomModel.safeParse({ id: "x", label: "" }).success).toBe(false);
    expect(() =>
      Settings.parse({ models: { custom: { codex: [{ id: "a" }, { id: "a" }] } } }),
    ).toThrow(/unique/);
    expect(() =>
      Settings.parse({ models: { custom: { "Not A Provider": [{ id: "x" }] } } }),
    ).toThrow();
  });

  it("round-trips favourites as provider and model pairs, in order", () => {
    const favorites = [
      { provider: "codex", model: "gpt-6.1-sol" },
      { provider: "claude", model: "opus" },
    ];
    const parsed = Settings.parse({ models: { favorites } });
    expect(parsed.models.favorites).toEqual(favorites);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
  });

  it("round-trips hidden model ids by provider", () => {
    const hidden = { codex: ["gpt-5.5-terra", "gpt-5.6-luna-mini"], claude: [] };
    const parsed = Settings.parse({ models: { hidden } });
    expect(parsed.models.hidden).toEqual(hidden);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
  });

  it("rejects malformed entries", () => {
    expect(ModelRef.safeParse({ provider: "codex", model: "" }).success).toBe(false);
    expect(ModelRef.safeParse({ provider: "Not A Provider", model: "x" }).success).toBe(false);
    expect(() => Settings.parse({ models: { favorites: [{ model: "opus" }] } })).toThrow();
    expect(() => Settings.parse({ models: { hidden: { codex: [""] } } })).toThrow();
    expect(() => Settings.parse({ models: { hidden: { "Not A Provider": ["x"] } } })).toThrow();
  });
});

describe("Settings.voice.readAloud.content", () => {
  it("defaults to a TL;DR, so settings files from before it existed still load", () => {
    const old = Settings.parse({
      voice: { readAloud: { enabled: true, engine: "elevenlabs" } },
      utilityModel: { jobs: { readAloudSummary: false } },
    });
    expect(old.voice.readAloud.content).toBe("summary");
    expect(old.voice.readAloud.engine).toBe("elevenlabs");
    expect(old.utilityModel.jobs.readAloudSummary).toBe(false);
    expect(defaultSettings().voice.readAloud.content).toBe("summary");
    expect(old.voice.readAloud.announceSpeaker).toBe(true);
  });

  it("round-trips both modes and rejects others", () => {
    for (const content of ["summary", "full"] as const) {
      const parsed = Settings.parse({ voice: { readAloud: { content } } });
      expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
      expect(parsed.voice.readAloud.content).toBe(content);
    }
    expect(() => Settings.parse({ voice: { readAloud: { content: "everything" } } })).toThrow();
    const quiet = Settings.parse({ voice: { readAloud: { announceSpeaker: false } } });
    expect(Settings.parse(JSON.parse(JSON.stringify(quiet))).voice.readAloud.announceSpeaker).toBe(
      false,
    );
  });
});

describe("speechExcerpt", () => {
  it("keeps whole leading sentences that fit", () => {
    expect(speechExcerpt("One. Two is here! Three?", 20)).toBe("One. Two is here!");
    expect(speechExcerpt("One. Two. Three.", 100, 2)).toBe("One. Two.");
  });

  it("cuts a single over-long sentence at a word with an ellipsis", () => {
    const out = speechExcerpt(`${"word ".repeat(100)}end.`, 50);
    expect(out.length).toBeLessThanOrEqual(50);
    expect(out.endsWith("word...")).toBe(true);
  });
});

describe("Settings.skills", () => {
  it("keeps the saved switch and stays unset when nothing was saved", () => {
    expect(defaultSettings().skills).toBeUndefined();
    const off = Settings.parse({ skills: { autoLoad: false } });
    expect(off.skills?.autoLoad).toBe(false);
    expect(Settings.parse(JSON.parse(JSON.stringify(off)))).toEqual(off);
  });

  it("still loads the other settings when the stored switch is not a boolean", () => {
    const odd = Settings.parse({ skills: { autoLoad: "no" }, sessions: { autoRetry: false } });
    expect(odd.skills?.autoLoad).toBeUndefined();
    expect(odd.sessions.autoRetry).toBe(false);
    expect(Settings.parse({ skills: "off" }).skills).toBeUndefined();
  });
});

describe("Settings.sessions", () => {
  it("turns PR feedback on by default, so settings files from before it existed still load", () => {
    expect(defaultSettings().sessions).toEqual({ prFeedback: true, autoRetry: true });
    expect(Settings.parse({ worktrees: { cleanup: false } }).sessions.prFeedback).toBe(true);
    // Saved before automatic retries existed.
    expect(Settings.parse({ sessions: { prFeedback: false } }).sessions.autoRetry).toBe(true);
  });

  it("round-trips the switch", () => {
    const off = Settings.parse({ sessions: { prFeedback: false } });
    expect(Settings.parse(JSON.parse(JSON.stringify(off)))).toEqual(off);
    expect(off.sessions.prFeedback).toBe(false);
    expect(Settings.safeParse({ sessions: { prFeedback: "yes" } }).success).toBe(false);
    expect(Settings.parse({ sessions: { pmWorkTasks: true } }).sessions.pmWorkTasks).toBe(true);
    expect(Settings.parse({}).sessions.pmWorkTasks).toBeUndefined();
    expect(Settings.safeParse({ sessions: { pmWorkTasks: "yes" } }).success).toBe(false);
    expect(
      Settings.parse({ sessions: { continueAfterRestart: false } }).sessions.continueAfterRestart,
    ).toBe(false);
    expect(Settings.parse({}).sessions.limitResumeMode).toBeUndefined();
    for (const mode of ["manual", "notify", "auto_resume"] as const) {
      const parsed = Settings.parse({ sessions: { limitResumeMode: mode } });
      expect(parsed.sessions.limitResumeMode).toBe(mode);
      expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
    }
    expect(Settings.safeParse({ sessions: { limitResumeMode: "auto" } }).success).toBe(false);
    expect(Settings.safeParse({ sessions: { limitResumeMode: null } }).success).toBe(false);
  });
});

describe("Settings.af.attach", () => {
  it("provides attach backoff defaults so older settings files still parse", () => {
    expect(defaultSettings().af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 3,
      backoffMs: 300_000,
      maxStalledTurns: 5,
    });
    expect(Settings.parse({ worktrees: { cleanup: false } }).af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 3,
      backoffMs: 300_000,
      maxStalledTurns: 5,
    });
    expect(Settings.parse({ af: { attach: { maxFastExits: 5 } } }).af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 5,
      backoffMs: 300_000,
      maxStalledTurns: 5,
    });
  });

  it("round-trips custom and zero values and rejects negative or non-integer values", () => {
    const custom = {
      fastExitThresholdMs: 2_500,
      maxFastExits: 2,
      backoffMs: 60_000,
      maxStalledTurns: 7,
    };
    const parsed = Settings.parse({ af: { attach: custom } });
    expect(parsed.af.attach).toEqual(custom);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);

    const disabled = Settings.parse({
      af: { attach: { fastExitThresholdMs: 0, maxFastExits: 0, backoffMs: 0, maxStalledTurns: 0 } },
    });
    expect(disabled.af.attach).toEqual({
      fastExitThresholdMs: 0,
      maxFastExits: 0,
      backoffMs: 0,
      maxStalledTurns: 0,
    });

    expect(Settings.safeParse({ af: { attach: { fastExitThresholdMs: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { maxFastExits: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { backoffMs: -100 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { maxFastExits: 1.5 } } }).success).toBe(false);
  });

  it("defaults maxStalledTurns to 5 and bounds it to integers 0..100", () => {
    expect(Settings.parse({}).af.attach.maxStalledTurns).toBe(5);
    expect(
      Settings.parse({ af: { attach: { maxStalledTurns: 0 } } }).af.attach.maxStalledTurns,
    ).toBe(0);
    expect(
      Settings.parse({ af: { attach: { maxStalledTurns: 100 } } }).af.attach.maxStalledTurns,
    ).toBe(100);
    expect(
      Settings.parse({ af: { attach: { maxStalledTurns: 1 } } }).af.attach.maxStalledTurns,
    ).toBe(1);
    for (const bad of [101, -1, 1.5, "5"]) {
      expect(Settings.safeParse({ af: { attach: { maxStalledTurns: bad } } }).success).toBe(false);
    }
  });
});

describe("Settings.af.progress", () => {
  it("provides progress loop defaults so older settings files still parse", () => {
    expect(defaultSettings().af.progress).toEqual({
      providerBackoffDeadlineMs: 1_800_000,
      ciDeadlineMs: 3_600_000,
      workerTurnDeadlineMs: 1_800_000,
      maxRetries: 3,
    });
    expect(Settings.parse({ worktrees: { cleanup: false } }).af.progress).toEqual({
      providerBackoffDeadlineMs: 1_800_000,
      ciDeadlineMs: 3_600_000,
      workerTurnDeadlineMs: 1_800_000,
      maxRetries: 3,
    });
    expect(Settings.parse({ af: { progress: { maxRetries: 5 } } }).af.progress).toEqual({
      providerBackoffDeadlineMs: 1_800_000,
      ciDeadlineMs: 3_600_000,
      workerTurnDeadlineMs: 1_800_000,
      maxRetries: 5,
    });
  });

  it("round-trips custom and zero values and rejects negative or non-integer values", () => {
    const custom = {
      providerBackoffDeadlineMs: 600_000,
      ciDeadlineMs: 1_200_000,
      workerTurnDeadlineMs: 900_000,
      maxRetries: 2,
    };
    const parsed = Settings.parse({ af: { progress: custom } });
    expect(parsed.af.progress).toEqual(custom);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);

    const disabled = Settings.parse({
      af: {
        progress: {
          providerBackoffDeadlineMs: 0,
          ciDeadlineMs: 0,
          workerTurnDeadlineMs: 0,
          maxRetries: 0,
        },
      },
    });
    expect(disabled.af.progress).toEqual({
      providerBackoffDeadlineMs: 0,
      ciDeadlineMs: 0,
      workerTurnDeadlineMs: 0,
      maxRetries: 0,
    });

    expect(
      Settings.safeParse({ af: { progress: { providerBackoffDeadlineMs: -1 } } }).success,
    ).toBe(false);
    expect(Settings.safeParse({ af: { progress: { ciDeadlineMs: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { progress: { workerTurnDeadlineMs: -1 } } }).success).toBe(
      false,
    );
    expect(Settings.safeParse({ af: { progress: { maxRetries: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { progress: { maxRetries: 2.5 } } }).success).toBe(false);
  });
});

describe("Settings.af.workflowDefaults", () => {
  it("defaults to an empty map and normalizes composition keys consistently", () => {
    expect(defaultSettings().af.workflowDefaults).toEqual({});
    expect(Settings.parse({ worktrees: { cleanup: false } }).af.workflowDefaults).toEqual({});

    expect(normalizeWorkflowDefaultKey("core-stage1")).toBe("core-stage1");
    expect(normalizeWorkflowDefaultKey(".agent-flow/compositions/fast-flow.yaml")).toBe(
      "fast-flow",
    );
    expect(normalizeWorkflowDefaultKey("./.agent-flow/compositions/team-flow.YAML")).toBe(
      "team-flow",
    );
    expect(normalizeWorkflowDefaultKey("  custom-flow.yaml  ")).toBe("custom-flow");
  });

  it("parses workflow defaults, drops effort when model is null, and rejects blank model ids", () => {
    const empty = AfWorkflowModelDefault.parse({});
    expect(empty).toEqual({ provider: null, model: null, effort: null });

    const effortWithoutModel = AfWorkflowModelDefault.parse({
      provider: "claude",
      model: null,
      effort: "high",
    });
    expect(effortWithoutModel).toEqual({ provider: "claude", model: null, effort: null });

    const virtualDefault = AfWorkflowModelDefault.parse({
      provider: "claude",
      model: "  DEFAULT  ",
      effort: "high",
    });
    expect(virtualDefault).toEqual({ provider: "claude", model: null, effort: null });

    const full = Settings.parse({
      af: {
        workflowDefaults: {
          "core-stage1": { provider: "claude", model: "  opus  ", effort: "high" },
          "fast-flow": { provider: "codex", model: null, effort: "max" },
          bugfix: { provider: "codex", model: "default", effort: "medium" },
          "agy-flow": {
            provider: "agy",
            model: "gemini-2.5-pro",
            effort: "high",
            steps: {
              plan: { provider: "agy", model: "gemini-2.5-flash", effort: "medium" },
              review: { provider: "future-provider-x", model: null, effort: "high" },
            },
          },
          "future-flow": {
            provider: "future-provider-x",
            model: "fx-model-1",
            effort: "low",
          },
        },
      },
    });
    expect(full.af.workflowDefaults).toEqual({
      "core-stage1": { provider: "claude", model: "opus", effort: "high" },
      "fast-flow": { provider: "codex", model: null, effort: null },
      bugfix: { provider: "codex", model: null, effort: null },
      "agy-flow": {
        provider: "agy",
        model: "gemini-2.5-pro",
        effort: "high",
        steps: {
          plan: { provider: "agy", model: "gemini-2.5-flash", effort: "medium" },
          review: { provider: "future-provider-x", model: null, effort: null },
        },
      },
      "future-flow": {
        provider: "future-provider-x",
        model: "fx-model-1",
        effort: "low",
      },
    });
    expect(Settings.parse(JSON.parse(JSON.stringify(full)))).toEqual(full);

    expect(AfWorkflowModelDefault.safeParse({ model: "   " }).success).toBe(false);
    for (const invalidProvider of ["Not A Provider", "", "UPPER", "1abc", "a_b", "a".repeat(41)]) {
      expect(AfWorkflowModelDefault.safeParse({ provider: invalidProvider }).success).toBe(false);
      expect(
        AfWorkflowModelDefault.safeParse({
          steps: { plan: { provider: invalidProvider } },
        }).success,
      ).toBe(false);
    }
  });
});

describe("Settings.responseStyle and live snapshot compatibility", () => {
  it("defaults to default preset with empty customText when omitted in legacy settings", () => {
    expect(defaultSettings().responseStyle).toEqual({ preset: "default", customText: "" });
    expect(Settings.parse({ appearance: { theme: "dark" } }).responseStyle).toEqual({
      preset: "default",
      customText: "",
    });
  });

  it("round-trips all presets and enforces preset enum and 4000-char Unicode cap", () => {
    for (const preset of RESPONSE_STYLE_PRESETS) {
      expect(ResponseStylePreset.parse(preset)).toBe(preset);
      const parsed = Settings.parse({
        responseStyle: { preset, customText: preset === "custom" ? "짧게 핵심만 답변" : "" },
      });
      expect(parsed.responseStyle.preset).toBe(preset);
      expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
    }
    expect(Settings.safeParse({ responseStyle: { preset: "invalid" } }).success).toBe(false);
    expect(
      Settings.safeParse({
        responseStyle: {
          preset: "custom",
          customText: "가".repeat(RESPONSE_STYLE_MAX_CUSTOM_CHARS),
        },
      }).success,
    ).toBe(true);
    expect(
      Settings.safeParse({
        responseStyle: {
          preset: "custom",
          customText: "가".repeat(RESPONSE_STYLE_MAX_CUSTOM_CHARS + 1),
        },
      }).success,
    ).toBe(false);
  });

  it("parses live Rust server snapshot with nullable responsive and partial provider capabilities", () => {
    const parsed = Snapshot.parse({
      seq: 1,
      serverVersion: "0.7.12",
      generatedAt: "2026-12-04T10:00:00.000Z",
      settings: { responseStyle: { preset: "concise", customText: "" } },
      projects: [],
      sessions: [],
      archivedSessionCounts: {},
      inbox: [],
      automations: [],
      scheduled: [],
      runner: {
        state: "disconnected",
        runnerId: null,
        version: null,
        lastError: null,
        responsive: null,
        providers: [
          {
            id: "claude",
            displayName: "Claude Code",
            models: [],
            capabilities: {
              reasoningEffort: true,
            },
          },
          {
            id: "codex",
            displayName: "Codex",
            models: [
              {
                id: "gpt-5.4",
                label: "GPT-5.4",
                efforts: ["low", "medium", "high", "xhigh", "max", "ultra", "future_tier"],
                defaultEffort: "medium",
              },
            ],
            capabilities: {
              reasoningEffort: true,
            },
          },
        ],
      },
      runners: [],
    });
    expect(parsed.runner.responsive).toBe(false);
    expect(parsed.runner.providers[0]?.capabilities.reasoningEffort).toBe(true);
    expect(parsed.runner.providers[0]?.capabilities.resume).toBe(false);
    expect(parsed.runner.providers[1]?.models[0]?.efforts).toEqual([
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
    ]);
    expect(parsed.settings.responseStyle).toEqual({ preset: "concise", customText: "" });
  });
});

describe("Settings §50.1 opt-in feature preferences", () => {
  it("preserves absence in defaults and older settings files without filling false", () => {
    const defaults = defaultSettings();
    expect(defaults.lsp).toBeUndefined();
    expect(defaults.bots).toBeUndefined();
    expect(defaults.sessions.conversationQuote).toBeUndefined();
    expect(defaults.sessions.approvedRecall).toBeUndefined();
    expect(defaults.providers.multiAccountLogin).toBeUndefined();
    expect(defaults.providers.agyReadOnlySandbox).toBeUndefined();
    expect(defaults.providers.claudeForceLivePreflight).toBeUndefined();

    const legacy = Settings.parse({ appearance: { theme: "dark" } });
    expect(legacy.lsp).toBeUndefined();
    expect(legacy.bots).toBeUndefined();
    expect(legacy.sessions.conversationQuote).toBeUndefined();
    expect(legacy.providers.agyReadOnlySandbox).toBeUndefined();
  });

  it("round-trips explicit false, true, and nullable agyReadOnlySandbox", () => {
    const explicitFalse = Settings.parse({
      lsp: { enabled: false, bridgeEnabled: false, directDownload: false },
      sessions: { conversationQuote: false, approvedRecall: false },
      bots: { memoryRestoreReview: false },
      providers: {
        multiAccountLogin: false,
        agyReadOnlySandbox: false,
        claudeForceLivePreflight: false,
      },
    });
    expect(Settings.parse(JSON.parse(JSON.stringify(explicitFalse)))).toEqual(explicitFalse);
    expect(explicitFalse.lsp).toEqual({
      enabled: false,
      bridgeEnabled: false,
      directDownload: false,
    });
    expect(explicitFalse.sessions.conversationQuote).toBe(false);
    expect(explicitFalse.sessions.approvedRecall).toBe(false);
    expect(explicitFalse.bots).toEqual({ memoryRestoreReview: false });
    expect(explicitFalse.providers.multiAccountLogin).toBe(false);
    expect(explicitFalse.providers.agyReadOnlySandbox).toBe(false);
    expect(explicitFalse.providers.claudeForceLivePreflight).toBe(false);

    const nullableAgy = Settings.parse({
      providers: { agyReadOnlySandbox: null },
    });
    expect(nullableAgy.providers.agyReadOnlySandbox).toBeNull();
    expect(Settings.parse(JSON.parse(JSON.stringify(nullableAgy)))).toEqual(nullableAgy);

    const explicitTrue = Settings.parse({
      lsp: { enabled: true, bridgeEnabled: true, directDownload: true },
      sessions: { conversationQuote: true, approvedRecall: true },
      bots: { memoryRestoreReview: true },
      providers: {
        multiAccountLogin: true,
        agyReadOnlySandbox: true,
        claudeForceLivePreflight: true,
      },
    });
    expect(explicitTrue.lsp).toEqual({
      enabled: true,
      bridgeEnabled: true,
      directDownload: true,
    });
    expect(explicitTrue.bots).toEqual({ memoryRestoreReview: true });
    expect(explicitTrue.providers.claudeForceLivePreflight).toBe(true);
  });

  it("rejects non-boolean opt-in values and non-object parent bypasses", () => {
    for (const bad of ["true", 1, null, {}]) {
      expect(Settings.safeParse({ lsp: { enabled: bad } }).success).toBe(false);
      expect(Settings.safeParse({ lsp: { bridgeEnabled: bad } }).success).toBe(false);
      expect(Settings.safeParse({ lsp: { directDownload: bad } }).success).toBe(false);
      expect(Settings.safeParse({ sessions: { conversationQuote: bad } }).success).toBe(false);
      expect(Settings.safeParse({ sessions: { approvedRecall: bad } }).success).toBe(false);
      expect(Settings.safeParse({ bots: { memoryRestoreReview: bad } }).success).toBe(false);
      expect(Settings.safeParse({ providers: { multiAccountLogin: bad } }).success).toBe(false);
      expect(Settings.safeParse({ providers: { claudeForceLivePreflight: bad } }).success).toBe(
        false,
      );
    }

    for (const badAgy of ["true", 1, {}]) {
      expect(Settings.safeParse({ providers: { agyReadOnlySandbox: badAgy } }).success).toBe(false);
    }

    for (const badParent of [null, "off", 0, false, []]) {
      expect(Settings.safeParse({ lsp: badParent }).success).toBe(false);
      expect(Settings.safeParse({ bots: badParent }).success).toBe(false);
      expect(Settings.safeParse({ sessions: badParent }).success).toBe(false);
      expect(Settings.safeParse({ providers: badParent }).success).toBe(false);
    }
  });
});

describe("desktop settings", () => {
  it("defaults to close-to-tray and keep-awake, not launch at login", () => {
    expect(defaultSettings().desktop).toEqual({
      launchAtLogin: false,
      closeToTray: true,
      keepAwake: true,
      nativeBrowser: true,
    });
  });

  it("keeps older settings files valid and round-trips changes", () => {
    const parsed = Settings.parse({ desktop: { launchAtLogin: true } });
    expect(parsed.desktop).toEqual({
      launchAtLogin: true,
      closeToTray: true,
      keepAwake: true,
      nativeBrowser: true,
    });
    expect(Settings.parse({ desktop: { nativeBrowser: false } }).desktop.nativeBrowser).toBe(false);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);
  });
});
