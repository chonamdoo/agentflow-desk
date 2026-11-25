import type { DiffFile, DiffResult, Session, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { createMockClient } from "@/lib/api/mock";
import { DIFF_LIMITS, isLargePatch, visibleFiles } from "@/lib/diff-limits";
import { useDiffReviewStore } from "@/stores/diff-review";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (props: {
    patch: string;
    options?: { enableGutterUtility?: boolean };
    renderHeaderMetadata?: () => ReactNode;
  }) => (
    <div data-testid="patch">
      {props.renderHeaderMetadata?.()}
      <pre>{props.patch.slice(0, 64)}</pre>
    </div>
  ),
}));

function makeFile(path: string, additions = 2, deletions = 1, patch?: string): DiffFile {
  return {
    path,
    change: "modify",
    additions,
    deletions,
    patch:
      patch ??
      `diff --git a/${path} b/${path}\n--- a/${path}\n+++ b/${path}\n@@ -1,1 +1,2 @@\n+line\n`,
  };
}

const session = {
  id: "s-diff-limits",
  role: "agent",
  status: "idle",
  provider: "claude",
  title: "Huge diff",
} as Session;

function renderDiffPanel(files: DiffFile[]) {
  const client = {
    ...createMockClient(),
    getSnapshot: async () => ({ sessions: [session], projects: [] }) as unknown as Snapshot,
    gitStatus: async () => ({ branch: "feat", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
    getDiff: async (_id: string, scope: DiffResult["scope"]): Promise<DiffResult> => ({
      scope,
      files,
      turns: [],
    }),
  };
  return renderWithClient(<DiffPanel sessionId={session.id} />, client);
}

afterEach(() => {
  useDiffReviewStore.setState({ comments: {}, sending: {} });
});

describe("diff-limits helpers", () => {
  it("flags large patches by changed line count or patch byte length", () => {
    expect(isLargePatch({ additions: 1000, deletions: 999, patch: "short" })).toBe(false);
    expect(
      isLargePatch({ additions: DIFF_LIMITS.largePatchLines, deletions: 0, patch: "short" }),
    ).toBe(true);
    expect(
      isLargePatch({
        additions: 1,
        deletions: 0,
        patch: "x".repeat(DIFF_LIMITS.largePatchChars),
      }),
    ).toBe(true);
  });

  it("caps visible files to the page size while retaining kept files in order", () => {
    const files = Array.from({ length: 55 }, (_, i) => makeFile(`src/f-${i}.ts`));
    const page = visibleFiles(files, 50, (f) => f.path === "src/f-53.ts");
    expect(page).toHaveLength(51);
    expect(page[0]?.path).toBe("src/f-0.ts");
    expect(page[49]?.path).toBe("src/f-49.ts");
    expect(page[50]?.path).toBe("src/f-53.ts");
  });
});

describe("DiffPanel huge diff pagination and collapsing", () => {
  it("paginates changed files in slices of 50 and loads more on demand", async () => {
    const files = Array.from({ length: 53 }, (_, i) => makeFile(`src/file-${i}.ts`));
    renderDiffPanel(files);

    await screen.findByText("Showing 50 of 53 changed files");
    expect(screen.getAllByTestId("patch")).toHaveLength(50);

    fireEvent.click(screen.getByRole("button", { name: /Show more files/ }));
    await waitFor(() => expect(screen.getAllByTestId("patch")).toHaveLength(53));
    expect(screen.queryByTestId("diff-more-files")).toBeNull();
  });

  it("collapses large patches by default and expands them when Show diff is clicked", async () => {
    const big = makeFile("src/generated.ts", 2100, 10);
    renderDiffPanel([makeFile("src/small.ts"), big]);

    await screen.findByTestId("diff-collapsed-file");
    expect(screen.getAllByTestId("patch")).toHaveLength(1);
    expect(screen.getByText("Large diff hidden")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: /Show diff/ }));
    await waitFor(() => expect(screen.getAllByTestId("patch")).toHaveLength(2));
    expect(screen.queryByTestId("diff-collapsed-file")).toBeNull();
  });

  it("keeps a large file expanded when it has an active review comment", async () => {
    const big = makeFile(
      "src/generated.ts",
      2100,
      10,
      "diff --git a/src/generated.ts b/src/generated.ts\n--- a/src/generated.ts\n+++ b/src/generated.ts\n@@ -1,1 +1,2 @@\n+const kept = 1;\n",
    );
    useDiffReviewStore.getState().start(session.id, {
      path: "src/generated.ts",
      scopeKey: "session",
      range: { start: 1, side: "additions", end: 1, endSide: "additions" },
      quote: ["+const kept = 1;"],
    });
    renderDiffPanel([big]);

    await waitFor(() => expect(screen.getAllByTestId("patch")).toHaveLength(1));
    expect(screen.queryByTestId("diff-collapsed-file")).toBeNull();
  });
});
