import { describe, expect, it } from "vitest";
import {
  BotOneShotTimeoutMs,
  DEFAULT_BOT_ONESHOT_TIMEOUT_MS,
  defaultSettings,
  LANE_FOR_SLOT,
  MAX_BOT_ONESHOT_TIMEOUT_MS,
  ModelRef,
  ResolvedRoute,
  RouteLane,
  RouteSlot,
  RouteSpec,
  Settings,
} from "../src";

describe("routing contracts", () => {
  it("pins every RouteSlot to its immutable RouteLane", () => {
    expect(Object.isFrozen(LANE_FOR_SLOT)).toBe(true);
    expect(LANE_FOR_SLOT).toEqual({
      orchestrator: "session_unscoped",
      pm: "session_unscoped",
      code_implement: "af_scoped",
      code_review: "af_scoped",
      code_propose: "session_unscoped",
      bot_turn: "bot_oneshot",
      bot_draft: "bot_oneshot",
      bot_polish: "bot_oneshot",
    });
    for (const slot of RouteSlot.options) {
      expect(RouteLane.safeParse(LANE_FOR_SLOT[slot]).success).toBe(true);
    }
  });

  it("validates RouteSpec fallback cap (max 2) and timeoutMs bounds (<= 300_000)", () => {
    expect(DEFAULT_BOT_ONESHOT_TIMEOUT_MS).toBe(60_000);
    expect(MAX_BOT_ONESHOT_TIMEOUT_MS).toBe(300_000);
    expect(BotOneShotTimeoutMs.safeParse(1).success).toBe(true);
    expect(BotOneShotTimeoutMs.safeParse(300_000).success).toBe(true);
    expect(BotOneShotTimeoutMs.safeParse(0).success).toBe(false);
    expect(BotOneShotTimeoutMs.safeParse(-1).success).toBe(false);
    expect(BotOneShotTimeoutMs.safeParse(300_001).success).toBe(false);

    const valid = RouteSpec.parse({
      provider: "claude",
      model: "claude-sonnet-4-5",
      effort: "high",
      fallback: [
        { provider: "codex", model: "gpt-5" },
        { provider: "agy", model: "gemini-4", effort: "medium" },
      ],
      timeoutMs: 180_000,
    });
    expect(valid.fallback).toHaveLength(2);
    expect(valid.timeoutMs).toBe(180_000);

    expect(
      RouteSpec.safeParse({
        provider: "claude",
        fallback: [
          { provider: "codex", model: "m1" },
          { provider: "agy", model: "m2" },
          { provider: "opencode", model: "m3" },
          { provider: "cursor", model: "m4" },
          { provider: "grok", model: "m5" },
          { provider: "claude", model: "m6" },
        ],
      }).success,
    ).toBe(true);

    expect(
      RouteSpec.safeParse({
        provider: "claude",
        fallback: [
          { provider: "codex", model: "m1" },
          { provider: "agy", model: "m2" },
          { provider: "opencode", model: "m3" },
          { provider: "cursor", model: "m4" },
          { provider: "grok", model: "m5" },
          { provider: "claude", model: "m6" },
          { provider: "codex", model: "m7" },
        ],
      }).success,
    ).toBe(false);

    expect(RouteSpec.safeParse({ provider: "claude", timeoutMs: 300_001 }).success).toBe(false);
    expect(RouteSpec.safeParse({ provider: "claude", timeoutMs: 0 }).success).toBe(false);
  });

  it("validates ModelRef and ResolvedRoute", () => {
    expect(ModelRef.parse({ provider: "codex", model: "gpt-5" })).toEqual({
      provider: "codex",
      model: "gpt-5",
    });
    const resolved = ResolvedRoute.parse({
      slot: "code_implement",
      lane: "af_scoped",
      provider: "claude",
      model: "claude-sonnet-4-5",
      effort: "high",
      tier: "project_default",
      usedFallback: false,
      timeoutMs: 120_000,
    });
    expect(resolved.slot).toBe("code_implement");
    expect(resolved.lane).toBe("af_scoped");
  });
});

describe("Settings.providers routing extensions", () => {
  it("preserves defaults so older settings files keep parsing cleanly", () => {
    const defaults = defaultSettings();
    expect(defaults.providers.reviewer).toEqual({ provider: "auto", model: null, effort: null });
    expect(defaults.providers.proposer).toEqual({ provider: "auto", model: null, effort: null });
    expect(defaults.providers.fallbacks).toEqual({});
    expect(defaults.providers.projects).toEqual({});

    const older = Settings.parse({
      providers: {
        pm: { provider: "codex", model: "gpt-5" },
      },
    });
    expect(older.providers.pm).toEqual({ provider: "codex", model: "gpt-5", effort: null });
    expect(older.providers.reviewer).toEqual({ provider: "auto", model: null, effort: null });
    expect(older.providers.proposer).toEqual({ provider: "auto", model: null, effort: null });
    expect(older.providers.fallbacks).toEqual({});
    expect(older.providers.projects).toEqual({});
  });

  it("round-trips reviewer, proposer, fallbacks, and per-project partial slot overrides", () => {
    const configured = Settings.parse({
      providers: {
        reviewer: { provider: "codex", model: "gpt-5", effort: "high" },
        proposer: { provider: "agy", model: "gemini-4" },
        fallbacks: {
          pm: [{ provider: "codex", model: "gpt-5" }],
          code_implement: [{ provider: "claude", model: "claude-sonnet-4-5" }],
        },
        projects: {
          "proj-1": {
            code_implement: { provider: "claude", model: "claude-opus-4", effort: "high" },
            bot_turn: { provider: "agy", timeoutMs: 120_000 },
          },
        },
      },
    });
    expect(Settings.parse(JSON.parse(JSON.stringify(configured)))).toEqual(configured);
    expect(configured.providers.projects["proj-1"]?.bot_turn?.timeoutMs).toBe(120_000);
  });
});
