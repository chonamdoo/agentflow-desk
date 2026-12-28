import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  AF_BUILTIN_COMPOSITION_SEEDS,
  AfCompositionListResponse,
  type AfProjectState,
  type ProviderInfo,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import {
  AfStartDialog,
  resolveAfModelListState,
  resolveAfProviderModels,
} from "@/components/af/af-start-dialog";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

interface StartRefusalSample {
  readonly name: string;
  readonly exitCode: number;
  readonly stdout: string;
  readonly stderr: string;
  readonly shows: string | null;
}

const startRefusalSamples: readonly StartRefusalSample[] = JSON.parse(
  readFileSync(
    resolve(import.meta.dirname, "../../../../design/fixtures/af-start-refusals.json"),
    "utf8",
  ),
);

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

function makeCodingClient() {
  const client = createMockClient();
  const origSnapshot = client.getSnapshot.bind(client);
  vi.spyOn(client, "getSnapshot").mockImplementation(async () => {
    const snap = await origSnapshot();
    return {
      ...snap,
      providers: snap.runner.providers.map((entry) => ({
        id: entry.id,
        displayName: entry.displayName,
        enabled: true,
        capabilities: {
          afCodingDelegation: entry.id === "claude" || entry.id === "codex",
        },
      })),
    };
  });
  return client;
}

