import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfCompositionListResponse,
  type AfPresetSummary,
  type AfProjectState,
  type ProviderInfo,
  Snapshot,
} from "@codeden/contracts";
import { onlineManager, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import {
  collectAuthoritativeProviders,
  readSnapshotProviderDescriptors,
} from "@/components/af/af-provider-policy";
import {
  createRequestingBanner,
  reconcileBannerWithBoard,
  resolvePinnedAbortTarget,
} from "@/components/af/af-request-banner-state";
import { AfRunPanel } from "@/components/af/af-run-panel";
import {
  AfStartDialog,
  evaluateAfStartProviderBlock,
  resolveInitialAfStartProvider,
} from "@/components/af/af-start-dialog";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider } from "@/lib/api";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

function makeCompositionsResponse(projectId = "proj-1"): AfCompositionListResponse {
  return {
    project: projectId,
    kit: {
      version: "2.0.0-alpha.2",
      capabilities: ["afdesk/5"],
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

function defaultDescriptorsFor(providers: readonly ProviderInfo[]) {
  return providers.map((entry) => ({
    id: entry.id,
    displayName: entry.displayName,
    ...(entry.id === "agy" ? { aliases: ["antigravity"] } : {}),
    enabled: true,
    capabilities: {
      afCodingDelegation: entry.id === "claude" || entry.id === "codex",
    },
  }));
}

async function buildSnapshot(
  customize: (base: Snapshot) => Snapshot = (base) => base,
): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  return customize(base);
}

function makeCodingMockClient() {
  const client = createMockClient();
  const orig = client.getSnapshot.bind(client);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const base = await orig();
    return {
      ...base,
      providers: defaultDescriptorsFor(base.runner.providers),
    };
  });
  return client;
}

