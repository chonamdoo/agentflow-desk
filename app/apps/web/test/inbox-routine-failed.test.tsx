import type { InboxItem } from "@codeden/contracts";
import { act, cleanup, fireEvent, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockClient } from "@/lib/api/mock";
import { InboxPage } from "@/routes/inbox";
import { useConnectionStore } from "@/stores/connection";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

const RUN_NOW = /지금 실행|Run now/;
const RETRY = /Retry/;
const DISMISS = /Dismiss/;
const REASON = "서버가 다시 켜져서 실행이 끊겼어요.";

afterEach(() => {
  cleanup();
  useConnectionStore.setState({ viewOnly: false });
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

function notice(resolution: InboxItem["resolution"]): InboxItem {
  return {
    id: "routine-failed:run-1",
    kind: "run_failed",
    status: "open",
    priority: "high",
    notify: "failure",
    title: "반복 작업이 3번 연달아 실패했어요: 아침 점검",
    body: `봇: 점검 봇\n마지막 오류: ${REASON}\n한 번 성공하기 전에는 다시 알리지 않아요.`,
    projectId: null,
    sessionId: null,
    threadId: null,
    itemId: null,
    requestId: null,
    issue: null,
    pr: null,
    automationRunId: null,
    attempts: 3,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    resolvedAt: null,
    resolution,
  };
}

async function open(item: InboxItem) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  vi.spyOn(client, "getSnapshot").mockResolvedValue({ ...snapshot, inbox: [item] });
  const retry = vi.spyOn(client, "retryInbox");
  renderWithClient(<InboxPage />, client, { withRouter: true });
  const row = await waitFor(() => {
    const el = document.getElementById(`inbox-item-${item.id}`);
    if (!el) throw new Error("no entry");
    return el;
  });
  return { row, retry };
}

const routine = { botId: "bot 1", routineId: "bot 1:daily" };

function answer(status: number, body: unknown) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockImplementation(async () => new Response(JSON.stringify(body), { status }));
}

describe("a routine that failed three times in a row", () => {
  it("runs that routine now instead of claiming a retry", async () => {
    const fetched = answer(201, { runId: "run-4", state: "RUNNING" });
    const { row, retry } = await open(notice({ routine }));

    expect(within(row).queryByRole("button", { name: RETRY })).toBeNull();
    expect(row.textContent).toContain(REASON);
    fireEvent.click(within(row).getByRole("button", { name: RUN_NOW }));

    await waitFor(() => expect(toast.success).toHaveBeenCalledTimes(1));
    const runs = fetched.mock.calls.filter(([url]) => String(url).endsWith("/run"));
    expect(runs).toHaveLength(1);
    expect(String(runs[0]?.[0])).toMatch(/\/api\/bots\/bot%201\/routines\/bot%201%3Adaily\/run$/);
    expect(runs[0]?.[1]).toMatchObject({ method: "POST", body: "{}" });
    expect(retry).not.toHaveBeenCalled();
  });

  it("links to the bot that owns the routine", async () => {
    const { row } = await open(notice({ routine }));
    const link = within(row).getByRole("link", { name: /봇 열기|Open bot/ });
    expect(decodeURIComponent(link.getAttribute("href") ?? "")).toBe("/bots/bot 1");
  });

  it("says why the run did not start", async () => {
    answer(409, { error: { code: "routine_run_active", message: "already has an active run" } });
    const { row } = await open(notice({ routine }));
    fireEvent.click(within(row).getByRole("button", { name: RUN_NOW }));
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith(expect.any(String), {
        description: "routine_run_active: already has an active run",
      }),
    );
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("does not run from a view-only device", async () => {
    const fetched = answer(201, {});
    const { row } = await open(notice({ routine }));
    act(() => useConnectionStore.setState({ viewOnly: true }));
    const button = within(row).getByRole("button", { name: RUN_NOW });
    expect(button).toHaveProperty("disabled", true);
    fireEvent.click(button);
    expect(fetched.mock.calls.filter(([url]) => String(url).endsWith("/run"))).toHaveLength(0);
  });

  it.each<InboxItem["resolution"]>([
    null,
    {},
    { routine: { botId: "bot-1" } },
    { routine: { botId: "", routineId: "r" } },
  ])("offers neither retry nor run when the routine is unknown: %j", async (resolution) => {
    const { row } = await open(notice(resolution));
    expect(within(row).queryByRole("button", { name: RETRY })).toBeNull();
    expect(within(row).queryByRole("button", { name: RUN_NOW })).toBeNull();
    expect(within(row).getByRole("button", { name: DISMISS })).toBeTruthy();
  });
});
