import { describe, expect, it } from "vitest";
import {
  AfWorkflowModelDefault,
  CustomModel,
  defaultSettings,
  ModelRef,
  normalizeWorkflowDefaultKey,
  Settings,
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
  });
});

describe("Settings.af.attach", () => {
  it("provides attach backoff defaults so older settings files still parse", () => {
    expect(defaultSettings().af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 3,
      backoffMs: 300_000,
    });
    expect(Settings.parse({ worktrees: { cleanup: false } }).af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 3,
      backoffMs: 300_000,
    });
    expect(Settings.parse({ af: { attach: { maxFastExits: 5 } } }).af.attach).toEqual({
      fastExitThresholdMs: 10_000,
      maxFastExits: 5,
      backoffMs: 300_000,
    });
  });

  it("round-trips custom and zero values and rejects negative or non-integer values", () => {
    const custom = { fastExitThresholdMs: 2_500, maxFastExits: 2, backoffMs: 60_000 };
    const parsed = Settings.parse({ af: { attach: custom } });
    expect(parsed.af.attach).toEqual(custom);
    expect(Settings.parse(JSON.parse(JSON.stringify(parsed)))).toEqual(parsed);

    const disabled = Settings.parse({
      af: { attach: { fastExitThresholdMs: 0, maxFastExits: 0, backoffMs: 0 } },
    });
    expect(disabled.af.attach).toEqual({
      fastExitThresholdMs: 0,
      maxFastExits: 0,
      backoffMs: 0,
    });

    expect(Settings.safeParse({ af: { attach: { fastExitThresholdMs: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { maxFastExits: -1 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { backoffMs: -100 } } }).success).toBe(false);
    expect(Settings.safeParse({ af: { attach: { maxFastExits: 1.5 } } }).success).toBe(false);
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
        },
      },
    });
    expect(full.af.workflowDefaults).toEqual({
      "core-stage1": { provider: "claude", model: "opus", effort: "high" },
      "fast-flow": { provider: "codex", model: null, effort: null },
      bugfix: { provider: "codex", model: null, effort: null },
    });
    expect(Settings.parse(JSON.parse(JSON.stringify(full)))).toEqual(full);

    expect(AfWorkflowModelDefault.safeParse({ model: "   " }).success).toBe(false);
    expect(AfWorkflowModelDefault.safeParse({ provider: "other" }).success).toBe(false);
  });
});