afterEach(() => {
  onlineManager.setOnline(true);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("C23 provider selection, Agy-only refusal, and inheritance (#834)", () => {
  it("selects agy without substituting claude or codex when only agy is enabled, blocks submit, and causes zero side effects", async () => {
    const client = createMockClient();
    const baseSnapshot = await buildSnapshot((base) => {
      const filtered = base.runner.providers.filter(
        (p) => p.id === "claude" || p.id === "codex" || p.id === "agy",
      );
      return {
        ...base,
        providers: defaultDescriptorsFor(filtered),
        runner: {
          ...base.runner,
          providers: filtered,
        },
        settings: {
          ...base.settings,
          providers: {
            ...base.settings.providers,
            disabled: ["claude", "codex"],
          },
        },
      };
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(baseSnapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositionsResponse("proj-1"));
    const executeAf = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const providerSelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(providerSelect.value).toBe("agy");
    });

    const blocked = screen.getByTestId("af-start-provider-blocked");
    expect(blocked.getAttribute("data-block-code")).toBe("unsupported_af_coding_provider");
    expect(blocked.getAttribute("data-provider")).toBe("agy");
    expect(blocked.textContent).toContain("자동 대체하지 않습니다");
    expect(screen.queryByTestId("af-task-model-select")).toBeNull();

    const submit = screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit");
    expect(submit.disabled).toBe(true);
    fireEvent.click(submit);
    expect(executeAf).not.toHaveBeenCalled();

    fireEvent.change(providerSelect, { target: { value: "claude" } });
    expect(providerSelect.value).toBe("claude");
    const claudeBlocked = screen.getByTestId("af-start-provider-blocked");
    expect(claudeBlocked.getAttribute("data-block-code")).toBe("provider_disabled");
    expect(claudeBlocked.getAttribute("data-provider")).toBe("claude");
    expect(submit.disabled).toBe(true);
    fireEvent.click(submit);
    expect(executeAf).not.toHaveBeenCalled();
  });

  it("inherits project defaultProvider=agy across distinct project id and af project path without falling back to claude", async () => {
    const client = createMockClient();
    const snapshot = await buildSnapshot((base) => {
      const templateProject = base.projects[0];
      if (!templateProject) throw new Error("missing project fixture");
      return {
        ...base,
        providers: defaultDescriptorsFor(base.runner.providers),
        projects: [
          {
            ...templateProject,
            id: "desk-proj-uuid",
            path: "/repos/agy-only",
            defaultProvider: "agy",
          },
        ],
        af: {
          projects: [
            {
              id: "af-proj-alias",
              path: "/repos/agy-only",
              cards: [],
              runs: [],
            },
          ],
          cards: [],
          runs: [],
        },
        settings: {
          ...base.settings,
          af: {
            ...base.settings.af,
            workflowDefaults: {
              "core-stage1": { provider: null, model: "opus", effort: "high" },
              bugfix: { provider: "codex", model: null, effort: null },
            },
          },
        },
      };
    });
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeCompositionsResponse("af-proj-alias"),
    );
    const executeAf = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="af-proj-alias"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const providerSelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(providerSelect.value).toBe("");
      expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
        "no_eligible_af_coding_provider",
      );
    });
    expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
      "unsupported_af_coding_provider",
    );
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);

    fireEvent.click(screen.getByTestId("af-start-flow-chip-bugfix"));
    expect(providerSelect.value).toBe("codex");
    expect(screen.queryByTestId("af-start-provider-blocked")).toBeNull();
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false);
  });

  it("blocks a provider denied by Rust executionMatrix or a preset backed by a disabled provider", async () => {
    const client = createMockClient();
    const presets: AfPresetSummary[] = [
      { name: "codex-team", provider: "codex", model: "gpt-5.4", effort: "high" },
    ];
    const snapshot = await buildSnapshot((base) => ({
      ...base,
      providers: defaultDescriptorsFor(base.runner.providers),
      settings: {
        ...base.settings,
        providers: {
          ...base.settings.providers,
          disabled: ["codex"],
        },
      },
      executionMatrix: {
        claude: {
          session: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          bot: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          room: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          automation: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          workflow: {
            allowed: false,
            code: "policy_read_only",
            reason: "Claude workflow execution is blocked by server policy.",
            effectiveAutonomy: null,
          },
          swarm: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
        },
        codex: {
          session: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
          bot: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
          room: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
          automation: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
          workflow: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
          swarm: {
            allowed: false,
            code: "provider_disabled",
            reason: "Codex disabled",
            effectiveAutonomy: null,
          },
        },
        agy: {
          session: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          bot: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          room: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          automation: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          workflow: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          swarm: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
        },
      },
    }));
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositionsResponse("proj-1"));
    const executeAf = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        presets={presets}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const providerSelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(providerSelect.value).toBe("");
      expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
        "no_eligible_af_coding_provider",
      );
    });

    fireEvent.change(providerSelect, { target: { value: "claude" } });
    const claudeBlocked = screen.getByTestId("af-start-provider-blocked");
    expect(claudeBlocked.getAttribute("data-block-code")).toBe("policy_read_only");
    expect(claudeBlocked.textContent).toContain(
      "Claude workflow execution is blocked by server policy.",
    );
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);

    fireEvent.change(providerSelect, { target: { value: "codex-team" } });
    const presetBlocked = screen.getByTestId("af-start-provider-blocked");
    expect(presetBlocked.getAttribute("data-block-code")).toBe("provider_disabled");
    expect(presetBlocked.getAttribute("data-provider")).toBe("codex");
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    expect(executeAf).not.toHaveBeenCalled();
  });

  it("evaluates helper resolution for agy-only runner providers and card restart without substitution", async () => {
    const baseCaps = (await createMockClient().getSnapshot()).runner.providers[0]?.capabilities;
    if (!baseCaps) throw new Error("missing capabilities");
    const agyOnlyRunner: ProviderInfo[] = [
      { id: "agy", displayName: "Antigravity", capabilities: baseCaps, models: [] },
    ];

    expect(
      resolveInitialAfStartProvider({
        presets: [],
        runnerProviders: agyOnlyRunner,
        disabledProviders: [],
      }),
    ).toBe("agy");

    expect(
      resolveInitialAfStartProvider({
        cardProvider: "antigravity",
        presets: [],
        runnerProviders: [],
        disabledProviders: [],
        providerDescriptors: [
          {
            id: "agy",
            aliases: ["antigravity"],
            enabled: true,
            capabilities: { af_coding_delegation: false },
          },
        ],
      }),
    ).toBe("agy");

    const claudeAndCodexRunner: ProviderInfo[] = [
      { id: "claude", displayName: "Claude", capabilities: baseCaps, models: [] },
      { id: "codex", displayName: "Codex", capabilities: baseCaps, models: [] },
    ];
    const allThreeRunner: ProviderInfo[] = [
      ...claudeAndCodexRunner,
      { id: "agy", displayName: "Antigravity", capabilities: baseCaps, models: [] },
    ];

    expect(
      evaluateAfStartProviderBlock({
        providerId: "agy",
        disabledProviders: [],
      })?.code,
    ).toBe("unknown_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "agy",
        disabledProviders: [],
        runnerProviders: agyOnlyRunner,
      })?.code,
    ).toBe("unsupported_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: ["claude"],
        runnerProviders: claudeAndCodexRunner,
        providerDescriptors: [
          { id: "claude", enabled: true, capabilities: { af_coding_delegation: true } },
          { id: "codex", enabled: true, capabilities: { af_coding_delegation: true } },
        ],
      })?.code,
    ).toBe("provider_disabled");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        runnerProviders: claudeAndCodexRunner,
        providerDescriptors: [
          { id: "claude", enabled: true, capabilities: { af_coding_delegation: true } },
          { id: "codex", enabled: true, capabilities: { af_coding_delegation: true } },
        ],
      }),
    ).toBeNull();
    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: [],
        runnerProviders: [],
      })?.code,
    ).toBe("unknown_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        runnerProviders: [],
      })?.code,
    ).toBe("unknown_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: [],
        runnerProviders: [],
      })?.code,
    ).toBe("no_eligible_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: ["claude", "codex", "agy"],
        runnerProviders: allThreeRunner,
      })?.code,
    ).toBe("all_providers_disabled");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: [],
        providerDescriptors: [
          { id: "claude", enabled: true, capabilities: { af_coding_delegation: false } },
        ],
      })?.code,
    ).toBe("unsupported_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "agy",
        disabledProviders: [],
        providerDescriptors: [
          { id: "agy", enabled: true, capabilities: { af_coding_delegation: true } },
        ],
      }),
    ).toBeNull();

    const omittedAndExplicitDescriptors = [
      { id: "claude", enabled: true, capabilities: {} },
      { id: "codex", enabled: true, capabilities: { af_coding_delegation: false } },
      { id: "agy", enabled: true, capabilities: {} },
    ];
    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: [],
        providerDescriptors: omittedAndExplicitDescriptors,
      })?.code,
    ).toBe("unsupported_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        providerDescriptors: omittedAndExplicitDescriptors,
      })?.code,
    ).toBe("unsupported_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "agy",
        disabledProviders: [],
        providerDescriptors: omittedAndExplicitDescriptors,
      })?.code,
    ).toBe("unsupported_af_coding_provider");

    expect(
      resolveInitialAfStartProvider({
        presets: [],
        runnerProviders: [],
        disabledProviders: [],
        providerDescriptors: omittedAndExplicitDescriptors,
      }),
    ).toBe("");

    expect(
      resolveInitialAfStartProvider({
        presets: [],
        runnerProviders: [],
        disabledProviders: ["claude"],
        providerDescriptors: omittedAndExplicitDescriptors,
      }),
    ).toBe("");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: ["claude"],
        providerDescriptors: omittedAndExplicitDescriptors,
      })?.code,
    ).toBe("no_eligible_af_coding_provider");
    expect(
      resolveInitialAfStartProvider({
        presets: [],
        runnerProviders: [],
        disabledProviders: ["claude", "codex"],
        providerDescriptors: omittedAndExplicitDescriptors,
      }),
    ).toBe("agy");

    const claudeDisabledExplicitDescriptors = [
      { id: "claude", enabled: true, capabilities: { af_coding_delegation: false } },
      { id: "codex", enabled: true, capabilities: { af_coding_delegation: true } },
      { id: "agy", enabled: true },
    ];
    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        providerDescriptors: claudeDisabledExplicitDescriptors,
      }),
    ).toBeNull();
    expect(
      resolveInitialAfStartProvider({
        presets: [],
        runnerProviders: [],
        disabledProviders: [],
        providerDescriptors: claudeDisabledExplicitDescriptors,
      }),
    ).toBe("codex");

    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: ["claude", "codex", "agy"],
        runnerProviders: allThreeRunner,
      })?.code,
    ).toBe("all_providers_disabled");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: ["agy"],
        executionMatrix: {
          claude: {
            session: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            bot: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            room: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            automation: {
              allowed: true,
              code: null,
              reason: null,
              effectiveAutonomy: "supervised",
            },
            workflow: {
              allowed: false,
              code: "policy_read_only",
              reason: "Read only",
              effectiveAutonomy: null,
            },
            swarm: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          },
          codex: {
            session: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            bot: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            room: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
            automation: {
              allowed: true,
              code: null,
              reason: null,
              effectiveAutonomy: "supervised",
            },
            workflow: {
              allowed: false,
              code: "policy_read_only",
              reason: "Read only",
              effectiveAutonomy: null,
            },
            swarm: { allowed: true, code: null, reason: null, effectiveAutonomy: "supervised" },
          },
          agy: {
            session: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
            bot: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
            room: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
            automation: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
            workflow: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
            swarm: {
              allowed: false,
              code: "provider_disabled",
              reason: "Disabled",
              effectiveAutonomy: null,
            },
          },
        },
      })?.code,
    ).toBe("no_eligible_af_coding_provider");
  });

  it("matches inheritance and block codes between AfStartDialog and AfWorkflowDialog for auto+agy, project=auto+agent, and all-disabled", async () => {
    const scenarios = [
      {
        projectDefault: "auto",
        agentDefault: "auto",
        disabled: ["claude", "codex"],
        expectedProvider: "agy",
        expectedCode: "unsupported_af_coding_provider",
        wfTestId: "af-wf-provider-agy-warning",
      },
      {
        projectDefault: "auto",
        agentDefault: "agy",
        disabled: [],
        expectedProvider: "agy",
        expectedCode: "unsupported_af_coding_provider",
        wfTestId: "af-wf-provider-agy-warning",
      },
      {
        projectDefault: "auto",
        agentDefault: "codex",
        disabled: [],
        expectedProvider: "codex",
        expectedCode: null,
        wfTestId: null,
      },
      {
        projectDefault: "auto",
        agentDefault: "auto",
        disabled: ["claude", "codex", "agy"],
        expectedProvider: "",
        expectedCode: "all_providers_disabled",
        wfTestId: "af-wf-provider-blocked",
      },
    ] as const;

    for (const scenario of scenarios) {
      const client = createMockClient();
      const snapshot = await buildSnapshot((base) => {
        const templateProject = base.projects[0];
        if (!templateProject) throw new Error("missing project fixture");
        const filtered = base.runner.providers.filter(
          (p) => p.id === "claude" || p.id === "codex" || p.id === "agy",
        );
        return {
          ...base,
          providers: defaultDescriptorsFor(filtered),
          runner: {
            ...base.runner,
            providers: filtered,
          },
          projects: [
            {
              ...templateProject,
              id: "proj-parity",
              defaultProvider: scenario.projectDefault,
            },
          ],
          settings: {
            ...base.settings,
            providers: {
              ...base.settings.providers,
              agent: {
                ...base.settings.providers.agent,
                provider: scenario.agentDefault,
              },
              disabled: [...scenario.disabled],
            },
          },
        };
      });
      vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
      vi.spyOn(client, "listAfCompositions").mockResolvedValue(
        makeCompositionsResponse("proj-parity"),
      );

      const startView = renderWithClient(
        <AfStartDialog
          projectId="proj-parity"
          card={null}
          busy={false}
          onOpenChange={() => {}}
          executeAf={vi.fn(async () => true)}
        />,
        client,
      );

      const providerSelect =
        await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
      await waitFor(() => {
        expect(providerSelect.value).toBe(scenario.expectedProvider);
      });
      if (scenario.expectedCode) {
        const blocked = screen.getByTestId("af-start-provider-blocked");
        expect(blocked.getAttribute("data-block-code")).toBe(scenario.expectedCode);
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
      } else {
        expect(screen.queryByTestId("af-start-provider-blocked")).toBeNull();
      }
      startView.unmount();

      const wfView = renderWithClient(
        <AfWorkflowDialog open projectId="proj-parity" onOpenChange={() => {}} />,
        client,
      );
      if (scenario.wfTestId) {
        const wfNotice = await screen.findByTestId(scenario.wfTestId);
        expect(wfNotice.getAttribute("data-block-code")).toBe(scenario.expectedCode);
        expect(wfNotice.getAttribute("data-provider")).toBe(scenario.expectedProvider);
      } else {
        const followBtn = await screen.findByTestId("af-wf-default-provider-follow");
        expect(followBtn.getAttribute("data-inherited-provider")).toBe(scenario.expectedProvider);
        expect(screen.queryByTestId("af-wf-provider-agy-warning")).toBeNull();
        expect(screen.queryByTestId("af-wf-provider-blocked")).toBeNull();
      }
      wfView.unmount();
    }
  });

  it("blocks start with zero side effects when server returns empty compositions, errors, or omits default core-stage1", async () => {
    const emptyClient = createMockClient();
    const emptyList = makeCompositionsResponse("proj-1");
    emptyList.builtins = [];
    emptyList.customs = [];
    vi.spyOn(emptyClient, "listAfCompositions").mockResolvedValue(emptyList);
    const executeEmpty = vi.fn(async () => true);

    const emptyView = renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeEmpty}
      />,
      emptyClient,
    );
    expect(await screen.findByTestId("af-start-no-compositions")).toBeTruthy();
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeEmpty).not.toHaveBeenCalled();
    emptyView.unmount();

    const errorClient = createMockClient();
    vi.spyOn(errorClient, "listAfCompositions").mockRejectedValue(
      new Error("compositions offline"),
    );
    const executeErr = vi.fn(async () => true);

    const errView = renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeErr}
      />,
      errorClient,
    );
    expect(await screen.findByTestId("af-start-compositions-error")).toBeTruthy();
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeErr).not.toHaveBeenCalled();
    errView.unmount();

    const restrictedClient = makeCodingMockClient();
    const restrictedList = makeCompositionsResponse("proj-1");
    restrictedList.builtins = restrictedList.builtins.filter((item) => item.id === "bugfix");
    vi.spyOn(restrictedClient, "listAfCompositions").mockResolvedValue(restrictedList);
    const executeRestricted = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeRestricted}
      />,
      restrictedClient,
    );
    const bugfixChip = await screen.findByTestId("af-start-flow-chip-bugfix");
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeRestricted).not.toHaveBeenCalled();

    fireEvent.click(bugfixChip);
    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Allowed bugfix" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Use server permitted workflow" },
    });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeRestricted).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({ composition: "bugfix" }),
        "작업을 시작했습니다.",
      );
    });
  });

  it("blocks submission while re-verifying cached compositions after server removal with zero side effects", async () => {
    const client = makeCodingMockClient();
    const initialList = makeCompositionsResponse("proj-stale");
    const updatedList = makeCompositionsResponse("proj-stale");
    updatedList.builtins = updatedList.builtins.filter((item) => item.id !== "bugfix");

    const deferred: { resolve: ((value: AfCompositionListResponse) => void) | null } = {
      resolve: null,
    };
    const listSpy = vi
      .spyOn(client, "listAfCompositions")
      .mockResolvedValueOnce(initialList)
      .mockImplementationOnce(
        () =>
          new Promise<AfCompositionListResponse>((resolve) => {
            deferred.resolve = resolve;
          }),
      );
    const executeAf = vi.fn(async () => true);

    const { queryClient } = renderWithClient(
      <AfStartDialog
        projectId="proj-stale"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const bugfixChip = await screen.findByTestId("af-start-flow-chip-bugfix");
    fireEvent.click(bugfixChip);
    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Stale composition test" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Must not submit while re-verifying" },
    });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );

    void queryClient.invalidateQueries({ queryKey: ["af-compositions", "proj-stale"] });

    await waitFor(() => {
      expect(listSpy).toHaveBeenCalledTimes(2);
      expect(screen.getByTestId("af-start-compositions-loading").textContent).toContain(
        "다시 확인하는 중",
      );
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    });

    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeAf).not.toHaveBeenCalled();

    deferred.resolve?.(updatedList);

    await waitFor(() => {
      expect(screen.queryByTestId("af-start-compositions-loading")).toBeNull();
      expect(screen.queryByTestId("af-start-flow-chip-bugfix")).toBeNull();
    });
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeAf).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("af-start-flow-chip-core-stage1"));
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({ composition: "core-stage1" }),
        "작업을 시작했습니다.",
      );
    });
  });

  it("never fabricates unlisted claude or codex when explicit server catalog contains only agy, or is empty", async () => {
    const agyOnlyCatalog = [
      { id: "agy", enabled: true, capabilities: { af_coding_delegation: false } },
    ] as const;

    expect(collectAuthoritativeProviders({ providerDescriptors: agyOnlyCatalog })).toEqual(["agy"]);
    expect(collectAuthoritativeProviders({ providerDescriptors: [] })).toEqual([]);
    expect(collectAuthoritativeProviders({})).toEqual([]);
    expect(
      resolveInitialAfStartProvider({
        presets: [],
        projectDefaultProvider: "auto",
        agentDefaultProvider: "auto",
        runnerProviders: [],
        disabledProviders: [],
      }),
    ).toBe("");

    expect(
      resolveInitialAfStartProvider({
        presets: [],
        projectDefaultProvider: "auto",
        agentDefaultProvider: "auto",
        runnerProviders: [],
        disabledProviders: [],
        providerDescriptors: agyOnlyCatalog,
      }),
    ).toBe("agy");

    expect(
      evaluateAfStartProviderBlock({
        providerId: "agy",
        disabledProviders: [],
        providerDescriptors: agyOnlyCatalog,
      })?.code,
    ).toBe("unsupported_af_coding_provider");

    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: [],
        providerDescriptors: agyOnlyCatalog,
      })?.code,
    ).toBe("unknown_provider");

    expect(
      evaluateAfStartProviderBlock({
        providerId: "codex",
        disabledProviders: [],
        providerDescriptors: agyOnlyCatalog,
      })?.code,
    ).toBe("unknown_provider");

    expect(
      resolveInitialAfStartProvider({
        presets: [],
        projectDefaultProvider: "auto",
        agentDefaultProvider: "auto",
        runnerProviders: [],
        disabledProviders: [],
        providerDescriptors: [],
      }),
    ).toBe("");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: [],
        providerDescriptors: [],
      })?.code,
    ).toBe("no_eligible_af_coding_provider");
    expect(
      evaluateAfStartProviderBlock({
        providerId: "claude",
        disabledProviders: [],
        providerDescriptors: [],
      })?.code,
    ).toBe("unknown_provider");

    expect(
      evaluateAfStartProviderBlock({
        providerId: "",
        disabledProviders: [],
        providerDescriptors: [
          { id: "agy", enabled: false, capabilities: { af_coding_delegation: false } },
        ],
      })?.code,
    ).toBe("all_providers_disabled");

    const client = createMockClient();
    const baseSnapshot = await buildSnapshot((base) => {
      const templateProject = base.projects[0];
      if (!templateProject) throw new Error("missing project fixture");
      return {
        ...base,
        runner: { ...base.runner, providers: [] },
        projects: [{ ...templateProject, id: "proj-agy-catalog", defaultProvider: "auto" }],
        settings: {
          ...base.settings,
          providers: {
            ...base.settings.providers,
            agent: { ...base.settings.providers.agent, provider: "auto" },
            disabled: [],
          },
        },
      };
    });
    const snapshotWithExplicitAgyOnly: Snapshot = {
      ...baseSnapshot,
      providers: agyOnlyCatalog.map((entry) => ({
        ...entry,
        capabilities: { ...entry.capabilities },
      })),
    };
    expect(readSnapshotProviderDescriptors(snapshotWithExplicitAgyOnly)).toEqual(agyOnlyCatalog);
    expect(readSnapshotProviderDescriptors({ ...baseSnapshot, providers: [] })).toEqual([]);
    expect(readSnapshotProviderDescriptors(baseSnapshot)).toBeUndefined();

    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshotWithExplicitAgyOnly);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeCompositionsResponse("proj-agy-catalog"),
    );
    const executeAf = vi.fn(async () => true);

    const startView = renderWithClient(
      <AfStartDialog
        projectId="proj-agy-catalog"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const select = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(select.value).toBe("agy");
    });
    const optionValues = Array.from(select.options).map((opt) => opt.value);
    expect(optionValues).toEqual(["agy"]);
    expect(optionValues).not.toContain("claude");
    expect(optionValues).not.toContain("codex");

    const blocked = screen.getByTestId("af-start-provider-blocked");
    expect(blocked.getAttribute("data-block-code")).toBe("unsupported_af_coding_provider");
    expect(blocked.getAttribute("data-provider")).toBe("agy");
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeAf).not.toHaveBeenCalled();
    startView.unmount();

    const wfView = renderWithClient(
      <AfWorkflowDialog open projectId="proj-agy-catalog" onOpenChange={() => {}} />,
      client,
    );
    const wfWarning = await screen.findByTestId("af-wf-provider-agy-warning");
    expect(wfWarning.getAttribute("data-block-code")).toBe("unsupported_af_coding_provider");
    expect(wfWarning.getAttribute("data-provider")).toBe("agy");

    expect(screen.queryByTestId("af-wf-default-provider-claude")).toBeNull();
    expect(screen.queryByTestId("af-wf-default-provider-codex")).toBeNull();
    wfView.unmount();
  });

  it("blocks submission when cached compositions refetch is paused offline (fetchStatus=paused) until fresh online response arrives", async () => {
    const client = makeCodingMockClient();
    const initialList = makeCompositionsResponse("proj-paused");
    const updatedList = makeCompositionsResponse("proj-paused");
    updatedList.builtins = updatedList.builtins.filter((item) => item.id !== "bugfix");

    const listSpy = vi
      .spyOn(client, "listAfCompositions")
      .mockResolvedValueOnce(initialList)
      .mockResolvedValueOnce(updatedList);
    const executeAf = vi.fn(async () => true);

    const firstView = renderWithClient(
      <AfStartDialog
        projectId="proj-paused"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    const bugfixChip = await screen.findByTestId("af-start-flow-chip-bugfix");
    fireEvent.click(bugfixChip);
    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Offline cached bugfix" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Must not submit paused cache" },
    });
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
    expect(listSpy).toHaveBeenCalledTimes(1);

    try {
      onlineManager.setOnline(false);
      void firstView.queryClient.invalidateQueries({
        queryKey: ["af-compositions", "proj-paused"],
      });

      await waitFor(() => {
        expect(
          firstView.queryClient.getQueryState(["af-compositions", "proj-paused"])?.fetchStatus,
        ).toBe("paused");
        expect(screen.getByTestId("af-start-compositions-paused")).toBeTruthy();
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
      });
      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
      expect(executeAf).not.toHaveBeenCalled();

      firstView.unmount();

      render(
        <ClientProvider client={client}>
          <QueryClientProvider client={firstView.queryClient}>
            <TooltipProvider>
              <AfStartDialog
                projectId="proj-paused"
                card={null}
                busy={false}
                onOpenChange={() => {}}
                executeAf={executeAf}
              />
            </TooltipProvider>
          </QueryClientProvider>
        </ClientProvider>,
      );

      await waitFor(() => {
        expect(
          firstView.queryClient.getQueryState(["af-compositions", "proj-paused"])?.fetchStatus,
        ).toBe("paused");
        expect(screen.getByTestId("af-start-compositions-paused")).toBeTruthy();
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
      });
      fireEvent.change(screen.getByTestId("af-task-title-input"), {
        target: { value: "Reopened offline" },
      });
      fireEvent.change(screen.getByTestId("af-task-desc-input"), {
        target: { value: "Still paused" },
      });
      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
      expect(executeAf).not.toHaveBeenCalled();
      expect(listSpy).toHaveBeenCalledTimes(1);

      onlineManager.setOnline(true);

      await waitFor(() => {
        expect(listSpy).toHaveBeenCalledTimes(2);
        expect(screen.queryByTestId("af-start-compositions-paused")).toBeNull();
        expect(screen.queryByTestId("af-start-flow-chip-bugfix")).toBeNull();
      });

      fireEvent.click(screen.getByTestId("af-start-flow-chip-core-stage1"));
      await waitFor(() =>
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(
          false,
        ),
      );
      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
      await waitFor(() => {
        expect(executeAf).toHaveBeenCalledWith(
          "start",
          expect.objectContaining({ composition: "core-stage1" }),
          "작업을 시작했습니다.",
        );
      });
    } finally {
      onlineManager.setOnline(true);
    }
  });

  it("blocks start submission when host/session is read-only or locked with zero side effects", async () => {
    const client = createMockClient();
    const snapshot = await buildSnapshot((base) => ({
      ...base,
      hostMode: "quarantine",
    }));
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeCompositionsResponse("proj-ro"));
    const executeAf = vi.fn(async () => true);

    renderWithClient(
      <AfStartDialog
        projectId="proj-ro"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAf}
      />,
      client,
    );

    expect(await screen.findByTestId("af-start-readonly-locked")).toBeTruthy();
    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Readonly blocked" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Must not start when read-only" },
    });
    const submit = screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit");
    expect(submit.disabled).toBe(true);
    fireEvent.click(submit);
    expect(executeAf).not.toHaveBeenCalled();
  });

  it("preserves snapshot.providers through createHttpClient -> Snapshot.parse -> AfStartDialog and AfWorkflowDialog for absent, empty, and restricted catalogs", async () => {
    const baseSnapshot = await buildSnapshot((base) => {
      const templateProject = base.projects[0];
      if (!templateProject) throw new Error("missing project fixture");
      return {
        ...base,
        runner: {
          ...base.runner,
          providers: base.runner.providers.filter((p) => p.id === "claude" || p.id === "codex"),
        },
        projects: [{ ...templateProject, id: "proj-http-parse", defaultProvider: "auto" }],
        settings: {
          ...base.settings,
          providers: {
            ...base.settings.providers,
            agent: { ...base.settings.providers.agent, provider: "auto" },
            disabled: [],
          },
        },
      };
    });

    const agyOnlyWirePayload = {
      ...baseSnapshot,
      providers: [
        {
          id: "agy",
          displayName: "Antigravity",
          aliases: ["antigravity"],
          enabled: true,
          capabilities: {
            reasoningEffort: true,
            routingTools: true,
            autoFallback: false,
            afCodingDelegation: false,
            readOnly: true,
          },
        },
      ],
    };

    const parsedAgyOnly = Snapshot.parse(agyOnlyWirePayload);
    expect(parsedAgyOnly.providers).toHaveLength(1);
    expect(parsedAgyOnly.providers?.[0]?.id).toBe("agy");
    expect(parsedAgyOnly.providers?.[0]?.capabilities?.afCodingDelegation).toBe(false);

    const startPosts: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(agyOnlyWirePayload);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsResponse("proj-http-parse"));
        }
        if (url.endsWith("/api/af/start")) {
          startPosts.push(url);
          return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
        }
        return Response.json({});
      }),
    );

    const httpClientAgy = createHttpClient("http://desk");
    const executeAgy = vi.fn(async () => true);
    const agyView = renderWithClient(
      <AfStartDialog
        projectId="proj-http-parse"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeAgy}
      />,
      httpClientAgy,
    );

    const agySelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(agySelect.value).toBe("agy");
    });
    expect(Array.from(agySelect.options).map((o) => o.value)).toEqual(["agy"]);
    expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
      "unsupported_af_coding_provider",
    );
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeAgy).not.toHaveBeenCalled();
    expect(startPosts).toHaveLength(0);
    agyView.unmount();

    const wfAgyView = renderWithClient(
      <AfWorkflowDialog open projectId="proj-http-parse" onOpenChange={() => {}} />,
      httpClientAgy,
    );
    const wfAgyNotice = await screen.findByTestId("af-wf-provider-agy-warning");
    expect(wfAgyNotice.getAttribute("data-block-code")).toBe("unsupported_af_coding_provider");
    expect(screen.queryByTestId("af-wf-default-provider-claude")).toBeNull();
    expect(screen.queryByTestId("af-wf-default-provider-codex")).toBeNull();
    wfAgyView.unmount();

    const emptyCatalogWirePayload = {
      ...baseSnapshot,
      providers: [],
    };
    const parsedEmpty = Snapshot.parse(emptyCatalogWirePayload);
    expect(parsedEmpty.providers).toEqual([]);

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(emptyCatalogWirePayload);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsResponse("proj-http-parse"));
        }
        return Response.json({});
      }),
    );

    const executeEmptyCatalog = vi.fn(async () => true);
    const emptyCatalogView = renderWithClient(
      <AfStartDialog
        projectId="proj-http-parse"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeEmptyCatalog}
      />,
      createHttpClient("http://desk"),
    );

    const emptySelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
        "no_eligible_af_coding_provider",
      );
    });
    expect(emptySelect.value).toBe("");
    expect(Array.from(emptySelect.options).map((o) => o.value)).toEqual([""]);
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeEmptyCatalog).not.toHaveBeenCalled();
    emptyCatalogView.unmount();

    const { providers: _omittedProviders, ...absentProvidersWirePayload } = agyOnlyWirePayload;
    const parsedAbsent = Snapshot.parse(absentProvidersWirePayload);
    expect(parsedAbsent.providers).toBeUndefined();

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(absentProvidersWirePayload);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsResponse("proj-http-parse"));
        }
        return Response.json({});
      }),
    );

    const absentWithRunnerView = renderWithClient(
      <AfStartDialog
        projectId="proj-http-parse"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={vi.fn(async () => true)}
      />,
      createHttpClient("http://desk"),
    );

    const absentSelect = await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(absentSelect.value).toBe("");
      expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
        "no_eligible_af_coding_provider",
      );
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    });
    expect(Array.from(absentSelect.options).map((o) => o.value)).toEqual(["", "claude", "codex"]);
    absentWithRunnerView.unmount();

    const absentNoRunnerWirePayload = {
      ...absentProvidersWirePayload,
      runner: { ...absentProvidersWirePayload.runner, providers: [] },
      executionMatrix: undefined,
    };
    const parsedAbsentNoRunner = Snapshot.parse(absentNoRunnerWirePayload);
    expect(parsedAbsentNoRunner.providers).toBeUndefined();

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(absentNoRunnerWirePayload);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsResponse("proj-http-parse"));
        }
        return Response.json({});
      }),
    );

    const executeNoRunner = vi.fn(async () => true);
    const noRunnerView = renderWithClient(
      <AfStartDialog
        projectId="proj-http-parse"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={executeNoRunner}
      />,
      createHttpClient("http://desk"),
    );

    await waitFor(() => {
      expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
        "no_eligible_af_coding_provider",
      );
    });
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    expect(executeNoRunner).not.toHaveBeenCalled();
    noRunnerView.unmount();

    const claudeDelegationOffWirePayload = {
      ...baseSnapshot,
      providers: [
        {
          id: "claude",
          enabled: true,
          capabilities: { afCodingDelegation: false },
        },
        {
          id: "codex",
          enabled: true,
          capabilities: { afCodingDelegation: true },
        },
      ],
    };
    const parsedDelegationOff = Snapshot.parse(claudeDelegationOffWirePayload);
    expect(parsedDelegationOff.providers?.[0]?.capabilities?.afCodingDelegation).toBe(false);
    expect(parsedDelegationOff.providers?.[1]?.capabilities?.afCodingDelegation).toBe(true);

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(claudeDelegationOffWirePayload);
        if (url.includes("/api/af/compositions")) {
          return Response.json(makeCompositionsResponse("proj-http-parse"));
        }
        return Response.json({});
      }),
    );

    const delegationOffView = renderWithClient(
      <AfStartDialog
        projectId="proj-http-parse"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={vi.fn(async () => true)}
      />,
      createHttpClient("http://desk"),
    );

    const delegationSelect =
      await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(delegationSelect.value).toBe("codex");
    });
    fireEvent.change(delegationSelect, { target: { value: "claude" } });
    expect(screen.getByTestId("af-start-provider-blocked").getAttribute("data-block-code")).toBe(
      "unsupported_af_coding_provider",
    );
    expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(true);
    delegationOffView.unmount();
  });
});

