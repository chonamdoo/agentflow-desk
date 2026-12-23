import type { Session } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { createHttpClient } from "@/lib/api/http-client";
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

describe("bulk dismiss and restore", () => {
  it("reports how many notices the server dismissed and what it left", async () => {
    const fetched = answer(server.dismiss);
    const left = server.dismiss.skippedAfIds[0] as string;
    expect(await createHttpClient(origin).dismissInbox(["n1", "n2", left])).toEqual({
      dismissed: 2,
      ids: ["n1", "n2"],
      kept: 1,
    });
    expect(JSON.parse(String(fetched.mock.calls[0]?.[1]?.body))).toEqual({
      ids: ["n1", "n2", left],
    });
  });

  it("offers nothing to undo when the server dismissed nothing", async () => {
    answer({ ...server.dismiss, updated: 0 });
    expect(await createHttpClient(origin).dismissInbox(["n1"])).toEqual({
      dismissed: 0,
      ids: [],
      kept: 1,
    });
  });

  it("reports how many notices came back", async () => {
    answer(server.restore);
    expect(await createHttpClient(origin).restoreInbox(["n1", "n2"])).toEqual({
      restored: 2,
      ids: ["n1", "n2"],
    });
  });
});

describe("project status", () => {
  it("reads the project and its sessions as the server sends them", async () => {
    answer(server.projectStatus);
    const api = httpOrchestrationApi(createFetcher(origin, () => {}));
    const status = await api.projectStatus(server.projectStatus.project.id);
    expect(status.project.id).toBe(server.projectStatus.project.id);
    expect(status.sessions.map((s) => [s.id, s.status])).toEqual([
      ["s-idle", "idle"],
      ["s-run", "running"],
    ]);
  });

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
