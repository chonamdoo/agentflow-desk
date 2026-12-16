import type { Session, SessionFileEntry } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FilesPanel } from "@/components/workbench/files-panel";
import type { CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  File: ({
    file,
    selectedLines,
  }: {
    file: { name: string; contents: string };
    selectedLines?: { start: number; end: number } | null;
  }) => (
    <pre
      data-testid="pierre-file-view"
      data-file-name={file.name}
      data-selected-start={selectedLines?.start ?? ""}
    >
      {file.contents}
    </pre>
  ),
  MultiFileDiff: () => <div data-testid="virtual-diff" />,
}));

const SESSION = makeSession({
  id: "s-lsp",
  projectId: "p-storefront",
  role: "agent",
  status: "running",
  provider: "claude",
  purpose: "lsp",
  workKey: "lsp",
  cwd: "/repo/stale-cwd",
  worktreePath: "/repo/wt/deleted",
  branch: "feat/lsp",
  baseBranch: "main",
  rootThreadId: "t-lsp",
});

const ENTRIES: SessionFileEntry[] = [
  { path: "src", kind: "dir" },
  { path: "src/main.rs", kind: "file", sizeBytes: 40 },
  { path: "src/lib.rs", kind: "file", sizeBytes: 40 },
  { path: "README.md", kind: "file", sizeBytes: 10 },
];

const FILES: Record<string, string> = {
  "src/main.rs": "fn main() {\n    demo::helper();\n}\n",
  "src/lib.rs": "\n\n\n\npub fn helper() {}\n",
  "README.md": "# demo\n",
};

function makeClient(sessions: Session[]): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      return {
        ...snap,
        sessions: [...snap.sessions, ...sessions],
        capabilities: {
          schema: 1,
          items: {
            ...snap.capabilities?.items,
            "lsp.manager": { state: "available" as const },
          },
        },
      };
    },
    listFiles: async () => ({ root: "/repo/wt/lsp", entries: ENTRIES, truncated: false }),
    readFile: async (_id, path) => {
      const content = FILES[path] ?? "";
      return { path, content, sizeBytes: content.length, binary: false, truncated: false };
    },
    gitStatus: async () => ({
      branch: "feat/lsp",
      baseBranch: "main",
      ahead: 0,
      behind: 0,
      files: [],
    }),
  };
}

const CAPS = {
  definition: true,
  references: true,
  hover: true,
  documentSymbols: true,
  workspaceSymbols: true,
  diagnostics: true,
};

let queries: Record<string, unknown>[] = [];

beforeEach(() => {
  queries = [];
  useLocaleStore.setState({ language: "en" });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/lsp/status")) {
        return new Response(
          JSON.stringify({
            enabled: true,
            disabledReason: null,
            policyDisabled: false,
            activeInstances: 0,
            servers: [
              {
                language: "rust",
                serverName: "rust-analyzer",
                installed: true,
                binaryPath: "/bin/rust-analyzer",
                compatibility: "compatible",
                runtimeAvailable: true,
                directInstallSupported: false,
                manualGuide: {
                  officialUrl: "https://rust-analyzer.github.io/",
                  recommendedCommand: "rustup component add rust-analyzer",
                  reason: "r",
                  rediscoverEndpoint: "/api/lsp/rediscover",
                },
                installState: "installed",
              },
            ],
          }),
          { status: 200 },
        );
      }
      queries.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>);
      return new Response(
        JSON.stringify({
          source: "lsp",
          language: "rust",
          worktreeRoot: "/repo/wt/lsp",
          operation: "definition",
          supported: true,
          advertisedCapabilities: CAPS,
          positionEncoding: "utf-16",
          pid: 1,
          locations: [
            {
              path: "src/lib.rs",
              range: {
                startLine: 4,
                startCharacter: 7,
                endLine: 4,
                endCharacter: 13,
                encoding: "utf-8",
              },
            },
          ],
          symbols: [],
          diagnostics: [],
        }),
        { status: 200 },
      );
    }),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("FilesPanel code analysis wiring", () => {
  it("offers code analysis only for language-server files and jumps to a definition in another file", async () => {
    renderWithClient(<FilesPanel sessionId={SESSION.id} />, makeClient([SESSION]));

    fireEvent.click(await screen.findByText("README.md"));
    await screen.findByTestId("files-markdown-preview");
    expect(screen.queryByRole("button", { name: "코드 분석" })).toBeNull();

    fireEvent.click(await screen.findByText("main.rs"));
    fireEvent.click(await screen.findByRole("button", { name: "코드 분석" }));
    fireEvent.click(await screen.findByRole("tab", { name: "이동" }));
    fireEvent.change(screen.getByLabelText("행"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("열"), { target: { value: "11" } });
    fireEvent.click(screen.getByRole("button", { name: "정의로 이동" }));
    fireEvent.click(await screen.findByRole("button", { name: /src\/lib\.rs:5행/ }));

    expect(queries[0]).toMatchObject({
      language: "rust",
      worktreeRoot: "/repo/wt/lsp",
      operation: "definition",
      path: "src/main.rs",
      line: 1,
      character: 10,
    });
    await waitFor(() =>
      expect(screen.getByTestId("pierre-file-view").getAttribute("data-file-name")).toBe(
        "src/lib.rs",
      ),
    );
    expect(screen.getByTestId("pierre-file-view").getAttribute("data-selected-start")).toBe("5");
    expect(screen.getByText("src/lib.rs 5행으로 이동했습니다.")).toBeTruthy();
    expect(screen.getByRole("button", { name: /src\/lib\.rs:5행/ })).toBeTruthy();
  });
});
