import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SwarmApproval } from "@/components/orchestration/swarm-approval";
import type { SwarmBatchDetail, SwarmBatchSliceDetail } from "@/lib/api/feature-apis";
import { createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { providers } from "@/lib/api/mock/fixtures/world";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import sentWorkflow from "../../../../design/fixtures/pm-plan-workflow.json";
import { renderWithClient } from "./utils";

const UPDATED_AT = "2026-12-23T01:00:00Z";
const toolId = (name: string) => name.toLowerCase().replaceAll(" ", "-");
const NEW_TOOL = toolId("Never Seen Tool");

function planSlice(ref: string, overrides: Partial<SwarmBatchSliceDetail> = {}) {
  return {
    ref,
    sliceId: `slice-${ref}`,
    attemptCount: 1,
    state: "scoped",
    status: "proposed",
    task: `Update ${ref} reporting`,
    ownedPaths: [`src/${ref}`],
    acceptanceCommand: "pnpm test",
    provider: "claude",
    model: "sonnet",
    effort: "medium",
    afRunId: null,
    retryable: false,
    ...overrides,
  } as SwarmBatchSliceDetail;
}

function plan(...slices: SwarmBatchSliceDetail[]): SwarmBatchDetail {
  return {
    batchId: "batch-1",
    planSha: "sha-v1",
    state: "proposed",
    baseOid: "abc1234",
    boardAvailable: true,
    slices,
  };
}

interface Sent {
  readonly method: string;
  readonly path: string;
  readonly body: { readonly planSha: string; readonly slices?: SwarmBatchSliceDetail[] };
}

function serve(initial: SwarmBatchDetail) {
  const server = {
    batch: initial,
    sent: [] as Sent[],
    refusals: [] as { status: number; code: string; message: string }[],
    storedWorkflow: undefined as SwarmBatchSliceDetail["composition"],
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const method = init?.method ?? "GET";
    if (method === "GET") return Response.json({ batches: [server.batch] });
    const path = new URL(String(input)).pathname.split("/swarm/batches/")[1] ?? "";
    const body = JSON.parse(String(init?.body)) as Sent["body"];
    server.sent.push({ method, path, body });
    const refusal = server.refusals.shift();
    if (refusal) {
      const { status, code, message } = refusal;
      return Response.json({ error: { code, message } }, { status });
    }
    if (method !== "PATCH") return Response.json({ slices: [] });
    const previousPlanSha = server.batch.planSha;
    server.batch = {
      ...server.batch,
      planSha: `${previousPlanSha}+`,
      slices: server.batch.slices.map((slice) => ({
        ...slice,
        ...body.slices?.find((next) => next.ref === slice.ref),
        ...(server.storedWorkflow !== undefined && { composition: server.storedWorkflow }),
      })),
    };
    return Response.json({ ...server.batch, previousPlanSha });
  });
  return server;
}

async function open(batch: SwarmBatchDetail) {
  const server = serve(batch);
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const [claude, ...rest] = providers;
  if (!claude) throw new Error("no provider fixture");
  const supported = { af_coding_delegation: true };
  const describeProvider = (id: string, capabilities = {}) => ({ id, enabled: true, capabilities });
  const client = {
    ...base,
    getSnapshot: async () =>
      ({
        ...snapshot,
        runner: {
          ...snapshot.runner,
          providers: [
            {
              ...claude,
              models: [
                { id: "default", label: "Default model", efforts: [], isDefault: true },
                ...claude.models,
              ],
            },
            ...rest,
            ...["Never Seen Tool", "Chat Only Tool", "Turned Off Tool"].map((displayName) => ({
              ...claude,
              id: toolId(displayName),
              displayName,
              models: [{ id: "first-model", label: "First Model", efforts: ["low", "high"] }],
            })),
          ],
        },
        providers: [
          describeProvider("claude", supported),
          describeProvider("codex"),
          describeProvider(NEW_TOOL, supported),
          describeProvider(toolId("Chat Only Tool")),
          { ...describeProvider(toolId("Turned Off Tool"), supported), enabled: false },
        ],
      }) as unknown as typeof snapshot,
    orchestration: {
      ...base.orchestration,
      ...httpOrchestrationApi(createFetcher("http://127.0.0.1:4318")),
    },
  };
  const rendered = renderWithClient(
    <SwarmApproval projectId="p1" updatedAt={UPDATED_AT} />,
    client,
    { withRouter: true },
  );
  await screen.findByTestId("swarm-batches-panel");
  return { ...rendered, server };
}

async function press(id: string) {
  const button = (await screen.findByTestId(id)) as HTMLButtonElement;
  await waitFor(() => expect(button.disabled).toBe(false));
  fireEvent.click(button);
}

