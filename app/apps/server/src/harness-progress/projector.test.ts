import { HarnessRunProgressSnapshot } from "@codeden/contracts";
import { describe, expect, it } from "vitest";
import type { ProjectionDb } from "../af/projection-db";
import { HarnessProgressProjector } from "./projector";

const TS_1 = "2026-11-25T04:00:00.000Z";
const TS_2 = "2026-11-25T04:01:00.000Z";
const TS_3 = "2026-11-25T04:02:00.000Z";

function makeAuthority(
  runId: string,
  overrides: Partial<{
    runDoneVerified: boolean;
    capacityCounted: number;
    cardState: string;
    desired: "live" | "done";
  }> = {},
) {
  return {
    runId,
    projectId: "proj-1",
    cardKey: `card:${runId}`,
    cardState: overrides.cardState ?? "WORKING",
    desired: overrides.desired ?? "live",
    runDoneVerified: overrides.runDoneVerified ?? false,
    capacityCounted: overrides.capacityCounted ?? 1,
    attempt: { task: "t1", n: 1 },
  };
}

describe("HarnessProgressProjector", () => {
  it("N1: never invents TODOs from assistant text and distinguishes unobserved from authoritative empty", () => {
    const projector = new HarnessProgressProjector();
    const initial = projector.registerRun({
      managedRun: makeAuthority("run-codex-n1"),
      provider: "codex",
      adapter: "codex_app_server",
      providerVersion: "0.171.0",
      providerSessionId: "thr-1",
    });

    expect(initial.plan.supportState).toBe("not_yet_received");
    expect(initial.plan.totalCount).toBeNull();
    expect(initial.plan.authoritativeEmpty).toBe(false);

    const afterAssistantText = projector.ingest({
      runId: "run-codex-n1",
      provider: "codex",
      adapter: "codex_app_server",
      epoch: 1,
      observedAt: TS_1,
      eventType: "assistant_message",
      payload: { text: "1. Build app\n2. Run tests" },
    });
    expect(afterAssistantText?.plan.supportState).toBe("not_yet_received");
    expect(afterAssistantText?.plan.totalCount).toBeNull();

    const afterAuthoritativeEmpty = projector.ingest({
      runId: "run-codex-n1",
      provider: "codex",
      adapter: "codex_app_server",
      epoch: 1,
      observedAt: TS_2,
      eventType: "turn/plan/updated",
      payload: { turnId: "turn-1", plan: [] },
    });
    expect(afterAuthoritativeEmpty?.plan.supportState).toBe("supported");
    expect(afterAuthoritativeEmpty?.plan.authoritativeEmpty).toBe(true);
    expect(afterAuthoritativeEmpty?.plan.totalCount).toBe(0);
  });

  it("Codex acceptance: replaces reordered turn plan without index IDs and separates started children from spawn requests", () => {
    const projector = new HarnessProgressProjector();
    projector.registerRun({
      managedRun: makeAuthority("run-codex-1"),
      provider: "codex",
      adapter: "codex_app_server",
      providerVersion: "0.171.0",
      providerSessionId: "thr-root",
    });

    projector.ingest({
      runId: "run-codex-1",
      provider: "codex",
      adapter: "codex_app_server",
      epoch: 1,
      observedAt: TS_1,
      eventType: "turn/plan/updated",
      payload: {
        turnId: "turn-1",
        plan: [
          { step: "Alpha", status: "in_progress" },
          { step: "Beta", status: "mystery_state" },
        ],
      },
    });

    const replaced = projector.ingest({
      runId: "run-codex-1",
      provider: "codex",
      adapter: "codex_app_server",
      epoch: 1,
      observedAt: TS_2,
      eventType: "turn/plan/updated",
      payload: {
        turnId: "turn-1",
        plan: [
          { step: "Beta", status: "completed" },
          { step: "Alpha", status: "completed" },
        ],
      },
    });

    expect(replaced?.plan.totalCount).toBe(2);
    expect(replaced?.plan.completedCount).toBe(2);
    expect(replaced?.plan.phases[0]?.items.map((i) => i.label)).toEqual(["Beta", "Alpha"]);
    expect(replaced?.plan.phases[0]?.items.every((i) => i.itemId === null)).toBe(true);
    expect(replaced?.managedRun.runDoneVerified).toBe(false);

    for (const id of ["c1", "c2", "c3"]) {
      projector.ingest({
        runId: "run-codex-1",
        provider: "codex",
        adapter: "codex_app_server",
        epoch: 1,
        observedAt: TS_2,
        eventType: "subAgentActivity.started",
        payload: { agentThreadId: id, title: "Worker", role: "coder" },
      });
    }

    const withSpawns = projector.ingest({
      runId: "run-codex-1",
      provider: "codex",
      adapter: "codex_app_server",
      epoch: 1,
      observedAt: TS_3,
      eventType: "collabAgentToolCall",
      payload: {
        receiverThreadIds: ["spawn-1", "spawn-2"],
        agentsStates: {
          "spawn-2": { status: "running", title: "Worker" },
        },
        prompt: "SECRET PROMPT MUST BE STRIPPED",
        reasoning: "INTERNAL REASONING",
      },
    });

    expect(withSpawns?.children.runningCount).toBe(3);
    expect(withSpawns?.children.unconfirmedCount).toBe(2);
    expect(withSpawns?.children.entries).toHaveLength(5);
    expect(withSpawns?.droppedSensitiveFieldCount).toBe(2);
    expect(JSON.stringify(withSpawns)).not.toContain("SECRET PROMPT");
    expect(JSON.stringify(withSpawns)).not.toContain("INTERNAL REASONING");
    expect(withSpawns?.managedRun.capacityCounted).toBe(1);
    expect(withSpawns?.managedRun.runDoneVerified).toBe(false);
  });

  it("N2, N3, N4 & Carbon: deduplicates, fences stale epochs, handles reconnect scoping, missing snapshot children, duplicate names, and terminal rollback", () => {
    const projector = new HarnessProgressProjector();
    projector.registerRun({
      managedRun: makeAuthority("run-omp-1"),
      provider: "omp",
      adapter: "omp_rpc",
      providerVersion: "19.1.0",
      providerSessionId: "omp-sess-1",
    });

    const offState = projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      observedAt: TS_1,
      eventType: "subscription_state",
      payload: { level: "off" },
    });
    expect(offState?.children.supportState).toBe("not_yet_received");
    expect(offState?.children.runningCount).toBeNull();

    projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      eventId: "ev-1",
      observedAt: TS_1,
      eventType: "subagent_lifecycle",
      payload: { id: "sub-alpha-001", name: "Same Title", status: "running" },
    });
    projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      eventId: "ev-1",
      observedAt: TS_1,
      eventType: "subagent_lifecycle",
      payload: { id: "sub-alpha-001", name: "Same Title", status: "running" },
    });
    projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      eventId: "ev-2",
      observedAt: TS_1,
      eventType: "subagent_lifecycle",
      payload: { id: "sub-alpha-002", name: "Same Title", status: "mystery_val" },
    });

    const beforeSnap = projector.getRun("run-omp-1");
    expect(beforeSnap?.children.entries).toHaveLength(2);
    expect(beforeSnap?.children.runningCount).toBe(1);
    expect(beforeSnap?.children.unconfirmedCount).toBe(1);

    const afterSnapMissing = projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      observedAt: TS_2,
      eventType: "get_subagents",
      payload: { subagents: [{ id: "sub-alpha-002", name: "Same Title", status: "completed" }] },
    });
    const missingChild = afterSnapMissing?.children.entries.find(
      (e) => e.childId === "sub-alpha-001",
    );
    expect(missingChild?.status).toBe("last_observed");

    const rollbackAttempt = projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      observedAt: TS_3,
      eventType: "subagent_lifecycle",
      payload: { id: "sub-alpha-002", status: "running" },
    });
    const rolledChild = rollbackAttempt?.children.entries.find(
      (e) => e.childId === "sub-alpha-002",
    );
    expect(rolledChild?.status).toBe("order_uncertain");

    const reconnected = projector.onReconnect("run-omp-1", 2, { observedAt: TS_3 });
    expect(reconnected?.supportState).toBe("syncing_last_observed");
    expect(reconnected?.children.runningCount).toBeNull();

    const staleDropped = projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 1,
      observedAt: TS_3,
      eventType: "subagent_lifecycle",
      payload: { id: "sub-stale", name: "Stale", status: "running" },
    });
    expect(staleDropped?.children.entries.some((e) => e.childId === "sub-stale")).toBe(false);

    const syncedSnap = projector.ingest({
      runId: "run-omp-1",
      provider: "omp",
      adapter: "omp_rpc",
      epoch: 2,
      observedAt: TS_3,
      eventType: "get_subagents",
      payload: { subagents: [{ id: "sub-alpha-001", name: "Same Title", status: "running" }] },
    });
    expect(syncedSnap?.supportState).toBe("supported");
    expect(syncedSnap?.children.entries.filter((e) => e.childId === "sub-alpha-001")).toHaveLength(
      1,
    );
    expect(syncedSnap?.children.runningCount).toBe(1);
  });

  it("handles Claude tool success gating, shell background task exclusion, and unsupported todo capability", () => {
    const projector = new HarnessProgressProjector();
    projector.registerRun({
      managedRun: makeAuthority("run-claude-1"),
      provider: "claude",
      adapter: "claude_agent_sdk",
      providerVersion: "2.1.330",
      providerSessionId: "cl-1",
    });

    projector.ingest({
      runId: "run-claude-1",
      provider: "claude",
      adapter: "claude_agent_sdk",
      epoch: 1,
      observedAt: TS_1,
      eventType: "TodoWrite",
      payload: {
        succeeded: false,
        todos: [{ id: "t1", content: "Ignored failed call", status: "in_progress" }],
      },
    });
    expect(projector.getRun("run-claude-1")?.plan.supportState).toBe("not_yet_received");

    projector.ingest({
      runId: "run-claude-1",
      provider: "claude",
      adapter: "claude_agent_sdk",
      epoch: 1,
      observedAt: TS_1,
      eventType: "background_task",
      payload: {
        task_id: "bg-shell-1",
        taskKind: "shell",
        isShellBackgroundTask: true,
        status: "running",
      },
    });
    expect(projector.getRun("run-claude-1")?.children.entries).toHaveLength(0);

    const withAgent = projector.ingest({
      runId: "run-claude-1",
      provider: "claude",
      adapter: "claude_agent_sdk",
      epoch: 1,
      observedAt: TS_2,
      eventType: "agent_subagent",
      payload: {
        parent_tool_use_id: "toolu_123",
        agent_id: "agent-sub-1",
        subagent_type: "explorer",
        description: "Inspect API with GITHUB_TOKEN=ghp_1234567890abcdefghij1234567890abcd",
        status: "running",
      },
    });
    expect(withAgent?.children.runningCount).toBe(1);
    expect(withAgent?.children.entries[0]?.displayName).not.toContain("ghp_123456");

    const unsupportedPlan = projector.ingest({
      runId: "run-claude-1",
      provider: "claude",
      adapter: "claude_agent_sdk",
      epoch: 1,
      observedAt: TS_3,
      eventType: "capabilities",
      payload: { todoToolAvailable: false },
    });
    expect(unsupportedPlan?.plan.supportState).toBe("unsupported");
  });

  it("handles ACP v1 standard patch/null semantics, idle->running, connection_scoped reconnect, and OpenCode child lineage", () => {
    const projector = new HarnessProgressProjector();
    projector.registerRun({
      managedRun: makeAuthority("run-acp-1"),
      provider: "acp",
      adapter: "acp_v1_standard",
      providerSessionId: "acp-s1",
    });

    projector.ingest({
      runId: "run-acp-1",
      provider: "acp",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_1,
      eventType: "plan_update",
      payload: {
        planId: "pA",
        title: "Plan A",
        entries: [{ id: "e1", content: "Do A", status: "in_progress" }],
      },
    });
    projector.ingest({
      runId: "run-acp-1",
      provider: "acp",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_1,
      eventType: "plan_update",
      payload: {
        planId: "pB",
        title: "Plan B",
        entries: [{ id: "e2", content: "Do B", status: "pending" }],
      },
    });
    const afterRemove = projector.ingest({
      runId: "run-acp-1",
      provider: "acp",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_2,
      eventType: "plan_removed",
      payload: { planId: "pA" },
    });
    expect(afterRemove?.plan.phases.map((p) => p.phaseId)).toEqual(["plan:pB"]);

    projector.ingest({
      runId: "run-acp-1",
      provider: "acp",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_1,
      eventType: "subagent_update",
      payload: {
        parentSessionId: "acp-s1",
        childSessionId: "child-conn-1",
        title: "Research",
        role: "analyst",
        status: "idle",
      },
    });

    const patched = projector.ingest({
      runId: "run-acp-1",
      provider: "acp",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_2,
      eventType: "subagent_update",
      payload: {
        childSessionId: "child-conn-1",
        role: null,
        status: "running",
      },
    });
    const entry = patched?.children.entries[0];
    expect(entry?.displayName).toBe("Research");
    expect(entry?.role).toBeNull();
    expect(entry?.status).toBe("running");

    const afterReconnect = projector.onReconnect("run-acp-1", 2, { observedAt: TS_3 });
    expect(afterReconnect?.children.previousConnectionCount).toBe(1);
    expect(afterReconnect?.children.entries[0]?.status).toBe("previous_connection");

    projector.registerRun({
      managedRun: makeAuthority("run-oc-1"),
      provider: "opencode",
      adapter: "acp_v1_opencode",
      providerSessionId: "oc-root",
    });
    projector.ingest({
      runId: "run-oc-1",
      provider: "opencode",
      adapter: "acp_v1_opencode",
      epoch: 1,
      observedAt: TS_1,
      eventType: "session/update",
      payload: {
        status: "running",
        _meta: {
          "opencode/child-session": {
            id: "oc-child-1",
            parentID: "oc-root",
            depth: 1,
            title: "OpenCode helper",
          },
        },
      },
    });
    const afterPromptEnd = projector.ingest({
      runId: "run-oc-1",
      provider: "opencode",
      adapter: "acp_v1_opencode",
      epoch: 1,
      observedAt: TS_2,
      eventType: "parent_prompt_ended",
      payload: {},
    });
    expect(afterPromptEnd?.children.entries[0]?.status).toBe("last_observed");
    expect(afterPromptEnd?.children.runningCount).toBe(0);
  });

  it("N8 & N9: maps agy via acp_v1_standard, preserves external_only_policy for external_only adapters, unsupported for Pi, and unverified_no_mapping for unknown ACP agents", () => {
    const projector = new HarnessProgressProjector();
    const agySnap = projector.registerRun({
      managedRun: makeAuthority("run-agy-acp-1"),
      provider: "agy",
      adapter: "acp_v1_standard",
      requestedModel: "gemini-pro-orchestrator",
    });
    expect(agySnap.supportState).toBe("not_yet_received");
    expect(agySnap.compositeModel?.requestedModel).toBe("gemini-pro-orchestrator");
    expect(agySnap.compositeModel?.isCompositeOrchestrator).toBe(true);
    expect(agySnap.compositeModel?.independentReviewSlotsSatisfied).toBe(0);
    expect(agySnap.compositeModel?.effortEditable).toBe(false);

    const agyWithPlan = projector.ingest({
      runId: "run-agy-acp-1",
      provider: "agy",
      adapter: "acp_v1_standard",
      epoch: 1,
      observedAt: TS_1,
      eventType: "plan",
      payload: {
        entries: [{ content: "Inspect repository", status: "in_progress" }],
      },
    });
    expect(agyWithPlan?.supportState).toBe("supported");
    expect(agyWithPlan?.plan.totalCount).toBe(1);

    const extSnap = projector.registerRun({
      managedRun: makeAuthority("run-ext-1"),
      provider: "acp",
      adapter: "external_only",
    });
    expect(extSnap.supportState).toBe("external_only_policy");
    expect(extSnap.children.runningCount).toBeNull();

    const extAfterAttempt = projector.ingest({
      runId: "run-ext-1",
      provider: "acp",
      adapter: "external_only",
      epoch: 1,
      observedAt: TS_1,
      eventType: "step_update",
      payload: { log_uri: "/tmp/secret.log", workspace_uris: ["/home/user"] },
    });
    expect(extAfterAttempt?.supportState).toBe("external_only_policy");
    expect(extAfterAttempt?.children.runningCount).toBeNull();
    expect(extAfterAttempt?.droppedSensitiveFieldCount).toBe(2);

    const piSnap = projector.registerRun({
      managedRun: makeAuthority("run-pi-1"),
      provider: "pi",
      adapter: "pi_rpc",
    });
    expect(piSnap.supportState).toBe("unsupported");

    const unverifiedAcp = projector.registerRun({
      managedRun: makeAuthority("run-acp-unknown"),
      provider: "acp",
      adapter: "acp_v1_standard",
      unverifiedMapping: true,
    });
    expect(unverifiedAcp.supportState).toBe("unverified_no_mapping");
  });

  it("syncFromProjectionDb marks unknown or missing providers as unverified_no_mapping instead of defaulting to codex while preserving agy", () => {
    const projector = new HarnessProgressProjector();
    const baseRow = {
      desired: "live" as const,
      intent_pending: false,
      request_id: "req-1",
      attempt: { task: "t1", n: 1 },
      waiting_on: "none",
      scope: { frozen: false, leaves: [] },
      cleanup: { pending: [], recovery: [] },
      lock: { held: false },
      card_state: "WORKING",
    };

    const fakeDb = {
      isInitialized: () => true,
      getProjects: () => [{ id: "proj-sync", path: "/repo" }],
      getBoardMeta: () => ({ capacity: { counted: 4, max_live_runs: 4 } }),
      getCards: () => [
        { run: "run-known-claude", provider: "claude" },
        { run: "run-known-agy", provider: "agy" },
        { run: "run-unknown-provider", provider: "mystery-agent" },
        { run: "run-missing-provider", provider: null },
      ],
      getRuns: () => [
        {
          run: "run-known-claude",
          row: { ...baseRow, run: "run-known-claude", origin: "card:c-claude" },
        },
        {
          run: "run-known-agy",
          row: { ...baseRow, run: "run-known-agy", origin: "card:c-agy" },
        },
        {
          run: "run-unknown-provider",
          row: { ...baseRow, run: "run-unknown-provider", origin: "card:c-unknown" },
        },
        {
          run: "run-missing-provider",
          row: { ...baseRow, run: "run-missing-provider", origin: "card:c-missing" },
        },
      ],
    } as unknown as ProjectionDb;

    projector.syncFromProjectionDb(fakeDb);

    const claudeSnap = projector.getRun("run-known-claude");
    expect(claudeSnap?.provider).toBe("claude");
    expect(claudeSnap?.adapter).toBe("claude_agent_sdk");
    expect(claudeSnap?.supportState).toBe("not_yet_received");

    const agySnap = projector.getRun("run-known-agy");
    expect(agySnap?.provider).toBe("agy");
    expect(agySnap?.adapter).toBe("acp_v1_standard");
    expect(agySnap?.supportState).toBe("not_yet_received");

    for (const runId of ["run-unknown-provider", "run-missing-provider"] as const) {
      const snap = projector.getRun(runId);
      expect(snap).not.toBeNull();
      expect(snap?.provider).not.toBe("codex");
      expect(snap?.adapter).not.toBe("codex_app_server");
      expect(snap?.supportState).toBe("unverified_no_mapping");
      expect(snap?.plan.supportState).toBe("unverified_no_mapping");
      expect(snap?.children.supportState).toBe("unverified_no_mapping");
      expect(() => HarnessRunProgressSnapshot.parse(snap)).not.toThrow();
    }
  });
});
