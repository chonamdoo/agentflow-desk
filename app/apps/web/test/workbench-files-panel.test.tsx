import type { Session, SessionFileEntry, Snapshot } from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as attachmentsMod from "@/components/composer/attachments";
import { TooltipProvider } from "@/components/ui/tooltip";
import { FilesPanel } from "@/components/workbench/files-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  File: ({ file }: { file: { name: string; contents: string } }) => (
    <pre data-testid="pierre-file-view" data-file-name={file.name}>
      {file.contents}
    </pre>
  ),
  PatchDiff: ({ fileDiff }: { fileDiff?: { name?: string } }) => (
    <div data-testid="pierre-patch-diff">{fileDiff?.name ?? "patch"}</div>
  ),
}));

const WORKTREE_SESSION = makeSession({
  id: "s-wt-files",
  projectId: "p-storefront",
  role: "agent",
  status: "running",
  provider: "claude",
  purpose: "Upgrade files panel",
  workKey: "files-panel",
  cwd: "/repo/wt/files-panel",
  worktreePath: "/repo/wt/files-panel",
  branch: "feat/files-panel",
  baseBranch: "main",
  rootThreadId: "t-wt-files",
});

const IN_PLACE_SESSION = makeSession({
  id: "s-inplace-files",
  projectId: "p-storefront",
  role: "agent",
  status: "running",
  provider: "claude",
  purpose: "Inspect repo in place",
  workKey: "inplace",
  cwd: "/repo/storefront",
  worktreePath: null,
  branch: "main",
  baseBranch: null,
  rootThreadId: "t-inplace-files",
});

const TREE_ENTRIES: SessionFileEntry[] = [
  { path: "src", kind: "dir" },
  { path: "src/components", kind: "dir" },
  { path: "src/components/App.tsx", kind: "file", sizeBytes: 120 },
  { path: "src/components/Header.tsx", kind: "file", sizeBytes: 90 },
  { path: "src/utils.ts", kind: "file", sizeBytes: 60 },
  { path: "docs", kind: "dir" },
  { path: "docs/guide.md", kind: "file", sizeBytes: 42 },
  { path: "README.md", kind: "file", sizeBytes: 88 },
  { path: "notes.mdx", kind: "file", sizeBytes: 54 },
  { path: "old.ts", kind: "file", sizeBytes: 18 },
];

function makeClient(
  sessions: Session[],
  opts: {
    gitStatus?: CodeDenClient["gitStatus"];
    files?: Record<string, string>;
    entries?: SessionFileEntry[];
    diffFilesCount?: number;
  } = {},
): CodeDenClient {
  const base = createMockClient();
  const contents: Record<string, string> = {
    "README.md": "# 제목\n\n**굵은 설명**입니다.",
    "notes.mdx": "## 노트\n\n`mdx` 내용입니다.",
    "src/components/App.tsx": "export function App() { return null; }\n",
    "src/utils.ts": "export const answer = 42;\n",
    ...(opts.files ?? {}),
  };

  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return { ...snap, sessions: [...snap.sessions, ...sessions] };
    },
    listFiles: async () => ({
      root: "/repo/storefront",
      entries: opts.entries ?? TREE_ENTRIES,
      truncated: false,
    }),
    readFile: async (_sessionId, path) => {
      const content = contents[path] ?? `content of ${path}`;
      return {
        path,
        content,
        sizeBytes: content.length,
        binary: false,
        truncated: false,
      };
    },
    gitStatus:
      opts.gitStatus ??
      (async () => ({
        branch: "feat/files-panel",
        baseBranch: "main",
        ahead: 2,
        behind: 1,
        files: [
          { path: "src/components/App.tsx", status: "M" },
          { path: "src/utils.ts", status: "A" },
          { path: "old.ts", status: "D" },
          { path: "README.md", status: "R" },
          { path: "notes.mdx", status: "M" },
          { path: "src/components/Header.tsx", status: "M" },
          { path: "docs/guide.md", status: "M" },
        ],
      })),
    getDiff: async (_sessionId, scope) => ({
      scope,
      files: Array.from({ length: opts.diffFilesCount ?? 0 }, (_, idx) => ({
        path: `src/file-${idx}.ts`,
        change: "modify" as const,
        additions: 1,
        deletions: 0,
        patch: `@@ -1 +1 @@\n-a\n+b`,
      })),
      turns: [],
    }),
  };
}

