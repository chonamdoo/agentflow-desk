import type { DiffResult, DiffScope, Session, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { describe, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

/**
 * A stand-in for the diff view: its header's buttons (comment and restore), and whether the
 * "+" by each line, which starts a comment, is on.
 */
vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (props: {
    patch: string;
    options: { enableGutterUtility: boolean; diffStyle?: string; overflow?: string };
    renderHeaderMetadata: () => ReactNode;
  }) => {
    const overflow = props.options.overflow ?? "wrap";
    const diffStyle = props.options.diffStyle ?? "unified";
    const rows = props.patch
      .split("\n")
      .filter((line) => line.startsWith("+") && !line.startsWith("+++"))
      .map((text, idx) => ({ num: idx + 1, idx, text }));
    const renderRows = (prefix: string, type: string) =>
      rows.map((row) => (
        <div
          key={`${prefix}-${row.num}`}
          data-line={String(row.num)}
          data-line-index={`${prefix}-${row.idx}`}
          data-line-type={type}
        >
          {row.text}
        </div>
      ));
    return (
      <div
        data-testid="patch"
        data-comments={String(props.options.enableGutterUtility)}
        data-overflow={overflow}
        data-diff-style={diffStyle}
      >
        {props.renderHeaderMetadata()}
        {diffStyle === "split" ? (
          <div>
            <div data-deletions="">{renderRows("d", "change-deletion")}</div>
            <div data-additions="">{renderRows("a", "change-addition")}</div>
          </div>
        ) : (
          <div>{renderRows("u", "change-addition")}</div>
        )}
        <pre>{props.patch}</pre>
      </div>
    );
  },
}));

const at = "2026-11-14T10:00:00.000Z";
const path = "src/cart.ts";
const patch = `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1 +1 @@\n-a\n+b\n`;
const session = (id: string, patch: Partial<Session>) =>
  ({
    id,
    role: "agent",
    status: "idle",
    provider: "claude",
    projectId: "p1",
    createdAt: at,
    ...patch,
  }) as Session;
const source = session("s-source", { title: "Cart totals" });
const fork = session("s-fork", {
  title: "Cart totals, another way",
  forkedFrom: { sessionId: "s-source", checkpoint: 2 },
});

function makeLongPatch(lineCount: number) {
  const sample =
    "\t한글-줄바꿈-검사 https://example.invalid/diff/wrap/preservation/very-long-segment";
  const lines = Array.from({ length: lineCount }, (_, i) => `+line-${i + 1}${sample}`);
  return [
    `diff --git a/${path} b/${path}`,
    `--- a/${path}`,
    `+++ b/${path}`,
    `@@ -0,0 +1,${lineCount} @@`,
    ...lines,
    "",
  ].join("\n");
}

function attachWrapGeometry(scroller: HTMLElement, clientHeight = 600) {
  let scrollTop = 0;
  let scrollTopWrites = 0;
  let extraHeight = 0;
  let zoom = 1;
  const lineHeight = () =>
    scroller.querySelector("[data-overflow]")?.getAttribute("data-overflow") === "scroll"
      ? 20
      : 100;
  const totalHeight = () => {
    const scope = scroller.querySelector("[data-additions]") ?? scroller;
    return scope.querySelectorAll("[data-line]").length * lineHeight() + extraHeight;
  };

  Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => clientHeight });
  Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: () => totalHeight() });
  Object.defineProperty(scroller, "scrollTop", {
    configurable: true,
    get: () => scrollTop,
    set: (v: number) => {
      scrollTopWrites += 1;
      scrollTop = Math.min(Math.max(0, totalHeight() - clientHeight), Math.max(0, v));
    },
  });
  scroller.getBoundingClientRect = () =>
    ({ top: 0, bottom: clientHeight * zoom, height: clientHeight * zoom }) as DOMRect;

  const sync = () => {
    for (const el of scroller.querySelectorAll<HTMLElement>("[data-line]")) {
      const n = Number.parseInt(el.getAttribute("data-line") ?? "1", 10);
      el.getBoundingClientRect = () => {
        const h = lineHeight();
        const top = ((n - 1) * h - scrollTop) * zoom;
        return { top, bottom: top + h * zoom, height: h * zoom } as DOMRect;
      };
    }
  };
  sync();
  const observer = new MutationObserver(sync);
  observer.observe(scroller, { childList: true, subtree: true, attributes: true });
  return {
    getScrollTop: () => scrollTop,
    getScrollTopWrites: () => scrollTopWrites,
    setScrollTop: (v: number) => {
      scrollTop = Math.min(Math.max(0, totalHeight() - clientHeight), Math.max(0, v));
    },
    setViewportHeight: (height: number) => {
      clientHeight = height;
    },
    setExtraHeight: (height: number) => {
      extraHeight = height;
    },
    setZoom: (z: number) => {
      zoom = z;
    },
    sync,
    disconnect: () => observer.disconnect(),
  };
}

