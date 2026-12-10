import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfBoardRunReview,
  type AfCompositionListResponse,
  type AutomationGuards,
  type CapabilityId,
  type CapabilityState,
  type ProviderInfo,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfReviewPanel, AfRunReviewersView } from "@/components/af/af-review-panel";
import { AfStartDialog } from "@/components/af/af-start-dialog";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { GuardsEditor } from "@/components/automations/guards-editor";
import { RoutineEditor } from "@/components/bots/routine-editor";
import { WorkflowBuilder } from "@/components/bots/workflow-builder";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { GeneralSettings, UtilitySettings } from "@/components/settings/sections-core";
import { createMockClient } from "@/lib/api/mock";
import { SettingsPage } from "@/routes/settings";
import { renderWithClient } from "./utils";

const PR9_CAPABILITY_IDS: readonly CapabilityId[] = [
  "bots.workflow_handoff_steps",
  "bots.workflow_triggers_skills",
  "bots.routine_run_once_on_wake",
  "automations.extended_guards",
  "af.stage_models",
  "af.parallel_review",
  "af.effort_max",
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
    withMaxEffortProvider?: boolean;
    workflowModelDefaults?: Record<
      string,
      { provider: string; model: string; effort?: "low" | "medium" | "high" | "max" }
    >;
  },
) {
  const client = createMockClient();
  const origSnapshot = client.getSnapshot.bind(client);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snap = await origSnapshot();
    const items: Record<string, CapabilityState> = {
      ...(snap.capabilities?.items ?? {}),
    };
    for (const id of PR9_CAPABILITY_IDS) {
      items[id] = enabled ? { state: "available" } : { state: "unavailable", reason: "disabled" };
    }
    const firstProvider = snap.runner.providers[0];
    const providers: ProviderInfo[] =
      extra?.withMaxEffortProvider && firstProvider
        ? [
            {
              ...firstProvider,
              id: "claude",
              displayName: "Claude",
              models: [
                {
                  id: "claude-opus-4-6",
                  label: "Claude Opus 4.6",
                  defaultEffort: "max",
                  efforts: ["low", "medium", "high", "max"],
                },
              ],
            },
          ]
        : snap.runner.providers;
    return {
      ...snap,
      capabilities: { schema: 1, items },
      runner: { ...snap.runner, providers },
      settings: extra?.workflowModelDefaults
        ? {
            ...snap.settings,
            af: {
              ...snap.settings.af,
              workflowModelDefaults: extra.workflowModelDefaults,
            },
          }
        : snap.settings,
    };
  });
  return client;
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
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("ADR-0035 PR9 capability-gated web surface hiding", () => {
  it("hides workflow handoff steps and trigger/skills sections when disabled and restores them when enabled", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => jsonResponse({ workflows: [] })),
    );

    const disabledClient = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <WorkflowBuilder
        botId="bot-1"
        bootHold={false}
        estopActive={false}
        availableSkills={[{ skillId: "skill-1", name: "Skill 1" }]}
      />,
      disabledClient,
    );
    fireEvent.click(screen.getByTestId("workflow-create-btn"));
    await waitFor(() => {
      const select = screen.getByTestId<HTMLSelectElement>("workflow-add-step-kind");
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).not.toContain("ai");
      expect(values).not.toContain("review");
      expect(values).not.toContain("delegate_af");
      expect(values).toContain("check");
      expect(values).toContain("ask_owner");
      expect(values).toContain("file");
    });
    expect(screen.queryByTestId("workflow-trigger-section")).toBeNull();
    expect(screen.queryByTestId("workflow-skills-section")).toBeNull();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <WorkflowBuilder
        botId="bot-1"
        bootHold={false}
        estopActive={false}
        availableSkills={[{ skillId: "skill-1", name: "Skill 1" }]}
      />,
      enabledClient,
    );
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

  it("hides run_once_on_wake for new routines with skip default and preserves existing saved run_once_on_wake on edit", async () => {
    const existingRoutine = {
      routineId: "rt-existing",
      name: "기존 루틴",
      triggerKind: "schedule",
      precheckStatus: "ok" as const,
      lastTickResult: "ok",
      promptMd: "점검",
      scheduleMode: "interval" as const,
      timezone: "Asia/Seoul",
      intervalMinutes: 60,
      missedPolicy: "run_once_on_wake" as const,
    };

    const disabledClient = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[existingRoutine]}
        bootHold={false}
        estopActive={false}
      />,
      disabledClient,
    );
    fireEvent.click(screen.getByTestId("routine-create-btn"));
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
      const values = Array.from(select.options).map((o) => o.value);
      expect(values).toContain("run_once_on_wake");
    });
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[existingRoutine]}
        bootHold={false}
        estopActive={false}
      />,
      enabledClient,
    );
    fireEvent.click(screen.getByTestId("routine-create-btn"));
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
      precheckStatus: "ok" as const,
      lastTickResult: "ok",
      promptMd: "점검",
      scheduleMode: "interval" as const,
      timezone: "Asia/Seoul",
      intervalMinutes: 30,
    };

    const disabledClient = makeClientWithPr9Capabilities(false);
    renderWithClient(
      <RoutineEditor
        botId="bot-1"
        routines={[legacyRoutineWithoutMissedPolicy]}
        bootHold={false}
        estopActive={false}
      />,
      disabledClient,
    );
    fireEvent.click(screen.getByTestId("routine-edit-btn-rt-missing-policy"));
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

    const disabledClient = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <GuardsEditor guards={guards} onChange={() => {}} projectTimezone="Asia/Seoul" />,
      disabledClient,
    );
    expect(screen.queryByTestId("automation-extended-guards")).toBeNull();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <GuardsEditor guards={guards} onChange={() => {}} projectTimezone="Asia/Seoul" />,
      enabledClient,
    );
    expect(await screen.findByTestId("automation-extended-guards")).toBeTruthy();
  });

  it("hides webhook ingress card in connector catalog while keeping inbound email card visible", async () => {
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

    const disabledClient = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(<ConnectorCatalog />, disabledClient);
    expect(await screen.findByTestId("catalog-inbound-email-card")).toBeTruthy();
    expect(screen.queryByTestId("catalog-webhook-ingress-card")).toBeNull();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(<ConnectorCatalog />, enabledClient);
    expect(await screen.findByTestId("catalog-webhook-ingress-card")).toBeTruthy();
  });

  it("hides parallel review panel and run reviewers without querying review status when disabled", async () => {
    const disabledClient = makeClientWithPr9Capabilities(false);
    const getReviewSpy = vi.spyOn(disabledClient, "getAfReviewStatus");

    const { unmount } = renderWithClient(
      <>
        <AfReviewPanel projectId="proj-1" />
        <AfRunReviewersView review={makeBoardReview()} />
      </>,
      disabledClient,
    );
    await waitFor(() => {
      expect(screen.queryByTestId("af-review-panel")).toBeNull();
      expect(screen.queryByTestId("af-run-reviewers")).toBeNull();
    });
    expect(getReviewSpy).not.toHaveBeenCalled();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(<AfRunReviewersView review={makeBoardReview()} />, enabledClient);
    expect(await screen.findByTestId("af-run-reviewers")).toBeTruthy();
  });

  it("hides stage model badges, review preflight banner, and max effort in AfStartDialog when disabled", async () => {
    const disabledClient = makeClientWithPr9Capabilities(false, {
      withMaxEffortProvider: true,
      workflowModelDefaults: {
        "builtin:default": { provider: "claude", model: "claude-opus-4-6", effort: "high" },
      },
    });
    vi.spyOn(disabledClient, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    const reviewSpy = vi.spyOn(disabledClient, "getAfReviewStatus");

    const { unmount } = renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={async () => true}
      />,
      disabledClient,
    );
    const modelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(Array.from(modelSelect.options).some((o) => o.value === "claude-opus-4-6")).toBe(true);
    });
    fireEvent.change(modelSelect, { target: { value: "claude-opus-4-6" } });
    const effortSelect = await screen.findByTestId<HTMLSelectElement>("af-task-effort-select");
    await waitFor(() => {
      const values = Array.from(effortSelect.options).map((o) => o.value);
      expect(values).not.toContain("max");
      expect(values).toContain("high");
    });
    expect(screen.queryByTestId("af-start-model-source-badge")).toBeNull();
    expect(screen.queryByTestId("af-review-preflight-banner")).toBeNull();
    expect(reviewSpy).not.toHaveBeenCalled();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true, {
      withMaxEffortProvider: true,
      workflowModelDefaults: {
        "builtin:default": { provider: "claude", model: "claude-opus-4-6", effort: "high" },
      },
    });
    vi.spyOn(enabledClient, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={async () => true}
      />,
      enabledClient,
    );
    const enabledModelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(
        Array.from(enabledModelSelect.options).some((o) => o.value === "claude-opus-4-6"),
      ).toBe(true);
    });
    fireEvent.change(enabledModelSelect, { target: { value: "claude-opus-4-6" } });
    await waitFor(() => {
      const enabledSelect = screen.getByTestId<HTMLSelectElement>("af-task-effort-select");
      const values = Array.from(enabledSelect.options).map((o) => o.value);
      expect(values).toContain("max");
    });
    expect(screen.getByTestId("af-start-model-source-badge")).toBeTruthy();
  });

  it("hides stage model summary and max effort in AfWorkflowDialog when disabled", async () => {
    const disabledClient = makeClientWithPr9Capabilities(false, {
      withMaxEffortProvider: true,
    });
    vi.spyOn(disabledClient, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());

    const { unmount } = renderWithClient(
      <AfWorkflowDialog projectId="proj-1" open onOpenChange={() => {}} />,
      disabledClient,
    );
    expect(await screen.findByTestId("af-workflow-dialog")).toBeTruthy();
    expect(screen.queryByTestId("af-workflow-model-summary")).toBeNull();
    unmount();

    const enabledClient = makeClientWithPr9Capabilities(true, {
      withMaxEffortProvider: true,
    });
    vi.spyOn(enabledClient, "listAfCompositions").mockResolvedValue(makeCompositionListResponse());
    renderWithClient(
      <AfWorkflowDialog projectId="proj-1" open onOpenChange={() => {}} />,
      enabledClient,
    );
    expect(await screen.findByTestId("af-workflow-model-summary")).toBeTruthy();
    const wfModelSelect = await screen.findByTestId<HTMLSelectElement>(
      "af-wf-default-model-select",
    );
    await waitFor(() => {
      expect(Array.from(wfModelSelect.options).some((o) => o.value === "claude-opus-4-6")).toBe(
        true,
      );
    });
    fireEvent.change(wfModelSelect, { target: { value: "claude-opus-4-6" } });
    await waitFor(() => {
      const effortSelect = screen.getByTestId<HTMLSelectElement>("af-wf-default-effort-select");
      const values = Array.from(effortSelect.options).map((o) => o.value);
      expect(values).toContain("max");
    });
  });

  it("hides prFeedback row, UtilitySettings, and utility settings rail item when disabled and restores them when enabled", async () => {
    const disabledClient = makeClientWithPr9Capabilities(false);
    const { unmount } = renderWithClient(
      <>
        <GeneralSettings />
        <UtilitySettings />
      </>,
      disabledClient,
    );
    await waitFor(() => {
      expect(screen.queryByTestId("settings-pr-feedback-row")).toBeNull();
      expect(screen.queryByTestId("settings-utility-model-section")).toBeNull();
    });
    unmount();

    const disabledPage = renderWithClient(<SettingsPage section="general" />, disabledClient, {
      withRouter: true,
    });
    const rail = await screen.findByTestId("settings-rail");
    expect(rail.textContent).not.toContain("Utility");
    expect(rail.textContent).not.toContain("보조 모델");
    disabledPage.unmount();

    const enabledClient = makeClientWithPr9Capabilities(true);
    renderWithClient(
      <>
        <GeneralSettings />
        <UtilitySettings />
      </>,
      enabledClient,
    );
    expect(await screen.findByTestId("settings-pr-feedback-row")).toBeTruthy();
    expect(await screen.findByTestId("settings-utility-model-section")).toBeTruthy();
  });
});
