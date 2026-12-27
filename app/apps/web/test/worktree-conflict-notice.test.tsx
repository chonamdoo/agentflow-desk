import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { WorktreeConflictNotice } from "@/components/thread/worktree-conflict-notice";
import { ApiRequestError } from "@/lib/api";
import { createFetcher } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { httpWorktreeConflictsApi, type WorktreeConflicts } from "@/lib/api/worktree-conflicts-api";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useLocaleStore.getState().setLanguage("ko");
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const found: WorktreeConflicts = {
  conflicts: [
    {
      sessionA: { id: "a", title: "first" },
      sessionB: { id: "b", title: "second" },
      sameWorktree: false,
      overlappingPaths: ["README.md"],
      overlappingCount: 1,
    },
  ],
  truncated: true,
};

function render(list: (projectId: string, signal?: AbortSignal) => unknown) {
  const client = { ...createMockClient(), worktreeConflicts: { list: vi.fn(list) } };
  const view = renderWithClient(
    <WorktreeConflictNotice projectId="project-1" />,
    client as ReturnType<typeof createMockClient>,
    { withRouter: true },
  );
  return { client, view };
}

it("says the check was partial without claiming zero hidden overlaps", async () => {
  render(async () => found);
  await userEvent.click(await screen.findByRole("button", { name: "펼치기" }));
  const text = screen.getByTestId("worktree-conflict-notice").textContent;
  expect(text).toContain("서버가 일부만 확인해서");
  expect(text).not.toContain("0건 생략");
});

it("drops an earlier warning on 404 and stops polling", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let gone = false;
  const { client, view } = render(async () => (gone ? null : found));
  await screen.findByTestId("worktree-conflict-notice");
  gone = true;
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  await waitFor(() => expect(screen.queryByTestId("worktree-conflict-notice")).toBeNull());
  const calls = client.worktreeConflicts.list.mock.calls.length;
  await act(() => vi.advanceTimersByTimeAsync(600_000));
  expect(client.worktreeConflicts.list).toHaveBeenCalledTimes(calls);
  view.unmount();
});

it("cancels the read when the notice goes away", async () => {
  let seen: AbortSignal | undefined;
  const { view } = render((_, signal) => {
    seen = signal;
    return new Promise(() => {});
  });
  await waitFor(() => expect(seen).toBeDefined());
  view.unmount();
  await waitFor(() => expect(seen?.aborted).toBe(true));
});

it("reads a missing project as gone, passes the signal on and keeps other failures", async () => {
  const signals: (AbortSignal | null | undefined)[] = [];
  let status = 404;
  vi.stubGlobal("fetch", async (_: string, init?: RequestInit) => {
    signals.push(init?.signal);
    return Response.json({ error: { code: "x", message: "x" } }, { status });
  });
  const api = httpWorktreeConflictsApi(createFetcher("http://localhost"));
  const signal = new AbortController().signal;
  await expect(api.list("p", signal)).resolves.toBeNull();
  expect(signals).toEqual([signal]);
  status = 500;
  await expect(api.list("p")).rejects.toBeInstanceOf(ApiRequestError);
});
