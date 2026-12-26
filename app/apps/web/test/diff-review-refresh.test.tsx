import type { DiffResult, Session, Snapshot } from "@codeden/contracts";
import type { DiffLineAnnotation, SelectedLineRange } from "@pierre/diffs";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { VIEW_ONLY_SEND_REASON } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";
import { useDiffReviewStore } from "@/stores/diff-review";
import { renderWithClient } from "./utils";

/**
 * A stand-in for the diff view. Like the real one, it draws the patch's rows, offers a "+" per
 * row that reports the line to `onGutterUtilityClick`, and shows an annotation only under a
 * row it belongs to: the real view gives each line its own slot, so an annotation on a line
 * that isn't in the patch has nowhere to show.
 */
vi.mock("@pierre/diffs/react", async () => {
  const { parsePatchRows } = await import("@/lib/diff-review");
  function PatchDiff(props: {
    patch: string;
    options: {
      enableGutterUtility?: boolean;
      onGutterUtilityClick?: (range: SelectedLineRange) => void;
    };
    lineAnnotations?: DiffLineAnnotation[];
    renderAnnotation: (a: DiffLineAnnotation) => ReactNode;
  }) {
    const rows = parsePatchRows(props.patch);
    return (
      <div data-testid="patch">
        {rows.map((r) => {
          const side = r.marker === "-" ? "deletions" : "additions";
          const line = (side === "additions" ? r.newLine : r.oldLine) ?? 0;
          const here = (props.lineAnnotations ?? []).filter((a) =>
            a.side === "additions" ? a.lineNumber === r.newLine : a.lineNumber === r.oldLine,
          );
          return (
            <div key={`${side}:${line}`}>
              <div data-row={`${side}:${line}`}>
                {props.options.enableGutterUtility !== false &&
                  props.options.onGutterUtilityClick && (
                    <button
                      type="button"
                      aria-label={`+ ${side}:${line}`}
                      onClick={() =>
                        props.options.onGutterUtilityClick?.({
                          start: line,
                          side,
                          end: line,
                          endSide: side,
                        })
                      }
                    />
                  )}
                <code>{r.marker + r.text}</code>
              </div>
              {here.map((a) => (
                <div
                  key={`${a.side}:${a.lineNumber}`}
                  data-annotation={`${a.side}:${a.lineNumber}`}
                >
                  {props.renderAnnotation(a)}
                </div>
              ))}
            </div>
          );
        })}
      </div>
    );
  }
  return { PatchDiff };
});

const sid = "s-refresh";
const path = "src/cart.ts";
const header = `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n`;

/** The agent's first change: a guard on new line 2, the line the user comments on. */
const guarded = `${header}@@ -1,4 +1,5 @@
 export function total(items: Item[]) {
+  if (items.length === 0) return 0;
   let sum = 0;
   for (const item of items) sum += item.price;
   return sum;
`;

/** The next checkpoint: two lines added above the guard, which moves to new line 4. */
const linesAbove = `${header}@@ -1,4 +1,7 @@
+/** The cart total, in cents. */
+// Prices are integers.
 export function total(items: Item[]) {
+  if (items.length === 0) return 0;
   let sum = 0;
   for (const item of items) sum += item.price;
   return sum;
`;

/** A later checkpoint: the guard is gone and the only change is further down the file. */
const guardGone = `${header}@@ -20,3 +20,3 @@
 export function tax(sum: number) {
-  return sum * 0.15;
+  return Math.round(sum * 0.15);
 }
`;

const session = {
  id: sid,
  role: "agent",
  status: "running",
  provider: "claude",
  title: "Cart totals",
} as Session;

/**
 * A Diff panel on a running session. "All changes" and the one turn's view both show
 * `patch.current`; the turn's view only once `turnDiff` settles, when given. Sent messages
 * land in `sendMessage`.
 */
