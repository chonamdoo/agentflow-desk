import type { Session } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { httpOrchestrationApi } from "@/lib/api/http-orchestration";
import { createMockClient } from "@/lib/api/mock";
import { useProjectStatus } from "@/lib/orchestration";
import { snapshotKey } from "@/lib/queries";
import server from "./fixtures/server-answers.json";
import { snapshotHookWrapper } from "./support/realtime";

const origin = "http://127.0.0.1:1";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

function answer(body: unknown, status = 200) {
  const fetched = vi.fn(async (_url: string, _init?: RequestInit) =>
    Response.json(body, { status }),
  );
  vi.stubGlobal("fetch", fetched);
  return fetched;
}

describe("project status", () => {
  it("lists running work, and trusts the live state over an older answer", async () => {
    const base = createMockClient();
    const snapshot = await base.getSnapshot();
    answer(server.projectStatus);
    const status = await httpOrchestrationApi(createFetcher(origin, () => {})).projectStatus("p");
    const running = status.sessions.find((s) => s.id === "s-run") as Session;
    const clientWith = (live: Session[]) =>
      ({
        ...base,
        getSnapshot: async () => ({ ...snapshot, sessions: live }),
        orchestration: { ...base.orchestration, projectStatus: async () => status },
      }) as CodeDenClient;
    const work = (live: Session[]) => {
      const queryClient = new QueryClient();
      queryClient.setQueryData(snapshotKey, { ...snapshot, sessions: live });
      return renderHook(() => useProjectStatus(running.projectId as string), {
        wrapper: snapshotHookWrapper(clientWith(live), queryClient),
      });
    };
    const unseen = work([]);
    await waitFor(() => expect(unseen.result.current.work.map((w) => w.id)).toEqual(["s-run"]));
    unseen.unmount();

    const finished = work([{ ...running, status: "completed" }]);
    await act(async () => {});
    expect(finished.result.current.work).toEqual([]);
  });
});
