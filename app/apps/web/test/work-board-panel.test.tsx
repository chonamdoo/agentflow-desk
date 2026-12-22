import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  type WorkBoardRow,
  type WorkBoardSnapshot,
  WorkBoardSnapshotSchema,
} from "@codeden/contracts";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  applyWorkBoardSnapshot,
  createEmptyWorkBoardProjection,
} from "../src/components/bots/bot-board-projection.hot";
import {
  CollapsibleWorkBoard,
  useWorkBoardSnapshot,
  WorkBoardPanel,
} from "../src/components/bots/work-board-panel";

function makeBotRow(
  overrides: Partial<Extract<WorkBoardRow, { truth: "bot" }>> = {},
): WorkBoardRow {
  return {
    truth: "bot",
    rowId: "bot:run-1",
    bucket: "in_progress",
    botId: "bot-1",
    runId: "run-1",
    botRunState: "RUNNING",
    deliverableSealed: false,
    title: "Alpha Bot",
    unread: false,
    updatedAt: 1000,
    stopReason: null,
    ...overrides,
  };
}

function makeSnapshot(overrides: Partial<WorkBoardSnapshot> = {}): WorkBoardSnapshot {
  return {
    kind: "snapshot",
    epoch: 1,
    seq: 1,
    asOf: 5000,
    workingCount: 1,
    needsYouCount: 0,
    bots: [
      {
        botId: "bot-1",
        displayName: "Alpha Bot",
        workingCount: 1,
        needsYouCount: 0,
        activeRing: true,
        estopped: false,
      },
    ],
    rows: [makeBotRow()],
    nextCursor: null,
    ...overrides,
  };
}

