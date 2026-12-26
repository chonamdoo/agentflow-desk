import { type AfProjectState, afActionKey, InboxItem } from "@codeden/contracts";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { AfCardRow } from "@/components/af/af-card-row";
import { buildBuiltinCompositionItems } from "@/components/af/af-composition-helpers";
import { AfHoldBanner, AfHoldButton } from "@/components/af/af-hold-banner";
import { AfInboxCard } from "@/components/af/af-inbox-card";
import { ApiRequestError, createFetcher } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const project = "project-1";
const run = "run-1";
const projectState: AfProjectState = {
  id: project,
  path: "/repos/project-1",
  runs: [],
  cards: [],
};
const cliSuccess = { code: 0, stdout: "", stderr: "", timedOut: false };
const cliPending = { ...cliSuccess, code: 4 };
const missingReceipt = "af start did not confirm the requested run";

async function snapshotResponse(state: AfProjectState) {
  const snapshot = await createMockClient().getSnapshot();
  return {
    ...snapshot,
    providers: snapshot.runner.providers.map((entry) => ({
      id: entry.id,
      displayName: entry.displayName,
      enabled: true,
      capabilities: {
        afCodingDelegation: entry.id === "claude" || entry.id === "codex",
      },
    })),
    af: { projects: [state], cards: state.cards, runs: state.runs },
  };
}