const row = (ref: string) => within(screen.getByTestId(`swarm-edit-slice-${ref}`));
const field = (label: string) => screen.getByLabelText(label) as HTMLInputElement;
const type = (label: string, value: string) =>
  fireEvent.change(field(label), { target: { value } });
const openRow = (ref: string) => fireEvent.click(row(ref).getAllByRole("button")[0] as HTMLElement);

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.getState().resetHostConnection();
  useConnectionStore.setState({ auth: "ok", checkingDrafts: false, hostMode: "normal" });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("editing a parallel plan before approval", () => {
  it("saves the edited plan, then approves that plan and not the old one", async () => {
    const { server } = await open(
      plan(planSlice("alpha", { composition: sentWorkflow }), planSlice("beta")),
    );

    await press("swarm-batch-edit");
    expect(document.activeElement?.textContent).toBe("시작하기 전에 계획을 고쳐요");
    expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();
    expect(screen.queryByTestId("swarm-batch-reject")).toBeNull();
    expect(row("alpha").getByTestId("swarm-slice-workflow-alpha").textContent).toContain("ad-copy");
    type("할 일", "지원서 화면을 고쳐요");
    type("맡은 폴더", " src/apply \n\nsrc/form");
    openRow("beta");
    type("끝나는 조건", "npm test");
    await press("swarm-edit-save");

    await screen.findByTestId("swarm-edit-saved");
    const kept = { provider: "claude", model: "sonnet", effort: "medium" };
    expect(server.sent).toEqual([
      {
        method: "PATCH",
        path: "batch-1",
        body: {
          planSha: "sha-v1",
          slices: [
            {
              ref: "alpha",
              task: "지원서 화면을 고쳐요",
              ownedPaths: ["src/apply", "src/form"],
              acceptanceCommand: "pnpm test",
              ...kept,
            },
            {
              ref: "beta",
              task: "Update beta reporting",
              ownedPaths: ["src/beta"],
              acceptanceCommand: "npm test",
              ...kept,
            },
          ],
        },
      },
    ]);
    expect(document.activeElement?.textContent).toBe("계획을 고쳤어요");
    expect(screen.queryByTestId("swarm-batch-approve")).toBeNull();

    await press("swarm-edit-view");
    expect((await screen.findByTestId("swarm-slice-alpha")).textContent).toContain(
      "지원서 화면을 고쳐요",
    );
    await press("swarm-batch-approve");
    await waitFor(() =>
      expect(server.sent[1]).toEqual({
        method: "POST",
        path: "batch-1/approve",
        body: { planSha: "sha-v1+", compositionsShown: true },
      }),
    );
  });

  it.each([
    ["a workflow", null, sentWorkflow, { planSha: "sha-v1+", compositionsShown: true }],
    ["no workflow", sentWorkflow, null, { planSha: "sha-v1+" }],
  ])(
    "says what it showed from the edited plan when that plan has %s",
    async (_name, before, after, body) => {
      const { server } = await open(
        plan(planSlice("alpha", { composition: before }), planSlice("beta")),
      );
      server.storedWorkflow = after;
      await press("swarm-batch-edit");
      await press("swarm-edit-save");
      await press("swarm-edit-view");
      await press("swarm-batch-approve");

      await waitFor(() => expect(server.sent[1]?.body).toEqual(body));
    },
  );

  it.each([
    ["할 일", "  "],
    ["맡은 폴더", " \n "],
    ["끝나는 조건", ""],
  ])("opens the task that has an empty '%s' and sends nothing", async (label, blank) => {
    const { server } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    openRow("beta");
    type(label, blank);
    openRow("alpha");
    await press("swarm-edit-save");

    expect((await screen.findByRole("alert")).textContent).toBe("2번 작업에 빈칸이 있어요.");
    expect(row("beta").getByLabelText(label).getAttribute("aria-invalid")).toBe("true");
    expect(server.sent).toEqual([]);

    type(label, "src/beta");
    expect(screen.queryByRole("alert")).toBeNull();
    await press("swarm-edit-save");
    await screen.findByTestId("swarm-edit-saved");
  });

  it("does not send a plan that gives one folder to two tasks", async () => {
    const { server } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    openRow("beta");
    type("맡은 폴더", "src/beta\nsrc/alpha");
    await press("swarm-edit-save");

    expect((await screen.findByRole("alert")).textContent).toContain("2번 작업");
    expect(server.sent).toEqual([]);
  });

  it.each([
    [409, "scope_rejected", "폴더가 다른 작업과 겹치거나"],
    [409, "plan_already_consumed", "이미 시작했거나 거절한 계획"],
    [400, "unsupported_af_coding_provider", "고른 도구로는"],
    [409, "composition_changed", "작업 흐름이 바뀌었거나 지워져"],
    [409, "a_code_nobody_knows", "고친 계획을 저장하지 못했어요. 적은 내용은 그대로 있어요."],
  ])("explains %i %s in plain words and keeps the text", async (status, code, expected) => {
    const { server } = await open(plan(planSlice("alpha"), planSlice("beta")));
    server.refusals.push({ status, code, message: "raw reason from the server" });
    await press("swarm-batch-edit");
    type("할 일", "다시 쓰기 싫은 긴 글");
    await press("swarm-edit-save");

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(expected);
    expect(alert.textContent).toContain("raw reason from the server");
    expect(field("할 일").value).toBe("다시 쓰기 싫은 긴 글");

    await press("swarm-edit-save");
    await screen.findByTestId("swarm-edit-saved");
    expect(server.sent[1]?.body.slices?.[0]?.task).toBe("다시 쓰기 싫은 긴 글");
  });

  it("locks saving when the plan changed elsewhere and keeps the text", async () => {
    const { server, queryClient } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    type("할 일", "내가 쓰던 글");
    server.batch = {
      ...plan(planSlice("alpha", { task: "PM이 바꾼 글" }), planSlice("beta")),
      planSha: "sha-pm",
    };
    await act(() => queryClient.refetchQueries({ queryKey: ["swarm-batches"] }));

    expect((await screen.findByRole("alert")).textContent).toContain("그사이");
    expect(field("할 일").value).toBe("내가 쓰던 글");
    expect((screen.getByTestId("swarm-edit-save") as HTMLButtonElement).disabled).toBe(true);
    fireEvent.submit(screen.getByTestId("swarm-edit-form"));
    expect(server.sent).toEqual([]);

    await press("swarm-edit-cancel");
    expect(screen.getByTestId("swarm-slice-alpha").textContent).toContain("PM이 바꾼 글");
  });

  it("closes the form when the plan was decided elsewhere", async () => {
    const { server, queryClient } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    server.batch = { ...server.batch, state: "active" };
    await act(() => queryClient.refetchQueries({ queryKey: ["swarm-batches"] }));

    await waitFor(() => expect(screen.queryByTestId("swarm-edit-form")).toBeNull());
    expect(screen.queryByTestId("swarm-batch-edit")).toBeNull();
  });

  it("goes back without sending anything", async () => {
    const { server } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    type("할 일", "버릴 글");
    await press("swarm-edit-cancel");

    expect(screen.getByTestId("swarm-slice-alpha").textContent).toContain("Update alpha reporting");
    expect(server.sent).toEqual([]);
  });

  it("offers a tool it has never seen and only tools that can take coding work", async () => {
    const { server } = await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    fireEvent.click(await row("alpha").findByRole("button", { name: /도구와 모델|Sonnet, / }));
    const picker = within(await screen.findByTestId("model-picker"));
    expect(picker.queryByText("Default model")).toBeNull();
    expect(picker.queryByRole("button", { name: /Chat Only|Turned Off/ })).toBeNull();
    fireEvent.click(picker.getByRole("button", { name: /Never Seen Tool/ }));
    fireEvent.click(await picker.findByRole("option", { name: /^First Model/ }));
    fireEvent.click(await picker.findByRole("radio", { name: /High/ }));
    await press("swarm-edit-save");

    await screen.findByTestId("swarm-edit-saved");
    expect(server.sent[0]?.body.slices?.[0]).toMatchObject({
      provider: NEW_TOOL,
      model: "first-model",
      effort: "high",
    });
  });

  it("keeps a tool and model that are not on the list unless the person picks another", async () => {
    const gone = { provider: "retired-tool", model: "retired-model", effort: "turbo" };
    const { server } = await open(plan(planSlice("alpha", gone), planSlice("beta")));
    await press("swarm-batch-edit");
    expect(row("alpha").getAllByRole("button")[0]?.textContent).toContain(
      "retired-tool · retired-model",
    );
    await press("swarm-edit-save");

    await screen.findByTestId("swarm-edit-saved");
    expect(server.sent[0]?.body.slices?.[0]).toMatchObject(gone);
  });

  it("does not open the form while the host is read-only", async () => {
    useConnectionStore.setState({ hostMode: "boot-hold" });
    await open(plan(planSlice("alpha"), planSlice("beta")));
    expect((screen.getByTestId("swarm-batch-edit") as HTMLButtonElement).disabled).toBe(true);
  });

  it("speaks English when the app does", async () => {
    useLocaleStore.setState({ language: "en" });
    await open(plan(planSlice("alpha"), planSlice("beta")));
    await press("swarm-batch-edit");
    type("Task", "");
    await press("swarm-edit-save");
    expect((await screen.findByRole("alert")).textContent).toBe("Task 1 has an empty field.");
  });
});