describe("C23 run.done authority vs worker self-report and failure/offline side effects (#834)", () => {
  it("refuses to show coding completion when worker self-reports DONE/READY_TO_MERGE/MERGED without run.done", async () => {
    const project = "proj-c23";
    const unverifiedState: AfProjectState = {
      id: project,
      path: "/repos/c23",
      prs: [
        {
          run: "run-fake-merged",
          sha: "abcdef1234567890",
          url: "https://github.com/org/repo/pull/10",
          merged: true,
        },
      ],
      cards: [
        {
          key: "card:self-done",
          origin: "card:self-done",
          run: "run-self-done",
          title: "Self-reported DONE task",
          card_state: "DONE",
        },
        {
          key: "card:self-ready",
          origin: "card:self-ready",
          run: "run-self-ready",
          title: "Self-reported READY_TO_MERGE task",
          card_state: "READY_TO_MERGE",
        },
        {
          key: "card:fake-merged",
          origin: "card:fake-merged",
          run: "run-fake-merged",
          title: "Self-reported MERGED task",
          card_state: "MERGED",
        },
        {
          key: "card:real-done",
          origin: "card:real-done",
          run: "run-real-done",
          title: "Ledger run.done task",
          card_state: "READY_TO_MERGE",
        },
      ],
      runs: [
        { run: "run-self-done", project, desired: "live", card_state: "DONE" },
        { run: "run-self-ready", project, desired: "live", card_state: "READY_TO_MERGE" },
        { run: "run-fake-merged", project, desired: "live", card_state: "MERGED" },
        { run: "run-real-done", project, desired: "done", card_state: "READY_TO_MERGE" },
      ],
    };
    const snapshot = await buildSnapshot((base) => ({
      ...base,
      af: {
        projects: [unverifiedState],
        cards: unverifiedState.cards,
        runs: unverifiedState.runs,
      },
    }));

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(snapshot)),
    );

    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const selfDoneCard = await screen.findByTestId("af-card-card:self-done");
    expect(selfDoneCard.getAttribute("data-state")).toBe("WORKING");
    expect(selfDoneCard.getAttribute("data-run-done")).toBe("false");
    expect(within(selfDoneCard).getByTestId("af-card-state").textContent).toBe("WORKING");
    expect(within(selfDoneCard).getByTestId("af-card-run-done-missing").textContent).toContain(
      "run.done 미확인",
    );
    expect(within(selfDoneCard).queryByTestId("af-action-publish")).toBeNull();
    expect(within(selfDoneCard).getByTestId("af-action-pause")).toBeTruthy();
    expect(within(selfDoneCard).getByTestId("af-action-abort")).toBeTruthy();

    const selfReadyCard = screen.getByTestId("af-card-card:self-ready");
    expect(selfReadyCard.getAttribute("data-state")).toBe("WORKING");
    expect(selfReadyCard.getAttribute("data-run-done")).toBe("false");
    expect(within(selfReadyCard).queryByTestId("af-action-publish")).toBeNull();

    const fakeMergedCard = screen.getByTestId("af-card-card:fake-merged");
    expect(fakeMergedCard.getAttribute("data-state")).toBe("WORKING");
    expect(fakeMergedCard.getAttribute("data-run-done")).toBe("false");
    expect(within(fakeMergedCard).queryByTestId("af-card-pr-link")).toBeNull();
    expect(within(fakeMergedCard).queryByTestId("af-action-restart")).toBeNull();
    expect(within(fakeMergedCard).getByTestId("af-action-abort")).toBeTruthy();

    const realDoneCard = screen.getByTestId("af-card-card:real-done");
    expect(realDoneCard.getAttribute("data-state")).toBe("READY_TO_MERGE");
    expect(realDoneCard.getAttribute("data-run-done")).toBe("true");
    expect(within(realDoneCard).queryByTestId("af-card-run-done-missing")).toBeNull();
    expect(within(realDoneCard).getByTestId("af-action-publish")).toBeTruthy();

    const filter = screen.getByTestId("af-task-state-filter");
    expect(within(filter).queryByRole("option", { name: /MERGED/ })).toBeNull();
    fireEvent.change(filter, { target: { value: "READY_TO_MERGE" } });
    expect(screen.getAllByTestId("af-card-state").map((el) => el.textContent)).toEqual([
      "READY_TO_MERGE",
    ]);
    expect(screen.getByTestId("af-card-card:real-done")).toBeTruthy();
    fireEvent.change(filter, { target: { value: "" } });
    const search = screen.getByTestId("af-task-search-input");
    fireEvent.change(search, { target: { value: "진행 중" } });
    expect(screen.getAllByTestId("af-card-run-done-missing")).toHaveLength(3);
    expect(screen.queryByTestId("af-card-card:real-done")).toBeNull();
    fireEvent.change(search, { target: { value: "" } });

    const target = resolvePinnedAbortTarget(project, {
      key: "card:fake-merged",
      run: "run-fake-merged",
      request_id: null,
    });
    if (!target) throw new Error("expected pinned abort target");
    const unknownBanner = {
      ...createRequestingBanner(target, 1, 1000),
      kind: "unknown" as const,
      reason: "network" as const,
      boardShowsNoIntent: false,
    };
    const reconciled = reconcileBannerWithBoard(
      unknownBanner,
      unverifiedState,
      snapshot.af,
      true,
      2000,
    );
    expect(reconciled.kind).toBe("unknown");
  });

  it("never promotes completion when runs=[] or desired is omitted, and aligns PR_OPEN + desired=live badge with blocked PR/merge actions", async () => {
    const project = "proj-unverified-missing";
    const missingRunsState: AfProjectState = {
      id: project,
      path: "/repos/missing-runs",
      prs: [
        {
          run: "run-pr-live",
          sha: "0123456789abcdef0123456789abcdef01234567",
          url: "https://github.com/org/repo/pull/77",
          merged: false,
        },
        {
          run: "run-merged-missing",
          sha: "fedcba9876543210fedcba9876543210fedcba98",
          url: "https://github.com/org/repo/pull/78",
          merged: true,
        },
      ],
      cards: [
        {
          key: "card:ready-no-run",
          origin: "card:ready-no-run",
          run: "run-ready-missing",
          title: "READY_TO_MERGE with empty runs",
          card_state: "READY_TO_MERGE",
        },
        {
          key: "card:merged-no-run",
          origin: "card:merged-no-run",
          run: "run-merged-missing",
          title: "MERGED with empty runs",
          card_state: "MERGED",
        },
        {
          key: "card:merged-no-desired",
          origin: "card:merged-no-desired",
          run: "run-merged-no-desired",
          title: "MERGED with omitted desired",
          card_state: "MERGED",
        },
        {
          key: "card:pr-open-live",
          origin: "card:pr-open-live",
          run: "run-pr-live",
          title: "PR_OPEN with desired live",
          card_state: "PR_OPEN",
        },
      ],
      runs: [
        { run: "run-merged-no-desired", project, card_state: "MERGED" },
        { run: "run-pr-live", project, desired: "live", card_state: "PR_OPEN" },
      ],
    };

    const snapshot = await buildSnapshot((base) => ({
      ...base,
      af: {
        projects: [missingRunsState],
        cards: missingRunsState.cards,
        runs: missingRunsState.runs,
      },
    }));

    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(snapshot)),
    );

    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const readyNoRun = await screen.findByTestId("af-card-card:ready-no-run");
    expect(readyNoRun.getAttribute("data-state")).toBe("WORKING");
    expect(readyNoRun.getAttribute("data-run-done")).toBe("false");
    expect(within(readyNoRun).getByTestId("af-card-state").textContent).toBe("WORKING");
    expect(within(readyNoRun).getByTestId("af-card-run-done-missing").textContent).toContain(
      "READY_TO_MERGE",
    );
    expect(within(readyNoRun).queryByTestId("af-action-publish")).toBeNull();

    const mergedNoRun = screen.getByTestId("af-card-card:merged-no-run");
    expect(mergedNoRun.getAttribute("data-state")).toBe("WORKING");
    expect(mergedNoRun.getAttribute("data-run-done")).toBe("false");
    expect(within(mergedNoRun).queryByTestId("af-card-pr-link")).toBeNull();
    expect(within(mergedNoRun).queryByTestId("af-action-restart")).toBeNull();

    const mergedNoDesired = screen.getByTestId("af-card-card:merged-no-desired");
    expect(mergedNoDesired.getAttribute("data-state")).toBe("WORKING");
    expect(mergedNoDesired.getAttribute("data-run-done")).toBe("false");
    expect(within(mergedNoDesired).queryByTestId("af-action-restart")).toBeNull();

    const prOpenLive = screen.getByTestId("af-card-card:pr-open-live");
    expect(prOpenLive.getAttribute("data-state")).toBe("WORKING");
    expect(prOpenLive.getAttribute("data-run-done")).toBe("false");
    expect(within(prOpenLive).getByTestId("af-card-state").textContent).toBe("WORKING");
    expect(within(prOpenLive).getByTestId("af-card-run-done-missing").textContent).toContain(
      "PR_OPEN",
    );
    expect(within(prOpenLive).queryByTestId("af-card-pr-link")).toBeNull();
    expect(within(prOpenLive).queryByTestId("af-action-merge")).toBeNull();
    expect(within(prOpenLive).getByTestId("af-action-pause")).toBeTruthy();
    expect(within(prOpenLive).getByTestId("af-action-abort")).toBeTruthy();

    for (const cardKey of ["card:merged-no-run", "card:merged-no-desired"] as const) {
      const card = missingRunsState.cards.find((c) => c.key === cardKey);
      if (!card) throw new Error(`missing card ${cardKey}`);
      const target = resolvePinnedAbortTarget(project, card);
      if (!target) throw new Error(`missing target ${cardKey}`);
      const banner = {
        ...createRequestingBanner(target, 1, 1000),
        kind: "unknown" as const,
        reason: "network" as const,
        boardShowsNoIntent: false,
      };
      expect(reconcileBannerWithBoard(banner, missingRunsState, snapshot.af, true, 2000).kind).toBe(
        "unknown",
      );
    }
  });

  it("does not cancel slow (>1.5s) snapshot fetches during live sync and eventually reflects run.done and permission changes", async () => {
    const project = "proj-slow-poll";
    const initialState: AfProjectState = {
      id: project,
      path: "/repos/slow-poll",
      cards: [
        {
          key: "card:slow-1",
          origin: "card:slow-1",
          run: "run-slow-1",
          title: "Slow poll task",
          card_state: "WORKING",
        },
      ],
      runs: [{ run: "run-slow-1", project, desired: "live", card_state: "WORKING" }],
    };
    const finalState: AfProjectState = {
      id: project,
      path: "/repos/slow-poll",
      cards: [
        {
          key: "card:slow-1",
          origin: "card:slow-1",
          run: "run-slow-1",
          title: "Slow poll task",
          card_state: "READY_TO_MERGE",
        },
      ],
      runs: [{ run: "run-slow-1", project, desired: "done", card_state: "READY_TO_MERGE" }],
    };

    const initialSnapshot = await buildSnapshot((base) => ({
      ...base,
      af: { projects: [initialState], cards: initialState.cards, runs: initialState.runs },
    }));
    const finalSnapshot = await buildSnapshot((base) => ({
      ...base,
      af: { projects: [finalState], cards: finalState.cards, runs: finalState.runs },
    }));

    let fetchCount = 0;
    let slowAborted = false;
    const slowHolder: { resolve: ((res: Response) => void) | null } = { resolve: null };

    vi.stubGlobal(
      "fetch",
      vi.fn((url: string, init?: RequestInit) => {
        if (!url.endsWith("/api/snapshot")) return Promise.resolve(Response.json({}));
        fetchCount += 1;
        if (fetchCount === 1) {
          return Promise.resolve(Response.json(initialSnapshot));
        }
        return new Promise<Response>((resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            slowAborted = true;
            reject(new DOMException("Aborted", "AbortError"));
          });
          slowHolder.resolve = resolve;
        });
      }),
    );

    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

      const card = await screen.findByTestId("af-card-card:slow-1");
      expect(within(card).getByTestId("af-card-state").textContent).toBe("WORKING");
      expect(fetchCount).toBe(1);

      await vi.advanceTimersByTimeAsync(1_600);
      expect(fetchCount).toBe(2);

      await vi.advanceTimersByTimeAsync(3_500);
      expect(slowAborted).toBe(false);
      expect(fetchCount).toBe(2);

      useConnectionStore.setState({ hostMode: "quarantine" });
      slowHolder.resolve?.(Response.json(finalSnapshot));

      await waitFor(() => {
        expect(screen.getByTestId("af-card-card:slow-1").getAttribute("data-run-done")).toBe(
          "true",
        );
        expect(
          within(screen.getByTestId("af-card-card:slow-1")).getByTestId("af-card-state")
            .textContent,
        ).toBe("READY_TO_MERGE");
        expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows run.done missing notice in AfRunPanel when run.desired is live despite card_state DONE", () => {
    const client = createMockClient();
    const first = renderWithClient(
      <AfRunPanel
        run={{ run: "run-1", project: "proj-1", desired: "live", card_state: "DONE" }}
        projectId="proj-1"
        onClose={() => {}}
      />,
      client,
    );

    const panel = screen.getByTestId("af-run-panel");
    expect(panel.getAttribute("data-state")).toBe("WORKING");
    expect(panel.getAttribute("data-run-done")).toBe("false");
    expect(screen.getByTestId("af-run-panel-state").textContent).toBe("WORKING");
    expect(screen.getByTestId("af-run-done-missing").textContent).toContain("run.done 원장 기록");

    first.unmount();

    renderWithClient(
      <AfRunPanel
        run={{ run: "run-1", project: "proj-1", desired: "done", card_state: "READY_TO_MERGE" }}
        projectId="proj-1"
        onClose={() => {}}
      />,
      client,
    );

    const donePanel = screen.getByTestId("af-run-panel");
    expect(donePanel.getAttribute("data-state")).toBe("READY_TO_MERGE");
    expect(donePanel.getAttribute("data-run-done")).toBe("true");
    expect(screen.getByTestId("af-run-panel-state").textContent).toBe("READY_TO_MERGE");
    expect(screen.queryByTestId("af-run-done-missing")).toBeNull();
  });

  it("blocks board mutations offline with zero side effects and reports HTTP 403 permission refusal on resume without faking state", async () => {
    const project = "proj-locks";
    const state: AfProjectState = {
      id: project,
      path: "/repos/locks",
      cards: [
        {
          key: "card:paused",
          origin: "card:paused",
          run: "run-paused",
          title: "Paused task",
          card_state: "PAUSED",
        },
      ],
      runs: [{ run: "run-paused", project, desired: "paused", card_state: "PAUSED" }],
    };
    const snapshot = await buildSnapshot((base) => ({
      ...base,
      af: { projects: [state], cards: state.cards, runs: state.runs },
    }));
    const errorToast = vi.spyOn(toast, "error");
    const opCalls: string[] = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        opCalls.push(url);
        return Response.json(
          { error: { code: "forbidden", message: "Permission revoked" } },
          { status: 403 },
        );
      }),
    );

    useConnectionStore.setState({ disconnected: true });
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const row = within(await screen.findByTestId("af-card-card:paused"));
    expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
    expect(row.getByTestId<HTMLButtonElement>("af-action-resume").disabled).toBe(true);
    expect(row.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(true);

    fireEvent.click(row.getByTestId("af-action-resume"));
    fireEvent.click(row.getByTestId("af-action-abort"));
    expect(opCalls).toHaveLength(0);

    useConnectionStore.setState({ disconnected: false });
    await waitFor(() => {
      expect(row.getByTestId<HTMLButtonElement>("af-action-resume").disabled).toBe(false);
    });

    fireEvent.click(row.getByTestId("af-action-resume"));
    await waitFor(() => {
      expect(opCalls).toHaveLength(1);
      expect(errorToast).toHaveBeenCalledWith("조작 실패", { description: "Permission revoked" });
      expect(screen.getByTestId("af-board-readonly-banner")).toBeTruthy();
      expect(screen.getByTestId<HTMLButtonElement>("af-action-new-task").disabled).toBe(true);
      expect(row.getByTestId<HTMLButtonElement>("af-action-resume").disabled).toBe(true);
      expect(row.getByTestId<HTMLButtonElement>("af-action-abort").disabled).toBe(true);
    });
    fireEvent.click(row.getByTestId("af-action-resume"));
    expect(opCalls).toHaveLength(1);
    expect(row.getByTestId("af-card-state").textContent).toBe("PAUSED");
  });
});