describe("AfStartDialog custom workflows, model/effort, and structured refusals", () => {
  it("loads compositions, previews stages, and sends selected custom composition + worker model/effort + managed", async () => {
    const client = makeCodingClient();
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

    const effortSelect = await screen.findByTestId<HTMLSelectElement>("af-task-effort-select");
    expect(effortSelect.disabled).toBe(true);

    const modelSelect = screen.getByTestId<HTMLSelectElement>("af-task-model-select");
    await waitFor(() => {
      expect(within(modelSelect).getByRole("option", { name: "Sonnet" })).toBeTruthy();
    });
    fireEvent.change(modelSelect, { target: { value: "sonnet" } });
    expect(effortSelect.disabled).toBe(false);
    expect(screen.getByTestId("af-start-managed-notice")).toBeTruthy();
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
          model: "sonnet",
          effort: "worker=high",
          managed: true,
        }),
        "작업을 시작했습니다.",
      );
    });
  });

  it.each([false, null, true])(
    "hides unsupported workflows with differsFromMachine=%s",
    async (differsFromMachine) => {
      const client = makeCodingClient();
      const list = makeListResponse();
      const selector = ".agent-flow/compositions/team-flow.yaml";
      const builtin = list.builtins[0];
      if (!builtin) throw new Error("missing built-in workflow fixture");
      list.customs = [
        {
          ...builtin,
          id: "team-flow",
          label: "Team flow",
          selector,
          source: "custom",
          relPath: selector,
          readOnly: false,
        },
      ];
      const supported = { ...list, builtins: [...list.builtins] };
      list.kit = {
        ...list.kit,
        capabilities: ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
        supportsCustomWorkflows: false,
        differsFromMachine,
      };
      list.builtins[0] = { ...builtin, label: "Installed built-in" };
      vi.spyOn(client, "listAfCompositions")
        .mockResolvedValueOnce(supported)
        .mockResolvedValue(list);
      const { queryClient } = renderWithClient(
        <AfStartDialog
          projectId="proj-1"
          card={null}
          busy={false}
          onOpenChange={() => {}}
          executeAf={vi.fn()}
        />,
        client,
      );
      fireEvent.click(await screen.findByTestId("af-start-flow-chip-team-flow"));
      const choices = screen.getByTestId<HTMLSelectElement>("af-task-composition-select");
      expect(choices.value).toBe(selector);
      await queryClient.invalidateQueries({ queryKey: ["af-compositions", "proj-1"] });
      await screen.findByRole("option", { name: /Installed built-in/ });
      expect(
        screen.getByText("이 프로젝트 엔진 버전에서는 사용자 정의 작업 흐름을 시작할 수 없습니다."),
      ).toBeTruthy();
      expect(screen.queryAllByRole("button", { name: "프로젝트 엔진 업데이트" })).toHaveLength(
        differsFromMachine === true ? 1 : 0,
      );
      expect(Array.from(choices.options, (option) => option.value)).not.toContain(selector);
      expect(screen.queryByTestId("af-start-flow-chip-team-flow")).toBeNull();
      const submit = screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit");
      expect(submit.disabled).toBe(true);
      fireEvent.change(choices, { target: { value: builtin.selector } });
      await waitFor(() => expect(submit.disabled).toBe(false));
    },
  );

  it("renders structured 422 composition_invalid and 409 kit_too_old refusal banners with one-click actions", async () => {
    const projectState: AfProjectState = {
      id: "proj-1",
      path: "/repos/proj-1",
      runs: [],
      cards: [],
    };
    const baseSnapshot = await makeCodingClient().getSnapshot();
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
    const list = makeListResponse();
    list.kit.differsFromMachine = true;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        if (url.includes("/api/af/compositions")) return Response.json(list);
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
    await waitFor(() =>
      expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(false),
    );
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

  it.each(startRefusalSamples)(
    "keeps the dialog open and explains a start the core refused: $name",
    async ({ exitCode, stdout, stderr, shows }) => {
      const baseSnapshot = await makeCodingClient().getSnapshot();
      const snapshot = {
        ...baseSnapshot,
        af: {
          projects: [{ id: "proj-1", path: "/repos/proj-1", runs: [], cards: [] }],
          cards: [],
          runs: [],
        },
      };
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string) => {
          if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
          if (url.includes("/api/af/compositions")) return Response.json(makeListResponse());
          return Response.json({ code: exitCode, stdout, stderr, timedOut: false });
        }),
      );
      const failureToast = vi.spyOn(toast, "error");
      const successToast = vi.spyOn(toast, "success");

      renderWithClient(<AfCardList projectId="proj-1" />, createHttpClient("http://desk"));
      fireEvent.click(await screen.findByTestId("af-action-new-task"));
      fireEvent.change(screen.getByTestId("af-task-title-input"), { target: { value: "Task 1" } });
      fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Desc 1" } });
      await waitFor(() =>
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(
          false,
        ),
      );
      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));

      const notice = await screen.findByTestId("af-start-refusal-notice");
      const diagnostics = within(notice).getByTestId<HTMLDetailsElement>(
        "af-start-refusal-diagnostics",
      );
      expect(diagnostics.open).toBe(false);
      expect(diagnostics.textContent).toContain(stderr.trim());

      const raw = stderr.trim();
      const visible = (notice.textContent ?? "").replace(diagnostics.textContent ?? "", "");
      const toastText = String(failureToast.mock.calls[0]?.[1]?.description);
      if (shows === null) {
        expect(visible).toContain(raw);
        expect(toastText).toContain(raw);
      } else {
        expect(visible).toContain(shows);
        expect(visible).not.toContain(raw);
        expect(toastText).toBe(shows);
      }
      expect(successToast).not.toHaveBeenCalled();
    },
  );

  it("auto-applies workflow defaults on open and workflow switch, shows badges, and preserves manual overrides", async () => {
    const customSelector = ".agent-flow/compositions/fast-flow.yaml";
    const baseSnapshot = await makeCodingClient().getSnapshot();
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
    expect(screen.getByTestId("af-start-flow-badge-core-stage1").textContent).toBe(
      "Claude Code · Opus",
    );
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
    expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe("");
    expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").disabled).toBe(true);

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
    expect(resolvedFallback).toEqual([]);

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
      providers: providers.map((entry) => ({
        id: entry.id,
        displayName: entry.displayName,
        enabled: true,
        capabilities: { afCodingDelegation: true },
      })),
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
    expect([...modelSelect.options].map((o) => o.value)).toEqual([""]);
    const listState = screen.getByTestId("af-start-model-list-state");
    expect(listState.getAttribute("data-state")).toBe("unavailable");
    expect(listState.textContent).toBe("모델 목록을 받지 못함");
    expect(screen.queryByTestId("af-start-managed-notice")).toBeNull();

    fireEvent.change(screen.getByTestId("af-task-provider-select"), {
      target: { value: "claude" },
    });
    fireEvent.change(modelSelect, { target: { value: "opus" } });
    fireEvent.change(screen.getByTestId("af-task-effort-select"), {
      target: { value: "low" },
    });
    expect(screen.getByTestId("af-start-managed-notice")).toBeTruthy();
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
          provider: "claude",
          composition: "bugfix",
          model: "opus",
          effort: "worker=low",
          managed: true,
        }),
        "작업을 시작했습니다.",
      );
    });
  });

  it("reports the live model list state without any fallback list", async () => {
    const baseCapabilities = (await createMockClient().getSnapshot()).runner.providers[0]
      ?.capabilities;
    if (!baseCapabilities) throw new Error("missing provider capabilities");
    const claude = (
      capabilities: ProviderInfo["capabilities"],
      models: ProviderInfo["models"],
    ): ProviderInfo[] => [{ id: "claude", displayName: "Claude", capabilities, models }];
    const fable = { id: "claude-fable-5-2", label: "Claude Fable 5.2", efforts: [] };

    expect(resolveAfModelListState([], "claude")).toEqual({ kind: "unavailable", detail: null });
    expect(
      resolveAfModelListState(
        claude({ ...baseCapabilities, discoveryStatus: "pending" }, []),
        "claude",
      ),
    ).toEqual({ kind: "loading" });
    expect(
      resolveAfModelListState(
        claude({ ...baseCapabilities, discoveryStatus: "failed", discoveryError: "timed out" }, []),
        "claude",
      ),
    ).toEqual({ kind: "unavailable", detail: "timed out" });
    expect(
      resolveAfModelListState(
        claude({ ...baseCapabilities, discoveryStatus: "live" }, [
          { id: "default", label: "Default", efforts: [] },
        ]),
        "claude",
      ),
    ).toEqual({ kind: "unavailable", detail: null });
    expect(
      resolveAfModelListState(
        claude({ ...baseCapabilities, discoveryStatus: "live" }, [fable]),
        "claude",
      ),
    ).toEqual({ kind: "ready" });
    expect(resolveAfProviderModels(claude(baseCapabilities, [fable]), "claude")).toEqual([
      {
        id: "claude-fable-5-2",
        label: "Claude Fable 5.2",
        resolvedId: undefined,
        defaultEffort: undefined,
        efforts: [],
      },
    ]);
    expect(resolveAfProviderModels([], "codex")).toEqual([]);
  });
});