beforeEach(() => {
  localStorage.clear();
  useLocaleStore.setState({ language: "en" });
  useLayoutStore.setState({
    rightOpen: false,
    rightSheetOpen: false,
    rightTab: "files",
    childThread: null,
    sideChat: null,
    dismissedRightForSession: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("FilesPanel and RightPanel workbench upgrades", () => {
  it("attaches same-basename files from distinct directories while deduplicating identical paths", async () => {
    const id = IN_PLACE_SESSION.id;
    const shared = "export const same = 1;\n";
    const client = makeClient([IN_PLACE_SESSION], {
      entries: [
        { path: "a", kind: "dir" },
        { path: "a/index.ts", kind: "file", sizeBytes: shared.length },
        { path: "b", kind: "dir" },
        { path: "b/index.ts", kind: "file", sizeBytes: shared.length },
      ],
      files: {
        "a/index.ts": shared,
        "b/index.ts": shared,
      },
    });
    const store = useComposerStore.getState();
    try {
      renderWithClient(<FilesPanel sessionId={id} />, client);
      const tree = await screen.findByTestId("files-tree");
      const [nodeA, nodeB] = within(tree).getAllByText("index.ts");
      if (!nodeA || !nodeB) throw new Error("expected two index.ts nodes");
      fireEvent.click(nodeA);
      const attachA = await screen.findByRole("button", { name: "a/index.ts 첨부" });
      fireEvent.click(attachA);
      await waitFor(() =>
        expect(getDraft(useComposerStore.getState(), id).attachments).toHaveLength(1),
      );
      fireEvent.click(nodeB);
      const attachB = await screen.findByRole("button", { name: "b/index.ts 첨부" });
      fireEvent.click(attachB);
      await waitFor(() =>
        expect(getDraft(useComposerStore.getState(), id).attachments).toHaveLength(2),
      );
      fireEvent.click(attachB);
      await waitFor(() => expect(attachB.hasAttribute("disabled")).toBe(false));
      expect(getDraft(useComposerStore.getState(), id).attachments).toMatchObject([
        { name: "index.ts", path: "a/index.ts", data: btoa(shared) },
        { name: "index.ts", path: "b/index.ts", data: btoa(shared) },
      ]);
    } finally {
      store.clear(id);
    }
  });

  it("aborts in-flight attach when the project is archived before conversion resolves", async () => {
    const id = IN_PLACE_SESSION.id;
    const content = "archive race check";
    const client = makeClient([IN_PLACE_SESSION], { files: { "README.md": content } });
    const store = useComposerStore.getState();
    let release!: (value: Awaited<ReturnType<typeof attachmentsMod.filesToAttachments>>) => void;
    const spy = vi.spyOn(attachmentsMod, "filesToAttachments").mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    try {
      const { queryClient } = renderWithClient(<FilesPanel sessionId={id} />, client);
      fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("README.md"));
      const attach = await screen.findByRole("button", { name: "README.md 첨부" });
      fireEvent.click(attach);
      await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
      const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
      if (!snap) throw new Error("expected snapshot");
      act(() => {
        queryClient.setQueryData<Snapshot>(snapshotKey, { ...snap, projects: [] });
      });
      await act(async () => {
        release({
          attachments: [
            {
              id: "att-1",
              type: "file",
              name: "README.md",
              path: "README.md",
              data: btoa(content),
            },
          ],
          tooLarge: [],
          errors: [],
          issues: [],
        });
      });
      expect(getDraft(useComposerStore.getState(), id).attachments).toHaveLength(0);
    } finally {
      spy.mockRestore();
      store.clear(id);
    }
  });

  it("aborts in-flight attach when switching sessions before conversion resolves", async () => {
    const idA = IN_PLACE_SESSION.id;
    const idB = WORKTREE_SESSION.id;
    const content = "session switch race check";
    const client = makeClient([IN_PLACE_SESSION, WORKTREE_SESSION], {
      files: { "README.md": content },
    });
    const store = useComposerStore.getState();
    let release!: (value: Awaited<ReturnType<typeof attachmentsMod.filesToAttachments>>) => void;
    const spy = vi.spyOn(attachmentsMod, "filesToAttachments").mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    try {
      const { rerender, queryClient } = renderWithClient(<FilesPanel sessionId={idA} />, client);
      fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("README.md"));
      const attach = await screen.findByRole("button", { name: "README.md 첨부" });
      fireEvent.click(attach);
      await waitFor(() => expect(spy).toHaveBeenCalledTimes(1));
      rerender(
        <QueryClientProvider client={queryClient}>
          <ClientProvider client={client}>
            <TooltipProvider>
              <FilesPanel sessionId={idB} />
            </TooltipProvider>
          </ClientProvider>
        </QueryClientProvider>,
      );
      await act(async () => {
        release({
          attachments: [
            {
              id: "att-2",
              type: "file",
              name: "README.md",
              path: "README.md",
              data: btoa(content),
            },
          ],
          tooLarge: [],
          errors: [],
          issues: [],
        });
      });
      expect(getDraft(useComposerStore.getState(), idA).attachments).toHaveLength(0);
      expect(getDraft(useComposerStore.getState(), idB).attachments).toHaveLength(0);
    } finally {
      spy.mockRestore();
      store.clear(idA);
      store.clear(idB);
    }
  });

  it("never offers a partial text preview as a complete attachment", async () => {
    const client = makeClient([IN_PLACE_SESSION]);
    client.readFile = async (_, path) => ({
      path,
      content: "partial",
      sizeBytes: 100,
      binary: false,
      truncated: true,
    });
    renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, client);
    fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("README.md"));
    await screen.findByTestId("files-markdown-preview");
    expect(screen.queryByRole("button", { name: "README.md 첨부" })).toBeNull();
  });

  it("decodes git-quoted escaped-quote and leading-space paths exactly once at the git status boundary", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content = `once:${path}`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });

    const entries: SessionFileEntry[] = [
      { path: '"report.md"', kind: "file", sizeBytes: 20 },
      { path: " lead.md", kind: "file", sizeBytes: 20 },
    ];

    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "feat/files-panel-r3",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          files: [
            { path: '"\\"report.md\\""', status: "M" },
            { path: '" lead.md"', status: "M" },
          ],
        })),
      }),
      readFile: readFileSpy,
    };

    const store = useComposerStore.getState();
    try {
      renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
      const card = await screen.findByTestId("changed-files-card");
      const buttons = within(card).getAllByRole("button");
      const quotedChanged = buttons.find(
        (b) => b.getAttribute("data-changed-path") === '"report.md"',
      );
      const leadSpaceChanged = buttons.find(
        (b) => b.getAttribute("data-changed-path") === " lead.md",
      );
      if (!quotedChanged || !leadSpaceChanged) {
        throw new Error("expected single-decoded git status buttons");
      }

      fireEvent.click(quotedChanged);
      await waitFor(() => {
        expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, '"report.md"');
      });

      const attachBtn = await screen.findByRole("button", { name: '"report.md" 첨부' });
      fireEvent.click(attachBtn);
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), WORKTREE_SESSION.id).attachments).toHaveLength(
          1,
        );
      });
      expect(
        getDraft(useComposerStore.getState(), WORKTREE_SESSION.id).attachments[0],
      ).toMatchObject({
        name: '"report.md"',
        path: '"report.md"',
      });

      fireEvent.click(leadSpaceChanged);
      await waitFor(() => {
        expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, " lead.md");
      });
    } finally {
      store.clear(WORKTREE_SESSION.id);
    }
  });

  it("clears stale selectedFile in layout store when switching sessions", () => {
    useLayoutStore.setState({
      selectedFile: { sessionId: WORKTREE_SESSION.id, path: "README.md", seq: 1 },
    });
    const client = makeClient([WORKTREE_SESSION, IN_PLACE_SESSION]);
    const view = renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    const wrap = (sessionId: string) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={sessionId} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );
    view.rerender(wrap(IN_PLACE_SESSION.id));
    expect(useLayoutStore.getState().selectedFile).toBeNull();
  });
});
