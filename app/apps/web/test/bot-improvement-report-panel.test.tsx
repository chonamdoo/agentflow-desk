import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotImprovementReportPanel } from "@/components/bots/bot-workspace";
import { ClientProvider } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";

function jsonResponse(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function deferredResponse() {
  let resolve!: (res: Response) => void;
  const promise = new Promise<Response>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

function openPanel(initialProjectId = "proj-1", handoffSupported = false) {
  const client = createMockClient();
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  queryClient.setQueryData(snapshotKey, {
    capabilities: {
      schema: 1,
      items: {
        "bots.project_improvement_handoff": handoffSupported
          ? { state: "available" }
          : { state: "unavailable", reason: "disabled" },
      },
    },
  });
  const view = render(
    <ClientProvider client={client}>
      <QueryClientProvider client={queryClient}>
        <BotImprovementReportPanel
          botId="bot-1"
          conversationId="conv-1"
          initialProjectId={initialProjectId}
          locked={false}
          handoffSupported={handoffSupported}
        />
      </QueryClientProvider>
    </ClientProvider>,
  );
  const details = screen.getByTestId("inspector-disclosure-project-improvement") as HTMLDetailsElement;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  return { ...view, client, queryClient };
}

const sampleReport = (projectId: string, reportId: string, target: string) => ({
  reportId,
  revision: 1,
  projectId,
  conversationId: "conv-1",
  statusCode: "ready",
  candidates: [
    {
      id: "cand-1",
      target,
      task: "Reduce latency",
      risk: "low",
      measurementIds: ["m-1"],
      verdict: "needs_check",
      reasonCode: null,
    },
  ],
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("BotImprovementReportPanel lifecycle", () => {
  it("settles loadReport cleanly across loading re-renders", async () => {
    const getDeferred = deferredResponse();
    vi.spyOn(globalThis, "fetch").mockImplementation(() => getDeferred.promise);

    openPanel("proj-1");
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-1" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));

    expect(await screen.findByText("Loading report…")).toBeTruthy();

    getDeferred.resolve(jsonResponse(sampleReport("proj-1", "rep-1", "suite-load")));
    expect(await screen.findByText("suite-load")).toBeTruthy();
  });

  it("settles submitReport and requestRefutation cleanly across busy re-renders", async () => {
    const createDeferred = deferredResponse();
    const loadDeferred = deferredResponse();
    const refuteDeferred = deferredResponse();
    const refreshDeferred = deferredResponse();
    let getCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/refute")) {
        return refuteDeferred.promise;
      }
      if (init?.method === "POST" && url.endsWith("/reports")) {
        return createDeferred.promise;
      }
      getCount += 1;
      return getCount === 1 ? loadDeferred.promise : refreshDeferred.promise;
    });

    openPanel("proj-1");
    fireEvent.change(screen.getByPlaceholderText("Report message ID"), {
      target: { value: "msg-src-1" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    expect(await screen.findByRole("button", { name: "Submitting…" })).toBeTruthy();

    createDeferred.resolve(
      jsonResponse({ reportId: "rep-new", revision: 1, messageId: "msg-rep-1" }, 201),
    );
    await waitFor(() => expect(getCount).toBe(1));
    loadDeferred.resolve(jsonResponse(sampleReport("proj-1", "rep-new", "suite-created")));
    expect(await screen.findByText("suite-created")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Request refutation" }));
    expect(await screen.findByRole("button", { name: "Requesting…" })).toBeTruthy();

    refuteDeferred.resolve(
      jsonResponse(
        { reportId: "rep-new", candidateId: "cand-1", reviewTurnId: "revturn-1" },
        202,
      ),
    );
    await waitFor(() => expect(getCount).toBe(2));
    refreshDeferred.resolve(
      jsonResponse({
        ...sampleReport("proj-1", "rep-new", "suite-created"),
        candidates: [
          {
            ...sampleReport("proj-1", "rep-new", "suite-created").candidates[0],
            verdict: "proceed",
          },
        ],
      }),
    );

    expect(await screen.findByText("Independent refutation requested.")).toBeTruthy();
    expect(await screen.findByText(/Verified/)).toBeTruthy();
  });

  it("ignores stale in-flight responses and resets busy state when projectId changes", async () => {
    const staleDeferred = deferredResponse();
    const nextDeferred = deferredResponse();
    let callCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(() => {
      callCount += 1;
      return callCount === 1 ? staleDeferred.promise : nextDeferred.promise;
    });

    openPanel("proj-1");
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-stale" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    expect(await screen.findByText("Loading report…")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.change(screen.getByPlaceholderText("Project ID"), { target: { value: "proj-2" } });
    expect(screen.queryByText("Loading report…")).toBeNull();
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(false);

    staleDeferred.resolve(jsonResponse(sampleReport("proj-1", "rep-stale", "stale-target")));
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText("stale-target")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    nextDeferred.resolve(jsonResponse(sampleReport("proj-2", "rep-stale", "proj-2-target")));
    expect(await screen.findByText("proj-2-target")).toBeTruthy();
  });

  it("disables sibling actions while busy and never leaves buttons stuck after supersession", async () => {
    const initialLoadDeferred = deferredResponse();
    const reloadDeferred = deferredResponse();
    const createDeferred = deferredResponse();
    const proj2LoadDeferred = deferredResponse();
    const refuteDeferred = deferredResponse();
    const refreshDeferred = deferredResponse();
    let getCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/refute")) {
        return refuteDeferred.promise;
      }
      if (init?.method === "POST" && url.endsWith("/reports")) {
        return createDeferred.promise;
      }
      getCount += 1;
      if (getCount === 1) return initialLoadDeferred.promise;
      if (getCount === 2) return reloadDeferred.promise;
      if (getCount === 3) return proj2LoadDeferred.promise;
      return refreshDeferred.promise;
    });

    openPanel("proj-1");
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-1" } });
    fireEvent.change(screen.getByPlaceholderText("Report message ID"), {
      target: { value: "msg-src-1" },
    });

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    initialLoadDeferred.resolve(jsonResponse(sampleReport("proj-1", "rep-1", "suite-1")));
    expect(await screen.findByText("suite-1")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByRole("button", { name: "Request refutation" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    reloadDeferred.resolve(jsonResponse(sampleReport("proj-1", "rep-1", "suite-1")));
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(
        false,
      ),
    );

    fireEvent.click(screen.getByRole("button", { name: "Submit" }));
    expect(await screen.findByRole("button", { name: "Submitting…" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Submitting…" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Request refutation" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    fireEvent.change(screen.getByPlaceholderText("Project ID"), { target: { value: "proj-2" } });
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      false,
    );
    createDeferred.resolve(
      jsonResponse({ reportId: "rep-stale", revision: 1, messageId: "msg-stale" }, 201),
    );
    await new Promise((r) => setTimeout(r, 20));
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      false,
    );

    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    proj2LoadDeferred.resolve(jsonResponse(sampleReport("proj-2", "rep-1", "suite-2")));
    expect(await screen.findByText("suite-2")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Request refutation" }));
    expect(await screen.findByRole("button", { name: "Requesting…" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByRole("button", { name: "Requesting…" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    refuteDeferred.resolve(
      jsonResponse(
        { reportId: "rep-1", candidateId: "cand-1", reviewTurnId: "revturn-2" },
        202,
      ),
    );
    await waitFor(() => expect(getCount).toBe(4));
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByRole("button", { name: "Requesting…" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    refreshDeferred.resolve(jsonResponse(sampleReport("proj-2", "rep-1", "suite-2")));
    expect(await screen.findByText("Independent refutation requested.")).toBeTruthy();
    await waitFor(() => {
      expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(
        false,
      );
      expect((screen.getByRole("button", { name: "Submit" }) as HTMLButtonElement).disabled).toBe(
        false,
      );
      expect(
        (screen.getByRole("button", { name: "Request refutation" }) as HTMLButtonElement).disabled,
      ).toBe(false);
    });
  });

  it("hides selection when handoff capability is disabled or verdict is not proceed", async () => {
    vi.spyOn(globalThis, "fetch").mockImplementation(() =>
      Promise.resolve(
        jsonResponse({
          ...sampleReport("proj-1", "rep-1", "suite-gate"),
          candidates: [
            {
              ...sampleReport("proj-1", "rep-1", "suite-gate").candidates[0],
              verdict: "proceed",
            },
          ],
        }),
      ),
    );

    openPanel("proj-1", false);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-1" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    expect(await screen.findByText("suite-gate")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Request approval" })).toBeNull();
    cleanup();

    vi.spyOn(globalThis, "fetch").mockImplementation(() =>
      Promise.resolve(jsonResponse(sampleReport("proj-1", "rep-2", "suite-unverified"))),
    );
    openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-2" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    expect(await screen.findByText("suite-unverified")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Request approval" })).toBeNull();
  });

  it("keeps controls busy through select POST and refresh GET and renders handoff state", async () => {
    const loadDeferred = deferredResponse();
    const selectDeferred = deferredResponse();
    const refreshDeferred = deferredResponse();
    let getCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/select")) {
        return selectDeferred.promise;
      }
      getCount += 1;
      return getCount === 1 ? loadDeferred.promise : refreshDeferred.promise;
    });

    openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-sel" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    loadDeferred.resolve(
      jsonResponse({
        ...sampleReport("proj-1", "rep-sel", "suite-proceed"),
        candidates: [
          {
            ...sampleReport("proj-1", "rep-sel", "suite-proceed").candidates[0],
            verdict: "proceed",
          },
        ],
      }),
    );

    const selectBtn = await screen.findByRole("button", { name: "Request approval" });
    fireEvent.click(selectBtn);

    expect(await screen.findByRole("button", { name: "Selecting…" })).toBeTruthy();
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Request refutation" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByRole("button", { name: "Selecting…" }) as HTMLButtonElement).disabled).toBe(
      true,
    );

    selectDeferred.resolve(
      jsonResponse(
        {
          reportId: "rep-sel",
          candidateId: "cand-1",
          approvalId: "appr-1",
          policyEpoch: 1,
          payloadSha256: "a".repeat(64),
        },
        201,
      ),
    );
    await waitFor(() => expect(getCount).toBe(2));
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(true);
    expect(await screen.findByText(/appr-1/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Selecting…" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Request approval" })).toBeNull();

    refreshDeferred.resolve(
      jsonResponse({
        ...sampleReport("proj-1", "rep-sel", "suite-proceed"),
        selectedCandidateId: "cand-1",
        candidates: [
          {
            ...sampleReport("proj-1", "rep-sel", "suite-proceed").candidates[0],
            verdict: "proceed",
            approvalId: "appr-1",
            handoffStatus: "submitted",
            handoffRef: "del-123",
          },
        ],
      }),
    );

    expect(await screen.findByText(/appr-1/)).toBeTruthy();
    expect(await screen.findByText(/Submitted/)).toBeTruthy();
    expect(await screen.findByText(/del-123/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Request approval" })).toBeNull();
    await waitFor(() => {
      expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(
        false,
      );
    });
  });

  it("shows selection errors and re-enables the button", async () => {
    let getCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/select")) {
        return Promise.resolve(
          jsonResponse(
            { error: { code: "selection_conflict", message: "Already selected" } },
            409,
          ),
        );
      }
      getCount += 1;
      return Promise.resolve(
        jsonResponse({
          ...sampleReport("proj-1", "rep-err", "suite-err"),
          candidates: [
            {
              ...sampleReport("proj-1", "rep-err", "suite-err").candidates[0],
              verdict: "proceed",
            },
          ],
        }),
      );
    });

    openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-err" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    fireEvent.click(await screen.findByRole("button", { name: "Request approval" }));

    expect(await screen.findByText("Already selected")).toBeTruthy();
    expect(getCount).toBe(1);
    expect(
      (screen.getByRole("button", { name: "Request approval" }) as HTMLButtonElement).disabled,
    ).toBe(false);
  });

  it("keeps selected approval visible and surfaces error when follow-up GET fails after 201 select", async () => {
    let getCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/select")) {
        return Promise.resolve(
          jsonResponse(
            {
              reportId: "rep-gf",
              candidateId: "cand-1",
              approvalId: "impr_appr_gf-1",
              policyEpoch: 1,
              payloadSha256: "b".repeat(64),
            },
            201,
          ),
        );
      }
      getCount += 1;
      if (getCount === 1) {
        return Promise.resolve(
          jsonResponse({
            ...sampleReport("proj-1", "rep-gf", "suite-gf"),
            candidates: [
              {
                ...sampleReport("proj-1", "rep-gf", "suite-gf").candidates[0],
                verdict: "proceed",
              },
            ],
          }),
        );
      }
      return Promise.resolve(
        jsonResponse({ error: { code: "internal_error", message: "Refresh failed" } }, 500),
      );
    });

    openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-gf" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    fireEvent.click(await screen.findByRole("button", { name: "Request approval" }));

    expect(await screen.findByText(/impr_appr_gf-1/)).toBeTruthy();
    expect(await screen.findByText("Refresh failed")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Request approval" })).toBeNull();
  });

  it("ignores stale select responses after projectId change or unmount", async () => {
    const selectDeferred = deferredResponse();
    let getCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/select")) {
        return selectDeferred.promise;
      }
      getCount += 1;
      return Promise.resolve(
        jsonResponse({
          ...sampleReport("proj-1", "rep-mid", "suite-mid"),
          candidates: [
            {
              ...sampleReport("proj-1", "rep-mid", "suite-mid").candidates[0],
              verdict: "proceed",
            },
          ],
        }),
      );
    });

    const view = openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), { target: { value: "rep-mid" } });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    fireEvent.click(await screen.findByRole("button", { name: "Request approval" }));
    expect(await screen.findByRole("button", { name: "Selecting…" })).toBeTruthy();

    fireEvent.change(screen.getByPlaceholderText("Project ID"), { target: { value: "proj-2" } });
    expect((screen.getByRole("button", { name: "Load" }) as HTMLButtonElement).disabled).toBe(false);
    selectDeferred.resolve(
      jsonResponse(
        {
          reportId: "rep-mid",
          candidateId: "cand-1",
          approvalId: "impr_appr_stale",
          policyEpoch: 1,
          payloadSha256: "c".repeat(64),
        },
        201,
      ),
    );
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText(/impr_appr_stale/)).toBeNull();
    expect(getCount).toBe(1);
    view.unmount();

    const unmountDeferred = deferredResponse();
    let unmountGetCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/select")) {
        return unmountDeferred.promise;
      }
      unmountGetCount += 1;
      return Promise.resolve(
        jsonResponse({
          ...sampleReport("proj-1", "rep-unmount", "suite-unmount"),
          candidates: [
            {
              ...sampleReport("proj-1", "rep-unmount", "suite-unmount").candidates[0],
              verdict: "proceed",
            },
          ],
        }),
      );
    });
    const view2 = openPanel("proj-1", true);
    fireEvent.change(screen.getByPlaceholderText("Report ID"), {
      target: { value: "rep-unmount" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Load" }));
    fireEvent.click(await screen.findByRole("button", { name: "Request approval" }));
    const callsBeforeUnmount = unmountGetCount;
    expect(callsBeforeUnmount).toBe(1);
    view2.unmount();
    unmountDeferred.resolve(
      jsonResponse(
        {
          reportId: "rep-unmount",
          candidateId: "cand-1",
          approvalId: "impr_appr_unmount",
          policyEpoch: 1,
          payloadSha256: "d".repeat(64),
        },
        201,
      ),
    );
    await new Promise((r) => setTimeout(r, 20));
    expect(unmountGetCount).toBe(callsBeforeUnmount);
  });
});
