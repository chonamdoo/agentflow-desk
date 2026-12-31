import type { Session, SessionFileEntry, Snapshot } from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as attachmentsMod from "@/components/composer/attachments";
import { TooltipProvider } from "@/components/ui/tooltip";
import { FilesPanel } from "@/components/workbench/files-panel";
import { RightPanel } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import type { FileViewerClient } from "@/lib/file-viewer-api";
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
  { path: "src/components/App.tsx", kind: "file", sizeBytes: 120, isExecutable: false },
  { path: "src/components/Header.tsx", kind: "file", sizeBytes: 90, isExecutable: false },
  { path: "src/utils.ts", kind: "file", sizeBytes: 60, isExecutable: false },
  { path: "docs", kind: "dir" },
  { path: "docs/guide.md", kind: "file", sizeBytes: 42, isExecutable: false },
  { path: "README.md", kind: "file", sizeBytes: 88, isExecutable: false },
  { path: "notes.mdx", kind: "file", sizeBytes: 54, isExecutable: false },
  { path: "old.ts", kind: "file", sizeBytes: 18, isExecutable: false },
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
    selectedFile: null,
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
        { path: "a/index.ts", kind: "file", sizeBytes: shared.length, isExecutable: false },
        { path: "b", kind: "dir" },
        { path: "b/index.ts", kind: "file", sizeBytes: shared.length, isExecutable: false },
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
            { path: '"\\"report.md\\""', status: "M", sessionPath: '"report.md"' },
            { path: '" lead.md"', status: "M", sessionPath: " lead.md" },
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

  it("opens only server-verified sessionPath/projectPath and disables unverified siblings", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: `content:${path}`,
      sizeBytes: path.length + 8,
      binary: false,
      truncated: false,
    }));
    const entries: SessionFileEntry[] = [
      { path: "src", kind: "dir", sizeBytes: 0 },
      { path: "src/lib.rs", kind: "file", sizeBytes: 12, isExecutable: false },
      { path: "packages", kind: "dir", sizeBytes: 0 },
      { path: "packages/api", kind: "dir", sizeBytes: 0 },
      { path: "packages/api/src", kind: "dir", sizeBytes: 0 },
      { path: "packages/api/src/lib.rs", kind: "file", sizeBytes: 16, isExecutable: false },
      { path: "back\\slash.txt", kind: "file", sizeBytes: 14, isExecutable: false },
    ];
    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "main",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          pathEncoding: "raw",
          files: [
            {
              path: "packages/api/src/lib.rs",
              status: "M",
              sessionPath: "src/lib.rs",
            },
            {
              path: "packages/api/packages/api/src/lib.rs",
              status: "M",
              sessionPath: "packages/api/src/lib.rs",
            },
            {
              path: "packages/api-v2/src/lib.rs",
              status: "M",
            },
            {
              path: "packages/api/back\\slash.txt",
              status: "??",
              sessionPath: "back\\slash.txt",
            },
          ],
        })),
      }),
      readFile: readFileSpy,
    };

    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    const card = await screen.findByTestId("changed-files-card");
    const buttons = within(card).getAllByRole("button");
    const apiBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api/src/lib.rs",
    );
    const nestedBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api/packages/api/src/lib.rs",
    );
    const siblingBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api-v2/src/lib.rs",
    );
    const backslashBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api/back\\slash.txt",
    );
    expect(apiBtn).toBeTruthy();
    expect(nestedBtn).toBeTruthy();
    expect((siblingBtn as HTMLButtonElement).disabled).toBe(true);
    expect(backslashBtn).toBeTruthy();

    fireEvent.click(apiBtn as HTMLButtonElement);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "src/lib.rs");
    });

    fireEvent.click(nestedBtn as HTMLButtonElement);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "packages/api/src/lib.rs");
    });

    fireEvent.click(backslashBtn as HTMLButtonElement);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "back\\slash.txt");
    });

    const callsBeforeSibling = readFileSpy.mock.calls.length;
    fireEvent.click(siblingBtn as HTMLButtonElement);
    expect(readFileSpy.mock.calls.length).toBe(callsBeforeSibling);
  });

  it("keeps selectedOrigin intact when cancelling the executable file alert", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: `content:${path}`,
      sizeBytes: path.length + 8,
      binary: false,
      truncated: false,
    }));
    const entries: SessionFileEntry[] = [
      { path: "config.json", kind: "file", sizeBytes: 14, isExecutable: false },
      { path: "scripts", kind: "dir", sizeBytes: 0 },
      { path: "scripts/deploy.sh", kind: "file", sizeBytes: 24, isExecutable: true },
    ];
    const directSession: Session = {
      ...WORKTREE_SESSION,
      id: "s-direct-cancel-origin",
      worktreePath: null,
      cwd: "/repo/packages/api",
    };
    const client: CodeDenClient = {
      ...makeClient([directSession, IN_PLACE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "main",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          pathEncoding: "raw",
          files: [
            {
              path: "packages/api/config.json",
              status: "??",
              sessionPath: "config.json",
            },
            {
              path: "packages/api/scripts/deploy.sh",
              status: "??",
              sessionPath: "scripts/deploy.sh",
              projectPath: "scripts/deploy.sh",
            },
          ],
        })),
      }),
      readFile: readFileSpy,
    };
    const fileViewerClient: FileViewerClient = {
      getMeta: vi.fn(),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(),
    };

    const view = renderWithClient(<FilesPanel sessionId={directSession.id} />, client);
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={directSession.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    const card = await screen.findByTestId("changed-files-card");
    const buttons = within(card).getAllByRole("button");
    const jsonBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api/config.json",
    );
    const shBtn = buttons.find(
      (b) => b.getAttribute("data-changed-path") === "packages/api/scripts/deploy.sh",
    );
    fireEvent.click(jsonBtn as HTMLButtonElement);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(directSession.id, "config.json");
    });

    fireEvent.click(shBtn as HTMLButtonElement);
    const dialog = await screen.findByRole("alertdialog");
    const closeBtn = within(dialog)
      .getAllByRole("button", { name: /^(닫기|Close)$/ })
      .at(-1);
    fireEvent.click(closeBtn as HTMLButtonElement);
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
    expect(await screen.findByText("content:config.json")).toBeTruthy();
    expect(fileViewerClient.getMeta).not.toHaveBeenCalled();
    expect(fileViewerClient.getGallery).not.toHaveBeenCalled();
    expect(fileViewerClient.getPreview).not.toHaveBeenCalled();
    expect(fileViewerClient.getRawText).not.toHaveBeenCalled();
    expect(fileViewerClient.getRawBlob).not.toHaveBeenCalled();

    fireEvent.click(shBtn as HTMLButtonElement);
    await screen.findByRole("alertdialog");
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={IN_PLACE_SESSION.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    await waitFor(() => {
      expect(screen.queryByRole("alertdialog")).toBeNull();
    });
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

  it("routes approved executable .sh files through FileViewer F7 gate instead of readFile", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: "should-not-be-called",
      sizeBytes: 20,
      binary: false,
      truncated: false,
    }));
    const client: CodeDenClient = {
      ...makeClient([IN_PLACE_SESSION], {
        entries: [{ path: "run.sh", kind: "file", sizeBytes: 28, isExecutable: true }],
      }),
      readFile: readFileSpy,
    };
    const fileViewerClient: FileViewerClient = {
      getMeta: vi.fn(async () => ({
        exists: true,
        path: "run.sh",
        name: "run.sh",
        sizeBytes: 28,
        etag: '"exec-etag-1"',
        viewerKind: "executable" as const,
        mimeType: "application/x-sh",
        isExecutable: true,
        previewable: false,
        maxPreviewBytes: 1024 * 1024,
      })),
      getGallery: vi.fn(async () => ({ dir: "", items: [], truncated: false })),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob(["#!/bin/sh\necho verified\n"], { type: "application/octet-stream" }),
        contentType: "application/octet-stream",
        etag: '"exec-etag-1"',
      })),
    };

    const view = renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, client);
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={IN_PLACE_SESSION.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const tree = await screen.findByTestId("files-tree");
    fireEvent.click(within(tree).getByRole("button", { name: "run.sh" }));
    fireEvent.click(await screen.findByRole("button", { name: "View content" }));

    await screen.findByTestId("file-viewer-executable-gate");
    expect(readFileSpy).not.toHaveBeenCalled();
    expect(fileViewerClient.getRawBlob).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-source").textContent).toContain("echo verified");
    });
    expect(readFileSpy).not.toHaveBeenCalled();
  });

  it("never falls back to unverified raw URLs in lightbox and closes on validation failure", async () => {
    const createSpy = vi.fn(() => "blob:verified-img-1");
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });

    const client = makeClient([IN_PLACE_SESSION], {
      entries: [
        { path: "a.png", kind: "file", sizeBytes: 10 },
        { path: "b.png", kind: "file", sizeBytes: 10 },
      ],
    });
    const fileViewerClient: FileViewerClient = {
      getMeta: vi.fn(async (_pid: string, path: string) => ({
        exists: true,
        path,
        name: path,
        sizeBytes: 10,
        etag: `"${path}-1"`,
        viewerKind: "image" as const,
        mimeType: "image/png",
        isExecutable: false,
        previewable: true,
        maxPreviewBytes: 1024 * 1024,
      })),
      getGallery: vi.fn(async () => ({
        dir: "",
        items: [
          {
            index: 0,
            path: "a.png",
            name: "a.png",
            sizeBytes: 10,
            etag: '"a.png-1"',
            viewerKind: "image" as const,
            mimeType: "image/png",
            isExecutable: false,
            previewable: true,
            maxPreviewBytes: 1024 * 1024,
          },
          {
            index: 1,
            path: "b.png",
            name: "b.png",
            sizeBytes: 10,
            etag: '"b.png-1"',
            viewerKind: "image" as const,
            mimeType: "image/png",
            isExecutable: false,
            previewable: true,
            maxPreviewBytes: 1024 * 1024,
          },
        ],
        truncated: false,
      })),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async (_pid, path) => {
        if (path === "b.png") {
          return {
            blob: new Blob(["<svg/>"], { type: "image/svg+xml" }),
            contentType: "image/svg+xml",
            etag: '"b.png-1"',
          };
        }
        return {
          blob: new Blob(["png"], { type: "image/png" }),
          contentType: "image/png",
          etag: `"${path}-1"`,
        };
      }),
    };

    const view = renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, client);
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={IN_PLACE_SESSION.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const tree = await screen.findByTestId("files-tree");
    fireEvent.click(within(tree).getByRole("button", { name: "a.png" }));
    fireEvent.click(await screen.findByTestId("file-viewer-open-lightbox"));

    await screen.findByTestId("media-lightbox");
    const img = screen.getByTestId("lightbox-image");
    expect(img.getAttribute("src")).toBe("blob:verified-img-1");
    expect(img.getAttribute("src")).not.toContain("/files/raw");

    fireEvent.click(screen.getByTestId("lightbox-next"));
    await waitFor(() => {
      expect(screen.queryByTestId("media-lightbox")).toBeNull();
    });
    expect(screen.getByTestId("file-viewer-unsupported")).toBeTruthy();
  });

  it("never calls readFile for an extensionless file opened externally before listFiles arrives and routes through FileViewer meta first", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: "should-not-be-read-directly",
      sizeBytes: 27,
      binary: false,
      truncated: false,
    }));
    let resolveListFiles!: (value: {
      root: string;
      entries: SessionFileEntry[];
      truncated: boolean;
    }) => void;
    const client: CodeDenClient = {
      ...makeClient([IN_PLACE_SESSION]),
      listFiles: vi.fn<CodeDenClient["listFiles"]>(
        () =>
          new Promise((resolve) => {
            resolveListFiles = resolve;
          }),
      ),
      readFile: readFileSpy,
    };
    const fileViewerClient: FileViewerClient = {
      getMeta: vi.fn(async (_pid, path) => ({
        exists: true,
        path,
        name: "deploy-tool",
        sizeBytes: 64,
        etag: '"deploy-tool-1"',
        viewerKind: "executable" as const,
        mimeType: "application/octet-stream",
        isExecutable: true,
        previewable: false,
        maxPreviewBytes: 1024 * 1024,
      })),
      getGallery: vi.fn(async () => ({ dir: "", items: [], truncated: false })),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob(["#!/bin/sh\necho deploy\n"], { type: "application/octet-stream" }),
        contentType: "application/octet-stream",
        etag: '"deploy-tool-1"',
      })),
    };

    const view = renderWithClient(<div />, client);
    useLayoutStore.setState({
      selectedFile: { sessionId: IN_PLACE_SESSION.id, path: "bin/deploy-tool", seq: 1 },
    });
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={IN_PLACE_SESSION.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    await screen.findByTestId("file-viewer-executable-gate");
    expect(fileViewerClient.getMeta).toHaveBeenCalledWith(
      "p-storefront",
      "bin/deploy-tool",
      expect.any(AbortSignal),
    );
    expect(readFileSpy).not.toHaveBeenCalled();
    expect(fileViewerClient.getRawBlob).not.toHaveBeenCalled();

    await act(async () => {
      resolveListFiles({
        root: "/repo/storefront",
        entries: [{ path: "bin/deploy-tool", kind: "file", sizeBytes: 64, isExecutable: true }],
        truncated: false,
      });
    });

    expect(screen.getByTestId("file-viewer-executable-gate")).toBeTruthy();
    expect(readFileSpy).not.toHaveBeenCalled();
  });

  it("never calls readFile for an executable file in a separate worktree before explicit confirmation", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: "#!/bin/sh\necho worktree-exec\n",
      sizeBytes: 28,
      binary: false,
      truncated: false,
    }));
    let resolveListFiles!: (value: {
      root: string;
      entries: SessionFileEntry[];
      truncated: boolean;
    }) => void;
    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION]),
      listFiles: vi.fn<CodeDenClient["listFiles"]>(
        () =>
          new Promise((resolve) => {
            resolveListFiles = resolve;
          }),
      ),
      readFile: readFileSpy,
    };

    useLayoutStore.setState({
      selectedFile: { sessionId: WORKTREE_SESSION.id, path: "bin/deploy-tool", seq: 2 },
    });

    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    expect(readFileSpy).not.toHaveBeenCalled();

    await act(async () => {
      resolveListFiles({
        root: "/repo/wt/files-panel",
        entries: [{ path: "bin/deploy-tool", kind: "file", sizeBytes: 28, isExecutable: true }],
        truncated: false,
      });
    });

    await screen.findByTestId("file-viewer-executable-gate");
    expect(readFileSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "bin/deploy-tool");
    });
  });

  it("invalidates executable approval across worktree session switches for the same path", async () => {
    const worktreeSessionB = makeSession({
      id: "s-wt-files-b",
      projectId: "p-storefront",
      role: "agent",
      status: "running",
      provider: "claude",
      purpose: "Second worktree",
      workKey: "files-panel-b",
      cwd: "/repo/wt/files-panel-b",
      worktreePath: "/repo/wt/files-panel-b",
      branch: "feat/files-panel-b",
      baseBranch: "main",
      rootThreadId: "t-wt-files-b",
    });
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (sid, path) => ({
      path,
      content: `#!/bin/sh\necho ${sid}\n`,
      sizeBytes: 28,
      binary: false,
      truncated: false,
    }));
    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION, worktreeSessionB], {
        entries: [{ path: "bin/deploy-tool", kind: "file", sizeBytes: 28, isExecutable: true }],
      }),
      readFile: readFileSpy,
    };

    useLayoutStore.setState({
      selectedFile: { sessionId: WORKTREE_SESSION.id, path: "bin/deploy-tool", seq: 1 },
    });

    const view = renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    await screen.findByTestId("file-viewer-executable-gate");
    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "bin/deploy-tool");
    });

    view.queryClient.setQueryData(["files", worktreeSessionB.id], {
      root: "/repo/wt/files-panel-b",
      entries: [{ path: "bin/deploy-tool", kind: "file", sizeBytes: 28, isExecutable: true }],
      truncated: false,
    });
    readFileSpy.mockClear();

    view.rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={worktreeSessionB.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    expect(readFileSpy).not.toHaveBeenCalled();

    act(() => {
      useLayoutStore.setState({
        selectedFile: { sessionId: worktreeSessionB.id, path: "bin/deploy-tool", seq: 1 },
      });
    });

    await screen.findByTestId("file-viewer-executable-gate");
    expect(readFileSpy).not.toHaveBeenCalled();
  });

  it("does not render cached file data while enableSessionReadFile is false", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => ({
      path,
      content: "should-not-fetch",
      sizeBytes: 16,
      binary: false,
      truncated: false,
    }));
    let resolveListFiles!: (value: {
      root: string;
      entries: SessionFileEntry[];
      truncated: boolean;
    }) => void;
    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION]),
      listFiles: vi.fn<CodeDenClient["listFiles"]>(
        () =>
          new Promise((resolve) => {
            resolveListFiles = resolve;
          }),
      ),
      readFile: readFileSpy,
    };

    useLayoutStore.setState({
      selectedFile: { sessionId: WORKTREE_SESSION.id, path: "bin/deploy-tool", seq: 1 },
    });

    const view = renderWithClient(<div />, client);
    view.queryClient.setQueryData(["file", WORKTREE_SESSION.id, "bin/deploy-tool"], {
      path: "bin/deploy-tool",
      content: "LEAKED_CACHED_CONTENT",
      sizeBytes: 21,
      binary: false,
      truncated: false,
    });
    view.rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={WORKTREE_SESSION.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    expect(screen.queryByText("LEAKED_CACHED_CONTENT")).toBeNull();
    expect(screen.queryByTestId("pierre-file-view")).toBeNull();
    expect(readFileSpy).not.toHaveBeenCalled();

    await act(async () => {
      resolveListFiles({
        root: "/repo/wt/files-panel",
        entries: [{ path: "bin/deploy-tool", kind: "file", sizeBytes: 21, isExecutable: true }],
        truncated: false,
      });
    });

    await screen.findByTestId("file-viewer-executable-gate");
    expect(screen.queryByText("LEAKED_CACHED_CONTENT")).toBeNull();
    expect(readFileSpy).not.toHaveBeenCalled();
  });

  it("starts a newly opened file at scrollTop 0 after scrolling another file and switching tabs", async () => {
    const id = WORKTREE_SESSION.id;
    let resolveY: ((value: Awaited<ReturnType<CodeDenClient["readFile"]>>) => void) | undefined;
    const base = makeClient([WORKTREE_SESSION], {
      entries: [
        { path: "file-x.ts", kind: "file", sizeBytes: 120, isExecutable: false },
        { path: "file-y.ts", kind: "file", sizeBytes: 120, isExecutable: false },
      ],
      files: {
        "file-x.ts": "export const x = 1;\n".repeat(40),
      },
    });
    const client: CodeDenClient = {
      ...base,
      readFile: async (sessionId, path) => {
        if (path === "file-y.ts") {
          return new Promise((resolve) => {
            resolveY = resolve;
          });
        }
        return base.readFile(sessionId, path);
      },
    };

    useLayoutStore.setState({
      rightOpen: true,
      rightTab: "files",
      activeRightSessionId: id,
      rightTabSelectedForSessionId: id,
    });
    const view = renderWithClient(<RightPanel sessionId={id} width={480} fill />, client, {
      withRouter: true,
    });
    fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("file-x.ts"));
    const viewX = await screen.findByTestId("pierre-file-view");
    expect(viewX.getAttribute("data-file-name")).toBe("file-x.ts");
    const previewX = viewX.closest<HTMLElement>("[data-panel-scroll]");
    expect(previewX?.getAttribute("data-panel-scroll")).toBe("files-preview:file-x.ts");
    if (previewX) {
      previewX.scrollTop = 800;
      fireEvent.scroll(previewX);
    }

    act(() => {
      useLayoutStore.getState().openRightTab("details", id);
    });
    await waitFor(() =>
      expect(view.container.querySelector('[data-panel-scroll="details"]')).toBeTruthy(),
    );

    act(() => {
      useLayoutStore.getState().openFileInPanel(id, "file-y.ts");
    });
    const loadingPreviewY = await waitFor(() => {
      const el = view.container.querySelector<HTMLElement>(
        '[data-panel-scroll="files-preview:file-y.ts"]',
      );
      expect(el).toBeTruthy();
      return el;
    });
    expect(loadingPreviewY?.scrollTop).toBe(0);

    await waitFor(() => expect(resolveY).toBeTypeOf("function"));
    const finishY = resolveY;
    if (!finishY) throw new Error("expected deferred readFile for file-y.ts");
    await act(async () => {
      finishY({
        path: "file-y.ts",
        content: "export const y = 2;\n".repeat(40),
        sizeBytes: 800,
        binary: false,
        truncated: false,
      });
    });
    const viewY = await screen.findByTestId("pierre-file-view");
    expect(viewY.getAttribute("data-file-name")).toBe("file-y.ts");
    const previewY = viewY.closest<HTMLElement>("[data-panel-scroll]");
    await act(async () => {
      await Promise.resolve();
    });
    expect(previewY?.getAttribute("data-panel-scroll")).toBe("files-preview:file-y.ts");
    expect(previewY?.scrollTop).toBe(0);
    view.unmount();
  });
});