function inboxItem(kind: InboxItem["kind"], resolution: InboxItem["resolution"]) {
  return InboxItem.parse({
    id: `af:${project}:${run}:${kind}`,
    kind,
    status: "open",
    title: "AgentFlow action",
    body: null,
    projectId: project,
    sessionId: null,
    threadId: null,
    itemId: null,
    requestId: null,
    issue: null,
    pr: null,
    automationRunId: null,
    createdAt: "2026-11-21T12:00:00.000Z",
    updatedAt: "2026-11-21T12:00:00.000Z",
    resolvedAt: null,
    resolution,
  });
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("AgentFlow UI operations", () => {
  it("sends either card's cancel without waiting for a pending pause", async () => {
    const otherRun = "run-2";
    const snapshot = await snapshotResponse({
      ...projectState,
      cards: [
        { key: "card:first", origin: "card:first", run, card_state: "WORKING" },
        { key: `run:${otherRun}`, run: otherRun, card_state: "WORKING" },
      ],
    });
    const pause = Promise.withResolvers<Response>();
    const otherCancel = Promise.withResolvers<Response>();
    const ops = vi.fn<(op: string, body: unknown) => void>();
    const clientFetch = vi.fn(async (url: string, init: RequestInit) => {
      if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
      const op = url.split("/").at(-1) ?? "";
      ops(op, JSON.parse(String(init.body)));
      if (op === "pause") return pause.promise;
      if (op === "abort-run") return otherCancel.promise;
      return Response.json(cliSuccess);
    });
    vi.stubGlobal("fetch", clientFetch);
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const first = within(await screen.findByTestId("af-card-card:first"));
    const second = within(screen.getByTestId(`af-card-run:${otherRun}`));
    const firstPause = first.getByTestId<HTMLButtonElement>("af-action-pause");
    const secondAbort = second.getByTestId<HTMLButtonElement>("af-action-abort");

    try {
      fireEvent.click(firstPause);
      expect(firstPause.disabled).toBe(true);
      expect(secondAbort.disabled).toBe(false);
      fireEvent.click(secondAbort);
      expect(secondAbort.disabled).toBe(true);
      fireEvent.click(secondAbort);
      fireEvent.click(first.getByTestId("af-action-abort"));
      await waitFor(() => {
        expect(ops.mock.calls).toEqual([
          ["pause", { project, run }],
          ["abort-run", { project, run: otherRun }],
          ["abort-run", { project, run }],
        ]);
      });

      otherCancel.resolve(Response.json(cliSuccess));
      await waitFor(() => expect(secondAbort.disabled).toBe(false));
      expect(firstPause.disabled).toBe(true);
    } finally {
      pause.resolve(Response.json(cliSuccess));
      otherCancel.resolve(Response.json(cliSuccess));
    }
    await waitFor(() => expect(firstPause.disabled).toBe(false));
  });

  it("allows cancelling a replacement request on the same card while an earlier cancel is pending", async () => {
    const req1 = "req-1";
    const req2 = "req-2";
    const run2 = "run-2";
    const firstSnapshot = await snapshotResponse({
      ...projectState,
      cards: [
        { key: "card:task", origin: "card:task", request_id: req1, run, card_state: "WORKING" },
      ],
    });
    const replacementSnapshot = await snapshotResponse({
      ...projectState,
      cards: [
        {
          key: "card:task",
          origin: "card:task",
          request_id: req2,
          run: run2,
          card_state: "WORKING",
        },
      ],
    });
    const firstAbort = Promise.withResolvers<Response>();
    const secondAbort = Promise.withResolvers<Response>();
    let abortCount = 0;
    const ops = vi.fn<(op: string, body: unknown) => void>();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) {
          return Response.json(abortCount === 0 ? firstSnapshot : replacementSnapshot);
        }
        const op = url.split("/").at(-1) ?? "";
        ops(op, JSON.parse(String(init.body)));
        abortCount += 1;
        return abortCount === 1 ? firstAbort.promise : secondAbort.promise;
      }),
    );
    const view = renderWithClient(
      <AfCardList projectId={project} />,
      createHttpClient("http://desk"),
    );

    const row = within(await screen.findByTestId("af-card-card:task"));
    const firstBtn = row.getByTestId<HTMLButtonElement>("af-action-abort");
    fireEvent.click(firstBtn);
    expect(firstBtn.disabled).toBe(true);
    fireEvent.click(firstBtn);
    expect(ops).toHaveBeenCalledTimes(1);

    await view.queryClient.refetchQueries();
    await waitFor(() => {
      const btn = screen.getByTestId<HTMLButtonElement>("af-action-abort");
      expect(btn.disabled).toBe(false);
    });
    const secondBtn = screen.getByTestId<HTMLButtonElement>("af-action-abort");
    fireEvent.click(secondBtn);
    expect(secondBtn.disabled).toBe(true);
    expect(ops.mock.calls).toEqual([
      ["abort-run", { project, run }],
      ["abort-run", { project, run: run2 }],
    ]);

    firstAbort.resolve(Response.json(cliSuccess));
    secondAbort.resolve(Response.json(cliSuccess));
    await waitFor(() => expect(secondBtn.disabled).toBe(false));
  });

  it("cancels a queued card by request_id and retries its cleanup by request", () => {
    const executeAf = vi.fn(async () => true);
    const requestId = "19d80c32-a467-4f0d-9e95-3e7c287d24e4";
    const card = {
      key: "card:task",
      origin: "card:task",
      request_id: requestId,
      run: null,
    };
    const row = { projectId: project, onRestart: vi.fn(), executeAf, busy: false };
    const { rerender } = render(<AfCardRow {...row} card={{ ...card, card_state: "QUEUED" }} />);

    fireEvent.click(screen.getByTestId("af-action-abort"));
    expect(executeAf).toHaveBeenCalledExactlyOnceWith(
      "abort",
      { project, request_id: requestId },
      expect.any(String),
    );

    rerender(
      <AfCardRow
        {...row}
        card={{ ...card, card_state: "ABORTING", cleanup: { pending: ["start_journal"] } }}
      />,
    );
    expect(screen.queryByTestId("af-action-abort")).toBeNull();
    fireEvent.click(screen.getByTestId("af-action-reconcile"));
    expect(executeAf).toHaveBeenCalledTimes(2);
    expect(executeAf).toHaveBeenLastCalledWith(
      "abort",
      { project, request_id: requestId },
      expect.any(String),
    );
  });

  it("says next to worktree cleanup that build caches are removed too", async () => {
    const snapshot = await snapshotResponse({
      ...projectState,
      runs: [{ run, worktree: "/repos/int-run-1", card_state: "DONE" }],
      cards: [{ key: "card:task", run, card_state: "DONE" }],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(snapshot)),
    );
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const card = within(await screen.findByTestId("af-card-card:task"));
    expect(card.getByTestId("af-action-gc").textContent).toContain("워크트리 정리");
    expect(card.getByText("The build cache is removed too.")).toBeTruthy();
  });

  it("says what to do when the server cannot clean one worktree yet", async () => {
    const snapshot = await snapshotResponse({
      ...projectState,
      runs: [{ run, worktree: "/repos/int-run-1", card_state: "DONE" }],
      cards: [{ key: "card:task", run, card_state: "DONE" }],
    });
    const error = vi.spyOn(toast, "error");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json(
          {
            error: {
              code: "capability_unavailable",
              message: "A component this feature needs is not installed.",
              capability: "af.gc_run",
              reason: "missing_dependency",
            },
          },
          { status: 503 },
        );
      }),
    );
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const card = within(await screen.findByTestId("af-card-card:task"));
    fireEvent.click(card.getByTestId("af-action-gc"));
    await waitFor(() =>
      expect(error).toHaveBeenCalledWith("조작 실패", {
        description: expect.stringContaining("a version that supports afdesk/11, then try again."),
      }),
    );
  });

  it("shows the worktree cleanup notes in Korean", async () => {
    useLocaleStore.getState().setLanguage("ko");
    const snapshot = await snapshotResponse({
      ...projectState,
      runs: [{ run, worktree: "/repos/int-run-1", card_state: "DONE" }],
      cards: [{ key: "card:task", run, card_state: "DONE" }],
    });
    const error = vi.spyOn(toast, "error");
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        return Response.json(
          { error: { code: "capability_unavailable", message: "Not installed." } },
          { status: 503 },
        );
      }),
    );
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    const card = within(await screen.findByTestId("af-card-card:task"));
    expect(card.getByText("빌드 캐시도 함께 지워져요.")).toBeTruthy();
    fireEvent.click(card.getByTestId("af-action-gc"));
    await waitFor(() =>
      expect(error).toHaveBeenCalledWith(expect.any(String), {
        description: expect.stringContaining("afdesk/11 지원 판으로 올린 뒤 다시 눌러 주세요."),
      }),
    );
  });

  it("shows a cancelled request's AF refusal from a snapshot with a missing kit", async () => {
    const snapshot = await snapshotResponse({
      ...projectState,
      kit: { version: null, digest: null, capabilities: [], differs_from_machine: false },
      cards: [
        {
          key: "card:refused",
          title: "Refused start",
          card_state: "CANCELLED",
          refused: "dirty_leader",
        },
      ],
    });
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(snapshot)),
    );
    renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

    expect(await screen.findByText("CANCELLED")).toBeTruthy();
    expect(screen.getByText(/dirty_leader/)).toBeTruthy();
  });

  it("rejects a stdout receipt for a different card or desk request", async () => {
    const requested = "00000000-0000-4000-8000-000000000001";
    for (const [body, origin] of [
      [{ card: "one" }, "card:two"],
      [{}, "desk:00000000-0000-4000-8000-000000000002"],
    ] as const) {
      vi.stubGlobal(
        "fetch",
        vi.fn(async () =>
          Response.json({
            ...cliSuccess,
            stdout: JSON.stringify({ requested, origin, run }),
          }),
        ),
      );
      await expect(createHttpClient("http://desk").afOp("start", body)).rejects.toThrow(
        missingReceipt,
      );
    }
  });

  it.each([
    [
      "HTTP 502 missing receipt",
      () =>
        Response.json(
          { error: { code: "invalid_start_response", message: missingReceipt } },
          { status: 502 },
        ),
      missingReceipt,
    ],
    [
      "HTTP 502 non-zero exit",
      () =>
        Response.json(
          {
            error: { code: "af_start_failed", message: "af start failed (exit 2): on_hold" },
            code: 2,
            stdout: "",
            stderr: "on_hold",
            timedOut: false,
          },
          { status: 502 },
        ),
      "af start failed (exit 2): on_hold",
    ],
    [
      "HTTP 502 raw non-zero exit body",
      () =>
        Response.json(
          { code: 2, stdout: "", stderr: "repo is held", timedOut: false },
          { status: 502 },
        ),
      "POST /af/start failed (exit 2): repo is held",
    ],
    [
      "HTTP 504 timeout",
      () =>
        Response.json(
          {
            error: { code: "af_start_timeout", message: "af start timed out" },
            code: 124,
            stdout: "",
            stderr: "",
            timedOut: true,
          },
          { status: 504 },
        ),
      "af start timed out (exit 124)",
    ],
    ["missing receipt on HTTP 200", () => Response.json(cliSuccess), missingReceipt],
  ] as const)(
    "keeps Start open on %s until a valid receipt arrives",
    async (_, failure, expectedMessage) => {
      const snapshot = await snapshotResponse(projectState);
      const error = vi.spyOn(toast, "error");
      const success = vi.spyOn(toast, "success");
      const valid = {
        ...cliSuccess,
        requested: "00000000-0000-4000-8000-000000000001",
        origin: "card:card-1",
        run,
      };
      const start = vi
        .fn()
        .mockImplementationOnce(failure)
        .mockImplementationOnce(() => Response.json(valid));
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string) => {
          if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
          if (url.includes("/api/af/compositions")) {
            return Response.json({
              project,
              kit: {
                version: "2.0.0-alpha.2",
                capabilities: ["afdesk/5"],
                supportsCustomWorkflows: true,
                differsFromMachine: false,
              },
              hasLiveRuns: false,
              activeRunCount: 0,
              builtins: buildBuiltinCompositionItems(),
              customs: [],
            });
          }
          expect(url).toBe("http://desk/api/af/start");
          return start();
        }),
      );
      renderWithClient(<AfCardList projectId={project} />, createHttpClient("http://desk"));

      fireEvent.click(screen.getByTestId("af-action-new-task"));
      fireEvent.change(screen.getByTestId("af-task-title-input"), {
        target: { value: "New task" },
      });
      fireEvent.change(screen.getByTestId("af-task-desc-input"), { target: { value: "Run it" } });
      await waitFor(() =>
        expect(screen.getByTestId<HTMLButtonElement>("af-start-dialog-submit").disabled).toBe(
          false,
        ),
      );
      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
      await waitFor(() =>
        expect(error).toHaveBeenCalledWith("조작 실패", { description: expectedMessage }),
      );
      expect(success).not.toHaveBeenCalled();
      expect(screen.getByTestId("af-start-dialog")).toBeTruthy();
      expect((screen.getByTestId("af-task-title-input") as HTMLInputElement).value).toBe(
        "New task",
      );

      fireEvent.click(screen.getByTestId("af-start-dialog-submit"));
      await waitFor(() => expect(screen.queryByTestId("af-start-dialog")).toBeNull());
      expect(start).toHaveBeenCalledTimes(2);
      expect(success).toHaveBeenCalledExactlyOnceWith("작업을 시작했습니다.");
    },
  );

  it("refreshes and shows pending feedback when hold is recorded with exit 4", async () => {
    const before = await snapshotResponse(projectState);
    const after = await snapshotResponse({
      ...projectState,
      hold: { gen: 1, mode: "pause", scope: "repo", drained: false },
    });
    const info = vi.spyOn(toast, "info");
    const error = vi.spyOn(toast, "error");
    const fetchSnapshot = vi
      .fn()
      .mockImplementationOnce(() => Response.json(before))
      .mockImplementationOnce(() => Response.json(after));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return fetchSnapshot();
        expect(url).toBe("http://desk/api/af/hold");
        expect(JSON.parse(String(init.body))).toEqual({ project, mode: "pause" });
        return Response.json(cliPending);
      }),
    );
    renderWithClient(
      <>
        <AfHoldBanner projectId={project} />
        <AfHoldButton projectId={project} />
      </>,
      createHttpClient("http://desk"),
    );

    await waitFor(() => expect(fetchSnapshot).toHaveBeenCalledTimes(1));
    fireEvent.click(screen.getByTestId("af-hold-button-pause"));
    expect((await screen.findByTestId("af-hold-banner")).textContent).toContain("자동 작업 잠김");
    await waitFor(() => expect(fetchSnapshot).toHaveBeenCalledTimes(2));
    expect(info).toHaveBeenCalledExactlyOnceWith(
      "자동 작업 잠김 변경이 접수되었습니다 (조정 대기 중)",
    );
    expect(error).not.toHaveBeenCalled();
  });

  it("upgrades a pause hold directly to cancel hold while keeping cancel hold clear-only", async () => {
    const pauseHoldSnapshot = await snapshotResponse({
      ...projectState,
      hold: { gen: 1, mode: "pause", scope: "repo", drained: false },
    });
    const cancelHoldSnapshot = await snapshotResponse({
      ...projectState,
      hold: { gen: 2, mode: "cancel", scope: "repo", drained: false },
    });
    const holdCalls: unknown[] = [];
    let snapshotIndex = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) {
          const snap = snapshotIndex === 0 ? pauseHoldSnapshot : cancelHoldSnapshot;
          snapshotIndex += 1;
          return Response.json(snap);
        }
        expect(url).toBe("http://desk/api/af/hold");
        holdCalls.push(JSON.parse(String(init.body)));
        return Response.json(cliSuccess);
      }),
    );
    renderWithClient(<AfHoldButton projectId={project} />, createHttpClient("http://desk"));

    expect(await screen.findByTestId("af-hold-button-clear")).toBeTruthy();
    const cancelTrigger = screen.getByTestId("af-hold-button-cancel-trigger");
    fireEvent.click(cancelTrigger);
    fireEvent.click(await screen.findByTestId("af-cancel-hold-confirm"));

    await waitFor(() => expect(holdCalls).toEqual([{ project, mode: "cancel" }]));
    await waitFor(() => expect(screen.queryByTestId("af-hold-button-cancel-trigger")).toBeNull());
    expect(screen.getByTestId("af-hold-button-clear")).toBeTruthy();
  });

  it.each(["card", "inbox"] as const)(
    "refreshes and shows pending feedback after %s reconcile exits 4",
    async (surface) => {
      const before = await snapshotResponse({
        ...projectState,
        cards: [{ key: "card:task", run, card_state: "ABORTING", title: "Before cleanup" }],
      });
      const after = await snapshotResponse({
        ...projectState,
        cards: [{ key: "card:task", run, card_state: "ABORTING", title: "Cleanup still pending" }],
      });
      const item = inboxItem("cleanup_failed", { af: { op: "reconcile", body: { project, run } } });
      const info = vi.spyOn(toast, "info");
      const error = vi.spyOn(toast, "error");
      const fetchSnapshot = vi
        .fn()
        .mockImplementationOnce(() => Response.json(before))
        .mockImplementationOnce(() => Response.json(after));
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string, init: RequestInit) => {
          if (url.endsWith("/api/snapshot")) return fetchSnapshot();
          expect(url).toBe("http://desk/api/af/reconcile");
          expect(JSON.parse(String(init.body))).toEqual({ project, run });
          return Response.json(cliPending);
        }),
      );
      renderWithClient(
        <>
          <AfCardList projectId={project} />
          {surface === "inbox" && <AfInboxCard item={item} />}
        </>,
        createHttpClient("http://desk"),
      );

      await screen.findByText("Before cleanup");
      fireEvent.click(
        screen.getByTestId(surface === "card" ? "af-action-reconcile" : "af-inbox-reconcile"),
      );
      expect(await screen.findByText("Cleanup still pending")).toBeTruthy();
      expect(fetchSnapshot).toHaveBeenCalledTimes(2);
      expect(info).toHaveBeenCalledExactlyOnceWith("정리할 작업이 남아 있습니다.");
      expect(error).not.toHaveBeenCalled();
    },
  );

  it.each(["card", "inbox"] as const)(
    "sends the displayed %s decision and choice identity",
    async (surface) => {
      const action = {
        op: "decide",
        decision: "decision-one",
        question: "Proceed?",
        choices: [{ label: "Yes", argv: ["decision", "answer", "yes-original"] }],
      };
      const snapshot = await snapshotResponse({
        ...projectState,
        cards: [{ key: "card:task", run, card_state: "NEEDS_YOU", title: "Decision test" }],
        runs: [{ run, card_state: "NEEDS_YOU", actions: [action] }],
      });
      const body = { project, run, op: "decide", index: 0, action_key: afActionKey(action) };
      const item = inboxItem("question", { af: { op: "act", body, action } });
      const error = vi.spyOn(toast, "error");
      const act = vi.fn((_body: unknown) =>
        Response.json(
          { error: { code: "action_unavailable", message: "Stale target" } },
          { status: 409 },
        ),
      );
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string, init: RequestInit) => {
          if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
          expect(url).toBe("http://desk/api/af/act");
          return act(JSON.parse(String(init.body)));
        }),
      );
      renderWithClient(
        surface === "card" ? <AfCardList projectId={project} /> : <AfInboxCard item={item} />,
        createHttpClient("http://desk"),
      );

      fireEvent.click(await screen.findByRole("button", { name: "Yes" }));
      await waitFor(() =>
        expect(error).toHaveBeenCalledWith(expect.any(String), { description: "Stale target" }),
      );
      expect(act).toHaveBeenCalledExactlyOnceWith({
        ...body,
        action_key: expect.stringContaining("decision-one"),
        choice: "Yes",
        choice_key: expect.stringContaining("yes-original"),
      });
    },
  );

  it.each(["card", "inbox"] as const)("sends a free-text answer from the %s", async (surface) => {
    const text = "  --literal\n한글 답변  ";
    const action = {
      op: "decide",
      decision: "d1",
      question: "How should we proceed?",
      input: "text",
      argv: [
        "decision",
        "answer",
        "--worktree",
        "/tmp/worktree",
        "--run",
        run,
        "--id",
        "d1",
        "--text-stdin",
      ],
      choices: [],
    };
    const snapshot = await snapshotResponse({
      ...projectState,
      cards: [{ key: "card:task", run, card_state: "NEEDS_YOU", title: "Decision test" }],
      runs: [{ run, card_state: "NEEDS_YOU", actions: [action] }],
    });
    const body = { project, run, op: "decide", index: 0, action_key: afActionKey(action) };
    const item = inboxItem("question", { af: { op: "act", body, action } });
    const act = vi.fn((_body: unknown) => Response.json(cliSuccess));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snapshot);
        expect(url).toBe("http://desk/api/af/act");
        return act(JSON.parse(String(init.body)));
      }),
    );
    renderWithClient(
      surface === "card" ? <AfCardList projectId={project} /> : <AfInboxCard item={item} />,
      createHttpClient("http://desk"),
    );
    const input = await screen.findByRole("textbox");
    fireEvent.change(input, { target: { value: text } });
    fireEvent.click(screen.getByRole("button", { name: "답변 전달" }));
    await waitFor(() => expect(act).toHaveBeenCalledExactlyOnceWith({ ...body, text }));
    await waitFor(() => expect((input as HTMLTextAreaElement).value).toBe(""));
  });

  it.each([
    {
      label: "non-zero exit 502",
      status: 502,
      body: {
        error: { code: "af_start_failed", message: "af start failed (exit 2): af: on_hold" },
        code: 2,
        stdout: "",
        stderr: "af: on_hold\n",
        timedOut: false,
      },
      expectedCode: "af_start_failed",
      expectedExitCode: 2,
      expectedTimedOut: false,
      expectedStderr: "af: on_hold\n",
      expectedParts: ["exit 2", "af: on_hold"],
    },
    {
      label: "timeout 504 with exit 143 and stderr",
      status: 504,
      body: {
        error: {
          code: "af_start_timeout",
          message: "af start timed out (exit 143): lock wait timed out",
        },
        code: 143,
        stdout: "",
        stderr: "lock wait timed out\n",
        timedOut: true,
      },
      expectedCode: "af_start_timeout",
      expectedExitCode: 143,
      expectedTimedOut: true,
      expectedStderr: "lock wait timed out\n",
      expectedParts: ["143", "lock wait timed out"],
    },
    {
      label: "timeout 504 with minimal error message still preserves exit 143 and stderr",
      status: 504,
      body: {
        error: { code: "af_start_timeout", message: "af start timed out" },
        code: 143,
        stdout: "",
        stderr: "lock wait timed out\n",
        timedOut: true,
      },
      expectedCode: "af_start_timeout",
      expectedExitCode: 143,
      expectedTimedOut: true,
      expectedStderr: "lock wait timed out\n",
      expectedParts: ["143", "lock wait timed out"],
    },
    {
      label: "timeout 504 of a stopped af, which has no exit code",
      status: 504,
      body: { code: null, stdout: "", stderr: "Timed out", timedOut: true },
      expectedCode: "af_timeout",
      expectedExitCode: undefined,
      expectedTimedOut: true,
      expectedStderr: "Timed out",
      expectedParts: ["Timed out"],
    },
    {
      label: "exit 0 missing confirmation line 502 with stderr",
      status: 502,
      body: {
        error: {
          code: "invalid_start_response",
          message: "af start did not confirm the requested run (exit 0): missing receipt detail",
        },
        code: 0,
        stdout: "diagnostic\n",
        stderr: "missing receipt detail\n",
        timedOut: false,
      },
      expectedCode: "invalid_start_response",
      expectedExitCode: 0,
      expectedTimedOut: false,
      expectedStderr: "missing receipt detail\n",
      expectedParts: ["exit 0", "missing receipt detail"],
    },
    {
      label:
        "exit 0 missing confirmation line 502 with minimal error message preserves exit 0 and stderr",
      status: 502,
      body: {
        error: {
          code: "invalid_start_response",
          message: "af start did not confirm the requested run",
        },
        code: 0,
        stdout: "diagnostic\n",
        stderr: "missing receipt detail\n",
        timedOut: false,
      },
      expectedCode: "invalid_start_response",
      expectedExitCode: 0,
      expectedTimedOut: false,
      expectedStderr: "missing receipt detail\n",
      expectedParts: ["exit 0", "missing receipt detail"],
    },
  ])(
    "preserves exitCode, stderr, and timedOut in ApiRequestError for /af/start $label",
    async ({
      status,
      body,
      expectedCode,
      expectedExitCode,
      expectedTimedOut,
      expectedStderr,
      expectedParts,
    }) => {
      vi.stubGlobal(
        "fetch",
        vi.fn(async () => Response.json(body, { status })),
      );
      const fetcher = createFetcher("http://desk", () => {});
      const client = createHttpClient("http://desk");

      for (const invoke of [
        () => fetcher.post("/af/start", { project }),
        () => client.afOp("start", { project }),
      ]) {
        let caught: unknown;
        try {
          await invoke();
        } catch (err) {
          caught = err;
        }
        expect(caught).toBeInstanceOf(ApiRequestError);
        const apiErr = caught as ApiRequestError;
        expect(apiErr.status).toBe(status);
        expect(apiErr.code).toBe(expectedCode);
        expect(apiErr.exitCode).toBe(expectedExitCode);
        expect(apiErr.timedOut).toBe(expectedTimedOut);
        expect(apiErr.stderr).toBe(expectedStderr);
        for (const part of expectedParts) {
          expect(apiErr.message).toContain(part);
        }
        if (expectedExitCode === undefined) expect(apiErr.message).not.toContain("exit");
      }
    },
  );

  it("preserves structured AfStartRefusalDiagnostic on 422 composition_invalid and 409 kit_too_old", async () => {
    const cases = [
      {
        status: 422,
        diagnostic: {
          code: "composition_invalid" as const,
          exitCode: 2 as const,
          message: "Fix the custom v2 YAML composition validation errors and retry `af start`.",
          errors: [{ code: "V07", path: "edges.review", message: "forward cycle" }],
        },
        stderr: "af: composition_invalid: forward cycle\n",
      },
      {
        status: 409,
        diagnostic: {
          code: "kit_too_old" as const,
          exitCode: 78 as const,
          message: "Run `af install` for this repository after unfinished runs settle.",
        },
        stderr: "af: kit_too_old: requires afdesk/5\n",
      },
    ];

    for (const tc of cases) {
      vi.stubGlobal(
        "fetch",
        vi.fn(async () =>
          Response.json(
            {
              error: { code: tc.diagnostic.code, message: tc.stderr.trim() },
              code: tc.diagnostic.exitCode,
              stdout: "",
              stderr: tc.stderr,
              timedOut: false,
              diagnostic: tc.diagnostic,
            },
            { status: tc.status },
          ),
        ),
      );
      const client = createHttpClient("http://desk");
      let caught: unknown;
      try {
        await client.afOp("start", { project });
      } catch (err) {
        caught = err;
      }
      expect(caught).toBeInstanceOf(ApiRequestError);
      const apiErr = caught as ApiRequestError;
      expect(apiErr.status).toBe(tc.status);
      expect(apiErr.code).toBe(tc.diagnostic.code);
      expect(apiErr.exitCode).toBe(tc.diagnostic.exitCode);
      expect(apiErr.diagnostic).toEqual(tc.diagnostic);
    }
  });

  it("accepts close and merge exit 4 as a partial result but still fails other exits", async () => {
    const closeBody = { project, run };
    let reply = cliPending;
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(reply)),
    );
    const client = createHttpClient("http://desk");

    await expect(client.afOp("close", closeBody)).resolves.toMatchObject({ code: 4 });
    await expect(client.afOp("merge", closeBody)).resolves.toMatchObject({ code: 4 });

    reply = { ...cliSuccess, code: 1, stderr: "reconcile failed\n" };
    await expect(client.afOp("close", closeBody)).rejects.toMatchObject({
      code: "af_failed",
      exitCode: 1,
    });

    reply = { ...cliSuccess, code: 2, stderr: "sha_mismatch\n" };
    await expect(client.afOp("merge", closeBody)).rejects.toMatchObject({
      code: "af_failed",
      exitCode: 2,
    });

    reply = cliPending;
    await expect(client.afOp("claim", { project, card: "c1" })).rejects.toMatchObject({
      code: "af_failed",
      exitCode: 4,
    });
  });

  it("shows the worktree GC button only when af.gc_run is available", async () => {
    const worktreeCard = { key: "card:gc", run, card_state: "WORKING", title: "GC test" };
    const worktreeRun = { run, card_state: "WORKING", worktree: "/repos/project-1/wt/run-1" };
    const base = await snapshotResponse({
      ...projectState,
      cards: [worktreeCard],
      runs: [worktreeRun],
    });
    const makeSnapshot = (
      gcState: { state: "available" } | { state: "unavailable"; reason: "missing_dependency" },
      seq: number,
    ) => ({
      ...base,
      seq,
      capabilities: {
        schema: 1,
        items: {
          ...base.capabilities?.items,
          "af.gc_run": gcState,
        },
      },
    });
    let current = makeSnapshot({ state: "unavailable", reason: "missing_dependency" }, base.seq);
    const gcCalls: unknown[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(current);
        gcCalls.push(JSON.parse(String(init?.body ?? "{}")));
        return Response.json(cliSuccess);
      }),
    );
    const view = renderWithClient(
      <AfCardList projectId={project} />,
      createHttpClient("http://desk"),
    );

    await screen.findByText("GC test");
    expect(screen.queryByTestId("af-action-gc")).toBeNull();

    current = makeSnapshot({ state: "available" }, base.seq + 1);
    await view.queryClient.refetchQueries();
    fireEvent.click(await screen.findByTestId("af-action-gc"));
    await waitFor(() => expect(gcCalls).toEqual([{ project, run }]));
  });
});
