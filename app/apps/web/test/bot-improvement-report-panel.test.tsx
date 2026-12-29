import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotImprovementReportPanel } from "@/components/bots/bot-workspace";
import { renderWithClient } from "./utils";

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

function openPanel(initialProjectId = "proj-1") {
  const view = renderWithClient(
    <BotImprovementReportPanel
      botId="bot-1"
      conversationId="conv-1"
      initialProjectId={initialProjectId}
      locked={false}
    />,
  );
  const details = screen.getByTestId("inspector-disclosure-project-improvement") as HTMLDetailsElement;
  details.open = true;
  fireEvent(details, new Event("toggle"));
  return view;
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
});
