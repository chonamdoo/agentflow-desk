import type { DiffFile, DiffResult, Session, Snapshot } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { type ReactNode, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DiffPanel } from "@/components/workbench/diff-panel";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  PatchDiff: (props: { renderHeaderMetadata?: () => ReactNode }) => (
    <div>{props.renderHeaderMetadata?.()}</div>
  ),
}));

const file = (path: string, change: DiffFile["change"]): DiffFile => ({
  path,
  change,
  additions: 1,
  deletions: 0,
  patch: `diff --git a/${path} b/${path}\n@@ -1,1 +1,2 @@\n+line\n`,
});

const recorded = [file("src/kept.ts", "modify"), file("src/new.ts", "add")];
let files = recorded;
let fileEvidence: DiffResult["fileEvidence"];

const sessions = [
  ["s-one", "claude"],
  ["s-two", "unknown-local-llm"],
].map(([id, provider]) => ({ id, role: "agent", status: "idle", provider, title: id }) as Session);

function TwoSessions() {
  const [id, setId] = useState("s-two");
  return (
    <>
      <button
        type="button"
        data-testid="switch-session"
        onClick={() => setId((v) => (v === "s-one" ? "s-two" : "s-one"))}
      >
        {id}
      </button>
      <DiffPanel sessionId={id} />
    </>
  );
}

function renderPanel() {
  const restoreFiles = vi.fn(async (_id: string, req: { paths?: string[] }) => ({
    index: 0,
    restored: req.paths ?? [],
    deleted: [],
  }));
  const client = {
    ...createMockClient(),
    restoreFiles,
    getSnapshot: async () => ({ sessions, projects: [] }) as unknown as Snapshot,
    gitStatus: async () => ({ branch: "feat", baseBranch: "main", ahead: 0, behind: 0, files: [] }),
    getDiff: async (_id: string, scope: DiffResult["scope"]): Promise<DiffResult> => ({
      scope,
      files,
      turns: [],
      fileEvidence,
    }),
  };
  renderWithClient(<TwoSessions />, client);
  return restoreFiles;
}

const restoreButton = (path: string) =>
  screen.findByRole("button", { name: `${path} 되돌리기`, hidden: true });

beforeEach(() => {
  files = recorded;
  fileEvidence = undefined;
  useLocaleStore.getState().setLanguage("ko");
});

afterEach(() => {
  useLocaleStore.getState().setLanguage("en");
});

describe("restoring one file from the diff", () => {
  it("sends nothing until the answer is yes, then only that file", async () => {
    const restoreFiles = renderPanel();

    fireEvent.click(await restoreButton("src/kept.ts"));
    const first = await screen.findByRole("alertdialog", { name: "파일을 되돌릴까요?" });
    expect(within(first).queryByText("되돌리면 이 파일이 지워져요.")).toBeNull();
    fireEvent.click(within(first).getByRole("button", { name: "취소" }));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(restoreFiles).not.toHaveBeenCalled();

    fireEvent.click(await restoreButton("src/kept.ts"));
    const second = await screen.findByRole("alertdialog");
    fireEvent.click(within(second).getByRole("button", { name: "되돌리기" }));
    await waitFor(() => expect(restoreFiles).toHaveBeenCalledTimes(1));
    expect(restoreFiles).toHaveBeenCalledWith("s-two", { index: 0, paths: ["src/kept.ts"] });
    expect(await screen.findByRole("button", { name: "Commit 안 된 변경" })).toBeTruthy();
  });

  it.each([
    ["a new file", "add"],
    ["a renamed file", "rename"],
  ] as const)("says restoring deletes %s", async (_name, change) => {
    files = [file("src/gone.ts", change)];
    renderPanel();
    fireEvent.click(await restoreButton("src/gone.ts"));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("되돌리면 이 파일이 지워져요.")).toBeTruthy();
  });

  it("says restoring deletes a new file on the card of a later edit too", async () => {
    files = [file("src/new.ts", "add"), file("src/new.ts", "modify")];
    renderPanel();
    await waitFor(() =>
      expect(screen.getAllByRole("button", { name: "src/new.ts 되돌리기" })).toHaveLength(2),
    );
    const [, later] = screen.getAllByRole("button", { name: "src/new.ts 되돌리기" });
    fireEvent.click(later as HTMLElement);
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("되돌리면 이 파일이 지워져요.")).toBeTruthy();
  });

  it("says restoring deletes a new file whose first record is too large to list", async () => {
    files = [file("src/big.ts", "modify")];
    fileEvidence = {
      truncated: false,
      files: [
        { path: "src/big.ts", action: "add", state: "applied", patchTruncated: true },
        { path: "src/big.ts", action: "edit", state: "applied" },
      ],
    };
    renderPanel();
    fireEvent.click(await restoreButton("src/big.ts"));
    const dialog = await screen.findByRole("alertdialog");
    expect(within(dialog).getByText("되돌리면 이 파일이 지워져요.")).toBeTruthy();
  });

  it("drops the question when the panel moves to another session", async () => {
    const restoreFiles = renderPanel();
    await restoreButton("src/kept.ts");
    fireEvent.click(screen.getByTestId("switch-session"));
    await waitFor(() => expect(screen.getByTestId("switch-session").textContent).toBe("s-one"));
    fireEvent.click(await restoreButton("src/kept.ts"));
    await screen.findByRole("alertdialog");

    fireEvent.click(screen.getByTestId("switch-session"));

    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(restoreFiles).not.toHaveBeenCalled();
  });
});
