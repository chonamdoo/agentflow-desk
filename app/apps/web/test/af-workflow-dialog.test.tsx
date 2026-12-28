import { AF_BUILTIN_COMPOSITION_SEEDS, type AfCompositionListResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfStartDialog } from "@/components/af/af-start-dialog";
import { AfWorkflowDialog } from "@/components/af/af-workflow-dialog";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makeListResponse(
  overrides: Partial<AfCompositionListResponse> = {},
): AfCompositionListResponse {
  return {
    project: "proj-1",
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
      ...(seed.cloneYaml ? { cloneYaml: seed.cloneYaml } : {}),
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
    ...overrides,
  };
}

const CUSTOM_YAML = [
  "id: team-flow",
  "version: 1",
  "kind: graph",
  "# preserve this comment",
  "entry: spec",
  "nodes:",
  "  spec:   {kind: spec, phase: spec_pending}",
  "  work:   {kind: agent_step, phase: executing, prompt_ref: prompts/work.md, collector: true, rounds_max: 3}",
  "  review: {kind: review, phase: verifying, scope: run, min_approvals: 2}",
  "  done:   {kind: done, disposition: pr}",
  "routes:",
  "  spec:   {baselined: work}",
  "  work:   {exited: review}",
  "  review: {approve: done, request-changes: work}",
  "",
].join("\n");

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("AfWorkflowDialog and entry points", () => {
  it("preserves exact raw YAML bytes across no-op tab switches and locks stage form on YAML syntax error", async () => {
    const customItem = {
      id: "team-flow",
      selector: ".agent-flow/compositions/team-flow.yaml",
      source: "custom" as const,
      readOnly: false,
      cloneable: true,
      label: "team-flow",
      summary: "4단계 사용자 정의 작업 흐름 (PR 완료)",
      disposition: "pr" as const,
      relPath: ".agent-flow/compositions/team-flow.yaml",
      yaml: CUSTOM_YAML,
      sha256: "b".repeat(64),
      valid: true,
      errors: [],
      hasActiveRun: false,
    };

    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({ customs: [customItem] }),
    );

    renderWithClient(<AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />, client);

    expect(await screen.findByTestId("af-workflow-immutability-notice")).toBeTruthy();
    expect(screen.getByText("변경한 흐름은 다음 작업부터 적용됩니다.")).toBeTruthy();
    const modelSummary = await screen.findByTestId("af-workflow-model-summary");
    expect(modelSummary.textContent).toContain("프로바이더");
    expect(modelSummary.textContent).not.toContain("공급자");

    const yamlTab = screen.getByTestId("af-workflow-tab-yaml");
    const stagesTab = screen.getByTestId("af-workflow-tab-stages");

    fireEvent.click(yamlTab);
    const textarea = screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea");
    expect(textarea.value).toBe(CUSTOM_YAML);
    expect(screen.getByTestId("af-yaml-header").textContent).toContain("team-flow.yaml");
    expect(screen.getByTestId("af-yaml-header").textContent).toContain("편집 가능");
    expect(screen.getByTestId("af-yaml-header").textContent).toContain(
      ".agent-flow/compositions/team-flow.yaml",
    );

    fireEvent.click(stagesTab);
    expect(screen.getByTestId("af-workflow-stages")).toBeTruthy();
    fireEvent.click(yamlTab);
    const remountedTextarea = screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea");
    expect(remountedTextarea.value).toBe(CUSTOM_YAML);

    fireEvent.change(remountedTextarea, {
      target: { value: "id: team-flow\nnodes:\n  work: {kind: spec\n" },
    });
    fireEvent.click(stagesTab);
    expect(screen.getByTestId("af-workflow-yaml-syntax-error")).toBeTruthy();
    expect(screen.queryByTestId("af-workflow-stages")).toBeNull();
  });

  it("supports cloning, stage reorder/inspector edits, cycle one-click fix, save 409 conflict & reload, and kit upgrade", async () => {
    const client = createMockClient();
    const listMock = vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({
        kit: {
          version: "1.0.0",
          capabilities: ["afdesk/4"],
          supportsCustomWorkflows: false,
          differsFromMachine: true,
        },
        hasLiveRuns: true,
        activeRunCount: 2,
      }),
    );
    const afOpSpy = vi
      .spyOn(client, "afOp")
      .mockResolvedValue({ code: 0, stdout: "", stderr: "", timedOut: false });

    renderWithClient(<AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />, client);

    const upgradeBanner = await screen.findByTestId("af-workflow-kit-upgrade-banner");
    expect(upgradeBanner).toBeTruthy();
    fireEvent.click(screen.getByTestId("af-workflow-upgrade-kit"));
    await waitFor(() => expect(afOpSpy).toHaveBeenCalledWith("install", { project: "proj-1" }));
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-workflow-check").disabled).toBe(false),
    );

    fireEvent.click(screen.getByTestId("af-workflow-clone-core-stage1"));
    expect(screen.getByTestId<HTMLInputElement>("af-workflow-id-input").value).toBe(
      "custom-core-stage1",
    );

    fireEvent.click(screen.getByTestId("af-stage-down-plan"));
    fireEvent.click(screen.getByTestId("af-workflow-stage-work"));
    const collectorSwitch = screen.getByTestId("af-inspector-collector");
    fireEvent.click(collectorSwitch);
    expect(screen.queryByTestId("af-inspector-rounds-max")).toBeNull();

    vi.spyOn(client, "checkAfComposition")
      .mockResolvedValueOnce({
        ok: false,
        errors: [
          {
            code: "V07",
            path: "routes.verify.fail",
            message: "Forward cycle to non-collector node work",
            cycle: ["work", "verify"],
          },
        ],
      })
      .mockResolvedValueOnce({
        ok: true,
        errors: [],
        nodes: [{ name: "work", kind: "agent_step", collector: true, params: {} }],
        edges: [],
      });

    fireEvent.click(screen.getByTestId("af-workflow-check"));
    const fixBtn = await screen.findByTestId("af-workflow-fix-cycle");
    fireEvent.click(fixBtn);
    await waitFor(() => {
      expect(screen.getByTestId("af-workflow-check-result").textContent).toContain(
        "검사를 통과했습니다",
      );
    });

    const saveSpy = vi.spyOn(client, "saveAfComposition").mockRejectedValueOnce(
      new (await import("@/lib/api")).ApiRequestError(409, "composition_conflict", "conflict", {
        currentSha256: "c".repeat(64),
      }),
    );

    fireEvent.click(screen.getByTestId("af-workflow-save"));
    expect(await screen.findByTestId("af-workflow-conflict-banner")).toBeTruthy();
    expect(saveSpy).toHaveBeenCalledTimes(1);

    const callsBeforeReload = listMock.mock.calls.length;
    listMock.mockResolvedValueOnce(makeListResponse());
    fireEvent.click(screen.getByTestId("af-workflow-conflict-reload"));
    await waitFor(() => expect(listMock.mock.calls.length).toBeGreaterThan(callsBeforeReload));

    const diag = screen.getByTestId<HTMLDetailsElement>("af-workflow-diagnostics");
    expect(diag.open).toBe(false);
    expect(diag.textContent).toContain("문제 해결 정보");
  });

  it("saves and resets per-workflow default provider/model/effort without overwriting unsaved YAML drafts", async () => {
    const customItem = {
      id: "team-flow",
      selector: ".agent-flow/compositions/team-flow.yaml",
      source: "custom" as const,
      readOnly: false,
      cloneable: true,
      label: "team-flow",
      summary: "4단계 사용자 정의 작업 흐름 (PR 완료)",
      disposition: "pr" as const,
      relPath: ".agent-flow/compositions/team-flow.yaml",
      yaml: CUSTOM_YAML,
      sha256: "b".repeat(64),
      valid: true,
      errors: [],
      hasActiveRun: false,
    };

    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    vi.spyOn(client, "getSnapshot").mockResolvedValue(baseSnapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({ customs: [customItem] }),
    );
    const updateSpy = vi.spyOn(client, "updateSettings");

    const { queryClient } = renderWithClient(
      <AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />,
      client,
    );

    await screen.findByTestId("af-workflow-model-summary");
    await waitFor(() => {
      expect(queryClient.getQueryData(["snapshot"])).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("af-workflow-item-core-stage1"));
    fireEvent.click(screen.getByTestId("af-wf-default-provider-codex"));
    fireEvent.change(screen.getByTestId("af-wf-default-model-select"), {
      target: { value: "gpt-6.1-sol" },
    });
    fireEvent.change(screen.getByTestId("af-wf-default-effort-select"), {
      target: { value: "high" },
    });
    fireEvent.click(screen.getByTestId("af-wf-default-save"));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        af: {
          workflowDefaults: {
            "core-stage1": {
              provider: "codex",
              model: "gpt-6.1-sol",
              effort: "high",
            },
          },
        },
      });
    });

    await waitFor(() => {
      expect(screen.getByTestId("af-workflow-item-model-core-stage1").textContent).toContain(
        "Codex · gpt-6.1-sol",
      );
    });

    fireEvent.click(screen.getByTestId("af-workflow-item-team-flow"));
    fireEvent.click(screen.getByTestId("af-workflow-tab-yaml"));
    const yamlBox = screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea");
    const unsavedYaml = `${CUSTOM_YAML}\n# unsaved draft line\n`;
    fireEvent.change(yamlBox, { target: { value: unsavedYaml } });
    fireEvent.click(screen.getByTestId("af-workflow-tab-stages"));

    fireEvent.click(screen.getByTestId("af-wf-default-provider-claude"));
    fireEvent.change(screen.getByTestId("af-wf-default-model-select"), {
      target: { value: "opus" },
    });
    fireEvent.click(screen.getByTestId("af-wf-default-save"));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        af: {
          workflowDefaults: {
            "team-flow": {
              provider: "claude",
              model: "opus",
              effort: null,
            },
          },
        },
      });
    });

    fireEvent.click(screen.getByTestId("af-workflow-tab-yaml"));
    expect(screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea").value).toBe(
      unsavedYaml,
    );

    fireEvent.click(screen.getByTestId("af-workflow-tab-stages"));
    fireEvent.click(screen.getByTestId("af-wf-default-reset"));

    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        af: {
          workflowDefaults: {
            "team-flow": null,
          },
        },
      });
    });

    await waitFor(() => {
      expect(screen.queryByTestId("af-workflow-item-model-team-flow")).toBeNull();
    });
  });

  it("shows stored min_approvals: 3 and sends identical text on check and save without lowering it", async () => {
    const threeYaml = CUSTOM_YAML.replace("min_approvals: 2", "min_approvals: 3");
    const customItem = {
      id: "team-flow",
      selector: ".agent-flow/compositions/team-flow.yaml",
      source: "custom" as const,
      readOnly: false,
      cloneable: true,
      label: "team-flow",
      summary: "4단계 사용자 정의 작업 흐름 (PR 완료)",
      disposition: "pr" as const,
      relPath: ".agent-flow/compositions/team-flow.yaml",
      yaml: threeYaml,
      sha256: "b".repeat(64),
      valid: true,
      errors: [],
      hasActiveRun: false,
    };

    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({ customs: [customItem] }),
    );
    const checkSpy = vi.spyOn(client, "checkAfComposition").mockResolvedValue({
      ok: true,
      errors: [],
    });
    const saveSpy = vi.spyOn(client, "saveAfComposition").mockResolvedValue({
      id: "team-flow",
      selector: ".agent-flow/compositions/team-flow.yaml",
      relPath: ".agent-flow/compositions/team-flow.yaml",
      sha256: "c".repeat(64),
      check: { ok: true, errors: [] },
    });

    renderWithClient(<AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />, client);

    const reviewRow = await screen.findByTestId("af-workflow-stage-review");
    fireEvent.click(within(reviewRow).getByRole("button", { name: /코드 리뷰/ }));
    const approvals = screen.getByTestId<HTMLSelectElement>("af-inspector-min-approvals");
    expect(approvals.value).toBe("3");
    expect([...approvals.options].map((option) => option.value)).toEqual(["2", "3"]);

    fireEvent.click(screen.getByTestId("af-workflow-check"));
    await waitFor(() => expect(checkSpy).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByTestId("af-workflow-save"));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));

    const checkedYaml = checkSpy.mock.calls[0]?.[1];
    const savedYaml = saveSpy.mock.calls[0]?.[2]?.yaml;
    expect(checkedYaml).toBe(threeYaml);
    expect(savedYaml).toBe(threeYaml);
    expect(savedYaml).toBe(checkedYaml);
  });

  it("supports claude, codex, agy, and future-provider-x in default/custom workflows via snapshot.providers descriptors", async () => {
    const customSelector = ".agent-flow/compositions/team-flow.yaml";
    const customItem = {
      id: "team-flow",
      selector: customSelector,
      source: "custom" as const,
      readOnly: false,
      cloneable: true,
      label: "team-flow",
      summary: "4단계 사용자 정의 작업 흐름 (PR 완료)",
      disposition: "pr" as const,
      relPath: customSelector,
      yaml: CUSTOM_YAML,
      sha256: "b".repeat(64),
      valid: true,
      errors: [],
      hasActiveRun: false,
    };

    const fourDescriptors = [
      {
        id: "claude",
        displayName: "Claude",
        aliases: ["claude-code"],
        enabled: true,
        usageMode: "per_turn_delta",
        models: [{ id: "opus", label: "Opus", efforts: ["low", "high"] as const }],
        capabilities: { afCodingDelegation: true },
      },
      {
        id: "codex",
        displayName: "Codex",
        enabled: true,
        usageMode: "per_turn_delta",
        models: [{ id: "gpt-6.1-sol", label: "GPT 6.1", efforts: ["medium", "high"] as const }],
        capabilities: { afCodingDelegation: true },
      },
      {
        id: "agy",
        displayName: "Antigravity",
        aliases: ["antigravity"],
        enabled: true,
        usageMode: "deduplicated_acp_session",
        models: [{ id: "gemini-3-pro", label: "Gemini 3 Pro", efforts: ["high"] as const }],
        capabilities: { afCodingDelegation: true },
      },
      {
        id: "future-provider-x",
        displayName: "Future X",
        aliases: ["future-x"],
        enabled: true,
        usageMode: "per_turn_delta",
        defaultModel: "fx-default-1",
        efforts: ["low", "high"] as const,
        capabilities: { afCodingDelegation: true },
      },
    ];

    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const snapshot = {
      ...baseSnapshot,
      providers: fourDescriptors.map((entry) => ({
        ...entry,
        ...(entry.models
          ? { models: entry.models.map((m) => ({ ...m, efforts: [...m.efforts] })) }
          : {}),
        ...(entry.efforts ? { efforts: [...entry.efforts] } : {}),
        ...(entry.aliases ? { aliases: [...entry.aliases] } : {}),
      })),
      runner: {
        ...baseSnapshot.runner,
        providers: [],
      },
      settings: {
        ...baseSnapshot.settings,
        af: {
          ...baseSnapshot.settings.af,
          workflowDefaults: {
            "core-stage1": {
              provider: "antigravity",
              model: "gemini-3-pro",
              effort: "high" as const,
            },
            "team-flow": {
              provider: "future-x",
              model: "fx-default-1",
              effort: "low" as const,
            },
          },
        },
      },
    };
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({ customs: [customItem] }),
    );
    const updateSpy = vi.spyOn(client, "updateSettings");

    const wfView = renderWithClient(
      <AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />,
      client,
    );

    await screen.findByTestId("af-workflow-model-summary");
    for (const [id, label] of [
      ["claude", "Claude"],
      ["codex", "Codex"],
      ["agy", "Antigravity"],
      ["future-provider-x", "Future X"],
    ] as const) {
      expect(screen.getByTestId(`af-wf-default-provider-${id}`).textContent).toBe(label);
    }

    fireEvent.click(screen.getByTestId("af-workflow-item-core-stage1"));
    await waitFor(() => {
      expect(screen.getByTestId("af-workflow-item-model-core-stage1").textContent).toContain(
        "Antigravity · gemini-3-pro",
      );
    });
    expect(screen.getByTestId("af-workflow-item-model-team-flow").textContent).toContain(
      "Future X · fx-default-1",
    );

    fireEvent.click(screen.getByTestId("af-wf-default-provider-future-provider-x"));
    await waitFor(() => {
      expect(screen.getByTestId<HTMLSelectElement>("af-wf-default-model-select").value).toBe("");
    });
    fireEvent.change(screen.getByTestId("af-wf-default-model-select"), {
      target: { value: "fx-default-1" },
    });
    fireEvent.change(screen.getByTestId("af-wf-default-effort-select"), {
      target: { value: "high" },
    });
    fireEvent.click(screen.getByTestId("af-wf-default-save"));
    await waitFor(() => {
      expect(updateSpy).toHaveBeenCalledWith({
        af: {
          workflowDefaults: {
            "core-stage1": {
              provider: "future-provider-x",
              model: "fx-default-1",
              effort: "high",
            },
          },
        },
      });
    });
    wfView.unmount();

    const executeAf = vi.fn(async () => true);
    const startView = renderWithClient(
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
      expect(Array.from(providerSelect.options).map((o) => o.value)).toEqual([
        "claude",
        "codex",
        "agy",
        "future-provider-x",
      ]);
      expect(providerSelect.value).toBe("agy");
    });
    expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe(
      "gemini-3-pro",
    );
    expect(screen.queryByTestId("af-start-provider-blocked")).toBeNull();
    fireEvent.change(screen.getByTestId("af-task-title-input"), { target: { value: "AGY run" } });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Default workflow on agy" },
    });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({
          provider: "agy",
          model: "gemini-3-pro",
          effort: "worker=high",
          managed: true,
          composition: "core-stage1",
        }),
        "작업을 시작했습니다.",
      );
    });

    fireEvent.click(screen.getByTestId("af-start-flow-chip-team-flow"));
    await waitFor(() => {
      expect(providerSelect.value).toBe("future-provider-x");
      expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe(
        "fx-default-1",
      );
      expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").value).toBe("low");
    });
    expect(screen.queryByTestId("af-start-provider-blocked")).toBeNull();
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({
          provider: "future-provider-x",
          model: "fx-default-1",
          effort: "worker=low",
          managed: true,
          composition: customSelector,
        }),
        "작업을 시작했습니다.",
      );
    });

    startView.unmount();

    const restrictedClient = createMockClient();
    vi.spyOn(restrictedClient, "getSnapshot").mockResolvedValue({
      ...snapshot,
      providers: snapshot.providers.map((entry) =>
        entry.id === "future-provider-x"
          ? { ...entry, capabilities: { afCodingDelegation: false } }
          : entry,
      ),
    });
    vi.spyOn(restrictedClient, "listAfCompositions").mockResolvedValue(
      makeListResponse({ customs: [customItem] }),
    );
    const blockedExecute = vi.fn(async () => true);
    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={blockedExecute}
      />,
      restrictedClient,
    );
    const restrictedSelect =
      await screen.findByTestId<HTMLSelectElement>("af-task-provider-select");
    await waitFor(() => {
      expect(restrictedSelect.value).toBe("agy");
    });
    fireEvent.change(restrictedSelect, { target: { value: "future-provider-x" } });
    const blockedNotice = await screen.findByTestId("af-start-provider-blocked");
    expect(blockedNotice.getAttribute("data-block-code")).toBe("unsupported_af_coding_provider");
    expect(blockedNotice.getAttribute("data-provider")).toBe("future-provider-x");
    expect(blockedExecute).not.toHaveBeenCalled();
  });

  it("clones doc-stage1 from cloneYaml while viewing built-in yaml and warns on afdesk/5-only kit for custom report workflows", async () => {
    const docStage1 = AF_BUILTIN_COMPOSITION_SEEDS.find((seed) => seed.id === "doc-stage1");
    if (!docStage1?.cloneYaml) throw new Error("missing doc-stage1 cloneYaml fixture");
    const customReport = {
      id: "team-report",
      selector: ".agent-flow/compositions/team-report.yaml",
      source: "custom" as const,
      readOnly: false,
      cloneable: true,
      label: "team-report",
      summary: "5단계 사용자 정의 작업 흐름 (보고서 완료)",
      disposition: "report" as const,
      relPath: ".agent-flow/compositions/team-report.yaml",
      yaml: docStage1.cloneYaml.replace("id: doc-stage1", "id: team-report"),
      sha256: "c".repeat(64),
      valid: true,
      errors: [],
      hasActiveRun: false,
    };

    const client = createMockClient();
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse({
        kit: {
          version: "2.0.0",
          capabilities: ["afdesk/5"],
          supportsCustomWorkflows: true,
          supportsCustomReportWorkflows: false,
          differsFromMachine: true,
        },
        customs: [customReport],
      }),
    );

    renderWithClient(<AfWorkflowDialog open projectId="proj-1" onOpenChange={() => {}} />, client);

    const upgradeBanner = await screen.findByTestId("af-workflow-kit-upgrade-banner");
    expect(upgradeBanner.textContent).toContain("afdesk/12");

    fireEvent.click(screen.getByTestId("af-workflow-item-doc-stage1"));
    fireEvent.click(screen.getByTestId("af-workflow-tab-yaml"));
    expect(screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea").value).not.toContain(
      "doc_gates: true",
    );

    fireEvent.click(screen.getByTestId("af-workflow-clone-doc-stage1"));
    expect(screen.getByTestId<HTMLInputElement>("af-workflow-id-input").value).toBe(
      "custom-doc-stage1",
    );
    fireEvent.click(screen.getByTestId("af-workflow-tab-yaml"));
    expect(screen.getByTestId<HTMLTextAreaElement>("af-workflow-yaml-textarea").value).toContain(
      "doc_gates: true",
    );
  });
});