describe("DiffPanel wrap toggle reading-line preservation", () => {
  it("preserves reading line across wrap toggles, stays no-op at top, and clears on manual scroll", async () => {
    const longPatch = makeLongPatch(90);
    const client = {
      ...createMockClient(),
      getSnapshot: async () => ({ sessions: [source, fork], projects: [] }) as unknown as Snapshot,
      gitStatus: async () => ({ branch: "b", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
      getDiff: async (_id: string, scope: DiffScope): Promise<DiffResult> => ({
        scope,
        files: [{ path, change: "modify", additions: 90, deletions: 0, patch: longPatch }],
        turns: [],
      }),
    };
    renderWithClient(<DiffPanel sessionId="s-fork" />, client, { withRouter: true });
    await screen.findByTestId("patch");
    const scroller = screen
      .getByTestId("diff-panel")
      .querySelector<HTMLElement>(".overflow-y-auto");
    expect(scroller).not.toBeNull();
    if (!scroller) return;

    const geo = attachWrapGeometry(scroller, 600);
    try {
      const wrapBtn = screen.getByRole("button", { name: /^(Toggle wrap|줄바꿈 전환)$/ });
      const splitBtn = screen.getByRole("button", {
        name: /^(Toggle split view|나란히 보기 전환)$/,
      });
      const refreshBtn = screen.getByRole("button", { name: /^(Refresh diff|Diff 새로고침)$/ });

      fireEvent.click(wrapBtn);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTopWrites()).toBe(0);

      geo.setScrollTop(5350);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1060);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(5350);

      fireEvent.click(splitBtn);
      geo.sync();
      geo.setScrollTop(5350);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1060);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(5350);

      geo.setZoom(1.25);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1060);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(5350);
      geo.setZoom(1);

      fireEvent.wheel(scroller);
      geo.setScrollTop(8400);
      fireEvent.scroll(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1200);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(8400);

      fireEvent.wheel(scroller);
      geo.setScrollTop(8100);
      fireEvent.scroll(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1200);
      fireEvent.wheel(scroller, { deltaX: 35, deltaY: 0 });
      fireEvent.wheel(scroller, { deltaX: 35, deltaY: 1 });
      fireEvent.touchStart(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(8100);

      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1200);
      fireEvent.wheel(scroller);
      geo.setScrollTop(400);
      fireEvent.scroll(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(2000);

      geo.setScrollTop(8400);
      fireEvent.scroll(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1200);
      geo.setExtraHeight(1000);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(6000);
      geo.setExtraHeight(0);
      geo.setScrollTop(8400);
      fireEvent.scroll(scroller);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(1200);
      geo.setViewportHeight(500);
      fireEvent.click(wrapBtn);
      expect(geo.getScrollTop()).toBe(6000);
      geo.setViewportHeight(600);
      geo.setScrollTop(2000);
      fireEvent.scroll(scroller);
      const writesBeforeRefresh = geo.getScrollTopWrites();
      fireEvent.click(refreshBtn);
      expect(geo.getScrollTop()).toBe(2000);
      expect(geo.getScrollTopWrites()).toBe(writesBeforeRefresh);
    } finally {
      geo.disconnect();
    }
  });
});

function renderFork(opts: { identical?: boolean } = {}) {
  const scopes: DiffScope[] = [];
  const client = {
    ...createMockClient(),
    getSnapshot: async () => ({ sessions: [source, fork], projects: [] }) as unknown as Snapshot,
    gitStatus: async () => ({ branch: "b", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
    getDiff: async (_id: string, scope: DiffScope): Promise<DiffResult> => {
      scopes.push(scope);
      const files =
        opts.identical && scope.kind === "compare"
          ? []
          : [{ path, change: "modify" as const, additions: 1, deletions: 1, patch }];
      return {
        scope,
        files,
        turns: [],
        ...(scope.kind === "compare"
          ? { against: { sessionId: scope.sessionId, index: 2, at } }
          : {}),
      };
    },
  };
  renderWithClient(<DiffPanel sessionId="s-fork" />, client, { withRouter: true });
  return { scopes };
}

async function compareWithSource() {
  fireEvent.keyDown(await screen.findByRole("button", { name: /All changes|모든 변경/ }), {
    key: "Enter",
  });
  const item = await screen.findByRole("menuitem", { name: /Cart totals\s*source/ });
  fireEvent.click(item);
}

describe("Compare with a related session", () => {
  it("compares the fork with its source, read-only, and goes back to its own changes", async () => {
    const { scopes } = renderFork();
    expect((await screen.findByTestId("patch")).dataset.comments).toBe("true");
    expect(
      screen.getByRole("button", { name: new RegExp(`Restore ${path}|${path} 되돌리기`) }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: `Comment on lines of ${path}` })).toBeTruthy();

    await compareWithSource();

    await waitFor(() => expect(scopes.at(-1)).toEqual({ kind: "compare", sessionId: "s-source" }));
    expect(
      await screen.findByRole("button", { name: /vs Cart totals|Cart totals와 비교/ }),
    ).toBeTruthy();
    const legend = await screen.findByTestId("compare-legend");
    expect(within(legend).getByRole("link", { name: "Cart totals" })).toBeTruthy();
    expect(legend.textContent).toContain("as of its last turn");
    expect(legend.textContent).toContain("this session, now");
    // No restoring another session's code, and no comments on it.
    await waitFor(() => expect(screen.getByTestId("patch").dataset.comments).toBe("false"));
    expect(screen.queryByRole("button", { name: /Restore|되돌리기/ })).toBeNull();
    expect(screen.queryByRole("button", { name: `Comment on lines of ${path}` })).toBeNull();

    fireEvent.keyDown(screen.getByRole("button", { name: /vs Cart totals|Cart totals와 비교/ }), {
      key: "Enter",
    });
    fireEvent.click(
      await screen.findByRole("menuitem", {
        name: /^(All changes in this session|이 세션의 모든 변경)$/,
      }),
    );

    await waitFor(() => expect(screen.getByTestId("patch").dataset.comments).toBe("true"));
    expect(screen.queryByTestId("compare-legend")).toBeNull();
    expect(
      screen.getByRole("button", { name: new RegExp(`Restore ${path}|${path} 되돌리기`) }),
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: `Comment on lines of ${path}` })).toBeTruthy();
  });
});