function HookHarness() {
  const wb = useWorkBoardSnapshot();
  useEffect(() => {
    void wb.refresh();
  }, [wb.refresh]);
  return (
    <div>
      <button type="button" data-testid="trigger-refresh" onClick={() => void wb.refresh()}>
        refresh
      </button>
      <CollapsibleWorkBoard
        defaultOpen
        projection={wb.projection}
        loading={wb.loading}
        error={wb.error}
        onRetry={() => void wb.retry()}
        onLoadMore={() => void wb.loadMore()}
      />
    </div>
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("work board projection merge and panel", () => {
  it("merges pages by rowId without replacing page 1, deduplicates overlaps, and drops removed rows on fresh page 1", () => {
    const page1 = makeSnapshot({
      epoch: 1,
      seq: 1,
      rows: [
        makeBotRow({ rowId: "bot:r-3", runId: "r-3", updatedAt: 3000, title: "Row 3" }),
        makeBotRow({ rowId: "bot:r-2", runId: "r-2", updatedAt: 2000, title: "Row 2 old" }),
      ],
      nextCursor: "2000:bot:r-2",
    });
    const page2 = makeSnapshot({
      epoch: 1,
      seq: 2,
      rows: [
        makeBotRow({ rowId: "bot:r-2", runId: "r-2", updatedAt: 2000, title: "Row 2 new" }),
        makeBotRow({ rowId: "bot:r-1", runId: "r-1", updatedAt: 1000, title: "Row 1" }),
      ],
      nextCursor: null,
    });

    const afterPage1 = applyWorkBoardSnapshot(createEmptyWorkBoardProjection(), page1);
    const merged = applyWorkBoardSnapshot(afterPage1, page2, { merge: true });
    expect(merged.rows.map((r) => r.rowId)).toEqual(["bot:r-3", "bot:r-2", "bot:r-1"]);
    expect(merged.rows[1]?.title).toBe("Row 2 new");
    expect(merged.nextCursor).toBeNull();

    const stale = applyWorkBoardSnapshot(
      merged,
      makeSnapshot({
        epoch: 1,
        seq: 1,
        rows: [makeBotRow({ rowId: "bot:stale", runId: "stale", updatedAt: 9000 })],
      }),
      { merge: true },
    );
    expect(stale.rows.map((r) => r.rowId)).toEqual(["bot:r-3", "bot:r-2", "bot:r-1"]);

    const freshPage1 = applyWorkBoardSnapshot(
      merged,
      makeSnapshot({
        epoch: 1,
        seq: 3,
        rows: [makeBotRow({ rowId: "bot:r-1", runId: "r-1", updatedAt: 1000, title: "Row 1" })],
        nextCursor: null,
      }),
    );
    expect(freshPage1.rows.map((r) => r.rowId)).toEqual(["bot:r-1"]);

    const pageAfterRestart = applyWorkBoardSnapshot(
      merged,
      makeSnapshot({
        epoch: 2,
        seq: 1,
        rows: [makeBotRow({ rowId: "bot:r-0", runId: "r-0", updatedAt: 500 })],
        nextCursor: null,
      }),
      { merge: true },
    );
    expect(pageAfterRestart.rows.map((r) => r.rowId)).toEqual([
      "bot:r-3",
      "bot:r-2",
      "bot:r-1",
      "bot:r-0",
    ]);
    const lateResponseFromOldEpoch = applyWorkBoardSnapshot(
      pageAfterRestart,
      makeSnapshot({ epoch: 1, seq: 99, rows: [] }),
    );
    expect(lateResponseFromOldEpoch).toBe(pageAfterRestart);
  });

  it("renders shared fixture without read/unread indicator even if unread is true", () => {
    const fixturePath = resolve(
      import.meta.dirname,
      "../../../../design/fixtures/work-board/snapshot-v1.json",
    );
    const fixture = WorkBoardSnapshotSchema.parse(JSON.parse(readFileSync(fixturePath, "utf8")));
    const projection = applyWorkBoardSnapshot(createEmptyWorkBoardProjection(), {
      ...fixture,
      rows: fixture.rows.map((row) => ({ ...row, unread: true })),
    });
    render(<WorkBoardPanel projection={projection} />);
    const rowEl = screen.getByTestId("work-board-row-bot:run-2");
    expect(rowEl.textContent).toContain("Daily Digest");
    expect(rowEl.querySelector("span.rounded-full")).toBeNull();
  });

  it("shows the completion mark only on runs with a sealed deliverable", () => {
    const projection = applyWorkBoardSnapshot(
      createEmptyWorkBoardProjection(),
      makeSnapshot({
        rows: [
          makeBotRow({ rowId: "bot:open", runId: "open" }),
          makeBotRow({
            rowId: "bot:sealed",
            runId: "sealed",
            bucket: "closed",
            botRunState: "DONE",
            deliverableSealed: true,
          }),
        ],
      }),
    );
    render(<WorkBoardPanel projection={projection} />);
    expect(screen.getByTestId("work-board-row-bot:open").querySelector("svg")).toBeNull();
    expect(screen.getByTestId("work-board-row-bot:sealed").querySelector("svg")).toBeTruthy();
  });

  it("toggles collapsible area and handles loading, empty, error, retry, and load more states", () => {
    const emptyProj = createEmptyWorkBoardProjection();
    const { rerender } = render(
      <CollapsibleWorkBoard
        projection={makeSnapshot({ workingCount: 2, needsYouCount: 1 })}
        loading={false}
        error={null}
      />,
    );
    const toggle = screen.getByTestId("work-board-toggle");
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(toggle.textContent).toContain("진행 중 2");
    expect(toggle.textContent).toContain("확인 필요 1");
    expect(screen.queryByTestId("work-board-panel")).toBeNull();

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByTestId("work-board-panel")).toBeTruthy();

    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByTestId("work-board-panel")).toBeNull();

    rerender(<WorkBoardPanel projection={emptyProj} loading error={null} />);
    expect(screen.getByTestId("work-board-loading")).toBeTruthy();
    expect(screen.queryByTestId("work-board-empty")).toBeNull();

    rerender(<WorkBoardPanel projection={emptyProj} loading={false} error={null} />);
    expect(screen.getByTestId("work-board-empty")).toBeTruthy();

    const onRetry = vi.fn();
    rerender(
      <WorkBoardPanel
        projection={emptyProj}
        loading={false}
        error="네트워크 오류"
        onRetry={onRetry}
      />,
    );
    expect(screen.getByTestId("work-board-error").textContent).toContain("네트워크 오류");
    expect(screen.queryByTestId("work-board-empty")).toBeNull();
    fireEvent.click(screen.getByTestId("work-board-retry"));
    expect(onRetry).toHaveBeenCalledTimes(1);

    const onLoadMore = vi.fn();
    const pagedProj = applyWorkBoardSnapshot(
      emptyProj,
      makeSnapshot({ nextCursor: "1000:bot:run-1" }),
    );
    rerender(
      <WorkBoardPanel
        projection={pagedProj}
        loading={false}
        error="다음 페이지 실패"
        onRetry={onRetry}
        onLoadMore={onLoadMore}
      />,
    );
    expect(screen.getByTestId("work-board-row-bot:run-1")).toBeTruthy();
    expect(screen.getByTestId("work-board-error")).toBeTruthy();
    fireEvent.click(screen.getByTestId("work-board-load-more"));
    expect(onLoadMore).toHaveBeenCalledWith("1000:bot:run-1");

    rerender(
      <WorkBoardPanel projection={pagedProj} loading error={null} onLoadMore={onLoadMore} />,
    );
    expect((screen.getByTestId("work-board-load-more") as HTMLButtonElement).disabled).toBe(true);
  });

  it("requests ?view=snapshot, retries failed cursor load, merges pages, and drops deleted rows on refresh", async () => {
    const urls: string[] = [];
    let attempt = 0;
    const jsonRes = (body: unknown, status = 200) =>
      new Response(JSON.stringify(body), {
        status,
        headers: { "content-type": "application/json" },
      });

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      urls.push(url);
      attempt += 1;
      if (attempt === 1) {
        return jsonRes({ wrong: true });
      }
      if (attempt === 2) {
        return jsonRes(
          makeSnapshot({
            epoch: 1,
            seq: 1,
            rows: [makeBotRow({ rowId: "bot:r-2", runId: "r-2", updatedAt: 2000, title: "Run 2" })],
            nextCursor: "2000:bot:r-2",
          }),
        );
      }
      if (attempt === 3) {
        return jsonRes({ error: { message: "boom" } }, 500);
      }
      if (attempt === 4) {
        return jsonRes(
          makeSnapshot({
            epoch: 1,
            seq: 2,
            rows: [makeBotRow({ rowId: "bot:r-1", runId: "r-1", updatedAt: 1000, title: "Run 1" })],
            nextCursor: null,
          }),
        );
      }
      return jsonRes(
        makeSnapshot({
          epoch: 1,
          seq: 3,
          rows: [makeBotRow({ rowId: "bot:r-1", runId: "r-1", updatedAt: 1000, title: "Run 1" })],
          nextCursor: null,
        }),
      );
    });

    render(<HookHarness />);

    await waitFor(() => {
      expect(screen.getByTestId("work-board-error").textContent).toContain(
        "작업 보드 응답 형식이 올바르지 않습니다.",
      );
    });
    expect(urls[0]).toContain("/api/bots/board?view=snapshot");

    fireEvent.click(screen.getByTestId("work-board-retry"));
    await waitFor(() => {
      expect(screen.getByTestId("work-board-row-bot:r-2")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("work-board-load-more"));
    await waitFor(() => {
      expect(screen.getByTestId("work-board-error")).toBeTruthy();
    });
    expect(urls[2]).toContain("cursor=2000%3Abot%3Ar-2");

    fireEvent.click(screen.getByTestId("work-board-retry"));
    await waitFor(() => {
      expect(screen.getByTestId("work-board-row-bot:r-1")).toBeTruthy();
    });
    expect(urls[3]).toContain("cursor=2000%3Abot%3Ar-2");
    expect(screen.getByTestId("work-board-row-bot:r-2")).toBeTruthy();

    fireEvent.click(screen.getByTestId("trigger-refresh"));
    await waitFor(() => {
      expect(screen.queryByTestId("work-board-row-bot:r-2")).toBeNull();
    });
    expect(urls[4]).not.toContain("cursor=");
    expect(screen.getByTestId("work-board-row-bot:r-1")).toBeTruthy();
  });

  describe("request queue", () => {
    const allRows = Array.from({ length: 60 }, (_, index) =>
      makeBotRow({ rowId: `bot:r-${index}`, runId: `r-${index}`, updatedAt: 1000 - index }),
    );
    type Reply = { readonly query: URLSearchParams; readonly send: (res: Response) => void };

    function stubBoard(): Reply[] {
      const requests: Reply[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation(
        (input) =>
          new Promise<Response>((send) => {
            requests.push({ query: new URL(String(input), "http://localhost").searchParams, send });
          }),
      );
      return requests;
    }

    async function answer(requests: Reply[], index: number, res?: Response): Promise<void> {
      await waitFor(() => expect(requests.length).toBeGreaterThan(index));
      const { query, send } = requests[index] as Reply;
      const limit = Number(query.get("limit"));
      const start = query.has("cursor") ? 50 : 0;
      send(
        res ??
          Response.json(
            makeSnapshot({
              seq: index + 1,
              rows: allRows.slice(start, start + limit),
              nextCursor: start + limit < allRows.length ? "951:digest:bot:r-49" : null,
            }),
          ),
      );
    }

    const refusal = (status: number, code: string) =>
      Response.json({ error: { code, message: code } }, { status });
    const click = (testId: string) => fireEvent.click(screen.getByTestId(testId));
    const row = (index: number) => screen.queryByTestId(`work-board-row-bot:r-${index}`);

    it("applies a response while newer refreshes wait and sends only one trailing request", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await waitFor(() => expect(requests).toHaveLength(1));
      for (let i = 0; i < 5; i += 1) click("trigger-refresh");
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());
      await waitFor(() => expect(requests).toHaveLength(2));
      expect((screen.getByTestId("work-board-load-more") as HTMLButtonElement).disabled).toBe(
        false,
      );
      await answer(requests, 1);
      await waitFor(() => expect(row(0)).toBeTruthy());
      expect(requests).toHaveLength(2);
    });

    it("keeps the loaded pages when a refresh arrives during a page load", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());
      expect(row(50)).toBeNull();
      click("work-board-load-more");
      click("trigger-refresh");
      await answer(requests, 1);
      await waitFor(() => expect(row(59)).toBeTruthy());
      await answer(requests, 2);
      expect(requests[2]?.query.has("cursor")).toBe(false);
      expect(requests[2]?.query.get("limit")).toBe("100");
      await waitFor(() => expect(row(59)).toBeTruthy());
    });

    it("reloads a larger first page when the server refuses a stale cursor", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());
      click("work-board-load-more");
      await answer(requests, 1, refusal(409, "cursor_stale"));
      await answer(requests, 2);
      expect(requests[2]?.query.has("cursor")).toBe(false);
      await waitFor(() => expect(row(59)).toBeTruthy());
      expect(screen.queryByTestId("work-board-error")).toBeNull();
    });

    it("does not enlarge the first page when page loads fail", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());
      click("work-board-load-more");
      await answer(requests, 1, refusal(500, "database_error"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      click("work-board-retry");
      await answer(requests, 2, refusal(500, "database_error"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      click("trigger-refresh");
      await waitFor(() => expect(requests).toHaveLength(4));
      expect(requests[2]?.query.has("cursor")).toBe(true);
      expect(requests[3]?.query.get("limit")).toBe("50");
    });
  });
});
