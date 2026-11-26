import type { AfProjectState, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AfCardList } from "@/components/af/af-card-list";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const PROJECT_ID = "proj-race";
const RUN_OLD = "run-old-1";
const RUN_NEW = "run-new-2";
const REQ_OLD = "11111111-1111-4111-8111-111111111111";
const REQ_NEW = "22222222-2222-4222-8222-222222222222";

async function snapshotWith(projectState: AfProjectState): Promise<Snapshot> {
  const base = await createMockClient().getSnapshot();
  return {
    ...base,
    af: {
      projects: [projectState],
      cards: projectState.cards,
      runs: projectState.runs,
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnectionStore.getState().resetHostConnection();
});

describe("Abort target pinning across 2-screen same-card race", () => {
  it("pins old run on retry when a second screen starts a new run on the same card while stale response/snapshot arrives late", async () => {
    const oldState: AfProjectState = {
      id: PROJECT_ID,
      path: "/repos/proj-race",
      cards: [
        {
          key: "card:shared",
          origin: "card:shared",
          title: "Shared card",
          request_id: REQ_OLD,
          run: RUN_OLD,
          card_state: "WORKING",
        },
      ],
      runs: [{ run: RUN_OLD, project: PROJECT_ID, desired: "live", card_state: "WORKING" }],
    };

    const newRunState: AfProjectState = {
      id: PROJECT_ID,
      path: "/repos/proj-race",
      cards: [
        {
          key: "card:shared",
          origin: "card:shared",
          title: "Shared card",
          request_id: REQ_NEW,
          run: RUN_NEW,
          card_state: "WORKING",
        },
      ],
      runs: [
        { run: RUN_OLD, project: PROJECT_ID, desired: "live", card_state: "WORKING" },
        { run: RUN_NEW, project: PROJECT_ID, desired: "live", card_state: "WORKING" },
      ],
    };

    let currentState: AfProjectState = oldState;
    const staleAbort = Promise.withResolvers<Response>();
    const staleSnapshot = Promise.withResolvers<Response>();
    const recordedOps: Array<{ op: string; body: Record<string, unknown> }> = [];
    let holdNextScreenASnapshot = false;

    const oldSnapJson = await snapshotWith(oldState);
    const newSnapJson = await snapshotWith(newRunState);

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) {
          if (url.startsWith("http://desk-a") && holdNextScreenASnapshot) {
            holdNextScreenASnapshot = false;
            return staleSnapshot.promise;
          }
          return Response.json(currentState === oldState ? oldSnapJson : newSnapJson);
        }
        const op = url.split("/").at(-1) ?? "";
        const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
        recordedOps.push({ op, body });
        if (recordedOps.length === 1) return staleAbort.promise;
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const screenA = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk-a"),
    );

    const cardA = within(await screen.findByTestId("af-card-card:shared"));
    fireEvent.click(cardA.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(recordedOps).toEqual([
        { op: "abort-run", body: { project: PROJECT_ID, run: RUN_OLD } },
      ]);
    });

    holdNextScreenASnapshot = true;
    const staleRefetchPromise = screenA.queryClient.refetchQueries();

    currentState = newRunState;
    const screenB = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk-b"),
    );
    await waitFor(() => {
      expect(screenB.container.textContent).toContain(RUN_NEW);
    });

    staleAbort.reject(new TypeError("Connection lost while awaiting response"));

    await waitFor(() => {
      const banner = within(screenA.container).getByTestId("af-request-banner");
      expect(banner.getAttribute("data-banner-state")).toBe("unknown");
      expect(banner.getAttribute("data-target")).toBe(`run:${RUN_OLD}`);
    });

    staleSnapshot.resolve(Response.json(oldSnapJson));
    await staleRefetchPromise;
    await screenA.queryClient.refetchQueries();

    await waitFor(() => {
      expect(within(screenA.container).getByText(`run: ${RUN_NEW}`)).toBeTruthy();
    });

    const retryBtn = within(screenA.container).getByTestId("af-request-banner-retry");
    fireEvent.click(retryBtn);

    await waitFor(() => {
      expect(recordedOps).toHaveLength(2);
    });
    expect(recordedOps[1]).toEqual({
      op: "abort-run",
      body: { project: PROJECT_ID, run: RUN_OLD },
    });
    expect(recordedOps[1]?.body).not.toHaveProperty("card");
    expect(recordedOps[1]?.body).not.toEqual({ project: PROJECT_ID, run: RUN_NEW });

    const newCardInA = within(within(screenA.container).getByTestId("af-card-card:shared"));
    expect(newCardInA.getByTestId("af-card-state").textContent).toContain("WORKING");
    const newCardInB = within(within(screenB.container).getByTestId("af-card-card:shared"));
    expect(newCardInB.getByTestId("af-card-state").textContent).toContain("WORKING");
  });

  it("pins pre-genesis request_id when card has no run yet and a replacement run starts later", async () => {
    const queuedState: AfProjectState = {
      id: PROJECT_ID,
      path: "/repos/proj-race",
      cards: [
        {
          key: "card:pregen",
          origin: "card:pregen",
          title: "Queued start",
          request_id: REQ_OLD,
          run: null,
          card_state: "QUEUED",
        },
      ],
      runs: [],
      requests: [{ request_id: REQ_OLD, origin: "card:pregen", run: null, state: "pending" }],
    };

    const replacementState: AfProjectState = {
      id: PROJECT_ID,
      path: "/repos/proj-race",
      cards: [
        {
          key: "card:pregen",
          origin: "card:pregen",
          title: "Queued start",
          request_id: REQ_NEW,
          run: RUN_NEW,
          card_state: "WORKING",
        },
      ],
      runs: [{ run: RUN_NEW, project: PROJECT_ID, desired: "live", card_state: "WORKING" }],
      requests: [
        { request_id: REQ_OLD, origin: "card:pregen", run: null, state: "pending" },
        { request_id: REQ_NEW, origin: "card:pregen", run: RUN_NEW, state: "started" },
      ],
    };

    let currentState = queuedState;
    const ops: Array<{ op: string; body: Record<string, unknown> }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (url: string, init?: RequestInit) => {
        if (url.endsWith("/api/snapshot")) return Response.json(await snapshotWith(currentState));
        const op = url.split("/").at(-1) ?? "";
        ops.push({ op, body: JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown> });
        if (ops.length === 1) throw new TypeError("Failed to fetch");
        return Response.json({ code: 0, stdout: "", stderr: "", timedOut: false });
      }),
    );

    const view = renderWithClient(
      <AfCardList projectId={PROJECT_ID} />,
      createHttpClient("http://desk"),
    );

    const card = within(await screen.findByTestId("af-card-card:pregen"));
    fireEvent.click(card.getByTestId("af-action-abort"));

    await waitFor(() => {
      expect(screen.getByTestId("af-request-banner").getAttribute("data-banner-state")).toBe(
        "unknown",
      );
    });

    currentState = replacementState;
    await view.queryClient.refetchQueries();
    await waitFor(() => {
      expect(screen.getByText(`run: ${RUN_NEW}`)).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("af-request-banner-retry"));
    await waitFor(() => {
      expect(ops).toHaveLength(2);
    });
    expect(ops).toEqual([
      { op: "abort", body: { project: PROJECT_ID, request_id: REQ_OLD } },
      { op: "abort", body: { project: PROJECT_ID, request_id: REQ_OLD } },
    ]);
    expect(card.getByTestId("af-card-state").textContent).toContain("WORKING");
  });
});