function renderPanel(opts: { turnDiff?: Promise<void>; targetSession?: Session } = {}) {
  const activeSession = opts.targetSession ?? session;
  const patch = { current: guarded };
  const base = createMockClient();
  const sendMessage = vi.fn(async (..._args: Parameters<CodeDenClient["sendMessage"]>) => {});
  const client = {
    ...base,
    sendMessage,
    getSnapshot: async () => ({ sessions: [activeSession], projects: [] }) as unknown as Snapshot,
    gitStatus: async () => ({ branch: "b", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
    getDiff: async (_id: string, scope: DiffResult["scope"]): Promise<DiffResult> => {
      if (scope.kind === "turn") await opts.turnDiff;
      return {
        scope,
        files:
          scope.kind === "uncommitted"
            ? []
            : [{ path, change: "modify", additions: 1, deletions: 0, patch: patch.current }],
        turns: [{ id: "t-1", index: 1, label: "Turn 1", at: "2026-11-12T10:00:00.000Z" }],
      };
    },
  };
  const view = renderWithClient(<DiffPanel sessionId={sid} />, client);
  /** A new checkpoint: the panel refetches its diff, as `invalidateWorkbench` makes it. */
  const checkpoint = async (next: string, rowNowShown: string) => {
    patch.current = next;
    await view.queryClient.invalidateQueries({ queryKey: ["diff", sid] });
    await waitFor(() =>
      expect(document.querySelector(`[data-row="${rowNowShown}"]`)).not.toBeNull(),
    );
  };
  return { ...view, checkpoint, sendMessage };
}

/** Comment on a row with the diff's "+", type `text` and, unless `open`, save it. */
async function commentOn(row: string, text: string, opts: { open?: boolean } = {}) {
  fireEvent.click(await screen.findByRole("button", { name: `+ ${row}` }));
  const editor = await screen.findByRole("textbox", { name: /^Comment on/ });
  fireEvent.change(editor, { target: { value: text } });
  if (!opts.open) fireEvent.click(screen.getByRole("button", { name: "Comment" }));
}

/** The diff row a comment shows under, by the text it shows, or null when it isn't shown. */
function rowUnder(body: string): string | null {
  const annotation = screen.queryByText(body)?.closest("[data-annotation]");
  return annotation?.previousElementSibling?.querySelector("code")?.textContent ?? null;
}

/** Send to agent is disabled for an open editor, and no comment editor is on screen. */

/** An editor left open in the Turn 1 view, which the panel isn't showing. */

const outdatedList = () => within(screen.getByRole("region", { name: "Outdated comments" }));
const sendButton = () => screen.getByRole("button", { name: /Send to agent/ }) as HTMLButtonElement;

afterEach(() => {
  useDiffReviewStore.setState({ comments: {}, sending: {}, pendingKeys: {} });
  useConnectionStore.setState({ viewOnly: false, disconnected: false });
  vi.restoreAllMocks();
});

describe("Diff review comments when the diff refreshes", () => {
  it("lists a comment whose line has left the diff as outdated, and still sends it as written", async () => {
    const { checkpoint, sendMessage } = renderPanel();
    await commentOn("additions:2", "Return early when empty.");

    await checkpoint(guardGone, "deletions:21");

    expect(screen.getByTestId("diff-review-bar").textContent).toContain("1 comment");
    expect(outdatedList().getByText("Return early when empty.")).toBeTruthy();
    const region = screen.getByRole("region", { name: "Outdated comments" });
    expect(region.querySelector("pre")?.textContent).toBe("+  if (items.length === 0) return 0;");
    expect(rowUnder("Return early when empty.")).toBeNull();

    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    const text = sendMessage.mock.calls[0]?.[1].text ?? "";
    expect(text).toContain(`${path}, new line 2`);
    expect(text).toContain("+  if (items.length === 0) return 0;\n```\nReturn early when empty.");
  });

  it("sends a comment that moved and then left the diff with the lines it was written on", async () => {
    const { checkpoint, sendMessage } = renderPanel();
    await commentOn("additions:2", "Return early when empty.");
    await checkpoint(linesAbove, "additions:7");
    expect(await screen.findByText("Comment on new line 4")).toBeTruthy();

    await checkpoint(guardGone, "deletions:21");

    expect(outdatedList().getByText(`${path}, new line 2`)).toBeTruthy();
    fireEvent.click(sendButton());
    await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
    const text = sendMessage.mock.calls[0]?.[1].text ?? "";
    expect(text).toContain(`${path}, new line 2`);
    expect(text).not.toContain("new line 4");
  });

  it("blocks adding, editing, and deleting comments and explains why for archived and view-only sessions", async () => {
    const emptyArchived = renderPanel({
      targetSession: { ...session, archivedAt: "2026-12-01T00:00:00Z" } as Session,
    });
    await waitFor(() => expect(document.querySelector('[data-row="additions:2"]')).not.toBeNull());
    expect(screen.queryByRole("button", { name: "+ additions:2" })).toBeNull();
    expect(screen.queryByRole("button", { name: `Comment on lines of ${path}` })).toBeNull();
    expect(screen.getByTestId("diff-comment-readonly-reason").textContent).toContain("archived");
    emptyArchived.unmount();

    const store = useDiffReviewStore.getState();
    store.start(sid, {
      path,
      scopeKey: "session",
      range: { start: 2, side: "additions", end: 2, endSide: "additions" },
      quote: ["+  if (items.length === 0) return 0;"],
    });
    const savedId = useDiffReviewStore.getState().comments[sid]?.[0]?.id ?? "";
    store.setDraft(sid, savedId, "Existing review note.");
    store.save(sid, savedId);

    const withCommentArchived = renderPanel({
      targetSession: { ...session, archivedAt: "2026-12-01T00:00:00Z" } as Session,
    });
    await screen.findByText("Existing review note.");
    expect(screen.queryByRole("button", { name: "+ additions:2" })).toBeNull();
    expect(screen.queryByRole("button", { name: `Comment on lines of ${path}` })).toBeNull();
    expect(
      (screen.getByRole("button", { name: "Edit comment" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Delete comment" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(screen.getByTestId("diff-review-blocked-reason").textContent).toContain("archived");
    withCommentArchived.unmount();

    useConnectionStore.setState({ viewOnly: true });
    renderPanel();
    await screen.findByText("Existing review note.");
    expect(screen.queryByRole("button", { name: "+ additions:2" })).toBeNull();
    expect(screen.queryByRole("button", { name: `Comment on lines of ${path}` })).toBeNull();
    expect(
      (screen.getByRole("button", { name: "Edit comment" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByRole("button", { name: "Delete comment" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(screen.getByTestId("diff-review-blocked-reason").textContent).toBe(
      VIEW_ONLY_SEND_REASON,
    );
  });
});
