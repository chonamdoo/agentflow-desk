import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  type AfCompositionListResponse,
  type AfProjectState,
  type ProviderInfo,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import {
  AfStartDialog,
  isAfStartAcceptedModel,
  resolveAfProviderModels,
} from "@/components/af/af-start-dialog";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

function makeListResponse(
  customs: AfCompositionListResponse["customs"] = [],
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
    customs,
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("AfStartDialog custom workflows, model/effort, and structured refusals", () => {
  it("loads compositions, previews stages, and sends selected custom composition + worker model/effort + managed", async () => {
    const client = createMockClient();
    const customSelector = ".agent-flow/compositions/fast-flow.yaml";
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse([
        {
          id: "fast-flow",
          selector: customSelector,
          source: "custom",
          readOnly: false,
          cloneable: true,
          label: "fast-flow",
          summary: "3단계 사용자 정의 작업 흐름 (PR 완료)",
          disposition: "pr",
          relPath: customSelector,
          yaml: "id: fast-flow\nversion: 1\nkind: graph\nentry: work\nnodes: {}\nroutes: {}\n",
          sha256: "b".repeat(64),
          valid: true,
          errors: [],
          nodesSummary: [
            { name: "work", kind: "agent_step", collector: true },
            { name: "verify", kind: "verify", collector: false },
            { name: "done", kind: "done", collector: false },
          ],
          hasActiveRun: false,
        },
      ]),
    );
    const executeAf = vi.fn(async () => true);
    const onEditWorkflow = vi.fn();

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        onEditWorkflow={onEditWorkflow}
        executeAf={executeAf}
      />,
      client,
    );

    const compSelect = await screen.findByTestId<HTMLSelectElement>("af-task-composition-select");
    await waitFor(() => {
      expect(within(compSelect).getByRole("option", { name: "fast-flow" })).toBeTruthy();
    });

    fireEvent.change(compSelect, { target: { value: customSelector } });
    expect(screen.getByTestId("af-start-composition-preview").textContent).toContain(
      "에이전트 작업",
    );

    fireEvent.click(screen.getByTestId("af-start-edit-workflow"));
    expect(onEditWorkflow).toHaveBeenCalledWith("fast-flow");

    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Custom flow run" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Execute custom workflow" },
    });

    const effortSelect = screen.getByTestId<HTMLSelectElement>("af-task-effort-select");
    expect(effortSelect.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("af-task-model-select"), {
      target: { value: "sonnet" },
    });
    expect(effortSelect.disabled).toBe(false);
    fireEvent.change(effortSelect, { target: { value: "high" } });

    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({
          project: "proj-1",
          title: "Custom flow run",
          task: "Execute custom workflow",
          provider: "claude",
          composition: customSelector,
          model: "worker=sonnet",
          effort: "worker=high",
          managed: true,
        }),
        "작업을 시작했습니다.",
      );
    });
  });

  it("renders structured 422 composition_invalid and 409 kit_too_old refusal banners with one-click actions", async () => {
    const projectState: AfProjectState = {
      id: "proj-1",
      path: "/repos/proj-1",
      runs: [],
      cards: [],
    };
    const baseSnapshot = await createMockClient().getSnapshot();
    const snapshot = {
      ...baseSnapshot,
      af: { projects: [projectState], cards: [], runs: [] },
    };

    const startMock = vi
      .fn()
      .mockImplementationOnce(() =>
        Response.json(
          {
            error: { code: "composition_invalid", message: "af: composition_invalid: cycle" },
            code: 2,
            stdout: "",
            stderr: "af: composition_invalid: forward cycle\n",
            timedOut: false,
            diagnostic: {
              code: "composition_invalid",
              exitCode: 2,
              message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
              errors: [
                {
                  code: "V07",
                  path: "routes.verify.fail",
                  message: "Forward cycle detected",
                  cycle: ["work", "verify"],
                },
              ],
            },
          },
          { status: 422 },
        ),
      )
      .mockImplementationOnce(() =>
        Response.json(
          {
            error: { code: "kit_too_old", message: "af: kit_too_old: requires afdesk/5" },
            code: 78,
            stdout: "",
            stderr: "af: kit_too_old: requires afdesk/5\n",
            timedOut: false,
            diagnostic: {
              code: "kit_too_old",
              exitCode: 78,
              message: "Run `af install` for this repository after unfinished runs settle.",
            },
          },
          { status: 409 },
        ),
      );
    const installCalls: unknown[] = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/compositions")) return Response.json(makeListResponse());
        if (url.endsWith("/api/af/install")) {
          installCalls.push(JSON.parse(String(init.body)));
          return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
        }
        return startMock();
      }),
    );

    renderWithClient(<AfCardList projectId="proj-1" />, createHttpClient("http://desk"));
    fireEvent.click(await screen.findByTestId("af-action-new-task"));
    fireEvent.change(screen.getByTestId("af-task-title-input"), { target: { value: "Task 1" } });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Desc 1" } });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    const refusal422 = await screen.findByTestId("af-start-refusal-notice");
    expect(refusal422.textContent).toContain("작업 흐름에 오류가 있어 시작할 수 없습니다");
    expect(refusal422.textContent).toContain("반복 허용이 켜져 있지 않은 단계");
    const diag422 = within(refusal422).getByTestId<HTMLDetailsElement>(
      "af-start-refusal-diagnostics",
    );
    expect(diag422.open).toBe(false);
    expect(diag422.textContent).toContain("문제 해결 정보");

    fireEvent.click(within(refusal422).getByTestId("af-start-refusal-edit-workflow"));
    expect(await screen.findByTestId("af-workflow-dialog")).toBeTruthy();

    fireEvent.click(
      within(screen.getByTestId("af-workflow-dialog")).getByRole("button", { name: "닫기" }),
    );
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    const upgradeBtn = await screen.findByTestId("af-start-refusal-upgrade-kit");
    fireEvent.click(upgradeBtn);
    await waitFor(() => expect(installCalls).toEqual([{ project: "proj-1" }]));
  });

  it("auto-applies workflow defaults on open and workflow switch, shows badges, and preserves manual overrides", async () => {
    const customSelector = ".agent-flow/compositions/fast-flow.yaml";
    const baseSnapshot = await createMockClient().getSnapshot();
    const snapshot = {
      ...baseSnapshot,
      settings: {
        ...baseSnapshot.settings,
        af: {
          ...baseSnapshot.settings.af,
          workflowDefaults: {
            "core-stage1": { provider: "claude" as const, model: "opus", effort: "high" as const },
            "fast-flow": { provider: "codex" as const, model: null, effort: null },
            refactor: {
              provider: "claude" as const,
              model: "custom-model-v2",
              effort: "medium" as const,
            },
          },
        },
      },
    };

    const client = createMockClient();
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(
      makeListResponse([
        {
          id: "fast-flow",
          selector: customSelector,
          source: "custom",
          readOnly: false,
          cloneable: true,
          label: "fast-flow",
          summary: "3단계 사용자 정의 작업 흐름 (PR 완료)",
          disposition: "pr",
          relPath: customSelector,
          yaml: "id: fast-flow\nversion: 1\nkind: graph\nentry: work\nnodes: {}\nroutes: {}\n",
          sha256: "b".repeat(64),
          valid: true,
          errors: [],
          hasActiveRun: false,
        },
      ]),
    );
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

    await waitFor(() => {
      expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe("opus");
    });
    expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("claude");
    expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").value).toBe("high");
    expect(screen.getByTestId("af-start-model-source-badge").textContent).toBe(
      "흐름 기본값 적용됨",
    );
    expect(screen.getByTestId("af-start-flow-badge-core-stage1").textContent).toBe("Claude · Opus");
    expect(screen.getByTestId("af-start-flow-badge-fast-flow").textContent).toBe("Codex");

    fireEvent.change(screen.getByTestId("af-task-model-select"), {
      target: { value: "sonnet" },
    });
    expect(screen.getByTestId("af-start-model-source-badge").textContent).toBe(
      "이 실행에서 직접 변경됨",
    );

    fireEvent.click(screen.getByTestId("af-start-flow-chip-fast-flow"));
    expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("codex");
    expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe("");
    expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").disabled).toBe(true);
    expect(screen.getByTestId("af-start-model-source-badge").textContent).toBe(
      "흐름 기본값 적용됨",
    );

    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Provider only workflow" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Run codex without worker model" },
    });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        {
          project: "proj-1",
          card: undefined,
          title: "Provider only workflow",
          task: "Run codex without worker model",
          provider: "codex",
          composition: customSelector,
        },
        "작업을 시작했습니다.",
      );
    });

    fireEvent.click(screen.getByTestId("af-start-flow-chip-refactor"));
    expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe(
      "custom-model-v2",
    );
    expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").value).toBe("medium");

    fireEvent.click(screen.getByTestId("af-start-flow-chip-bugfix"));
    expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("claude");
    expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe("");
    expect(screen.queryByTestId("af-start-model-source-badge")).toBeNull();
  });

  it("filters virtual default models, ignores saved default model, and submits per-run manual override", async () => {
    const client = createMockClient();
    const baseSnapshot = await client.getSnapshot();
    const baseCapabilities = baseSnapshot.runner.providers[0]?.capabilities;
    if (!baseCapabilities) throw new Error("missing provider capabilities");

    const resolvedFallback = resolveAfProviderModels(
      [
        {
          id: "codex",
          displayName: "Codex",
          capabilities: baseCapabilities,
          models: [{ id: " default ", label: "Default", efforts: [] }],
        },
      ],
      "codex",
    );
    expect(resolvedFallback.some((m) => m.id.toLowerCase() === "default")).toBe(false);
    expect(resolvedFallback.map((m) => m.id)).toContain("gpt-6.1-sol");

    const providers: ProviderInfo[] = [
      {
        id: "claude",
        displayName: "Claude",
        capabilities: baseCapabilities,
        models: [
          { id: "default", label: "Default", efforts: [] },
          {
            id: "opus",
            label: "Opus",
            efforts: ["low", "medium", "high", "xhigh", "max"],
          },
        ],
      },
      {
        id: "codex",
        displayName: "Codex",
        capabilities: baseCapabilities,
        models: [{ id: "DEFAULT", label: "Default", efforts: [] }],
      },
    ];
    const snapshot = {
      ...baseSnapshot,
      runner: {
        ...baseSnapshot.runner,
        providers,
      },
      settings: {
        ...baseSnapshot.settings,
        af: {
          ...baseSnapshot.settings.af,
          workflowDefaults: {
            "core-stage1": { provider: "claude" as const, model: "opus", effort: "high" as const },
            bugfix: { provider: "codex" as const, model: "default", effort: null },
          },
        },
      },
    };
    vi.spyOn(client, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(makeListResponse());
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

    const modelSelect = await screen.findByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(modelSelect.value).toBe("opus");
    });
    expect([...modelSelect.options].some((o) => o.value.toLowerCase() === "default")).toBe(false);

    fireEvent.click(screen.getByTestId("af-start-flow-chip-bugfix"));
    expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("codex");
    expect(modelSelect.value).toBe("");
    expect([...modelSelect.options].some((o) => o.value.toLowerCase() === "default")).toBe(false);
    expect([...modelSelect.options].some((o) => o.value === "gpt-6.1-sol")).toBe(true);

    fireEvent.change(modelSelect, { target: { value: "gpt-6-astra" } });
    fireEvent.change(screen.getByTestId("af-task-effort-select"), {
      target: { value: "low" },
    });
    expect(screen.getByTestId("af-start-model-source-badge").textContent).toBe(
      "이 실행에서 직접 변경됨",
    );

    fireEvent.change(screen.getByTestId("af-task-title-input"), {
      target: { value: "Override run" },
    });
    fireEvent.change(screen.getByTestId("af-task-desc-input"), {
      target: { value: "Manual model override" },
    });
    fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

    await waitFor(() => {
      expect(executeAf).toHaveBeenCalledWith(
        "start",
        expect.objectContaining({
          project: "proj-1",
          provider: "codex",
          composition: "bugfix",
          model: "worker=gpt-6-astra",
          effort: "worker=low",
          managed: true,
        }),
        "작업을 시작했습니다.",
      );
    });
  });

  it("validates provider: model ids with exact core af-cli start.rs constraints", () => {
    expect(isAfStartAcceptedModel("opus")).toBe(true);
    expect(isAfStartAcceptedModel("claude-sonnet-5-5")).toBe(true);
    expect(isAfStartAcceptedModel("claude:a-1")).toBe(true);
    expect(isAfStartAcceptedModel("claude:claude-opus-5-5")).toBe(true);
    expect(isAfStartAcceptedModel("codex:gpt-5.4-mini")).toBe(true);
    expect(isAfStartAcceptedModel("codex:gpt-5_1-mini")).toBe(true);
    expect(isAfStartAcceptedModel(`claude:m-${"1".repeat(126)}`)).toBe(true);

    expect(isAfStartAcceptedModel("")).toBe(false);
    expect(isAfStartAcceptedModel("default")).toBe(false);
    expect(isAfStartAcceptedModel("haiku")).toBe(false);
    expect(isAfStartAcceptedModel("gpt-6.1-sol")).toBe(false);
    expect(isAfStartAcceptedModel("other:gpt-5-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:a-")).toBe(false);
    expect(isAfStartAcceptedModel("claude:a1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:no-digits")).toBe(false);
    expect(isAfStartAcceptedModel("claude:12345")).toBe(false);
    expect(isAfStartAcceptedModel("claude:-bad-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:.bad-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:_bad-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:bad id-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:foo:bar-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:bad/model-1")).toBe(false);
    expect(isAfStartAcceptedModel("claude:bad-1!")).toBe(false);
    expect(isAfStartAcceptedModel("codex:모델-1")).toBe(false);
    expect(isAfStartAcceptedModel(`claude:m-${"1".repeat(127)}`)).toBe(false);
    expect(isAfStartAcceptedModel("claude:opus")).toBe(false);
    expect(isAfStartAcceptedModel(`claude:${["sk", "ant", "1234567890abcdef"].join("-")}`)).toBe(
      false,
    );
    expect(
      isAfStartAcceptedModel(`codex:${["ghp", "1234567890abcdefghij1234567890"].join("_")}-1`),
    ).toBe(false);
    expect(isAfStartAcceptedModel(`claude:${["AKIA", "1234567890ABCDEF"].join("")}-1`)).toBe(false);
    expect(
      isAfStartAcceptedModel(
        `codex:${["eyJ123456789", "abcdefghij12", "klmnopqrst34-1"].join(".")}`,
      ),
    ).toBe(false);
  });
});
