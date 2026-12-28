import {
  type StopReason,
  type WorkBoardRow,
  type WorkBoardSnapshot,
  WorkBoardSnapshotSchema,
} from "@codeden/contracts";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  applyWorkBoardSnapshot,
  createEmptyWorkBoardProjection,
} from "../src/components/bots/bot-board-projection.hot";
import {
  CollapsibleWorkBoard,
  useWorkBoardSnapshot,
  WorkBoardPanel,
} from "../src/components/bots/work-board-panel";
import { useLocaleStore } from "../src/stores/locale";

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

function makeAfRow(
  overrides: Partial<Extract<WorkBoardRow, { truth: "af" }>> = {},
): WorkBoardRow {
  return {
    truth: "af",
    rowId: "af:card-1",
    bucket: "in_progress",
    botId: "bot-1",
    delegationId: null,
    projectId: "proj-1",
    afRunId: null,
    cardKey: "card-1",
    cardState: "WORKING",
    title: "Project Card",
    unread: false,
    updatedAt: 2000,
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

function HookHarness({
  onSnapshot,
}: {
  onSnapshot?: (snapshot: WorkBoardSnapshot | null) => void;
} = {}) {
  const wb = useWorkBoardSnapshot();
  useEffect(() => {
    void wb.refresh();
    return wb.stop;
  }, [wb.refresh, wb.stop]);
  useEffect(() => {
    onSnapshot?.(wb.snapshot);
  }, [onSnapshot, wb.snapshot]);
  return (
    <div>
      <button type="button" data-testid="trigger-refresh" onClick={() => void wb.refresh()}>
        refresh
      </button>
      <CollapsibleWorkBoard
        defaultOpen
        projection={wb.projection}
        filter={wb.filter}
        filterReady={wb.filterReady}
        onFilterChange={wb.setFilter}
        loading={wb.loading}
        error={wb.error}
        onRetry={() => void wb.retry()}
        onLoadMore={() => void wb.loadMore()}
      />
    </div>
  );
}

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
});

