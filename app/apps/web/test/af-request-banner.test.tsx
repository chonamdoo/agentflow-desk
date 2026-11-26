import type { AfProjectState, AfRun, Snapshot } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const PROJECT_ID = "proj-1";
const RUN_1 = "run-1";
const REQ_1 = "11111111-1111-4111-8111-111111111111";

async function buildSnapshot(
  projectState: Partial<AfProjectState>,
  overrides: Partial<Snapshot> = {},
): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  const state: AfProjectState = {
    id: PROJECT_ID,
    path: "/repos/proj-1",
    cards: [],
    runs: [],
    ...projectState,
  };
  return {
    ...base,
    ...overrides,
    af: {
      projects: [state],
      cards: state.cards,
      runs: state.runs,
    },
  };
}

function makeWorkingState(
  cardOverrides: Partial<AfProjectState["cards"][number]> = {},
  runOverrides: Partial<AfRun> = {},
): Partial<AfProjectState> {
  const runId = cardOverrides.run === undefined ? RUN_1 : cardOverrides.run;
  return {
    cards: [
      {
        key: "card:task-1",
        origin: "card:task-1",
        title: "Build cloud banner",
        run: runId,
        request_id: REQ_1,
        card_state: "WORKING",
        ...cardOverrides,
      },
    ],
    runs: runId
      ? [
          {
            run: runId,
            project: PROJECT_ID,
            desired: "live",
            card_state: "WORKING",
            ...runOverrides,
          },
        ]
      : [],
  };
}

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("Model 12 5-State Request Banner (9 screen invariants)", () => {
  it("1. remote_optimistic (R1): shows 요청 중 on send and never 접수됨 before response", async () => {
    const snap = await buildSnapshot(makeWorkingState());
    const pendingAbort = Promise.withResolvers<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/af/abort-run")) return pendingAbort.promise;
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    const banner = await screen.findByTestId("af-request-banner");
    expect(banner.getAttribute("data-banner-state")).toBe("requesting");
    expect(banner.textContent).toContain("요청 중");
    expect(banner.textContent).not.toContain("접수됨");
    expect(card.getByTestId("af-card-state").textContent).toContain("WORKING");

    pendingAbort.resolve(Response.json({ code: 0, stdout: "", stderr: "", timedOut: false }));
    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "accepted",
      );
    });
  });

  it("2. remote_eof_accept (R1): treats EOF, exit 75, and network drop as 접수 여부 미확인 and never asserts 미접수", async () => {
    for (const mode of ["eof", "code75", "network"] as const) {
      const snap = await buildSnapshot(makeWorkingState());
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string) => {
          if (url.endsWith("/api/snapshot")) return Response.json(snap);
          if (url.endsWith("/api/af/abort-run")) {
            if (mode === "network") throw new TypeError("Failed to fetch");
            if (mode === "code75") {
              return Response.json({
                code: 75,
                stdout: "",
                stderr: JSON.stringify({ error: "remote_unreachable", accepted: "unknown" }),
                timedOut: false,
              });
            }
            return new Response("", { status: 502 });
          }
          return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
        }),
      );

      const view = renderWithClient(
        <AfCardList projectId={PROJECT_ID} />,
        createHttpClient("http://desk"),
      );
      const card = within(await screen.findByTestId("af-card-card:task-1"));
      fireEvent.click(card.getByTestId("af-action-abort"));

      const banner = await screen.findByTestId("af-request-banner");
      await waitFor(() => {
        expect(banner.getAttribute("data-banner-state")).toBe("unknown");
      });
      expect(banner.textContent).toContain("접수 여부 미확인");
      expect(banner.textContent).toContain("지금은 표지가 없어요 · 다시 누르기");
      expect(banner.textContent).not.toContain("접수됨");
      expect(banner.textContent).not.toContain("미접수");
      view.unmount();
    }
  });

  it("3. remote_code4_durable (R1): inspects code 4 pending for intent_durability", async () => {
    const snap = await buildSnapshot(makeWorkingState());
    let attempt = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/af/abort-run")) {
          attempt += 1;
          if (attempt === 1) {
            return Response.json({
              code: 4,
              stdout: JSON.stringify({ pending: ["intent_durability", "leaf:worker-1"] }),
              stderr: "",
              timedOut: false,
            });
          }
          return Response.json({
            code: 4,
            stdout: JSON.stringify({ pending: ["leaf:worker-1"] }),
            stderr: "",
            timedOut: false,
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    const banner = await screen.findByTestId("af-request-banner");
    await waitFor(() => {
      expect(banner.getAttribute("data-banner-state")).toBe("effective_unconfirmed");
    });
    expect(banner.textContent).toContain("취소 중 · 저장 확인 대기");
    expect(banner.textContent).not.toContain("접수됨");
    view.unmount();

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card2 = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card2.getByTestId("af-action-abort"));
    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "accepted",
      );
    });
    expect(screen.getByTestId("af-request-banner").textContent).toContain("접수됨");
  });

  it("4. remote_aborting_durable (R1): board ABORTING promotes unknown to 취소 중 · 저장 확인 대기, never 접수됨", async () => {
    let snapshotState = makeWorkingState();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(await buildSnapshot(snapshotState));
        if (url.endsWith("/api/af/abort-run")) throw new TypeError("Failed to fetch");
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
    });

    snapshotState = makeWorkingState(
      { card_state: "ABORTING", cleanup: { pending: ["intent_durability"] } },
      {
        desired: "aborted",
        card_state: "ABORTING",
        cleanup: { pending: ["intent_durability"], recovery: [] },
      },
    );
    await view.queryClient.refetchQueries();

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "effective_unconfirmed",
      );
    });
    expect(screen.getByTestId("af-request-banner").textContent).toContain(
      "취소 중 · 저장 확인 대기",
    );
    expect(screen.getByTestId("af-request-banner").textContent).not.toContain("접수됨");
  });

  it("5. remote_code0_cancelled (R2): exit code 0 never rewrites card_state to CANCELLED and already done clears banner", async () => {
    const snap = await buildSnapshot(makeWorkingState());
    let call = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/af/abort-run")) {
          call += 1;
          if (call === 1) {
            return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
          }
          return Response.json({
            code: 0,
            stdout: JSON.stringify({ already: "done" }),
            stderr: "",
            timedOut: false,
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "accepted",
      );
    });
    expect(card.getByTestId("af-card-state").textContent).toContain("WORKING");
    expect(card.getByTestId("af-card-state").textContent).not.toContain("CANCELLED");
    view.unmount();

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card2 = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card2.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.queryByTestId("af-request-banner")).toBeNull();
    });
    expect(card2.getByTestId("af-card-state").textContent).toContain("WORKING");
  });

  it("6. remote_no_deadline (R4): expires 요청 중 into 접수 여부 미확인 on client deadline and ignores late response", async () => {
    const snap = await buildSnapshot(makeWorkingState());
    vi.useFakeTimers();
    const pendingAbort = Promise.withResolvers<Response>();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/af/abort-run")) return pendingAbort.promise;
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(
      <AfCardList projectId={PROJECT_ID} abortDeadlineMs={250} />,
      createHttpClient("http://desk"),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    const card = within(screen.getByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));
    expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
      "requesting",
    );

    await act(async () => {
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
      "unknown",
    );

    await act(async () => {
      pendingAbort.resolve(Response.json({ code: 0, stdout: "", stderr: "", timedOut: false }));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
      "unknown",
    );
  });

  it("7. remote_no_reread (R5): reconciles unknown banner against refreshed board for CANCELLED and done", async () => {
    let snapshotState = makeWorkingState();
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(await buildSnapshot(snapshotState));
        if (url.endsWith("/api/af/abort-run")) throw new TypeError("Failed to fetch");
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
    });

    snapshotState = makeWorkingState(
      { card_state: "CANCELLED" },
      { desired: "aborted", card_state: "CANCELLED", cleanup: { pending: [], recovery: [] } },
    );
    await view.queryClient.refetchQueries();

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "accepted",
      );
    });
    expect(card.getByTestId("af-card-state").textContent).toContain("CANCELLED");

    const doneState = makeWorkingState(
      { card_state: "MERGED" },
      { desired: "done", card_state: "MERGED" },
    );
    snapshotState = makeWorkingState();
    view.unmount();

    const view2 = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );
    const card2 = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card2.getByTestId("af-action-abort"));
    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
    });
    snapshotState = doneState;
    await view2.queryClient.refetchQueries();
    await waitFor(() => {
      expect(screen.queryByTestId("af-request-banner")).toBeNull();
    });
  });

  it("8. remote_no_demote (R6): demotes effective_unconfirmed to unknown on disconnect while keeping accepted durable", async () => {
    const snap = await buildSnapshot(
      makeWorkingState(
        { card_state: "ABORTING", cleanup: { pending: ["intent_durability"] } },
        {
          desired: "aborted",
          card_state: "ABORTING",
          cleanup: { pending: ["intent_durability"], recovery: [] },
        },
      ),
    );
    const initialSnap = await buildSnapshot(makeWorkingState());
    let snapCalls = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) {
          snapCalls += 1;
          return Response.json(snapCalls === 1 ? initialSnap : snap);
        }
        if (url.endsWith("/api/af/abort-run")) {
          return Response.json({
            code: 4,
            stdout: JSON.stringify({ pending: ["intent_durability"] }),
            stderr: "",
            timedOut: false,
          });
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "effective_unconfirmed",
      );
    });

    act(() => {
      useConnectionStore.getState().markDisconnected(Date.now());
    });

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
    });
    expect(screen.getByTestId("af-request-banner").textContent).toContain("접수 여부 미확인");
  });

  it("9. remote_retry_by_origin (R8) and rejected codes: pins run/request_id and renders 이번 요청 거절됨(코드)", async () => {
    const ops: Array<{ op: string; body: Record<string, unknown> }> = [];
    const snap = await buildSnapshot(makeWorkingState());
    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        const op = url.split("/").at(-1) ?? "";
        ops.push({ op, body: JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown> });
        return Response.json({
          code: 3,
          stdout: "",
          stderr: "commit gate busy",
          timedOut: false,
        });
      }),
    );

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    const banner = await screen.findByTestId("af-request-banner");
    await waitFor(() => {
      expect(banner.getAttribute("data-banner-state")).toBe("rejected");
    });
    expect(banner.textContent).toContain("이번 요청 거절됨(3)");

    fireEvent.click(within(banner).getByTestId("af-request-banner-retry"));
    await waitFor(() => {
      expect(ops).toHaveLength(2);
    });
    expect(ops).toEqual([
      { op: "abort-run", body: { project: PROJECT_ID, run: RUN_1 } },
      { op: "abort-run", body: { project: PROJECT_ID, run: RUN_1 } },
    ]);
    for (const call of ops) {
      expect(call.body).not.toHaveProperty("card");
    }
  });

  it("10. scopes deadline timer and pending cleanup by attemptId across retries", async () => {
    const snap = await buildSnapshot(makeWorkingState());
    const firstAbort = Promise.withResolvers<Response>();
    const secondAbort = Promise.withResolvers<Response>();
    let abortCalls = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) return Response.json(snap);
        if (url.endsWith("/api/af/abort-run")) {
          abortCalls += 1;
          return abortCalls === 1 ? firstAbort.promise : secondAbort.promise;
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    vi.useFakeTimers();
    try {
      renderWithClient(
        <AfCardList projectId={PROJECT_ID} abortDeadlineMs={1_000} />,
        createHttpClient("http://desk"),
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(0);
      });

      const card = within(screen.getByTestId("af-card-card:task-1"));
      await act(async () => {
        fireEvent.click(card.getByTestId("af-action-abort"));
        await vi.advanceTimersByTimeAsync(1_050);
      });

      const banner = screen.getByTestId("af-request-banner");
      expect(banner.getAttribute("data-banner-state")).toBe("unknown");

      await act(async () => {
        fireEvent.click(within(banner).getByTestId("af-request-banner-retry"));
        await vi.advanceTimersByTimeAsync(0);
      });
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "requesting",
      );
      expect(card.getByTestId("af-action-abort").hasAttribute("disabled")).toBe(true);

      await act(async () => {
        firstAbort.reject(new Error("late network failure"));
        await vi.advanceTimersByTimeAsync(0);
      });

      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "requesting",
      );
      expect(card.getByTestId("af-action-abort").hasAttribute("disabled")).toBe(true);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(1_050);
      });
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
      expect(card.getByTestId("af-action-abort").hasAttribute("disabled")).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });

  it("11. rereads and reconciles the board after an ambiguous abort failure resolves in snapshot", async () => {
    const workingSnap = await buildSnapshot(makeWorkingState());
    const cancelledSnap = await buildSnapshot(
      makeWorkingState(
        { card_state: "CANCELLED" },
        { card_state: "CANCELLED", desired: "cancelled" },
      ),
    );
    let snapshotCalls = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string) => {
        if (url.endsWith("/api/snapshot")) {
          snapshotCalls += 1;
          return Response.json(snapshotCalls <= 1 ? workingSnap : cancelledSnap);
        }
        if (url.endsWith("/api/af/abort-run")) {
          throw new Error("ECONNRESET");
        }
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    renderWithClient(<AfCardList projectId={PROJECT_ID} />, createHttpClient("http://desk"));
    const card = within(await screen.findByTestId("af-card-card:task-1"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(snapshotCalls).toBeGreaterThanOrEqual(2);
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "accepted",
      );
    });
  });
});
