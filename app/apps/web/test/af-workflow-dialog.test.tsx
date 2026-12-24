import { AF_BUILTIN_COMPOSITION_SEEDS, type AfCompositionListResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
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
});