afterEach(() => {
  window.sessionStorage.clear();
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
    const fixture = WorkBoardSnapshotSchema.parse({
      kind: "snapshot",
      epoch: 1,
      seq: 1,
      asOf: 1766361600000,
      workingCount: 1,
      needsYouCount: 1,
      bots: [
        {
          botId: "bot-alpha",
          displayName: "Alpha Bot",
          workingCount: 1,
          needsYouCount: 1,
          activeRing: true,
          estopped: false,
        },
      ],
      rows: [
        {
          truth: "bot",
          rowId: "bot:run-2",
          bucket: "needs_you",
          botId: "bot-alpha",
          runId: "run-2",
          botRunState: "WAITING_APPROVAL",
          deliverableSealed: false,
          title: "Daily Digest",
          unread: false,
          updatedAt: 1766361590000,
          stopReason: null,
        },
        {
          truth: "bot",
          rowId: "bot:run-1",
          bucket: "in_progress",
          botId: "bot-alpha",
          runId: "run-1",
          botRunState: "RUNNING",
          deliverableSealed: false,
          title: "Alpha Bot",
          unread: false,
          updatedAt: 1766361580000,
          stopReason: {
            kind: "human_hold",
            mode: "paused",
          },
        },
      ],
      nextCursor:
        "1766361580000:2:5b82ab52bb5b17b409181375d05a7d0daa61334e73ec1acdf569872f1bf3bd76:bot:run-1",
    });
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

  it("names every run state in Korean and tells failed, cancelled and stopped runs from finished ones", () => {
    const ended: Record<string, readonly [string, string]> = {
      DONE: ["완료", "idle"],
      QUIET_SKIP: ["건너뜀", "idle"],
      FAILED: ["실패", "failed"],
      CANCELLED: ["취소됨", "idle"],
      ESTOPPED: ["전체 정지로 중단됨", "failed"],
      FUTURE_STATE: ["알 수 없는 상태", "idle"],
    };
    const open = [
      "QUEUED",
      "PRECHECK",
      "RUNNING",
      "WAITING_APPROVAL",
      "WAITING_HUMAN_WALL",
      "WAITING_DELEGATION",
      "VERIFYING",
      "AWAITING_SIGNOFF",
      "NEEDS_YOU",
    ];
    const rows = [...Object.keys(ended), ...open].map((state, index) =>
      makeBotRow({
        rowId: `bot:wb-${index}`,
        runId: `wb-${index}`,
        botRunState: state,
        bucket: state in ended ? "closed" : "in_progress",
        title: `작업 ${index}`,
        stopReason:
          state === "ESTOPPED" || state === "RUNNING" ? { kind: "estop", estopEpoch: 3 } : null,
      }),
    );
    render(
      <WorkBoardPanel
        projection={applyWorkBoardSnapshot(
          createEmptyWorkBoardProjection(),
          makeSnapshot({ rows, workingCount: open.length }),
        )}
      />,
    );
    Object.values(ended).forEach(([label, tone], index) => {
      const badge = screen
        .getByTestId(`work-board-row-bot:wb-${index}`)
        .querySelector('[data-slot="badge"]');
      expect(badge?.textContent).toBe(`봇 작업 · ${label}`);
      expect(badge?.getAttribute("data-tone")).toBe(tone);
    });
    const panel = screen.getByTestId("work-board-panel");
    expect(panel.textContent).not.toMatch(/[A-Z]+_[A-Z]+|[A-Z]{4,}|epoch|wb-/);
    expect(screen.getByTestId("work-board-tab-closed").textContent).toBe("종료 (6)");
    expect(screen.getAllByTestId("stop-reason-estop")).toHaveLength(1);
    expect(
      screen
        .getByTestId("work-board-row-bot:wb-8")
        .querySelector('[data-testid="stop-reason-estop"]'),
    ).toBeTruthy();
  });

  it("follows the language setting for the board, its rows, stop notices and errors", async () => {
    const stops: readonly StopReason[] = [
      { kind: "estop", estopEpoch: 3 },
      { kind: "human_hold", mode: "held" },
      { kind: "human_hold", mode: "paused" },
      { kind: "capability_unavailable", capability: "browser" },
      { kind: "provider_backoff", retryAt: 5_060, autoResumeEligible: true },
      { kind: "provider_backoff", retryAt: null, autoResumeEligible: false },
    ];
    const states = [
      ["needs_you", "WAITING_APPROVAL"],
      ["in_progress", "RUNNING"],
      ["planned", "QUEUED"],
      ["closed", "FAILED"],
      ["in_progress", "FUTURE_STATE"],
      ["in_progress", "VERIFYING"],
    ] as const;
    const rows = states.map(([bucket, botRunState], index) =>
      makeBotRow({
        rowId: `bot:l-${index}`,
        runId: `l-${index}`,
        bucket,
        botRunState,
        updatedAt: 5_000 - index,
        stopReason: stops[index] ?? null,
      }),
    );
    let failing = true;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      failing
        ? Response.json({ error: { code: "internal_error", message: "x" } }, { status: 500 })
        : Response.json(makeSnapshot({ rows, nextCursor: "next" })),
    );
    render(<HookHarness />);
    const alert = await screen.findByTestId("work-board-error");
    expect(alert.textContent).toContain("서버에서 작업 보드를 읽지 못했습니다");
    act(() => useLocaleStore.setState({ language: "en" }));
    expect(alert.textContent).toContain("The server couldn't read the work board.");

    failing = false;
    fireEvent.click(screen.getByTestId("work-board-retry"));
    await screen.findByTestId("work-board-row-bot:l-0");
    fireEvent.change(screen.getByLabelText("Search work"), { target: { value: "alpha" } });
    await screen.findByTestId("work-board-search-note");
    const board = screen.getByTestId("work-board-collapsible");
    expect(board.textContent).not.toMatch(/[가-힣]/);
    expect(board.innerHTML).not.toMatch(/[가-힣]/);
    expect(screen.getByTestId("work-board-row-bot:l-0").textContent).toContain(
      "Bot work · Waiting for approval",
    );
    expect(screen.getByTestId("work-board-row-bot:l-4").textContent).toContain("can retry in 60 s");
    act(() => useLocaleStore.setState({ language: "ko" }));
    expect(board.textContent).not.toMatch(/bots\.|\{\w+\}/);
    expect(screen.getByTestId("work-board-row-bot:l-4").textContent).toContain("60초 후");
  });

  it("never claims zero work before the board has loaded", () => {
    const empty = createEmptyWorkBoardProjection();
    const { rerender } = render(<CollapsibleWorkBoard projection={empty} loading error={null} />);
    const toggle = screen.getByTestId("work-board-toggle");
    expect(toggle.textContent).toContain("불러오는 중");
    expect(toggle.textContent).not.toContain("0");
    rerender(<CollapsibleWorkBoard projection={empty} error="연결 실패" />);
    expect(toggle.textContent).toContain("불러오기 실패");
    expect(toggle.textContent).not.toContain("0");
    fireEvent.click(toggle);
    for (const loading of [false, true]) {
      rerender(
        <CollapsibleWorkBoard
          projection={empty}
          loading={loading}
          error={loading ? null : "연결 실패"}
        />,
      );
      const text = screen.getByTestId("work-board-collapsible").textContent;
      expect(text).not.toContain("0");
      expect(text).not.toContain("표시할 항목이 없습니다.");
      expect(screen.queryByTestId("work-board-tab-closed")).toBeNull();
    }
    rerender(<CollapsibleWorkBoard projection={applyWorkBoardSnapshot(empty, makeSnapshot())} />);
    expect(toggle.textContent).toContain("진행 중 1");
    expect(screen.getByTestId("work-board-tab-closed").textContent).toBe("종료 (0)");
  });

  it("tells loaded rows from the board total and shows the board name once", () => {
    const projection = applyWorkBoardSnapshot(
      createEmptyWorkBoardProjection(),
      makeSnapshot({ workingCount: 55, needsYouCount: 0, nextCursor: "next" }),
    );
    const { rerender } = render(
      <CollapsibleWorkBoard defaultOpen projection={projection} onLoadMore={() => {}} />,
    );
    const board = screen.getByTestId("work-board-collapsible");
    expect(board.textContent?.match(/작업 보드/g)).toHaveLength(1);
    expect(board.textContent?.match(/진행 중 55/g)).toHaveLength(1);
    expect(screen.getByTestId("work-board-tab-in_progress").textContent).toBe("진행 중 (1/55)");
    expect(screen.getByTestId("work-board-tab-needs_you").textContent).toBe("확인 필요 (0)");
    expect(screen.getByTestId("work-board-tab-closed").textContent).toBe("종료 (0+)");
    expect(screen.queryByTestId("work-board-tab-automations")).toBeNull();
    expect(screen.getByTestId("work-board-bucket-closed").textContent).toContain(
      "불러온 작업 중에는 없습니다.",
    );
    rerender(
      <CollapsibleWorkBoard
        defaultOpen
        projection={{ ...projection, needsYouCount: 3 }}
        onLoadMore={() => {}}
      />,
    );
    expect(screen.getByTestId("work-board-tab-needs_you").textContent).toBe("확인 필요 (0/3)");
    expect(screen.getByTestId("work-board-bucket-needs_you").textContent).toContain(
      "아직 불러오지 않은 작업이 3개 있습니다.",
    );
    expect(screen.getByTestId("work-board-load-more").textContent).toBe("더 보기");
    expect(screen.getByTestId("work-board-loaded-note").textContent).toContain("1개");
    expect(screen.queryByTestId("work-board-limit-note")).toBeNull();

    const rows = Array.from({ length: 1000 }, (_, index) => makeBotRow({ rowId: `bot:${index}` }));
    rerender(<WorkBoardPanel projection={{ ...projection, rows, nextCursor: null }} />);
    expect(screen.getByTestId("work-board-limit-note").textContent).toContain("1,000개까지만");
  });

  it.each([
    ["a lost connection", null, "서버에 연결하지 못했습니다"],
    ["a raw English error", "raw_error", "서버에 연결하지 못했습니다"],
    ["a timeout error", "timeout", "서버 응답이 늦어 작업 보드를 불러오지 못했습니다"],
    [
      "an expired attach session",
      { status: 401, code: "sign_in_required" },
      "로그인이 만료됐습니다",
    ],
    ["a bare 401 response", { status: 401, code: undefined }, "로그인이 만료됐습니다"],
    ["a forbidden origin", { status: 403, code: "forbidden_origin" }, "볼 권한이 없습니다"],
    ["a bare 403 response", { status: 403, code: undefined }, "볼 권한이 없습니다"],
    [
      "a bad request code",
      { status: 400, code: "invalid_cursor" },
      "요청 형식이 올바르지 않습니다",
    ],
    [
      "a known server code",
      { status: 500, code: "internal_error" },
      "서버에서 작업 보드를 읽지 못했습니다",
    ],
    [
      "an unknown 5xx code",
      { status: 503, code: "future_code" },
      "서버에서 작업 보드를 읽지 못했습니다",
    ],
    [
      "a 502 with no code",
      { status: 502, code: undefined },
      "서버에서 작업 보드를 읽지 못했습니다",
    ],
    [
      "an unknown 4xx code",
      { status: 429, code: "rate_limited" },
      "작업 보드를 불러오지 못했습니다",
    ],
  ])(
    "explains %s in Korean without raw English or server codes",
    async (_name, refusal, expected) => {
      vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
        if (refusal === null) throw new TypeError("Failed to fetch");
        if (typeof refusal === "string") {
          if (refusal === "raw_error") throw new Error("Unexpected token < in JSON");
          const err = new Error("The operation timed out");
          err.name = "TimeoutError";
          throw err;
        }
        return Response.json(
          { error: { code: refusal.code, message: "Database connection was lost" } },
          { status: refusal.status },
        );
      });
      render(<HookHarness />);
      const alert = await screen.findByTestId("work-board-error");
      expect(alert.textContent).toContain(expected);
      expect(alert.textContent).not.toMatch(/[A-Za-z]/);
    },
  );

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
    afterEach(() => {
      window.sessionStorage.clear();
    });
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

    const waitingRow = makeBotRow({
      rowId: "bot:waiting",
      runId: "waiting",
      bucket: "needs_you",
      botRunState: "WAITING_APPROVAL",
      title: "오래 기다린 승인",
      updatedAt: 1,
    });
    const page = (seq: number, rows: WorkBoardRow[]) =>
      Response.json(makeSnapshot({ seq, workingCount: 60, needsYouCount: 1, rows }));

    it("asks the server for a tab so waiting work outside the loaded page can be reached", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0, page(1, allRows.slice(0, 50)));
      await waitFor(() => expect(row(49)).toBeTruthy());
      expect(screen.queryByTestId("work-board-row-bot:waiting")).toBeNull();

      click("work-board-tab-needs_you");
      await waitFor(() => expect(requests).toHaveLength(2));
      expect(requests[1]?.query.get("bucket")).toBe("needs_you");
      expect(requests[1]?.query.has("cursor")).toBe(false);
      const lane = () => screen.getByTestId("work-board-bucket-needs_you").textContent;
      expect(lane()).toContain("불러오는 중");
      expect(screen.getByTestId("work-board-tab-closed").textContent).toBe("종료");
      await answer(requests, 1, page(2, [waitingRow]));
      await waitFor(() => expect(screen.getByTestId("work-board-row-bot:waiting")).toBeTruthy());
      expect(screen.getByTestId("work-board-tab-needs_you").textContent).toBe("확인 필요 (1)");
      expect(screen.getByTestId("work-board-tab-in_progress").textContent).toBe("진행 중 (60)");
      expect(screen.getByTestId("work-board-toggle").textContent).toContain("진행 중 60");

      click("work-board-tab-all");
      await answer(requests, 2, refusal(500, "database_error"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      expect(requests[2]?.query.has("bucket")).toBe(false);
      expect(screen.getByTestId("work-board-bucket-planned").textContent).toContain(
        "불러오지 못했습니다.",
      );
      click("work-board-retry");
      await answer(requests, 3, page(4, allRows.slice(0, 50)));
      await waitFor(() => expect(row(49)).toBeTruthy());
    });

    it("sends one search after typing stops and ignores the failure of an older filter", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0, page(1, allRows.slice(0, 50)));
      await waitFor(() => expect(row(49)).toBeTruthy());

      const input = screen.getByLabelText("작업 검색");
      for (const value of ["오", "오래", "오래 "]) fireEvent.change(input, { target: { value } });
      expect(screen.queryByTestId("work-board-empty")).toBeNull();
      await waitFor(() => expect(requests).toHaveLength(2));
      expect(requests[1]?.query.get("search")).toBe("오래");

      click("work-board-tab-needs_you");
      await answer(requests, 1, refusal(500, "database_error"));
      await waitFor(() => expect(requests).toHaveLength(3));
      expect(screen.queryByTestId("work-board-error")).toBeNull();
      expect(requests[2]?.query.get("search")).toBe("오래");
      expect(requests[2]?.query.get("bucket")).toBe("needs_you");
      await answer(requests, 2, page(3, [waitingRow]));
      await waitFor(() => expect(screen.getByTestId("work-board-row-bot:waiting")).toBeTruthy());
      expect(screen.getByTestId("work-board-search-note").textContent).toContain("2,000개 안에서");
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

    it("clears cached rows and cursor when the server returns HTTP 401", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());
      expect(screen.getByTestId("work-board-load-more")).toBeTruthy();

      click("trigger-refresh");
      await answer(requests, 1, refusal(401, "unauthorized"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      expect(row(49)).toBeNull();
      expect(screen.queryByTestId("work-board-load-more")).toBeNull();
    });

    it("persists bucket filter and search query in sessionStorage across remounts", async () => {
      const requests = stubBoard();
      const { unmount } = render(<HookHarness />);
      await answer(requests, 0, page(1, allRows.slice(0, 50)));
      await waitFor(() => expect(row(49)).toBeTruthy());

      click("work-board-tab-needs_you");
      await answer(requests, 1, page(2, [waitingRow]));
      const input = screen.getByLabelText("작업 검색");
      fireEvent.change(input, { target: { value: "승인" } });
      await waitFor(() => expect(requests).toHaveLength(3));
      await answer(requests, 2, page(3, [waitingRow]));
      unmount();

      render(<HookHarness />);
      await waitFor(() => expect(requests).toHaveLength(4));
      expect(requests[3]?.query.get("bucket")).toBe("needs_you");
      expect(requests[3]?.query.get("search")).toBe("승인");
      expect((screen.getByLabelText("작업 검색") as HTMLInputElement).value).toBe("승인");
    });

    it("preserves more than 200 loaded rows across refresh using multi-page chunks", async () => {
      const manyRows = Array.from({ length: 260 }, (_, index) =>
        makeBotRow({ rowId: `bot:m-${index}`, runId: `m-${index}`, updatedAt: 5000 - index }),
      );
      const requests: Reply[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation(
        (input) =>
          new Promise<Response>((send) => {
            requests.push({ query: new URL(String(input), "http://localhost").searchParams, send });
          }),
      );
      const replyMany = async (index: number) => {
        await waitFor(() => expect(requests.length).toBeGreaterThan(index));
        const { query, send } = requests[index] as Reply;
        const limit = Number(query.get("limit"));
        const rawCursor = query.get("cursor");
        const start = rawCursor ? Number(rawCursor) : 0;
        const slice = manyRows.slice(start, start + limit);
        const next = start + slice.length;
        send(
          Response.json(
            makeSnapshot({
              seq: index + 1,
              rows: slice,
              nextCursor: next < manyRows.length ? String(next) : null,
            }),
          ),
        );
      };

      render(<HookHarness />);
      await replyMany(0);
      await waitFor(() => expect(screen.getByTestId("work-board-row-bot:m-49")).toBeTruthy());
      for (let pageIdx = 1; pageIdx <= 4; pageIdx += 1) {
        const loadMoreBtn = await screen.findByTestId("work-board-load-more");
        fireEvent.click(loadMoreBtn);
        await replyMany(pageIdx);
        await waitFor(() =>
          expect(screen.getByTestId(`work-board-row-bot:m-${pageIdx * 50 + 49}`)).toBeTruthy(),
        );
      }
      await waitFor(() => expect(screen.getByTestId("work-board-row-bot:m-249")).toBeTruthy());

      click("trigger-refresh");
      const refreshedRows = manyRows
        .filter((item) => item.rowId !== "bot:m-249")
        .map((item) => (item.rowId === "bot:m-0" ? { ...item, title: "Updated M0" } : item));
      const replyRefreshed = async (index: number) => {
        await waitFor(() => expect(requests.length).toBeGreaterThan(index));
        const { query, send } = requests[index] as Reply;
        const limit = Number(query.get("limit"));
        const rawCursor = query.get("cursor");
        const start = rawCursor ? Number(rawCursor) : 0;
        const slice = refreshedRows.slice(start, start + limit);
        const next = start + slice.length;
        send(
          Response.json(
            makeSnapshot({
              seq: index + 1,
              rows: slice,
              nextCursor: next < refreshedRows.length ? String(next) : null,
            }),
          ),
        );
      };
      await replyRefreshed(5);
      await replyRefreshed(6);
      expect(requests[5]?.query.get("limit")).toBe("200");
      expect(requests[5]?.query.has("cursor")).toBe(false);
      expect(requests[6]?.query.get("limit")).toBe("50");
      expect(requests[6]?.query.get("cursor")).toBe("200");
      await waitFor(() =>
        expect(screen.getByTestId("work-board-row-bot:m-0").textContent).toContain("Updated M0"),
      );
      expect(screen.getByTestId("work-board-row-bot:m-248")).toBeTruthy();
      expect(screen.queryByTestId("work-board-row-bot:m-249")).toBeNull();
    });

    it("clears cached rows even when HTTP 401 arrives for a stale filter and stops queued refreshes", async () => {
      const requests = stubBoard();
      render(<HookHarness />);
      await answer(requests, 0);
      await waitFor(() => expect(row(49)).toBeTruthy());

      click("trigger-refresh");
      await waitFor(() => expect(requests).toHaveLength(2));
      click("work-board-tab-needs_you");
      click("trigger-refresh");
      await answer(requests, 1, refusal(401, "unauthorized"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      expect(row(49)).toBeNull();
      expect(screen.queryByTestId("work-board-load-more")).toBeNull();
      expect(requests).toHaveLength(2);
    });

    it("retries a multi-page refresh once without growing limit when a later chunk returns cursor_stale", async () => {
      const manyRows = Array.from({ length: 260 }, (_, index) =>
        makeBotRow({ rowId: `bot:s-${index}`, runId: `s-${index}`, updatedAt: 5000 - index }),
      );
      const requests: Reply[] = [];
      vi.spyOn(globalThis, "fetch").mockImplementation(
        (input) =>
          new Promise<Response>((send) => {
            requests.push({ query: new URL(String(input), "http://localhost").searchParams, send });
          }),
      );
      const replyPage = async (index: number) => {
        await waitFor(() => expect(requests.length).toBeGreaterThan(index));
        const { query, send } = requests[index] as Reply;
        const limit = Number(query.get("limit"));
        const rawCursor = query.get("cursor");
        const start = rawCursor ? Number(rawCursor) : 0;
        const slice = manyRows.slice(start, start + limit);
        const next = start + slice.length;
        send(
          Response.json(
            makeSnapshot({
              seq: index + 1,
              rows: slice,
              nextCursor: next < manyRows.length ? String(next) : null,
            }),
          ),
        );
      };

      render(<HookHarness />);
      await replyPage(0);
      await waitFor(() => expect(screen.getByTestId("work-board-row-bot:s-49")).toBeTruthy());
      for (let pageIdx = 1; pageIdx <= 4; pageIdx += 1) {
        const loadMoreBtn = await screen.findByTestId("work-board-load-more");
        fireEvent.click(loadMoreBtn);
        await replyPage(pageIdx);
        await waitFor(() =>
          expect(screen.getByTestId(`work-board-row-bot:s-${pageIdx * 50 + 49}`)).toBeTruthy(),
        );
      }

      click("trigger-refresh");
      await replyPage(5);
      await answer(requests, 6, refusal(409, "cursor_stale"));
      await replyPage(7);
      await answer(requests, 8, refusal(409, "cursor_stale"));
      await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
      expect(requests[7]?.query.get("limit")).toBe("200");
      expect(requests[8]?.query.get("limit")).toBe("50");
      expect(requests).toHaveLength(9);
    });
  });

  it("filters by bot, draft/review focus, and renders delegation/run/bot grouping without extra focus requests", async () => {
    const bots = [
      {
        botId: "bot-a",
        displayName: "Alpha Bot",
        workingCount: 2,
        needsYouCount: 1,
        activeRing: true,
        estopped: false,
      },
      {
        botId: "bot-b",
        displayName: "Beta Bot",
        workingCount: 2,
        needsYouCount: 0,
        activeRing: true,
        estopped: false,
      },
    ];
    const rows: WorkBoardRow[] = [
      makeAfRow({
        rowId: "af:parent",
        cardKey: "parent-1",
        botId: "bot-a",
        delegationId: "child-run",
        afRunId: "af-run-1",
        cardState: "PR_OPEN",
        title: "릴리스 PR 검토",
        updatedAt: 6000,
      }),
      makeAfRow({
        rowId: "af:sibling",
        cardKey: "sibling-1",
        botId: "bot-b",
        afRunId: "af-run-1",
        cardState: "WORKING",
        title: "문서 정리 작업",
        updatedAt: 5500,
      }),
      makeBotRow({
        rowId: "bot:child-run",
        runId: "child-run",
        botId: "bot-a",
        botRunState: "VERIFYING",
        title: "검증 하위 실행",
        updatedAt: 5000,
      }),
      makeBotRow({
        rowId: "bot:draft-done",
        runId: "draft-done",
        botId: "bot-b",
        bucket: "closed",
        botRunState: "DONE",
        deliverableSealed: false,
        title: "미봉인 초안",
        updatedAt: 4000,
      }),
      makeBotRow({
        rowId: "bot:sealed-done",
        runId: "sealed-done",
        botId: "bot-b",
        bucket: "closed",
        botRunState: "DONE",
        deliverableSealed: true,
        title: "봉인된 완료",
        updatedAt: 3000,
      }),
    ];

    const projection = applyWorkBoardSnapshot(
      createEmptyWorkBoardProjection(),
      makeSnapshot({ bots, rows, workingCount: 3, needsYouCount: 0 }),
    );
    const { unmount } = render(<WorkBoardPanel projection={projection} />);

    expect(screen.getByTestId("work-board-group-header-af_run-af-run-1").textContent).toContain(
      "같은 프로젝트 실행",
    );
    expect(screen.getByTestId("work-board-parent-bot:child-run").textContent).toContain(
      "릴리스 PR 검토 › 위임 작업",
    );
    expect(screen.getByTestId("work-board-group-header-bot-bot-b").textContent).toContain(
      "Beta Bot",
    );

    const reviewToggle = screen.getByTestId("work-board-filter-review-draft");
    expect(reviewToggle.getAttribute("aria-pressed")).toBe("false");
    expect(reviewToggle.textContent).toBe("초안·검토 (3)");
    fireEvent.click(reviewToggle);
    expect(reviewToggle.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("work-board-row-af:parent")).toBeTruthy();
    expect(screen.getByTestId("work-board-row-bot:child-run")).toBeTruthy();
    expect(screen.getByTestId("work-board-row-bot:draft-done")).toBeTruthy();
    expect(screen.queryByTestId("work-board-row-af:sibling")).toBeNull();
    expect(screen.queryByTestId("work-board-row-bot:sealed-done")).toBeNull();
    expect(screen.getByTestId("work-board-tab-in_progress").textContent).toBe("진행 중 (2)");

    fireEvent.click(screen.getByTestId("work-board-bot-bot-b"));
    expect(screen.getByTestId("work-board-row-bot:draft-done")).toBeTruthy();
    expect(screen.queryByTestId("work-board-row-af:parent")).toBeNull();
    expect(screen.queryByTestId("work-board-group-header-bot-bot-b")).toBeNull();
    unmount();

    const queries: URLSearchParams[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = new URL(String(input), "http://localhost");
      queries.push(url.searchParams);
      const botId = url.searchParams.get("botId");
      return Response.json(
        makeSnapshot({
          seq: queries.length,
          bots,
          rows: botId ? rows.filter((row) => row.botId === botId) : rows,
          workingCount: botId ? 2 : 3,
          needsYouCount: 0,
        }),
      );
    });

    const hookRender = render(<HookHarness />);
    await waitFor(() => expect(queries).toHaveLength(1));
    expect(screen.getByTestId("work-board-bot-bot-a")).toBeTruthy();
    fireEvent.click(screen.getByTestId("work-board-filter-review-draft"));
    expect(queries).toHaveLength(1);
    fireEvent.click(screen.getByTestId("work-board-bot-bot-a"));
    await waitFor(() => expect(queries).toHaveLength(2));
    expect(queries[1]?.get("botId")).toBe("bot-a");
    expect(screen.getByTestId("work-board-bot-bot-b")).toBeTruthy();
    hookRender.unmount();

    render(<HookHarness />);
    await waitFor(() => expect(queries).toHaveLength(3));
    expect(queries[2]?.get("botId")).toBe("bot-a");
    expect(
      screen.getByTestId("work-board-filter-review-draft").getAttribute("aria-pressed"),
    ).toBe("true");
  });

  it("handles uncontrolled initial filter prop, cross-bucket parent links, draft loadedNote accuracy, and preserves global needs-you counts when bot-filtered", async () => {
    const bots = [
      {
        botId: "bot-a",
        displayName: "Alpha Bot",
        workingCount: 50,
        needsYouCount: 0,
        activeRing: true,
        estopped: false,
      },
      {
        botId: "bot-b",
        displayName: "Beta Bot",
        workingCount: 0,
        needsYouCount: 1,
        activeRing: false,
        estopped: false,
      },
    ];
    const crossRows: WorkBoardRow[] = [
      makeAfRow({
        rowId: "af:cross-parent",
        cardKey: "cross-parent",
        bucket: "in_progress",
        botId: "bot-a",
        delegationId: "cross-child",
        cardState: "WORKING",
        title: "상위 실행 카드",
        updatedAt: 9000,
      }),
      makeBotRow({
        rowId: "bot:cross-child",
        runId: "cross-child",
        bucket: "needs_you",
        botId: "bot-a",
        botRunState: "WAITING_APPROVAL",
        title: "다른 열 하위 승인",
        updatedAt: 8000,
      }),
      makeBotRow({
        rowId: "bot:alpha-2",
        runId: "alpha-2",
        bucket: "in_progress",
        botId: "bot-a",
        botRunState: "RUNNING",
        title: "Alpha second run",
        updatedAt: 7000,
      }),
    ];
    const proj = applyWorkBoardSnapshot(
      createEmptyWorkBoardProjection(),
      makeSnapshot({ bots, rows: crossRows, workingCount: 50, needsYouCount: 1, nextCursor: "next" }),
    );
    const { unmount } = render(
      <WorkBoardPanel
        projection={proj}
        filter={{ bucket: null, search: "", botId: null, focus: "all" }}
        onLoadMore={() => {}}
      />,
    );
    expect(screen.getByTestId("work-board-parent-bot:cross-child").textContent).toContain(
      "상위 실행 카드 › 위임 작업",
    );
    expect(screen.getByTestId("work-board-group-header-bot-bot-a")).toBeTruthy();

    fireEvent.click(screen.getByTestId("work-board-bot-bot-a"));
    expect(screen.queryByTestId("work-board-group-header-bot-bot-a")).toBeNull();
    expect(screen.getByTestId("work-board-row-af:cross-parent")).toBeTruthy();
    expect(screen.getByTestId("work-board-row-bot:alpha-2")).toBeTruthy();

    fireEvent.click(screen.getByTestId("work-board-filter-review-draft"));
    expect(
      screen.getByTestId("work-board-filter-review-draft").getAttribute("aria-pressed"),
    ).toBe("true");
    expect(screen.getByTestId("work-board-loaded-note").textContent).toBe(
      "불러온 최근 작업 3개 중 초안·검토 1개를 보여줍니다.",
    );
    unmount();

    const alphaOnlyRows = Array.from({ length: 50 }, (_, index) =>
      makeBotRow({
        rowId: `bot:a-${index}`,
        runId: `a-${index}`,
        botId: "bot-a",
        bucket: "in_progress",
        botRunState: "RUNNING",
        updatedAt: 5000 - index,
      }),
    );
    const snapshotRef: { current: WorkBoardSnapshot | null } = { current: null };
    let allFail = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const botId = new URL(String(input), "http://localhost").searchParams.get("botId");
      if (botId === "bot-a") {
        return new Promise<Response>((resolve) => {
          setTimeout(() => {
            resolve(
              Response.json(
                makeSnapshot({
                  seq: 2,
                  bots,
                  rows: alphaOnlyRows,
                  workingCount: 50,
                  needsYouCount: 0,
                  nextCursor: "next",
                }),
              ),
            );
          }, 20);
        });
      }
      if (allFail) {
        return new Promise<Response>((resolve) => {
          setTimeout(() => {
            resolve(Response.json({ error: { code: "internal_error", message: "boom" } }, { status: 500 }));
          }, 20);
        });
      }
      return Response.json(
        makeSnapshot({
          seq: 1,
          bots,
          rows: alphaOnlyRows,
          workingCount: 50,
          needsYouCount: 1,
          nextCursor: "next",
        }),
      );
    });

    render(
      <HookHarness
        onSnapshot={(snap) => {
          snapshotRef.current = snap;
        }}
      />,
    );
    await waitFor(() => expect(screen.getByTestId("work-board-bot-bot-a")).toBeTruthy());
    fireEvent.click(screen.getByTestId("work-board-filter-review-draft"));
    expect(screen.getByTestId("work-board-loaded-note").textContent).toBe(
      "불러온 최근 작업 50개 중 초안·검토 0개를 보여줍니다.",
    );
    fireEvent.click(screen.getByTestId("work-board-filter-review-draft"));
    fireEvent.click(screen.getByTestId("work-board-bot-bot-a"));
    expect(screen.getByTestId("work-board-tab-in_progress").textContent).toBe("진행 중");
    expect(screen.queryByTestId("work-board-loaded-note")).toBeNull();
    await waitFor(() => expect(snapshotRef.current?.seq).toBe(2));
    expect(screen.getByTestId("work-board-toggle").textContent).toContain("확인 필요 1");
    expect(snapshotRef.current?.needsYouCount).toBe(1);
    expect(screen.getByTestId("work-board-tab-needs_you").textContent).toBe("확인 필요 (0)");

    allFail = true;
    fireEvent.click(screen.getByTestId("work-board-bot-all"));
    expect(screen.getByTestId("work-board-toggle").textContent).toContain("확인 필요 1");
    expect(snapshotRef.current?.needsYouCount).toBe(1);
    expect(screen.queryByTestId("work-board-loaded-note")).toBeNull();
    await waitFor(() => expect(screen.getByTestId("work-board-error")).toBeTruthy());
    expect(screen.getByTestId("work-board-toggle").textContent).toContain("확인 필요 1");
    expect(snapshotRef.current?.needsYouCount).toBe(1);
    expect(screen.queryByTestId("work-board-loaded-note")).toBeNull();
  });
});
