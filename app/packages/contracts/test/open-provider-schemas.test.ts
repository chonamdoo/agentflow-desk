import { describe, expect, it } from "vitest";
import {
  AfPresetSummarySchema,
  AgentConfigProvider,
  FileReadQuery,
  FileRoot,
  HARNESS_PROGRESS_SCHEMA_VERSION,
  HarnessProgressListQuery,
  HarnessProviderKind,
  HarnessRunProgressSnapshot,
  HookSource,
  SkillEvaluationConfig,
  SkillEvaluationImport,
  SkillEvaluationState,
  Snapshot,
} from "../src";
import { defaultSettings } from "../src/settings";

const HASH = "a".repeat(64);
const NOW = "2026-12-28T00:00:00.000Z";

describe("open provider schemas accept unseen fourth providers", () => {
  it.each(["kimi", "custom-cli"])(
    "accepts %s in agent-config, hooks, file-root, harness-progress, presets, and executionMatrix",
    (provider) => {
      expect(AgentConfigProvider.parse(provider)).toBe(provider);
      expect(
        HookSource.parse({
          provider,
          scope: "user",
          projectId: null,
          file: `/home/user/.${provider}/settings.json`,
          exists: true,
          disableAllHooks: false,
        }).provider,
      ).toBe(provider);

      expect(FileRoot.parse("project")).toBe("project");
      expect(FileRoot.parse(provider)).toBe(provider);
      expect(FileReadQuery.parse({ root: provider, path: "config.toml" }).root).toBe(provider);

      expect(HarnessProviderKind.parse(provider)).toBe(provider);
      expect(HarnessProgressListQuery.parse({ provider }).provider).toBe(provider);
      expect(
        HarnessRunProgressSnapshot.parse({
          schema: HARNESS_PROGRESS_SCHEMA_VERSION,
          runId: "run-01",
          projectId: "proj-1",
          cardKey: "card:1",
          provider,
          adapter: "acp_v1_standard",
          providerVersion: null,
          providerSessionId: null,
          epoch: 1,
          connected: true,
          supportState: "not_yet_received",
          readOnly: true,
          managedRun: {
            runId: "run-01",
            projectId: "proj-1",
            cardKey: "card:1",
            cardState: "WORKING",
            desired: "live",
            runDoneVerified: false,
            capacityCounted: 1,
            attempt: null,
          },
          plan: {
            supportState: "not_yet_received",
            authoritativeEmpty: false,
            planId: null,
            turnId: null,
            replacementMode: "whole_list",
            completedCount: null,
            totalCount: null,
            phases: [],
            lastObservedAt: null,
          },
          children: {
            supportState: "not_yet_received",
            authoritativeEmpty: false,
            runningCount: null,
            unconfirmedCount: 0,
            previousConnectionCount: 0,
            entries: [],
            lastObservedAt: null,
          },
          compositeModel: null,
          lastObservedAt: null,
          droppedSensitiveFieldCount: 0,
        }).provider,
      ).toBe(provider);

      expect(AfPresetSummarySchema.parse({ name: "custom", provider }).provider).toBe(provider);

      const decision = {
        allowed: true,
        code: null,
        reason: null,
        effectiveAutonomy: "auto" as const,
      };
      const snapshot = Snapshot.parse({
        seq: 1,
        serverVersion: "0.1.0",
        generatedAt: NOW,
        settings: defaultSettings(),
        projects: [],
        sessions: [],
        inbox: [],
        automations: [],
        runner: {
          state: "connected",
          runnerId: "home",
          version: "0.1.0",
          providers: [],
          lastError: null,
        },
        executionMatrix: {
          [provider]: {
            session: decision,
            bot: decision,
            room: decision,
            automation: decision,
            workflow: decision,
            swarm: decision,
          },
        },
      });
      expect(snapshot.executionMatrix?.[provider]?.workflow).toEqual(decision);
    },
  );

  it("accepts four providers including kimi and custom-cli in skill evaluation config, state, and imports", () => {
    const providers = ["claude", "codex", "kimi", "custom-cli"];
    const config = SkillEvaluationConfig.parse({
      enabled: true,
      providers,
      onModel: true,
      onCli: true,
      onSkill: true,
      onFailure: true,
      idleMinutes: 10,
      monthlyLimit: 20,
    });
    expect(config.providers).toEqual(providers);

    const rows = providers.flatMap((provider, idx) =>
      [0, 1, 2, 3].map((n) => ({
        provider,
        model: `${provider}-model`,
        task: n < 2 ? ("simple" as const) : ("complex" as const),
        arm: n % 2 ? ("post" as const) : ("pre" as const),
        passed: true,
        tokens: 100,
        elapsedMs: 500,
        runId: `${provider}-${n}`,
        inputHash: (n < 2 ? "a" : "b").repeat(64),
        graderHash: "e".repeat(64),
        evidenceHash: (idx * 4 + n).toString(16).repeat(64),
        delivered: true,
        completed: true,
      })),
    );
    expect(rows).toHaveLength(16);
    expect(SkillEvaluationImport.parse({ planId: "plan-4", rows }).rows).toHaveLength(16);

    const state = SkillEvaluationState.parse({
      revision: 2,
      config,
      canRestore: false,
      used: 0,
      pending: false,
      disabled: false,
      planId: "plan-4",
      plan: {
        id: "plan-4",
        projectId: "p-1",
        providers,
        binding: HASH,
        skillHash: HASH,
        expiresAt: "2099-02-01T00:00:00Z",
      },
      history: [
        {
          at: NOW,
          reason: "manual",
          results: [
            {
              provider: "kimi",
              model: "kimi-k2",
              decision: "keep",
              reducedTasks: [],
              pairs: 0,
              rounds: 0,
              before: null,
              after: null,
            },
          ],
        },
      ],
    });
    expect(state.config.providers).toEqual(providers);
    expect(state.history[0]?.results[0]?.provider).toBe("kimi");
  });
});
