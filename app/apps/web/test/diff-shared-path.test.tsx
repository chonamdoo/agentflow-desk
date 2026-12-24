import type { DiffFile, DiffResult, Session, Snapshot } from "@codeden/contracts";
import type { DiffLineAnnotation } from "@pierre/diffs";
import { screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { createMockClient } from "@/lib/api/mock";
import { diffScopeKey } from "@/lib/diff-review";
import { useDiffReviewStore } from "@/stores/diff-review";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (props: {
    patch: string;
    lineAnnotations?: DiffLineAnnotation[];
    renderAnnotation: (a: DiffLineAnnotation) => ReactNode;
  }) => (
    <div>
      <pre>{props.patch}</pre>
      {props.lineAnnotations?.map((a) => (
        <div key={`${a.side}:${a.lineNumber}`}>{props.renderAnnotation(a)}</div>
      ))}
    </div>
  ),
}));

const sid = "s-shared";
const file = (path: string, patch: string): DiffFile => ({
  path,
  change: "modify",
  additions: 1,
  deletions: 0,
  patch,
});
const hunk = file("a.ts", "@@ -1,1 +1,1 @@\n-old\n+new\n");
const file2 = "diff --git a/c.ts b/c.ts\n--- a/c.ts\n+++ b/c.ts\n@@ -1 +1 @@\n-old\n+two\n";
const twoFiles = file(
  "a.ts",
  `diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n${hunk.patch}${file2}`,
);
const other = file("b.ts", "@@ -1,1 +1,1 @@\n-old\n+other\n");

afterEach(() => useDiffReviewStore.setState({ comments: {}, sending: {} }));

it("keeps one card per returned entry when entries share a path", async () => {
  let files = [hunk, twoFiles, other];
  const client = {
    ...createMockClient(),
    getSnapshot: async () =>
      ({
        sessions: [{ id: sid, role: "agent", status: "idle", title: sid } as Session],
        projects: [],
      }) as unknown as Snapshot,
    gitStatus: async () => ({ branch: "b", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
    getDiff: async (_id: string, scope: DiffResult["scope"]): Promise<DiffResult> => ({
      scope,
      files,
      turns: [],
    }),
  };
  useDiffReviewStore.getState().start(sid, {
    path: "a.ts",
    scopeKey: diffScopeKey({ kind: "session" }),
    range: { start: 1, side: "additions", end: 1, endSide: "additions" },
    quote: ["+new"],
  });
  const view = renderWithClient(<DiffPanel sessionId={sid} />, client);
  const cards = () =>
    [...document.querySelectorAll("[data-file]")].map((c) => c.getAttribute("data-file"));
  await waitFor(() => expect(cards()).toEqual(["a.ts", "a.ts", "b.ts"]));
  expect(screen.getAllByRole("textbox", { name: /^Comment on/ })).toHaveLength(1);

  files = [other];
  await view.queryClient.invalidateQueries({ queryKey: ["diff", sid] });
  await waitFor(() => expect(cards()).toEqual(["b.ts"]));
});
