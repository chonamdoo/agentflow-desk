import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfBoardRunReview,
  type AfCompositionListResponse,
  type AfWorkflowModelDefault,
  type AutomationGuards,
  type CapabilityId,
  type CapabilityState,
  type ProviderInfo,
  type Snapshot,
} from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfReviewPanel, AfRunReviewersView } from "@/components/af/af-review-panel";
import { AfStartDialog } from "@/components/af/af-start-dialog";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { GuardsEditor } from "@/components/automations/guards-editor";
import { RoutineEditor } from "@/components/bots/routine-editor";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { GeneralSettings, UtilitySettings } from "@/components/settings/sections-core";
import { CommandPalette } from "@/components/shell/command-palette";
import { ClientProvider } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey, useOptionalSnapshotData, useSnapshot } from "@/lib/queries";
import { SettingsPage } from "@/routes/settings";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const PR9_CAPABILITY_IDS: readonly CapabilityId[] = [
  "bots.workflow_handoff_steps",
  "bots.workflow_triggers_skills",
  "bots.routine_run_once_on_wake",
  "automations.extended_guards",
  "af.stage_models",
  "af.parallel_review",
  "af.effort_max",
  "af.unverified_start_models",
  "sessions.pr_feedback",
  "settings.utility_model",
  "channels.webhook_bot_wake",
];

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function makeClientWithPr9Capabilities(
  enabled: boolean,
  extra?: {
    overrides?: Partial<Record<CapabilityId, CapabilityState>>;
    withMaxEffortProvider?: boolean;
    providers?: (baseCapabilities: ProviderInfo["capabilities"]) => ProviderInfo[];
    workflowDefaults?: Record<string, AfWorkflowModelDefault>;
    utilityProvider?: string;
  },
) {
  const client = createMockClient();
  const origSnapshot = client.getSnapshot.bind(client);
  let resolvedCount = 0;
  let awaitedCount = 0;
  const getSnapshotSpy = vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snap = await origSnapshot();
    const items: Record<string, CapabilityState> = {
      ...(snap.capabilities?.items ?? {}),
    };
    for (const id of PR9_CAPABILITY_IDS) {
      items[id] = enabled ? { state: "available" } : { state: "unavailable", reason: "disabled" };
    }
    if (extra?.overrides) {
      for (const [id, state] of Object.entries(extra.overrides)) {
        if (state) items[id] = state;
      }
    }
    const firstProvider = snap.runner.providers[0];
    const providers: ProviderInfo[] =
      extra?.providers && firstProvider
        ? extra.providers(firstProvider.capabilities)
        : extra?.withMaxEffortProvider && firstProvider
          ? [
              {
                ...firstProvider,
                id: "claude",
                displayName: "Claude",
                models: [
                  {
                    id: "opus",
                    label: "Opus",
                    defaultEffort: "max",
                    efforts: ["low", "medium", "high", "max"],
                  },
                  {
                    id: "haiku",
                    label: "Haiku",
                    efforts: ["low", "medium", "high"],
                  },
                ],
              },
              {
                ...firstProvider,
                id: "codex",
                displayName: "Codex",
                models: [
                  {
                    id: "gpt-6.1-sol",
                    label: "gpt-6.1-sol",
                    efforts: ["low", "medium", "high", "max"],
                  },
                ],
              },
            ]
          : snap.runner.providers;
    resolvedCount += 1;
    const descriptorEntries = providers.map((entry) => ({
      id: entry.id,
      displayName: entry.displayName,
      enabled: true,
      ...(entry.id === "codex"
        ? { usageMode: "cumulative_thread" }
        : { usageMode: "per_turn_delta" }),
      capabilities: {
        afCodingDelegation: entry.id !== "agy",
        reasoningEffort: entry.capabilities.reasoningEffort,
      },
    }));
    return {
      ...snap,
      capabilities: { schema: 1, items },
      providers: descriptorEntries,
      runner: { ...snap.runner, providers },
      settings: {
        ...snap.settings,
        af: {
          ...snap.settings.af,
          ...(extra?.workflowDefaults ? { workflowDefaults: extra.workflowDefaults } : {}),
        },
        utilityModel: {
          ...snap.settings.utilityModel,
          ...(extra?.utilityProvider ? { provider: extra.utilityProvider } : {}),
        },
      },
    };
  });
  return {
    client,
    getSnapshotSpy,
    waitLoaded: async () => {
      const target = awaitedCount + 1;
      await waitFor(() => {
        expect(resolvedCount).toBeGreaterThanOrEqual(target);
      });
      awaitedCount = resolvedCount;
    },
  };
}

function makeCompositionListResponse(): AfCompositionListResponse {
  return {
    project: "proj-1",
    kit: {
      version: "2.0.0-alpha.2",
      capabilities: ["afdesk/5", "afdesk/6"],
      supportsCustomWorkflows: true,
      differsFromMachine: false,
    },
    hasLiveRuns: false,
    activeRunCount: 0,
    builtins: AF_BUILTIN_COMPOSITION_SEEDS.map((seed) => ({
      id: seed.id,
      selector: seed.id,
      source: "builtin" as const,
      readOnly: true,
      cloneable: seed.cloneable,
      label: seed.label,
      summary: seed.summary,
      disposition: seed.disposition,
      relPath: null,
      yaml: seed.yaml,
      sha256: "a".repeat(64),
      valid: true,
      errors: [],
      nodes: [...seed.nodes],
      edges: [...seed.edges],
      nodesSummary: seed.nodes.map((n) => ({
        name: n.name,
        kind: n.kind,
        collector: n.collector,
      })),
      hasActiveRun: false,
    })),
    customs: [],
  };
}

function makeBoardReview(): AfBoardRunReview {
  return {
    floor: "single",
    required: 1,
    max_parallel: 2,
    independence: "single",
    slots: [
      {
        reviewer: "claude",
        model_requested: "claude-sonnet-4-6",
        model_observed: "claude-sonnet-4-6",
        effort: "high",
        verdict: "approve",
        seq: 1,
      },
    ],
  };
}