describe("team pin from .agent-flow/team.yaml (#2874)", () => {
  it("moves to the pinned flow, disables the others and keeps the server's reason", async () => {
    const client = makeCodingClient();
    const base = makeListResponse();
    const pinned = base.builtins[1];
    if (!pinned) throw new Error("expected a second built-in flow");
    const response = AfCompositionListResponse.parse({
      ...base,
      pinnedComposition: { kind: "id", label: pinned.label, routable: true, reason: null },
      builtins: base.builtins.map((item) =>
        item.id === pinned.id
          ? { ...item, pinned: true, selectable: true }
          : { ...item, pinned: false, selectable: false, blockedReason: "team pin conflict" },
      ),
    });
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(response);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        onEditWorkflow={vi.fn()}
        executeAf={vi.fn(async () => true)}
      />,
      client,
    );

    expect((await screen.findByTestId("af-start-team-pin")).textContent).toContain(pinned.label);
    const select = screen.getByTestId<HTMLSelectElement>("af-task-composition-select");
    await waitFor(() => expect(select.value).toBe(pinned.selector));
    expect(screen.getByTestId<HTMLButtonElement>("af-start-flow-chip-core-stage1").disabled).toBe(
      pinned.id !== "core-stage1",
    );
  });

  it("applies the pinned non-core-stage1 flow workflow defaults instead of core-stage1", async () => {
    const baseClient = makeCodingClient();
    const baseSnapshot = await baseClient.getSnapshot();
    const base = makeListResponse();
    const pinned = base.builtins[1];
    if (!pinned || pinned.id === "core-stage1") {
      throw new Error("expected a non-core-stage1 built-in flow");
    }
    const baseCapabilities = baseSnapshot.runner.providers[0]?.capabilities;
    if (!baseCapabilities) throw new Error("missing provider capabilities");
    const providers: ProviderInfo[] = [
      {
        id: "claude",
        displayName: "Claude",
        capabilities: baseCapabilities,
        models: [{ id: "opus", label: "Opus", efforts: ["high"] }],
      },
      {
        id: "codex",
        displayName: "Codex",
        capabilities: baseCapabilities,
        models: [{ id: "gpt-5", label: "GPT-5", efforts: ["medium", "high"] }],
      },
    ];
    const snapshot = {
      ...baseSnapshot,
      providers: providers.map((entry) => ({
        id: entry.id,
        displayName: entry.displayName,
        enabled: true,
        capabilities: { afCodingDelegation: true },
      })),
      runner: { ...baseSnapshot.runner, providers },
      settings: {
        ...baseSnapshot.settings,
        af: {
          ...baseSnapshot.settings.af,
          workflowDefaults: {
            "core-stage1": { provider: "claude" as const, model: "opus", effort: "high" as const },
            [pinned.id]: {
              provider: "codex" as const,
              model: "gpt-5",
              effort: "medium" as const,
            },
          },
        },
      },
    };
    const response = AfCompositionListResponse.parse({
      ...base,
      pinnedComposition: { kind: "id", label: pinned.label, routable: true, reason: null },
      builtins: base.builtins.map((item) =>
        item.id === pinned.id
          ? { ...item, pinned: true, selectable: true }
          : { ...item, pinned: false, selectable: false, blockedReason: "team pin conflict" },
      ),
    });
    vi.spyOn(baseClient, "getSnapshot").mockResolvedValue(snapshot);
    vi.spyOn(baseClient, "listAfCompositions").mockResolvedValue(response);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        onEditWorkflow={vi.fn()}
        executeAf={vi.fn(async () => true)}
      />,
      baseClient,
    );

    await waitFor(() => {
      expect(screen.getByTestId<HTMLSelectElement>("af-task-provider-select").value).toBe("codex");
      expect(screen.getByTestId<HTMLSelectElement>("af-task-model-select").value).toBe("gpt-5");
      expect(screen.getByTestId<HTMLSelectElement>("af-task-effort-select").value).toBe("medium");
    });
  });

  it("hides custom report workflows on afdesk/5-only kits while keeping custom PR workflows startable", async () => {
    const client = makeCodingClient();
    const list = makeListResponse([
      {
        id: "team-pr",
        selector: ".agent-flow/compositions/team-pr.yaml",
        source: "custom",
        readOnly: false,
        cloneable: true,
        label: "Team PR",
        summary: "custom PR flow",
        disposition: "pr",
        relPath: ".agent-flow/compositions/team-pr.yaml",
        yaml: "id: team-pr\nversion: 1\nkind: graph\nentry: work\nnodes: {}\nroutes: {}\n",
        sha256: "b".repeat(64),
        valid: true,
        errors: [],
        hasActiveRun: false,
      },
      {
        id: "team-report",
        selector: ".agent-flow/compositions/team-report.yaml",
        source: "custom",
        readOnly: false,
        cloneable: true,
        label: "Team Report",
        summary: "custom report flow",
        disposition: "report",
        relPath: ".agent-flow/compositions/team-report.yaml",
        yaml: "id: team-report\nversion: 1\nkind: graph\nentry: work\nnodes: {}\nroutes: {}\n",
        sha256: "c".repeat(64),
        valid: true,
        errors: [],
        hasActiveRun: false,
      },
    ]);
    list.kit = {
      version: "2.0.0",
      capabilities: ["afdesk/5"],
      supportsCustomWorkflows: true,
      supportsCustomReportWorkflows: false,
      differsFromMachine: true,
    };
    vi.spyOn(client, "listAfCompositions").mockResolvedValue(list);

    renderWithClient(
      <AfStartDialog
        projectId="proj-1"
        card={null}
        busy={false}
        onOpenChange={() => {}}
        executeAf={vi.fn(async () => true)}
      />,
      client,
    );

    expect(await screen.findByTestId("af-start-flow-chip-team-pr")).toBeTruthy();
    expect(screen.queryByTestId("af-start-flow-chip-team-report")).toBeNull();
    expect(
      screen.getByText(
        "이 프로젝트 엔진 버전에서는 사용자 정의 보고서 작업 흐름을 시작할 수 없습니다(afdesk/12 필요).",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "프로젝트 엔진 업데이트" })).toBeTruthy();
  });
});
