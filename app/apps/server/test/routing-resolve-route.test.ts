import type { ProviderCapabilities, ProviderInfo } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import { computeApprovalPayloadSha256 } from "../src/bots/af-delegation/af-delegation";
import { createRealAfControlBridgeAdapter } from "../src/bots/p45-wiring/adapters";
import { resolveExecutionRoute } from "../src/services/routing/resolve-route";

function makeProvider(id: string, capOverrides: Partial<ProviderCapabilities> = {}): ProviderInfo {
  return {
    id,
    displayName: id,
    capabilities: {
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
      reasoningEffort: true,
      mcp: true,
      skills: false,
      readOnly: true,
      oneShot: true,
      ...capOverrides,
    },
    models: [{ id: `${id}-default`, label: `${id}-default`, efforts: [], isDefault: true }],
  };
}

describe("resolveExecutionRoute (4-tier lane-pinned resolver)", () => {
  const allProviders = [
    makeProvider("claude"),
    makeProvider("codex"),
    makeProvider("agy", { reasoningEffort: false }),
    makeProvider("opencode", { readOnly: false, mcp: false, oneShot: true }),
  ];

  it("enforces 4-tier precedence: call_override (user only) > unit_preset > project_default > global_default", () => {
    const baseSettings = {
      agent: { provider: "claude" as const, model: "claude-global", effort: "low" as const },
      projects: {
        "proj-1": {
          code_implement: {
            provider: "codex" as const,
            model: "codex-proj",
            effort: "medium" as const,
          },
        },
      },
    };

    const t1 = resolveExecutionRoute("code_implement", {
      provenance: "user",
      callOverride: { provider: "claude", model: "claude-override", effort: "high" },
      unitPreset: { provider: "codex", model: "codex-unit", effort: "low" },
      projectId: "proj-1",
      settings: baseSettings,
      providers: allProviders,
    });
    expect(t1).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "claude",
        model: "claude-override",
        effort: "high",
        tier: "call_override",
        usedFallback: false,
      },
    });

    const t2NonUser = resolveExecutionRoute("code_implement", {
      provenance: "automation",
      callOverride: { provider: "claude", model: "claude-override", effort: "high" },
      unitPreset: { provider: "codex", model: "codex-unit", effort: "low" },
      projectId: "proj-1",
      settings: baseSettings,
      providers: allProviders,
    });
    expect(t2NonUser).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "codex",
        model: "codex-unit",
        effort: "low",
        tier: "unit_preset",
        usedFallback: false,
      },
    });

    const t3ProjectMap = resolveExecutionRoute("code_implement", {
      provenance: "pm",
      callOverride: { provider: "claude", model: "ignored" },
      projectId: "proj-1",
      settings: baseSettings,
      providers: allProviders,
    });
    expect(t3ProjectMap).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "codex",
        model: "codex-proj",
        effort: "medium",
        tier: "project_default",
        usedFallback: false,
      },
    });

    const t3ProjectDefault = resolveExecutionRoute("code_implement", {
      provenance: "user",
      projectId: "proj-2",
      projectDefaultProvider: "codex",
      settings: baseSettings,
      providers: allProviders,
    });
    expect(t3ProjectDefault).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "codex",
        tier: "project_default",
        usedFallback: false,
      },
    });

    const t4Global = resolveExecutionRoute("code_implement", {
      provenance: "user",
      settings: baseSettings,
      providers: allProviders,
    });
    expect(t4Global).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "claude",
        model: "claude-global",
        effort: "low",
        tier: "global_default",
        usedFallback: false,
      },
    });
  });

  it("resolves auto global default using autoOrder filtered by lane and capabilities", () => {
    const res = resolveExecutionRoute("code_review", {
      settings: { reviewer: { provider: "auto", model: null, effort: null } },
      providers: [makeProvider("agy"), makeProvider("codex"), makeProvider("claude")],
    });
    expect(res).toEqual({
      ok: true,
      route: {
        slot: "code_review",
        lane: "af_scoped",
        provider: "claude",
        tier: "global_default",
        usedFallback: false,
      },
    });
  });

  it("fails closed on af_scoped lane mismatch without silent fallback", () => {
    const res = resolveExecutionRoute("code_implement", {
      provenance: "user",
      callOverride: {
        provider: "agy",
        model: "gemini-4",
        fallback: [{ provider: "claude", model: "claude-sonnet-4-5" }],
      },
      providers: allProviders,
    });
    expect(res.ok).toBe(false);
    if (!res.ok) {
      expect(res.code).toBe("lane_scope_required");
      expect(res.lane).toBe("af_scoped");
    }
  });

  it("gates session_unscoped role slots by mcp, readOnly, and optional host role afScope", () => {
    const noMcp = resolveExecutionRoute("pm", {
      provenance: "user",
      callOverride: {
        provider: "opencode",
        fallback: [{ provider: "claude", model: "claude-sonnet-4-5" }],
      },
      providers: allProviders,
    });
    expect(noMcp.ok).toBe(false);
    if (!noMcp.ok) {
      expect(noMcp.code).toBe("capability_unavailable");
    }

    const noReadOnly = resolveExecutionRoute("orchestrator", {
      provenance: "user",
      callOverride: { provider: "custom-rw" },
      providers: [makeProvider("custom-rw", { mcp: true, readOnly: false })],
    });
    expect(noReadOnly.ok).toBe(false);
    if (!noReadOnly.ok) {
      expect(noReadOnly.code).toBe("capability_unavailable");
    }

    const unscopedAllowedWithoutRoleScope = resolveExecutionRoute("pm", {
      provenance: "user",
      callOverride: { provider: "agy", model: "gemini-4", effort: "high" },
      hostHasRoleAfScope: false,
      providers: allProviders,
    });
    expect(unscopedAllowedWithoutRoleScope).toEqual({
      ok: true,
      route: {
        slot: "pm",
        lane: "session_unscoped",
        provider: "agy",
        model: "gemini-4",
        tier: "call_override",
        usedFallback: false,
      },
    });

    const unscopedBlockedWithRoleScope = resolveExecutionRoute("pm", {
      provenance: "user",
      callOverride: { provider: "agy", model: "gemini-4" },
      hostHasRoleAfScope: true,
      providers: allProviders,
    });
    expect(unscopedBlockedWithRoleScope.ok).toBe(false);
    if (!unscopedBlockedWithRoleScope.ok) {
      expect(unscopedBlockedWithRoleScope.code).toBe("lane_scope_required");
    }
  });

  it("gates bot_oneshot by oneShot and optional mcp for tools, and strips effort when reasoningEffort is false", () => {
    const noOneShot = resolveExecutionRoute("bot_turn", {
      provenance: "user",
      callOverride: { provider: "no-oneshot" },
      providers: [makeProvider("no-oneshot", { oneShot: false })],
    });
    expect(noOneShot.ok).toBe(false);
    if (!noOneShot.ok) expect(noOneShot.code).toBe("capability_unavailable");

    const needsToolsNoMcp = resolveExecutionRoute("bot_draft", {
      provenance: "user",
      callOverride: { provider: "no-mcp" },
      requiresTools: true,
      providers: [makeProvider("no-mcp", { oneShot: true, mcp: false })],
    });
    expect(needsToolsNoMcp.ok).toBe(false);
    if (!needsToolsNoMcp.ok) expect(needsToolsNoMcp.code).toBe("capability_unavailable");

    const strippedEffort = resolveExecutionRoute("bot_polish", {
      provenance: "user",
      callOverride: { provider: "agy", model: "gemini-4", effort: "xhigh", timeoutMs: 120_000 },
      providers: allProviders,
    });
    expect(strippedEffort).toEqual({
      ok: true,
      route: {
        slot: "bot_polish",
        lane: "bot_oneshot",
        provider: "agy",
        model: "gemini-4",
        tier: "call_override",
        usedFallback: false,
        timeoutMs: 120_000,
      },
    });
  });

  it("uses explicit fallback ONLY on pre-start availability errors (unavailable, disabled, usage_limit)", () => {
    const onDisabled = resolveExecutionRoute("code_implement", {
      provenance: "user",
      callOverride: {
        provider: "claude",
        model: "claude-opus-4",
        fallback: [{ provider: "codex", model: "gpt-5", effort: "high" }],
      },
      disabled: ["claude"],
      providers: allProviders,
    });
    expect(onDisabled).toEqual({
      ok: true,
      route: {
        slot: "code_implement",
        lane: "af_scoped",
        provider: "codex",
        model: "gpt-5",
        effort: "high",
        tier: "call_override",
        usedFallback: true,
      },
    });

    const onLimit = resolveExecutionRoute("pm", {
      settings: {
        pm: { provider: "claude", model: "claude-sonnet-4-5", effort: null },
        fallbacks: {
          pm: [{ provider: "codex", model: "gpt-5" }],
        },
      },
      limited: { claude: new Date(2_000_000).toISOString() },
      now: 1_000_000,
      providers: allProviders,
    });
    expect(onLimit).toEqual({
      ok: true,
      route: {
        slot: "pm",
        lane: "session_unscoped",
        provider: "codex",
        model: "gpt-5",
        tier: "global_default",
        usedFallback: true,
      },
    });

    const onUnavailable = resolveExecutionRoute("bot_turn", {
      unitPreset: {
        provider: "claude",
        model: "claude-sonnet-4-5",
        fallback: [{ provider: "agy", model: "gemini-4" }],
      },
      ready: ["agy"],
      providers: allProviders,
    });
    expect(onUnavailable).toEqual({
      ok: true,
      route: {
        slot: "bot_turn",
        lane: "bot_oneshot",
        provider: "agy",
        model: "gemini-4",
        tier: "unit_preset",
        usedFallback: true,
      },
    });
  });

  it("rejects out-of-range timeoutMs", () => {
    const tooLarge = resolveExecutionRoute("bot_turn", {
      provenance: "user",
      callOverride: { provider: "claude", timeoutMs: 300_001 },
      providers: allProviders,
    });
    expect(tooLarge.ok).toBe(false);
    if (!tooLarge.ok) expect(tooLarge.code).toBe("invalid_timeout");

    const zero = resolveExecutionRoute("bot_turn", {
      provenance: "user",
      callOverride: { provider: "claude", timeoutMs: 0 },
      providers: allProviders,
    });
    expect(zero.ok).toBe(false);
    if (!zero.ok) expect(zero.code).toBe("invalid_timeout");
  });

  it("wires resolveExecutionRoute into af_delegate without changing the 3-tuple approval SHA-256 hash", async () => {
    const invokedArgvs: string[][] = [];
    const { controlBridge } = createRealAfControlBridgeAdapter({
      invoker: async (call) => {
        invokedArgvs.push(call.argv);
        return { code: 0, stdout: JSON.stringify({ run: "af-run-1" }), stderr: "" };
      },
      resolveRepoPath: () => "/tmp/repo-1",
      resolveRouteContext: () => ({
        provenance: "bot",
        projectId: "repo-1",
        settings: {
          projects: {
            "repo-1": { code_implement: { provider: "codex" } },
          },
        },
        providers: allProviders,
      }),
    });

    const approvalHashBefore = computeApprovalPayloadSha256({
      repoId: "repo-1",
      task: "Fix auth",
      acceptance: "pnpm test passes",
    });

    const submitted = await controlBridge.submitRun({
      requestId: "req-1",
      stepId: "step_1",
      repoId: "repo-1",
      task: "Fix auth",
      acceptance: "pnpm test passes",
      taskSha256: approvalHashBefore,
    });
    expect(submitted.afRunId).toBe("af-run-1");
    expect(invokedArgvs[0]).toContain("--provider");
    expect(invokedArgvs[0]?.[invokedArgvs[0].indexOf("--provider") + 1]).toBe("codex");

    const approvalHashAfter = computeApprovalPayloadSha256({
      repoId: "repo-1",
      task: "Fix auth",
      acceptance: "pnpm test passes",
    });
    expect(approvalHashAfter).toBe(approvalHashBefore);

    const blockedInvocations: string[][] = [];
    const blocked = createRealAfControlBridgeAdapter({
      invoker: async (call) => {
        blockedInvocations.push(call.argv);
        return { code: 0, stdout: JSON.stringify({ run: "af-run-blocked" }), stderr: "" };
      },
      resolveRepoPath: () => "/tmp/repo-1",
      resolveRouteContext: () => ({
        provenance: "bot",
        projectId: "repo-1",
        settings: {
          projects: {
            "repo-1": { code_implement: { provider: "agy" } },
          },
        },
        providers: allProviders,
      }),
    });

    await expect(
      blocked.controlBridge.submitRun({
        requestId: "req-2",
        stepId: "step_2",
        repoId: "repo-1",
        task: "Fix auth",
        acceptance: "pnpm test passes",
        taskSha256: approvalHashBefore,
      }),
    ).rejects.toThrow(/lane_scope_required/);
    expect(blockedInvocations).toHaveLength(0);
  });
});