afterEach(() => {
  useUiStore.getState().setPaletteOpen(false);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function GuardedSnapshotHarness() {
  const { data } = useSnapshot();
  const caps = useOptionalSnapshotData((s) => s.capabilities, undefined);
  return (
    <div data-testid="guarded-seq">
      {data?.seq}:{caps ? "caps" : "none"}
    </div>
  );
}

describe("ADR-0035 PR9 capability-gated web surface hiding", () => {
  it("preserves mergeGuardedSnapshot seq protection when useOptionalSnapshotData shares snapshotKey", async () => {
    const client = createMockClient();
    const baseSnap = await client.getSnapshot();
    const freshSnap = { ...baseSnap, seq: 7 };
    const staleSnap = { ...baseSnap, seq: 6 };
    vi.spyOn(client, "getSnapshot").mockResolvedValue(staleSnap);

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, freshSnap);

    render(
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>
          <GuardedSnapshotHarness />
        </ClientProvider>
      </QueryClientProvider>,
    );

    await queryClient.invalidateQueries({ queryKey: snapshotKey });
    await waitFor(() => {
      const cached = queryClient.getQueryData<{ seq: number }>(snapshotKey);
      expect(cached?.seq).toBe(7);
      expect(screen.getByTestId("guarded-seq").textContent).toContain("7:");
    });
  });

  it("hides workflow handoff steps, trigger/skills sections, and list trigger label when disabled and restores them when enabled", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        jsonResponse({
          workflows: [
            {
              workflowId: "wf-1",
              botId: "bot-1",
              name: "배포 점검",
              description: "",
              enabled: true,
              version: 1,
              trigger: { type: "watch", paths: ["src/**"] },
              skillIds: ["skill-1"],
              definition: { steps: [{ name: "step1", kind: "check" }] },
              createdAt: "2026-12-10T00:00:00Z",
              updatedAt: "2026-12-10T00:00:00Z",
            },
          ],
        }),
      ),
    );

    const disabled = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <WorkflowBuilder
        botId="bot-1"
        bootHold={false}
        estopActive={false}
        availableSkills={[{ skillId: "skill-1", name: "Skill 1" }]}
      />,
      disabled.client,
    );
    await disabled.waitLoaded();
    const cardDisabled = await screen.findByTestId("workflow-card-wf-1");
    expect(cardDisabled.textContent).not.toContain("watch");
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("workflow-add-step-kind");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).toContain("ai");
      expect(values).toContain("review");
      expect(values).not.toContain("delegate_af");
      expect(values).toContain("check");
      expect(values).toContain("ask_owner");
      expect(values).toContain("file");
    });
    expect(screen.queryByTestId("workflow-trigger-section")).toBeNull();
    expect(screen.queryByTestId("workflow-skills-section")).toBeNull();
    unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <WorkflowBuilder
        botId="bot-1"
        bootHold={false}
        estopActive={false}
        availableSkills={[{ skillId: "skill-1", name: "Skill 1" }]}
      />,
      enabled.client,
    );
    await enabled.waitLoaded();
    const cardEnabled = await screen.findByTestId("workflow-card-wf-1");
    expect(cardEnabled.textContent).toContain("watch");
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("workflow-add-step-kind");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).toContain("ai");
      expect(values).toContain("review");
      expect(values).toContain("delegate_af");
    });
    expect(screen.getByTestId("workflow-trigger-section")).toBeTruthy();
    expect(screen.getByTestId("workflow-skills-section")).toBeTruthy();
  });

  it("hides run_once_on_wake for new routines with skip default and preserves existing saved run_once_on_wake across edit toggles", async () => {
    const existingRoutine = {
      routineId: "rt-existing",
      name: "기존 루틴",
      triggerKind: "schedule",
      paused: false,
      promptMd: "점검",
      scheduleMode: "interval" as const,
      timezone: "Asia/Seoul",
      intervalMinutes: 60,
      missedPolicy: "run_once_on_wake" as const,
    };

    const disabled = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[existingRoutine]}
        bootHold={false}
        estopActive={false}
      />,
      disabled.client,
    );
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    await disabled.waitLoaded();
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("routine-missed-policy-select");
      expect(select.value).toBe("skip");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).not.toContain("run_once_on_wake");
      expect(values).toContain("skip");
    });

    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-existing"));
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("routine-missed-policy-select");
      expect(select.value).toBe("run_once_on_wake");
    });
    fireEvent.change(screen.getByTestId("routine-missed-policy-select"), {
      target: { value: "skip" },
    });
    const afterToggle = screen.getByTestId<HTMLSelectElement>("routine-missed-policy-select");
    expect(Array.from(afterToggle.options).map((o) => o.value)).toContain("run_once_on_wake");
    unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[existingRoutine]}
        bootHold={false}
        estopActive={false}
      />,
      enabled.client,
    );
    fireEvent.click(screen.getByTestId("routine-create-btn"));
    await enabled.waitLoaded();
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("routine-missed-policy-select");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).toContain("run_once_on_wake");
    });
  });

  it("keeps skip and never fills run_once_on_wake when editing an existing routine with missing missedPolicy while disabled", async () => {
    const legacyRoutineWithoutMissedPolicy = {
      routineId: "rt-missing-policy",
      name: "누락 정책 없는 기존 루틴",
      triggerKind: "schedule",
      paused: false,
      promptMd: "점검",
      scheduleMode: "interval" as const,
      timezone: "Asia/Seoul",
      intervalMinutes: 30,
    };

    const disabled = makeClientWithPr9Capabilities(false);
    renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[legacyRoutineWithoutMissedPolicy]}
        bootHold={false}
        estopActive={false}
      />,
      disabled.client,
    );
    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-missing-policy"));
    await disabled.waitLoaded();
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("routine-missed-policy-select");
      expect(select.value).toBe("skip");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).not.toContain("run_once_on_wake");
      expect(values).toContain("skip");
    });
  });

  it("hides extended automation guards while preserving overlapPolicy and restores them when enabled", async () => {
    const guards: AutomationGuards = {
      overlapPolicy: "skip-if-running",
      maxConcurrent: 1,
      maxPerDay: null,
      quietHours: null,
      catchUpMissed: false,
    };

    const disabled = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <GuardsEditor guards={guards} onChange={() => {}} projectTimezone="Asia/Seoul" />,
      disabled.client,
    );
    await disabled.waitLoaded();
    expect(screen.queryByTestId("automation-extended-guards")).toBeNull();
    unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <GuardsEditor guards={guards} onChange={() => {}} projectTimezone="Asia/Seoul" />,
      enabled.client,
    );
    await enabled.waitLoaded();
    expect(await screen.findByTestId("automation-extended-guards")).toBeTruthy();
  });

  it("hides webhook ingress card with single-column grid while keeping inbound email card visible", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (rawUrl: string | URL | Request) => {
        const url =
          typeof rawUrl === "string" ? rawUrl : rawUrl instanceof URL ? rawUrl.href : rawUrl.url;
        if (url.endsWith("/api/channels/ingress")) {
          return jsonResponse({
            webhookIngress: {
              configured: true,
              endpointBasePath: "/api/webhooks",
              supportedProviders: ["github"],
              configuredProviders: ["github"],
              signatureHeader: "x-webhook-signature",
              signatureAlgorithm: "HMAC-SHA256",
              maxBodyBytes: 262_144,
              maxReplaySkewSeconds: 300,
              allowedActions: ["inbox_proposal"],
            },
            inboundEmail: {
              mode: "read_only_trigger",
              previewPath: "/api/channels/inbound/email/preview",
              taint: 1,
              authorityCeiling: 1,
              maxAutonomyMode: "read_and_draft",
              approvalAllowed: false,
              outboundSendAllowed: false,
              maxBodyBytes: 131_072,
              allowedActions: ["read_local"],
              rejectedCommandClasses: ["approve"],
            },
          });
        }
        return jsonResponse({ servers: [] });
      }),
    );

    const disabled = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(<ConnectorCatalog />, disabled.client);
    await disabled.waitLoaded();
    const emailCard = await screen.findByTestId("catalog-inbound-email-card");
    expect(emailCard).toBeTruthy();
    expect(emailCard.parentElement?.className).not.toContain("lg:grid-cols-2");
    expect(screen.queryByTestId("catalog-webhook-ingress-card")).toBeNull();
    unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(<ConnectorCatalog />, enabled.client);
    await enabled.waitLoaded();
    const webhookCard = await screen.findByTestId("catalog-webhook-ingress-card");
    expect(webhookCard).toBeTruthy();
    expect(webhookCard.parentElement?.className).toContain("lg:grid-cols-2");
  });

  it("hides parallel review panel and run reviewers without querying review status when disabled", async () => {
    const disabled = makeClientWithPr9Capabilities(false);
    const getReviewSpy = vi.spyOn(disabled.client, "getAfReviewStatus");

    const { unmount } = renderWithClient(
      <>
        <AfReviewPanel projectId="proj-1" />
        <AfRunReviewersView review={makeBoardReview()} />
      </>,
      disabled.client,
    );
    await disabled.waitLoaded();
    expect(screen.queryByTestId("af-review-panel")).toBeNull();
    expect(screen.queryByTestId("af-run-reviewers")).toBeNull();
    expect(getReviewSpy).not.toHaveBeenCalled();
    unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(<AfRunReviewersView review={makeBoardReview()} />, enabled.client);
    await enabled.waitLoaded();
    expect(await screen.findByTestId("af-run-reviewers")).toBeTruthy();
  });

  it("hides stage model defaults/badges, review preflight, and max effort in AfStartDialog when disabled while claude models follow the live list", async () => {
    const disabled = makeClientWithPr9Capabilities(false, {
      withMaxEffortProvider: true,
      workflowDefaults: {
        "core-stage1": { provider: "claude", model: "opus", effort: "high" },
      },
    });
    vi.spyOn(disabled.client, "listAfCompositions").mockResolvedValue(
      makeCompositionListResponse(),
    );
    const reviewSpy = vi.spyOn(disabled.client, "getAfReviewStatus");

    const { unmount } = renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={async () => true}
      />,
      disabled.client,
    );
    await disabled.waitLoaded();
    const modelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    expect(modelSelect.value).toBe("");
    const modelValues = Array.from(modelSelect.options).map((o) => o.value);
    expect(modelValues).toEqual(["", "opus", "haiku"]);
    expect(screen.queryByTestId("af-start-flow-badge-core-stage1")).toBeNull();
    expect(screen.queryByTestId("af-start-model-source-badge")).toBeNull();
    expect(screen.queryByTestId("af-review-preflight-banner")).toBeNull();
    expect(reviewSpy).not.toHaveBeenCalled();

    fireEvent.change(modelSelect, { target: { value: "opus" } });
    const effortSelect = await screen.findByTestId<HTMLSelectElement>("af-task-effort-select");
    await waitFor(() => {
      const values = Array.from(effortSelect.options).map((o) => o.value);
      expect(values).not.toContain("max");
      expect(values).toContain("high");
    });
    unmount();

    const enabled = makeClientWithPr9Capabilities(true, {
      withMaxEffortProvider: true,
      workflowDefaults: {
        "core-stage1": { provider: "claude", model: "opus", effort: "high" },
      },
    });
    vi.spyOn(enabled.client, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={async () => true}
      />,
      enabled.client,
    );
    await enabled.waitLoaded();
    const enabledModelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(enabledModelSelect.value).toBe("opus");
      expect(Array.from(enabledModelSelect.options).map((o) => o.value)).toContain("haiku");
    });
    expect(screen.getByTestId("af-start-flow-badge-core-stage1")).toBeTruthy();
    expect(screen.getByTestId("af-start-model-source-badge")).toBeTruthy();
    await waitFor(() => {
      const enabledEffort = screen.getByTestId<HTMLSelectElement>("af-task-effort-select");
      expect(Array.from(enabledEffort.options).map((o) => o.value)).toContain("max");
    });
  });

  it("shows claude live models as discovered and hides codex model selection with one reason when af.unverified_start_models is disabled", async () => {
    const liveProviders = (baseCaps: ProviderInfo["capabilities"]): ProviderInfo[] => [
      {
        id: "claude",
        displayName: "Claude",
        capabilities: { ...baseCaps, discoveryStatus: "live" },
        models: [
          { id: "claude-fable-5-2", label: "Claude Fable 5.2", efforts: ["low", "high"] },
          { id: "claude-opus-5-5", label: "Claude Opus 5.5", efforts: ["high"] },
        ],
      },
      {
        id: "codex",
        displayName: "Codex",
        capabilities: { ...baseCaps, discoveryStatus: "live" },
        models: [{ id: "gpt-5.4", label: "GPT-5.4", efforts: ["high"] }],
      },
    ];
    const disabled = makeClientWithPr9Capabilities(false, { providers: liveProviders });
    vi.spyOn(disabled.client, "listAfCompositions").mockResolvedValue(
      makeCompositionListResponse(),
    );
    const executeAf = vi.fn(async () => true);

    const { unmount } = renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      disabled.client,
    );
    await disabled.waitLoaded();

    const modelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      const claudeValues = Array.from(modelSelect.options).map((o) => o.value);
      expect(claudeValues).toEqual(["", "claude-fable-5-2", "claude-opus-5-5"]);
    });
    expect(screen.queryByTestId("af-start-managed-notice")).toBeNull();
    fireEvent.change(modelSelect, { target: { value: "claude-fable-5-2" } });
    expect(screen.getByTestId("af-start-managed-notice").textContent).toContain("제어기");

    fireEvent.change(screen.getByTestId("af-task-provider-select"), {
      target: { value: "codex" },
    });
    await waitFor(() => {
      expect(screen.queryByTestId("af-task-model-select")).toBeNull();
    });
    expect(screen.queryByTestId("af-task-effort-select")).toBeNull();
    expect(screen.queryByTestId("af-start-managed-notice")).toBeNull();
    expect(screen.getByTestId("af-start-codex-model-hidden-reason").textContent).toBe(
      "codex 관리 모드 비용 미관측",
    );

    fireEvent.change(screen.getByTestId("af-task-title-input"), { target: { value: "Codex run" } });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Host session worker" },
    });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({ provider: "codex" }),
        "작업을 시작했습니다.",
      );
    });
    const codexPayload = (executeAf.mock.calls[0] as unknown[] | undefined)?.[1] as Record<
      string,
      unknown
    >;
    expect(codexPayload).not.toHaveProperty("model");
    expect(codexPayload).not.toHaveProperty("managed");
    expect(codexPayload).not.toHaveProperty("effort");
    unmount();

    const enabled = makeClientWithPr9Capabilities(true, { providers: liveProviders });
    vi.spyOn(enabled.client, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={async () => true}
      />,
      enabled.client,
    );
    await enabled.waitLoaded();
    fireEvent.change(await screen.findByTestId("af-task-provider-select"), {
      target: { value: "codex" },
    });
    await waitFor(() => {
      const codexValues = Array.from(
        screen.getByTestId<HTMLSelectElement>("af-task-model-select").options,
      ).map((o) => o.value);
      expect(codexValues).toEqual(["", "gpt-5.4"]);
    });
    expect(screen.queryByTestId("af-start-codex-model-hidden")).toBeNull();
  });

  it("keeps stored claude workflow defaults from the live list and drops stored codex models when af.unverified_start_models is disabled", async () => {
    const mixed = makeClientWithPr9Capabilities(false, {
      withMaxEffortProvider: true,
      overrides: {
        "af.stage_models": { state: "available" },
        "af.unverified_start_models": { state: "unavailable", reason: "disabled" },
      },
      workflowDefaults: {
        "core-stage1": { provider: "claude", model: "haiku", effort: "high" },
        bugfix: { provider: "codex", model: "gpt-6.1-sol", effort: "medium" },
      },
    });
    vi.spyOn(mixed.client, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    const updateSettingsSpy = vi.spyOn(mixed.client, "updateSettings");
    const executeAf = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      mixed.client,
    );
    await mixed.waitLoaded();

    const modelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(modelSelect.value).toBe("haiku");
    });
    expect(screen.getByTestId("af-start-managed-notice")).toBeTruthy();
    expect(screen.getByTestId("af-start-flow-badge-core-stage1").textContent).toBe(
      "Claude · Haiku",
    );
    expect(screen.getByTestId("af-start-flow-badge-bugfix").textContent).toBe("Codex");

    fireEvent.click(screen.getByTestId("af-start-flow-chip-bugfix"));
    await waitFor(() => {
      expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("codex");
    });
    expect(screen.queryByTestId("af-task-model-select")).toBeNull();
    expect(screen.getByTestId("af-start-codex-model-hidden-reason").textContent).toBe(
      "codex 관리 모드 비용 미관측",
    );

    fireEvent.change(screen.getByTestId("af-task-title-input"), { target: { value: "Safe run" } });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Do not submit stored codex model" },
    });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.not.objectContaining({ model: expect.anything() }),
        "작업을 시작했습니다.",
      );
    });
    expect(updateSettingsSpy).not.toHaveBeenCalled();
  });

  it("hides stage model summary when af.stage_models is disabled and clamps max effort in AfWorkflowDialog when af.effort_max is independently disabled", async () => {
    const disabled = makeClientWithPr9Capabilities(false, {
      withMaxEffortProvider: true,
    });
    vi.spyOn(disabled.client, "listAfCompositions").mockResolvedValue(
      makeCompositionListResponse(),
    );

    const { unmount } = renderWithClient(
      <AfWorkflowDialog projectId="proj-1" open onOpenChange={() => {}} />,
      disabled.client,
    );
    await disabled.waitLoaded();
    expect(await screen.findByTestId("af-workflow-dialog")).toBeTruthy();
    expect(screen.queryByTestId("af-workflow-model-summary")).toBeNull();
    unmount();

    const stageOnly = makeClientWithPr9Capabilities(true, {
      withMaxEffortProvider: true,
      overrides: {
        "af.effort_max": { state: "unavailable", reason: "disabled" },
      },
      workflowDefaults: {
        "core-stage1": { provider: "claude", model: "opus", effort: "max" },
      },
    });
    vi.spyOn(stageOnly.client, "listAfCompositions").mockResolvedValue(
      makeCompositionListResponse(),
    );
    const baseSnap = await createMockClient().getSnapshot();
    const updateSpy = vi
      .spyOn(stageOnly.client, "updateSettings")
      .mockResolvedValue(baseSnap.settings);
    const stageOnlyView = renderWithClient(
      <AfWorkflowDialog projectId="proj-1" open onOpenChange={() => {}} />,
      stageOnly.client,
    );
    await stageOnly.waitLoaded();
    expect(await screen.findByTestId("af-workflow-model-summary")).toBeTruthy();
    await waitFor(() => {
      const effortSelect = screen.getByTestId<HTMLSelectElement>("af-wf-default-effort-select");
      expect(effortSelect.value).toBe("");
      expect(Array.from(effortSelect.options).map((o) => o.value)).not.toContain("max");
    });
    fireEvent.click(screen.getByTestId("af-wf-default-save"));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalled();
    });
    const sentPatch = updateSpy.mock.calls[0]?.[0] as {
      af?: { workflowDefaults?: Record<string, { effort?: string | null }> };
    };
    expect(sentPatch.af?.workflowDefaults?.["core-stage1"]?.effort).toBeNull();
    stageOnlyView.unmount();

    const allEnabled = makeClientWithPr9Capabilities(true, {
      withMaxEffortProvider: true,
    });
    vi.spyOn(allEnabled.client, "listAfCompositions").mockResolvedValue(
      makeCompositionListResponse(),
    );
    renderWithClient(
      <AfWorkflowDialog projectId="proj-1" open onOpenChange={() => {}} />,
      allEnabled.client,
    );
    await allEnabled.waitLoaded();
    const wfModelSelect = await screen.findByTestId<HTMLSelectElement>(
      "af-wf-default-model-select",
    );
    await waitFor(() => {
      expect(Array.from(wfModelSelect.options).some((o) => o.value === "opus")).toBe(true);
    });
    fireEvent.change(wfModelSelect, { target: { value: "opus" } });
    await waitFor(() => {
      const effortSelect = screen.getByTestId<HTMLSelectElement>("af-wf-default-effort-select");
      expect(Array.from(effortSelect.options).map((o) => o.value)).toContain("max");
    });
  });

  it("only offers the utility model shortcut when its settings page is available", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const disabled = makeClientWithPr9Capabilities(false);
    const first = renderWithClient(<SettingsPage section="providers" />, disabled.client, {
      withRouter: true,
    });
    await disabled.waitLoaded();
    const direct = await screen.findByRole("link", { name: "모델 설정" });
    expect(direct.getAttribute("href")).toBe("/settings/images");
    expect(screen.queryByText("이미지와 보조 모델")).toBeNull();
    first.unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    renderWithClient(<SettingsPage section="providers" />, enabled.client, { withRouter: true });
    await enabled.waitLoaded();
    const trigger = await screen.findByRole("button", { name: "모델 설정" });
    fireEvent.keyDown(trigger, { key: "Enter" });
    for (const [name, section] of [
      ["이미지 생성", "images"],
      ["유틸리티 모델", "utility"],
    ]) {
      const link = await screen.findByRole("menuitem", { name });
      expect(link.getAttribute("href")).toBe(`/settings/${section}`);
    }
  });

  it("hides prFeedback row, UtilitySettings, settings rail/picker utility entry, and command palette utility entry when disabled", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const disabled = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <>
        <GeneralSettings />
        <UtilitySettings />
      </>,
      disabled.client,
      { withRouter: true },
    );
    await disabled.waitLoaded();
    expect(screen.queryByTestId("settings-pr-feedback-row")).toBeNull();
    expect(screen.queryByTestId("settings-utility-model-section")).toBeNull();
    unmount();

    const disabledPage = renderWithClient(<SettingsPage section="general" />, disabled.client, {
      withRouter: true,
    });
    await disabled.waitLoaded();
    const rail = await screen.findByTestId("settings-rail");
    expect(rail.textContent).not.toContain("유틸리티 모델");
    expect(rail.textContent).not.toContain("Utility");
    const picker = screen.getByTestId("settings-section-picker");
    expect(picker.querySelector('[data-section="utility"]')).toBeNull();
    disabledPage.unmount();

    useUiStore.getState().setPaletteOpen(true);
    const disabledPalette = renderWithClient(<CommandPalette />, disabled.client, {
      withRouter: true,
    });
    await disabled.waitLoaded();
    expect(await screen.findByText(/설정: 화면과 언어/)).toBeTruthy();
    expect(screen.queryByText(/유틸리티 모델/)).toBeNull();
    disabledPalette.unmount();

    const enabled = makeClientWithPr9Capabilities(true);
    const enabledPage = renderWithClient(
      <>
        <UtilitySettings />
        <SettingsPage section="general" />
      </>,
      enabled.client,
      { withRouter: true },
    );
    await enabled.waitLoaded();
    expect(await screen.findByTestId("settings-pr-feedback-row")).toBeTruthy();
    expect(await screen.findByTestId("settings-utility-model-section")).toBeTruthy();
    const enabledRail = await screen.findByTestId("settings-rail");
    expect(enabledRail.textContent).toContain("유틸리티 모델");
    const enabledPicker = screen.getByTestId("settings-section-picker");
    expect(enabledPicker.querySelector('[data-section="utility"]')).toBeTruthy();
    enabledPage.unmount();

    useUiStore.getState().setPaletteOpen(true);
    const enabledPalette = renderWithClient(<CommandPalette />, enabled.client, {
      withRouter: true,
    });
    await enabled.waitLoaded();
    expect(await screen.findByText(/설정: 화면과 언어/)).toBeTruthy();
    expect(await screen.findByText(/유틸리티 모델/)).toBeTruthy();
    enabledPalette.unmount();
    expect(disabled.getSnapshotSpy).toHaveBeenCalledTimes(3);
    expect(enabled.getSnapshotSpy).toHaveBeenCalledTimes(2);
  });

  it.each([true, false])("shows Backups in settings only when it is available: %s", async (on) => {
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      overrides: {
        "bots.backup_restore": on
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    });
    const list = vi.spyOn(client.botBackups, "list");
    renderWithClient(<SettingsPage section="backup" />, client, { withRouter: true });
    await waitLoaded();
    const rail = await screen.findByTestId("settings-rail");
    if (on) {
      await waitFor(() => expect(rail.querySelector('[href="/settings/backup"]')).toBeTruthy());
      expect(await screen.findByTestId("settings-bot-backups")).toBeTruthy();
      expect(list).toHaveBeenCalledTimes(1);
      return;
    }
    expect(rail.querySelector('[href="/settings/backup"]')).toBeNull();
    expect(screen.queryByTestId("settings-bot-backups")).toBeNull();
    expect(list).not.toHaveBeenCalled();
  });

  it("offers side-job models only from providers that report one-shot calls, whatever their id", async () => {
    useLocaleStore.getState().setLanguage("en");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      providers: (base) => [
        {
          id: "future-a",
          displayName: "Future A",
          capabilities: { ...base, oneShot: true },
          models: [{ id: "a-1", label: "Model A1", efforts: [] }],
        },
        {
          id: "future-b",
          displayName: "Future B",
          capabilities: { ...base, oneShot: false },
          models: [{ id: "b-1", label: "Model B1", efforts: [] }],
        },
      ],
    });
    const patch = vi.spyOn(client, "updateSettings");
    renderWithClient(<UtilitySettings />, client, { withRouter: true });
    await waitLoaded();
    fireEvent.click(await screen.findByRole("button", { name: /Auto \(no model\)/ }));
    const option = await screen.findByText("Model A1");
    const tabs = Array.from(
      screen.getByTestId("model-picker").querySelectorAll("[data-picker-tab]"),
    ).map((tab) => tab.getAttribute("aria-label") ?? "");
    expect(tabs.some((label) => label.includes("Future A"))).toBe(true);
    expect(tabs.some((label) => label.includes("Future B"))).toBe(false);
    fireEvent.click(option);
    await waitFor(() =>
      expect(patch).toHaveBeenCalledWith({
        utilityModel: { provider: "future-a", model: "a-1" },
      }),
    );
  });

  it("shows localized no-one-shot empty state instead of disconnected runner error when non-oneShot providers are connected", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      providers: (base) => [
        {
          id: "future-b",
          displayName: "Future B",
          capabilities: { ...base, oneShot: false },
          models: [{ id: "b-1", label: "Model B1", efforts: [] }],
        },
      ],
    });
    renderWithClient(<UtilitySettings />, client, { withRouter: true });
    await waitLoaded();
    const section = await screen.findByTestId("settings-utility-model-section");
    expect(section.textContent).toContain("유틸리티 모델");
    expect(section.textContent).toContain("후속 제안");
    expect(section.textContent).toContain("세션 제목");
    expect(section.textContent).toContain("알림 요약");
    expect(section.textContent).toContain("인수인계 요약");
    expect(section.textContent).not.toContain("Utility model");
    expect(section.textContent).not.toContain("Follow-up suggestions");

    fireEvent.click(await screen.findByRole("button", { name: /자동 \(모델 없음\)/ }));
    const emptyMessage = await screen.findByTestId("model-picker-empty-message");
    expect(emptyMessage.textContent).toContain("단발 글 호출을 지원하는 항목이 없습니다");
    expect(emptyMessage.textContent).not.toContain("No providers are connected");
    expect(screen.queryByTestId("model-picker-connect-shortcut")).toBeNull();
    expect(screen.getByText("자동: 모델 없이 로컬 규칙만 사용")).toBeTruthy();
  });

  it("says why a saved provider without one-shot calls runs no side jobs with warning styling and localized copy", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      providers: (base) => [
        {
          id: "future-b",
          displayName: "Future B",
          capabilities: { ...base, oneShot: false },
          models: [{ id: "b-1", label: "Model B1", efforts: [] }],
        },
      ],
      utilityProvider: "future-b",
    });
    renderWithClient(
      <>
        <GeneralSettings />
        <UtilitySettings />
      </>,
      client,
      { withRouter: true },
    );
    await waitLoaded();
    const warning = await screen.findByTestId("settings-utility-incapable-warning");
    expect(warning.getAttribute("role")).toBe("alert");
    expect(warning.className).toContain("text-status-waiting");
    expect(warning.textContent).toContain("Future B 프로바이더는 지금 단발 글 호출을 쓸 수 없어");
    const prRow = await screen.findByTestId("settings-pr-feedback-row");
    expect(prRow.textContent).toContain("확인 탭");
    expect(prRow.textContent).toContain("세션의 PR에 수정이 필요할 때");
    expect(prRow.textContent).not.toContain("받은편지함");
    expect(prRow.textContent).not.toContain("A session's pull request needs a fix");
  });

  it("formats display_text capability_unavailable errors cleanly in the settings save toast", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      providers: (base) => [
        {
          id: "future-a",
          displayName: "Future A",
          capabilities: { ...base, oneShot: true },
          models: [{ id: "a-1", label: "Model A1", efforts: [] }],
        },
      ],
    });
    vi.spyOn(client, "updateSettings").mockRejectedValueOnce(
      new ApiRequestError(
        400,
        "capability_unavailable",
        "Provider 'future-b' lacks the required capability 'display_text'.",
        { capability: "display_text" },
      ),
    );
    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    renderWithClient(<UtilitySettings />, client, { withRouter: true });
    await waitLoaded();
    fireEvent.click(await screen.findByRole("button", { name: /자동 \(모델 없음\)/ }));
    fireEvent.click(await screen.findByText("Model A1"));
    await waitFor(() => {
      expect(toastErrorSpy).toHaveBeenCalled();
    });
    const description = (toastErrorSpy.mock.calls[0]?.[1] as { description?: string } | undefined)
      ?.description;
    expect(description).toContain("단발 글 호출을 쓸 수 없어");
    expect(description).not.toContain("display_text");
    toastErrorSpy.mockRestore();
  });

  it("explains why auto utility mode creates no follow-ups and links to utility settings only when available", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const koEnabled = makeClientWithPr9Capabilities(true);
    const koView = renderWithClient(<GeneralSettings />, koEnabled.client, { withRouter: true });
    await koEnabled.waitLoaded();
    const koHelp = await screen.findByTestId("settings-followups-auto-help");
    expect(koHelp.textContent).toContain(
      "보조 모델을 직접 고른 때만 만들어요. 고르면 답이 끝날 때마다 그 모델을 한 번 더 불러요.",
    );
    const koLink = await screen.findByTestId("settings-followups-utility-link");
    expect(koLink.textContent).toBe("유틸리티 모델 설정");
    expect(koLink.getAttribute("href")).toBe("/settings/utility");
    koView.unmount();

    useLocaleStore.getState().setLanguage("en");
    const enEnabled = makeClientWithPr9Capabilities(true);
    const enView = renderWithClient(<GeneralSettings />, enEnabled.client, { withRouter: true });
    await enEnabled.waitLoaded();
    const enHelp = await screen.findByTestId("settings-followups-auto-help");
    expect(enHelp.textContent).toContain(
      "Only created when you pick a utility model. Choosing one calls that model once more after each reply.",
    );
    const enLink = await screen.findByTestId("settings-followups-utility-link");
    expect(enLink.textContent).toBe("Utility model settings");
    expect(enLink.getAttribute("href")).toBe("/settings/utility");
    enView.unmount();

    useLocaleStore.getState().setLanguage("ko");
    const koDisabled = makeClientWithPr9Capabilities(false);
    renderWithClient(<GeneralSettings />, koDisabled.client, { withRouter: true });
    await koDisabled.waitLoaded();
    const disabledHelp = await screen.findByTestId("settings-followups-auto-help");
    expect(disabledHelp.textContent).toContain(
      "보조 모델을 직접 고른 때만 만들어요. 고르면 답이 끝날 때마다 그 모델을 한 번 더 불러요.",
    );
    expect(screen.queryByTestId("settings-followups-utility-link")).toBeNull();
  });

  it("hides the auto follow-ups explanation when any provider, including an unknown id, is chosen", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      utilityProvider: "future-a",
    });
    renderWithClient(<GeneralSettings />, client, { withRouter: true });
    await waitLoaded();
    await screen.findByTestId("settings-pr-feedback-row");
    expect(screen.queryByTestId("settings-followups-auto-help")).toBeNull();
  });

  it("describes all follow-up state combinations accurately across auto, supported, and unsupported providers", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const { client, waitLoaded } = makeClientWithPr9Capabilities(true, {
      providers: (base) => [
        {
          id: "future-a",
          displayName: "Future A",
          capabilities: { ...base, oneShot: true },
          models: [{ id: "a-1", label: "Model A1", efforts: [] }],
        },
        {
          id: "future-b",
          displayName: "Future B",
          capabilities: { ...base, oneShot: false },
          models: [{ id: "b-1", label: "Model B1", efforts: [] }],
        },
        {
          id: "future-c",
          displayName: "Future C",
          capabilities: { ...base, oneShot: true, followups: false },
          models: [{ id: "c-1", label: "Model C1", efforts: [] }],
        },
      ],
    });
    const { queryClient } = renderWithClient(
      <>
        <GeneralSettings />
        <UtilitySettings />
      </>,
      client,
      { withRouter: true },
    );
    await waitLoaded();
    await screen.findByTestId("settings-utility-model-section");

    const cases: Array<{
      provider: string;
      show: boolean;
      job: boolean;
      expected: string;
      testId: "settings-followups-auto-help" | "settings-followups-state-help";
    }> = [
      {
        provider: "auto",
        show: false,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-auto-help",
      },
      {
        provider: "auto",
        show: false,
        job: true,
        expected: "꺼짐:",
        testId: "settings-followups-auto-help",
      },
      {
        provider: "auto",
        show: true,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-auto-help",
      },
      {
        provider: "auto",
        show: true,
        job: true,
        expected: "준비 필요:",
        testId: "settings-followups-auto-help",
      },
      {
        provider: "future-a",
        show: false,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-a",
        show: false,
        job: true,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-a",
        show: true,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-a",
        show: true,
        job: true,
        expected: "사용 가능:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-c",
        show: true,
        job: true,
        expected: "준비 필요:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-b",
        show: false,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-b",
        show: false,
        job: true,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-b",
        show: true,
        job: false,
        expected: "꺼짐:",
        testId: "settings-followups-state-help",
      },
      {
        provider: "future-b",
        show: true,
        job: true,
        expected: "준비 필요:",
        testId: "settings-followups-state-help",
      },
    ];

    for (const c of cases) {
      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, (prev) =>
          prev
            ? {
                ...prev,
                settings: {
                  ...prev.settings,
                  followups: { ...prev.settings.followups, enabled: c.show },
                  utilityModel: {
                    ...prev.settings.utilityModel,
                    provider: c.provider,
                    jobs: { ...prev.settings.utilityModel.jobs, followups: c.job },
                  },
                },
              }
            : prev,
        );
      });
      await waitFor(() => {
        const generalHelp = screen.getByTestId(c.testId);
        const utilityStatus = screen.getByTestId("settings-utility-followups-status");
        expect(generalHelp.textContent).toContain(c.expected);
        expect(utilityStatus.textContent).toContain(c.expected);
        if (!c.show || !c.job) {
          expect(generalHelp.textContent).toContain("0건");
          expect(generalHelp.textContent).not.toContain("한 번 더 불러요");
        }
      });
    }
  });

  it("shows legacy combined retry explanation when split capabilities or limitResumeMode are absent and opens split policy only when both exist (#4730/#4740)", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const legacy = makeClientWithPr9Capabilities(false, {
      overrides: {
        "sessions.limit_resume_policy": { state: "unavailable", reason: "disabled" },
        "sessions.limit_reset_notify": { state: "unavailable", reason: "disabled" },
      },
    });
    const legacyUpdate = vi.spyOn(legacy.client, "updateSettings");
    const legacyView = renderWithClient(<GeneralSettings />, legacy.client, { withRouter: true });
    await legacy.waitLoaded();
    const legacyBlock = await screen.findByTestId("limit-policy-legacy");
    expect(legacyBlock.textContent).toContain("켬:");
    expect(legacyBlock.textContent).toContain("끔:");
    expect(screen.queryByTestId("limit-policy-supported")).toBeNull();
    expect(legacyUpdate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("limit-policy-legacy-switch"));
    await waitFor(() =>
      expect(legacyUpdate).toHaveBeenCalledExactlyOnceWith({ sessions: { autoRetry: false } }),
    );
    legacyView.unmount();

    const partial = makeClientWithPr9Capabilities(true, {
      overrides: {
        "sessions.limit_resume_policy": { state: "available" },
        "sessions.limit_reset_notify": { state: "unavailable", reason: "disabled" },
      },
    });
    const partialView = renderWithClient(<GeneralSettings />, partial.client, { withRouter: true });
    await partial.waitLoaded();
    expect(await screen.findByTestId("limit-policy-legacy")).toBeTruthy();
    expect(screen.queryByTestId("limit-policy-supported")).toBeNull();
    partialView.unmount();

    const missingField = makeClientWithPr9Capabilities(true, {
      overrides: {
        "sessions.limit_resume_policy": { state: "available" },
        "sessions.limit_reset_notify": { state: "available" },
      },
    });
    const prevMissingSnapshot = missingField.getSnapshotSpy.getMockImplementation();
    missingField.getSnapshotSpy.mockImplementation(async () => {
      if (!prevMissingSnapshot) throw new Error("missing base snapshot mock");
      const snap = await prevMissingSnapshot();
      const { limitResumeMode: _omitted, ...restSessions } = snap.settings.sessions;
      return {
        ...snap,
        settings: { ...snap.settings, sessions: restSessions },
      };
    });
    const missingFieldView = renderWithClient(<GeneralSettings />, missingField.client, {
      withRouter: true,
    });
    await missingField.waitLoaded();
    expect(await screen.findByTestId("limit-policy-legacy")).toBeTruthy();
    expect(screen.queryByTestId("limit-policy-supported")).toBeNull();
    missingFieldView.unmount();

    const supported = makeClientWithPr9Capabilities(true, {
      overrides: {
        "sessions.limit_resume_policy": { state: "available" },
        "sessions.limit_reset_notify": { state: "available" },
      },
    });
    const splitUpdate = vi.spyOn(supported.client, "updateSettings");
    const supportedView = renderWithClient(<GeneralSettings />, supported.client, {
      withRouter: true,
    });
    await supported.waitLoaded();
    expect(await screen.findByTestId("limit-policy-supported")).toBeTruthy();
    expect(screen.queryByTestId("limit-policy-legacy")).toBeNull();
    expect(screen.getByTestId("limit-policy-choice-notify").getAttribute("aria-pressed")).toBe(
      "true",
    );
    expect(screen.getByTestId("limit-policy-notif-note")).toBeTruthy();

    fireEvent.click(screen.getByTestId("limit-policy-choice-auto_resume"));
    await waitFor(() =>
      expect(splitUpdate).toHaveBeenCalledWith({
        sessions: { limitResumeMode: "auto_resume" },
      }),
    );
    await waitFor(() => expect(screen.getByTestId("limit-policy-auto-warning")).toBeTruthy());

    const transientSwitch = screen.getByTestId<HTMLButtonElement>("limit-policy-transient-switch");
    await waitFor(() => expect(transientSwitch.disabled).toBe(false));
    fireEvent.click(transientSwitch);
    await waitFor(() =>
      expect(splitUpdate).toHaveBeenCalledWith({
        sessions: { autoRetry: false, limitResumeMode: "auto_resume" },
      }),
    );

    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    splitUpdate.mockRejectedValueOnce(new ApiRequestError(403, "owner_required", "owner required"));
    const manualChoice = screen.getByTestId<HTMLButtonElement>("limit-policy-choice-manual");
    await waitFor(() => expect(manualChoice.disabled).toBe(false));
    fireEvent.click(manualChoice);
    await waitFor(() => expect(screen.getByTestId("limit-policy-save-error")).toBeTruthy());
    expect(screen.getByTestId("limit-policy-choice-auto_resume").getAttribute("aria-pressed")).toBe(
      "true",
    );
    toastErrorSpy.mockRestore();
    supportedView.unmount();
  });

  it("keeps settings save error when hostInstanceId fills during initial connection period and drops it after period change", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const toastErrorSpy = vi.spyOn(toast, "error").mockImplementation(() => "");
    try {
      useConnectionStore.setState({
        hostInstanceId: null,
        accountScope: null,
        connectionPeriod: 0,
      });
      const samePeriod = makeClientWithPr9Capabilities(true, {
        overrides: {
          "sessions.limit_resume_policy": { state: "available" },
          "sessions.limit_reset_notify": { state: "available" },
        },
      });
      const deferredSame = Promise.withResolvers<never>();
      const sameUpdate = vi
        .spyOn(samePeriod.client, "updateSettings")
        .mockReturnValueOnce(deferredSame.promise);
      const sameView = renderWithClient(<GeneralSettings />, samePeriod.client, {
        withRouter: true,
      });
      await samePeriod.waitLoaded();
      fireEvent.click(await screen.findByTestId("limit-policy-choice-auto_resume"));
      await waitFor(() => expect(sameUpdate).toHaveBeenCalledTimes(1));
      act(() => {
        useConnectionStore.setState({ hostInstanceId: "host-a" });
      });
      await act(async () => {
        deferredSame.reject(new ApiRequestError(403, "owner_required", "owner required"));
      });
      await waitFor(() => expect(screen.getByTestId("limit-policy-save-error")).toBeTruthy());
      expect(toastErrorSpy).toHaveBeenCalledTimes(1);
      sameView.unmount();

      toastErrorSpy.mockClear();
      useConnectionStore.setState({
        hostInstanceId: null,
        accountScope: null,
        connectionPeriod: 0,
      });
      const nextPeriod = makeClientWithPr9Capabilities(true, {
        overrides: {
          "sessions.limit_resume_policy": { state: "available" },
          "sessions.limit_reset_notify": { state: "available" },
        },
      });
      const deferredNext = Promise.withResolvers<never>();
      const nextUpdate = vi
        .spyOn(nextPeriod.client, "updateSettings")
        .mockReturnValueOnce(deferredNext.promise);
      const nextView = renderWithClient(<GeneralSettings />, nextPeriod.client, {
        withRouter: true,
      });
      await nextPeriod.waitLoaded();
      fireEvent.click(await screen.findByTestId("limit-policy-choice-auto_resume"));
      await waitFor(() => expect(nextUpdate).toHaveBeenCalledTimes(1));
      act(() => {
        useConnectionStore.setState({ hostInstanceId: "host-b", connectionPeriod: 1 });
      });
      await act(async () => {
        deferredNext.reject(new ApiRequestError(403, "owner_required", "owner required"));
      });
      await Promise.resolve();
      expect(screen.queryByTestId("limit-policy-save-error")).toBeNull();
      expect(toastErrorSpy).not.toHaveBeenCalled();
      nextView.unmount();
    } finally {
      toastErrorSpy.mockRestore();
      useConnectionStore.getState().resetHostConnection();
    }
  });
});
