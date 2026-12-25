import type { DiffFile, DiffResult, Session, Snapshot } from "@codeden/contracts";
import type { DiffLineAnnotation } from "@pierre/diffs";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { cardKeys } from "@/lib/diff-limits";
import { useDiffReviewStore } from "@/stores/diff-review";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (p: {
    renderHeaderMetadata: () => ReactNode;
    lineAnnotations?: DiffLineAnnotation[];
    renderAnnotation: (a: DiffLineAnnotation) => ReactNode;
  }) => (
    <div>
      {p.renderHeaderMetadata()}
      {p.lineAnnotations?.map((a) => (
        <div key={`${a.side}:${a.lineNumber}`}>{p.renderAnnotation(a)}</div>
      ))}
    </div>
  ),
}));

const sid = "s-shared";
const file = (patch: string): DiffFile => ({
  path: "a.ts",
  change: "modify",
  additions: 1,
  deletions: 0,
  patch,
});
const first = file("@@ -1,3 +1,4 @@\n one\n two\n three\n+  return 0;\n");
const later = file("@@ -40,1 +40,2 @@\n forty\n+  return 0;\n");

afterEach(() => useDiffReviewStore.setState({ comments: {}, sending: {} }));

it("keys every entry apart, over the whole list", () => {
  const files = [first, later, { ...first, path: "b.ts" }];
  expect([...cardKeys(files).values()]).toEqual(["0:a.ts", "1:a.ts", "0:b.ts"]);
});

it("sends a comment with the line of the entry it was written on", async () => {
  const sendMessage = vi.fn(async (..._args: Parameters<CodeDenClient["sendMessage"]>) => {});
  let files = [first];
  const client = {
    ...createMockClient(),
    sendMessage,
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
  const view = renderWithClient(<DiffPanel sessionId={sid} />, client);
  fireEvent.click(await screen.findByRole("button", { name: "Comment on lines of a.ts" }));
  const lines = await screen.findByRole("listbox", { name: "Lines of a.ts" });
  fireEvent.keyDown(lines, { key: "End" });
  fireEvent.keyDown(lines, { key: "Enter" });
  fireEvent.change(await screen.findByRole("textbox", { name: /^Comment on/ }), {
    target: { value: "Name it." },
  });
  fireEvent.click(screen.getByRole("button", { name: "Comment" }));

  files = [first, later];
  await view.queryClient.invalidateQueries({ queryKey: ["diff", sid] });
  await waitFor(() => expect(document.querySelectorAll("[data-file]")).toHaveLength(2));
  const cards = [...document.querySelectorAll("[data-file]")];
  expect(cards.map((c) => c.textContent?.includes("Name it."))).toEqual([true, false]);

  fireEvent.click(screen.getByRole("button", { name: "Send to agent" }));
  await waitFor(() => expect(sendMessage).toHaveBeenCalledTimes(1));
  expect(sendMessage.mock.calls[0]?.[1].text).toContain("a.ts, new line 4\n");
});
