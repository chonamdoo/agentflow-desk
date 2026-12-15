import type { Session, SessionFileEntry, Snapshot } from "@codeden/contracts";
import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useEffect } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as attachmentsMod from "@/components/composer/attachments";
import { TooltipProvider } from "@/components/ui/tooltip";
import { FilesPanel } from "@/components/workbench/files-panel";
import { RightPanel, useRightPanelAutoOpen } from "@/components/workbench/right-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function ShellWatcherHarness({ sessionId, panelOpen }: { sessionId: string; panelOpen: boolean }) {
  const setActiveRightSessionId = useLayoutStore((s) => s.setActiveRightSessionId);
  useEffect(() => {
    setActiveRightSessionId(sessionId);
  }, [sessionId, setActiveRightSessionId]);
  useRightPanelAutoOpen(sessionId, true);
  return panelOpen ? <RightPanel sessionId={sessionId} width={460} /> : null;
}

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
  it("renders repo context strip, changed files card top 5, +N overflow button switching to diff tab, and 99+ cap", async () => {
    const client = makeClient([WORKTREE_SESSION]);
    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);

    expect(await screen.findByText("Storefront")).toBeTruthy();
    expect(screen.getByText("feat/files-panel")).toBeTruthy();
    expect(screen.getByText("↑2 ↓1")).toBeTruthy();
    expect(screen.getByText("worktree에서 작업 중")).toBeTruthy();

    const card = await screen.findByTestId("changed-files-card");
    expect(within(card).getByText("이 에이전트가 고친 파일")).toBeTruthy();
    expect(within(card).getByText("7")).toBeTruthy();
    expect(within(card).getByText("App.tsx")).toBeTruthy();
    expect(within(card).getByText("src/components")).toBeTruthy();
    expect(within(card).getByText("R")).toBeTruthy();
    expect(within(card).queryByText("Header.tsx")).toBeNull();

    const overflowBtn = within(card).getByRole("button", {
      name: "+2개 더 · 변경 탭에서 보기",
    });
    fireEvent.click(overflowBtn);
    expect(useLayoutStore.getState().rightTab).toBe("diff");
    expect(useLayoutStore.getState().rightOpen).toBe(true);

    const manyFiles = Array.from({ length: 105 }, (_, i) => ({
      path: `src/f-${i}.ts`,
      status: "M",
    }));
    const largeClient = makeClient([IN_PLACE_SESSION], {
      gitStatus: async () => ({
        branch: "main",
        baseBranch: null,
        ahead: 0,
        behind: 0,
        files: manyFiles,
      }),
    });
    renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, largeClient);
    expect(await screen.findByText("worktree 없이 저장소에서 바로 작업 중")).toBeTruthy();
    expect(await screen.findByText("99+")).toBeTruthy();
    expect(screen.getByRole("button", { name: "+100개 더 · 변경 탭에서 보기" })).toBeTruthy();
  });

  it("finds content on distinct lines and attaches the open text only once to its session", async () => {
    const id = IN_PLACE_SESSION.id;
    const content = "first\nNeedle needle\n\nNEEDLE";
    const client = makeClient([IN_PLACE_SESSION], { files: { "README.md": content } });
    const store = useComposerStore.getState();
    store.setText(id, "pending");
    try {
      renderWithClient(<FilesPanel sessionId={id} />, client);
      fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("README.md"));
      const attach = await screen.findByRole("button", { name: "README.md 첨부" });
      fireEvent.change(screen.getByLabelText("파일 찾기"), { target: { value: "needle" } });
      expect(screen.getByText("열린 파일 내용 · 2줄 일치")).toBeTruthy();
      expect(screen.getByText("2행")).toBeTruthy();
      expect(screen.getByText("4행")).toBeTruthy();
      fireEvent.click(attach);
      await waitFor(() =>
        expect(getDraft(useComposerStore.getState(), id).attachments).toHaveLength(1),
      );
      fireEvent.click(attach);
      await waitFor(() => expect(attach.hasAttribute("disabled")).toBe(false));
      expect(getDraft(useComposerStore.getState(), id)).toMatchObject({
        text: "pending",
        attachments: [{ name: "README.md", path: "README.md", data: btoa(content) }],
      });
    } finally {
      store.clear(id);
    }
  });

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

  it("keeps archived files readable without adding to an inaccessible draft", async () => {
    const client = makeClient([IN_PLACE_SESSION]);
    const snapshot = await client.getSnapshot();
    client.getSnapshot = async () => ({ ...snapshot, projects: [] });
    renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, client);
    fireEvent.click(within(await screen.findByTestId("files-tree")).getByText("README.md"));
    await screen.findByTestId("files-markdown-preview");
    expect(screen.queryByRole("button", { name: "README.md 첨부" })).toBeNull();
  });

  it("distinguishes an empty workspace from an empty change list", async () => {
    const client = makeClient([IN_PLACE_SESSION], { entries: [] });
    renderWithClient(<FilesPanel sessionId={IN_PLACE_SESSION.id} />, client);
    await screen.findByText("작업 공간에 파일이 없습니다");
    expect(screen.queryByText("변경된 파일이 없습니다")).toBeNull();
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

  it("propagates warm amber indicator dots to ancestor directories with modified descendants", async () => {
    const client = makeClient([WORKTREE_SESSION], {
      gitStatus: async () => ({
        branch: "feat/files-panel",
        baseBranch: "main",
        ahead: 0,
        behind: 0,
        files: [{ path: "src/components/App.tsx", status: "M" }],
      }),
    });
    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);

    const srcDot = await screen.findByTestId("dir-dirty-dot-src");
    expect(srcDot.className).toContain("bg-[var(--needs,var(--status-waiting))]");
    expect(screen.getByTestId("dir-dirty-dot-src/components")).toBeTruthy();
    expect(screen.queryByTestId("dir-dirty-dot-docs")).toBeNull();
  });

  it("filters tree with '파일 찾기' search, '변경만' toggle, and handles '따라가기' on refresh", async () => {
    let statusCalls = 0;
    const client = makeClient([WORKTREE_SESSION], {
      gitStatus: async () => {
        statusCalls += 1;
        return {
          branch: "feat/files-panel",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          files:
            statusCalls === 1
              ? [{ path: "src/components/App.tsx", status: "M" }]
              : [
                  { path: "src/components/App.tsx", status: "M" },
                  { path: "src/utils.ts", status: "A" },
                ],
        };
      },
    });

    const { queryClient } = renderWithClient(
      <FilesPanel sessionId={WORKTREE_SESSION.id} />,
      client,
    );

    await screen.findByText("README.md");

    const searchInput = screen.getByPlaceholderText("파일 찾기");
    fireEvent.change(searchInput, { target: { value: "App.tsx" } });
    const tree = screen.getByTestId("files-tree");
    expect(within(tree).getByText("src")).toBeTruthy();
    expect(within(tree).getByText("components")).toBeTruthy();
    expect(within(tree).getByText("App.tsx")).toBeTruthy();
    expect(within(tree).queryByText("README.md")).toBeNull();
    expect(within(tree).queryByText("docs")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "검색 지우기" }));
    expect(within(screen.getByTestId("files-tree")).getByText("README.md")).toBeTruthy();

    const changedOnlyBtn = screen.getByRole("button", { name: "변경만" });
    expect(changedOnlyBtn.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(changedOnlyBtn);
    expect(changedOnlyBtn.getAttribute("aria-pressed")).toBe("true");
    const filteredTree = screen.getByTestId("files-tree");
    expect(within(filteredTree).getByText("App.tsx")).toBeTruthy();
    expect(within(filteredTree).queryByText("Header.tsx")).toBeNull();
    expect(within(filteredTree).queryByText("README.md")).toBeNull();

    const followBtn = screen.getByRole("button", { name: "따라가기" });
    expect(followBtn.getAttribute("aria-pressed")).toBe("true");

    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: ["git-status", WORKTREE_SESSION.id] });
    });

    await waitFor(() => {
      const view = screen.getByTestId("pierre-file-view");
      expect(view.getAttribute("data-file-name")).toBe("src/utils.ts");
    });

    fireEvent.click(followBtn);
    expect(followBtn.getAttribute("aria-pressed")).toBe("false");
  });

  it("shows 미리보기 | 코드 toggle for .md/.mdx files defaulting to 미리보기 and switching to FileView", async () => {
    const client = makeClient([WORKTREE_SESSION], {
      gitStatus: async () => ({
        branch: "feat/files-panel",
        baseBranch: "main",
        ahead: 0,
        behind: 0,
        files: [{ path: "README.md", status: "M" }],
      }),
    });
    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);

    const card = await screen.findByTestId("changed-files-card");
    fireEvent.click(within(card).getByText("README.md"));

    const preview = await screen.findByTestId("files-markdown-preview");
    expect(preview.textContent).toContain("굵은 설명");
    expect(screen.queryByTestId("pierre-file-view")).toBeNull();

    const previewBtn = screen.getByRole("button", { name: "미리보기" });
    const codeBtn = screen.getByRole("button", { name: "코드" });
    expect(previewBtn.getAttribute("aria-pressed")).toBe("true");
    expect(codeBtn.getAttribute("aria-pressed")).toBe("false");

    fireEvent.click(codeBtn);
    expect(codeBtn.getAttribute("aria-pressed")).toBe("true");
    expect(await screen.findByTestId("pierre-file-view")).toBeTruthy();
    expect(screen.queryByTestId("files-markdown-preview")).toBeNull();
  });

  it("auto-opens RightPanel when session changes exist, respects manual dismissal per session, and localizes tabs cleanly", async () => {
    const gitStatusSpy = vi.fn<CodeDenClient["gitStatus"]>(async () => ({
      branch: "feat/files-panel",
      baseBranch: "main",
      ahead: 1,
      behind: 0,
      files: [{ path: "src/components/App.tsx", status: "M" }],
    }));
    const client = makeClient([WORKTREE_SESSION, IN_PLACE_SESSION], {
      gitStatus: gitStatusSpy,
      diffFilesCount: 2,
    });

    const view = renderWithClient(
      <RightPanel sessionId={WORKTREE_SESSION.id} width={460} />,
      client,
    );

    await waitFor(() => expect(useLayoutStore.getState().rightOpen).toBe(true));
    expect(gitStatusSpy).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Close panel" }));
    expect(useLayoutStore.getState().rightOpen).toBe(false);
    expect(useLayoutStore.getState().dismissedRightForSession[WORKTREE_SESSION.id]).toBe(true);

    const wrap = (id: string) => (
      <ClientProvider client={client}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <RightPanel sessionId={id} width={460} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>
    );

    view.rerender(wrap(WORKTREE_SESSION.id));
    await new Promise((r) => setTimeout(r, 30));
    expect(useLayoutStore.getState().rightOpen).toBe(false);

    view.rerender(wrap(IN_PLACE_SESSION.id));
    await waitFor(() => expect(useLayoutStore.getState().rightOpen).toBe(true));

    act(() => {
      useLocaleStore.getState().setLanguage("ko");
    });
    expect(screen.getByRole("tab", { name: "변경" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "폴더" })).toBeTruthy();
  });

  it("auto-opens from AppShell-style headless watcher when rightOpen is false and session switches", async () => {
    const client = makeClient([WORKTREE_SESSION, IN_PLACE_SESSION], {
      gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
        branch: "main",
        baseBranch: "main",
        ahead: 0,
        behind: 0,
        files: [{ path: "src/components/App.tsx", status: "M" }],
      })),
      diffFilesCount: 1,
    });

    useLayoutStore.setState({
      rightOpen: false,
      rightSheetOpen: false,
      activeRightSessionId: WORKTREE_SESSION.id,
      dismissedRightForSession: { [WORKTREE_SESSION.id]: true },
    });

    const view = renderWithClient(
      <ShellWatcherHarness sessionId={WORKTREE_SESSION.id} panelOpen={false} />,
      client,
    );
    await new Promise((r) => setTimeout(r, 30));
    expect(useLayoutStore.getState().rightOpen).toBe(false);

    view.rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <ShellWatcherHarness sessionId={IN_PLACE_SESSION.id} panelOpen={false} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );
    await waitFor(() => expect(useLayoutStore.getState().rightOpen).toBe(true));

    useLayoutStore.getState().toggleRight(false);
    expect(useLayoutStore.getState().dismissedRightForSession[IN_PLACE_SESSION.id]).toBe(true);
  });

  it("guards trailing-slash directory entries from legacy git/status without blank names or readFile calls, and opens nested duplicate Korean files distinctly", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content =
        path === "폴더가/중첩/동일문서.md"
          ? "# 폴더가 본문\n\n가-전용-마커"
          : path === "폴더나/중첩/동일문서.md"
            ? "# 폴더나 본문\n\n나-전용-마커"
            : `content:${path}`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });

    const entries: SessionFileEntry[] = [
      { path: "dir-a", kind: "dir" },
      { path: "dir-a/inside.txt", kind: "file", sizeBytes: 12 },
      { path: "nested", kind: "dir" },
      { path: "nested/dir-b", kind: "dir" },
      { path: "nested/dir-b/deep.txt", kind: "file", sizeBytes: 12 },
      { path: "폴더가", kind: "dir" },
      { path: "폴더가/중첩", kind: "dir" },
      { path: "폴더가/중첩/동일문서.md", kind: "file", sizeBytes: 40 },
      { path: "폴더나", kind: "dir" },
      { path: "폴더나/중첩", kind: "dir" },
      { path: "폴더나/중첩/동일문서.md", kind: "file", sizeBytes: 40 },
    ];

    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "feat/files-panel",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          files: [
            { path: "dir-a/", status: "??" },
            { path: "nested/dir-b/", status: "??" },
            { path: '"\\354\\230\\201\\354\\227\\255\\352\\260\\200/"', status: "??" },
            { path: "폴더가/중첩/동일문서.md", status: "??" },
            { path: "폴더나/중첩/동일문서.md", status: "??" },
          ],
        })),
      }),
      readFile: readFileSpy,
    };

    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);

    const card = await screen.findByTestId("changed-files-card");
    const dirABtn = card.querySelector('button[data-changed-path="dir-a/"]') as HTMLButtonElement;
    const dirBBtn = card.querySelector(
      'button[data-changed-path="nested/dir-b/"]',
    ) as HTMLButtonElement;
    const koQuotedDirBtn = card.querySelector(
      'button[data-changed-path="영역가/"]',
    ) as HTMLButtonElement;
    expect(dirABtn).not.toBeNull();
    expect(dirBBtn).not.toBeNull();
    expect(koQuotedDirBtn).not.toBeNull();
    expect(koQuotedDirBtn.getAttribute("data-changed-kind")).toBe("dir");
    expect(koQuotedDirBtn.textContent).toContain("영역가/");
    expect(dirABtn.getAttribute("data-changed-kind")).toBe("dir");
    expect(dirABtn.textContent).toContain("dir-a/");
    expect(dirBBtn.textContent).toContain("dir-b/");
    expect(dirBBtn.textContent).toContain("nested");

    fireEvent.click(dirBBtn);
    await waitFor(() => {
      expect(within(screen.getByTestId("files-tree")).getByText("deep.txt")).toBeTruthy();
    });
    expect(readFileSpy).not.toHaveBeenCalled();

    const koFileA = card.querySelector(
      'button[data-changed-path="폴더가/중첩/동일문서.md"]',
    ) as HTMLButtonElement;
    const koFileB = card.querySelector(
      'button[data-changed-path="폴더나/중첩/동일문서.md"]',
    ) as HTMLButtonElement;
    expect(koFileA.getAttribute("data-changed-kind")).toBe("file");
    expect(koFileB.getAttribute("data-changed-kind")).toBe("file");

    fireEvent.click(koFileA);
    await waitFor(() => {
      expect(screen.getByText(/가-전용-마커/)).toBeTruthy();
    });
    fireEvent.click(koFileB);
    await waitFor(() => {
      expect(screen.getByText(/나-전용-마커/)).toBeTruthy();
    });
    expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "폴더가/중첩/동일문서.md");
    expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "폴더나/중첩/동일문서.md");
  });

  it("decodes git-quoted UTF-8 files for followChanges, changedOnly tree filter, C-escapes/surrogates, and re-expands a collapsed dir on repeat click", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content = `# ${path}\n\n한글-자동열기-본문`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });

    const entries: SessionFileEntry[] = [
      { path: "nested", kind: "dir" },
      { path: "nested/dir-b", kind: "dir" },
      { path: "nested/dir-b/deep.txt", kind: "file", sizeBytes: 12 },
      { path: "docs", kind: "dir" },
      { path: "docs/한글.md", kind: "file", sizeBytes: 40 },
      { path: "docs/🚀note.txt", kind: "file", sizeBytes: 10 },
      { path: "docs/untouched.txt", kind: "file", sizeBytes: 10 },
    ];

    let gitFiles = [
      { path: "nested/dir-b/", status: "??" },
      { path: '"docs/🚀note.txt"', status: "M" },
      { path: '"docs/\\400bad.txt"', status: "M" },
    ];
    const gitStatusSpy = vi.fn<CodeDenClient["gitStatus"]>(async () => ({
      branch: "feat/files-panel-r2",
      baseBranch: "main",
      ahead: 0,
      behind: 0,
      files: gitFiles,
    }));

    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], { entries, gitStatus: gitStatusSpy }),
      readFile: readFileSpy,
    };

    const { queryClient } = renderWithClient(
      <FilesPanel sessionId={WORKTREE_SESSION.id} />,
      client,
    );
    const card = await screen.findByTestId("changed-files-card");

    expect(card.querySelector('button[data-changed-path="docs/🚀note.txt"]')).not.toBeNull();
    expect(card.querySelector('button[data-changed-path="docs/400bad.txt"]')).toBeNull();

    const dirBBtn = card.querySelector(
      'button[data-changed-path="nested/dir-b/"]',
    ) as HTMLButtonElement;
    fireEvent.click(dirBBtn);
    await waitFor(() => {
      expect(within(screen.getByTestId("files-tree")).getByText("deep.txt")).toBeTruthy();
    });
    fireEvent.click(within(screen.getByTestId("files-tree")).getByText("dir-b"));
    await waitFor(() => {
      expect(within(screen.getByTestId("files-tree")).queryByText("deep.txt")).toBeNull();
    });
    fireEvent.click(dirBBtn);
    await waitFor(() => {
      expect(within(screen.getByTestId("files-tree")).getByText("deep.txt")).toBeTruthy();
    });

    gitFiles = [...gitFiles, { path: '"docs/\\355\\225\\234\\352\\270\\200.md"', status: "??" }];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: ["git-status", WORKTREE_SESSION.id] });
    });

    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "docs/한글.md");
    });
    await waitFor(() => {
      expect(screen.getByText(/한글-자동열기-본문/)).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: "변경만" }));
    await waitFor(() => {
      const tree = screen.getByTestId("files-tree");
      expect(within(tree).getByText("한글.md")).toBeTruthy();
      expect(within(tree).queryByText("untouched.txt")).toBeNull();
    });
  });

  it("preserves literal leading-space and quoted filenames clicked from files-tree without trimming or unquoting", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content = `literal:${path}`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });

    const entries: SessionFileEntry[] = [
      { path: " README.md", kind: "file", sizeBytes: 20 },
      { path: '"report.md"', kind: "file", sizeBytes: 20 },
    ];

    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "feat/files-panel-r3",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          files: [],
        })),
      }),
      readFile: readFileSpy,
    };

    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    const tree = await screen.findByTestId("files-tree");
    const buttons = within(tree).getAllByRole("button");
    const spaceBtn = buttons.find((b) => b.textContent === " README.md");
    const quotedBtn = buttons.find((b) => b.textContent === '"report.md"');
    if (!spaceBtn || !quotedBtn) throw new Error("expected literal filename buttons in tree");

    fireEvent.click(spaceBtn);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, " README.md");
    });

    fireEvent.click(quotedBtn);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, '"report.md"');
    });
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

  it("preserves raw git/status paths without unquoting or backslash normalization when pathEncoding is raw", async () => {
    const contentByPath: Record<string, string> = {
      '"report.md"': "QUOTED-REPORT-BODY-755C",
      "report.md": "PLAIN-REPORT-BODY-755C",
      "\\report.md": "LEADING-BACKSLASH-REPORT-BODY-768C",
      "영역가/하위/공통명세.md": "KOREAN-NESTED-BODY-755C",
      " lead.md": "LEADING-SPACE-BODY-755C",
      "back\\slash.txt": "LITERAL-BACKSLASH-BODY-755C",
      "back/slash.txt": "NESTED-SLASH-BODY-767C",
    };
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content = contentByPath[path] ?? `missing:${path}`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });

    const entries: SessionFileEntry[] = [
      { path: '"report.md"', kind: "file", sizeBytes: 24 },
      { path: "report.md", kind: "file", sizeBytes: 22 },
      { path: "\\report.md", kind: "file", sizeBytes: 34 },
      { path: "영역가", kind: "dir" },
      { path: "영역가/하위", kind: "dir" },
      { path: "영역가/하위/공통명세.md", kind: "file", sizeBytes: 24 },
      { path: " lead.md", kind: "file", sizeBytes: 24 },
      { path: "back\\slash.txt", kind: "file", sizeBytes: 28 },
      { path: "back", kind: "dir" },
      { path: "back/slash.txt", kind: "file", sizeBytes: 24 },
      { path: "untouched.txt", kind: "file", sizeBytes: 10 },
    ];

    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "feat/raw-path-755c",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          pathEncoding: "raw",
          files: Object.keys(contentByPath).map((p) => ({ path: p, status: "??" })),
        })),
      }),
      readFile: readFileSpy,
    };

    const store = useComposerStore.getState();
    try {
      renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
      const card = await screen.findByTestId("changed-files-card");
      const cardFileRows = within(card)
        .getAllByRole("button")
        .filter((b) => b.hasAttribute("data-changed-path"));
      expect(cardFileRows).toHaveLength(5);
      expect(within(card).getByText("+2개 더 · 변경 탭에서 보기")).toBeTruthy();

      fireEvent.click(screen.getByRole("button", { name: "변경만" }));
      const tree = await screen.findByTestId("files-tree");
      await waitFor(() => {
        expect(within(tree).queryByText("untouched.txt")).toBeNull();
      });

      const expectedLeafByPath: Record<string, string> = {
        '"report.md"': '"report.md"',
        "report.md": "report.md",
        "\\report.md": "\\report.md",
        "영역가/하위/공통명세.md": "공통명세.md",
        " lead.md": " lead.md",
        "back\\slash.txt": "back\\slash.txt",
        "back/slash.txt": "slash.txt",
      };

      const attachedPairs: { name: string; path: string }[] = [];
      for (const [targetPath, expectedBody] of Object.entries(contentByPath)) {
        store.clear(WORKTREE_SESSION.id);
        const cardRow = cardFileRows.find(
          (b) => b.getAttribute("data-changed-path") === targetPath,
        );
        if (cardRow) {
          expect(cardRow.getAttribute("data-changed-kind")).toBe("file");
          fireEvent.click(cardRow);
        } else {
          const leafName = expectedLeafByPath[targetPath] ?? targetPath;
          const treeRow = within(tree)
            .getAllByRole("button")
            .find((b) => (b.querySelector("span.truncate")?.textContent ?? "") === leafName);
          if (!treeRow) throw new Error(`missing files-tree row for ${targetPath}`);
          fireEvent.click(treeRow);
        }
        await waitFor(() => {
          expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, targetPath);
        });
        await waitFor(() => {
          expect(screen.getByText(expectedBody)).toBeTruthy();
        });
        const attachBtn = await screen.findByRole("button", {
          name: `${targetPath.trim()} 첨부`,
        });
        fireEvent.click(attachBtn);
        await waitFor(() => {
          expect(
            getDraft(useComposerStore.getState(), WORKTREE_SESSION.id).attachments,
          ).toHaveLength(1);
        });
        const att = getDraft(useComposerStore.getState(), WORKTREE_SESSION.id).attachments[0];
        attachedPairs.push(
          att && att.type === "file" ? { name: att.name, path: att.path } : { name: "", path: "" },
        );
      }

      expect(attachedPairs).toEqual([
        { name: '"report.md"', path: '"report.md"' },
        { name: "report.md", path: "report.md" },
        { name: "\\report.md", path: "\\report.md" },
        { name: "공통명세.md", path: "영역가/하위/공통명세.md" },
        { name: " lead.md", path: " lead.md" },
        { name: "back\\slash.txt", path: "back\\slash.txt" },
        { name: "slash.txt", path: "back/slash.txt" },
      ]);
    } finally {
      store.clear(WORKTREE_SESSION.id);
    }
  });

  it("preserves literal backslash filenames even on legacy servers without pathEncoding", async () => {
    const readFileSpy = vi.fn<CodeDenClient["readFile"]>(async (_sid, path) => {
      const content = `legacy-bs:${path}`;
      return {
        path,
        content,
        sizeBytes: new TextEncoder().encode(content).byteLength,
        binary: false,
        truncated: false,
      };
    });
    const entries: SessionFileEntry[] = [{ path: "a\\b.txt", kind: "file", sizeBytes: 18 }];
    const client: CodeDenClient = {
      ...makeClient([WORKTREE_SESSION], {
        entries,
        gitStatus: vi.fn<CodeDenClient["gitStatus"]>(async () => ({
          branch: "feat/legacy-bs",
          baseBranch: "main",
          ahead: 0,
          behind: 0,
          files: [{ path: '"a\\\\b.txt"', status: "??" }],
        })),
      }),
      readFile: readFileSpy,
    };

    renderWithClient(<FilesPanel sessionId={WORKTREE_SESSION.id} />, client);
    const card = await screen.findByTestId("changed-files-card");
    const row = within(card)
      .getAllByRole("button")
      .find((b) => b.getAttribute("data-changed-path") === "a\\b.txt");
    if (!row) throw new Error("expected legacy literal backslash row a\\b.txt");
    fireEvent.click(row);
    await waitFor(() => {
      expect(readFileSpy).toHaveBeenCalledWith(WORKTREE_SESSION.id, "a\\b.txt");
    });
  });
});
