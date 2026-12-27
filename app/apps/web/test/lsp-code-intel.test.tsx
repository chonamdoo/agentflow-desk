import type { CapabilityState } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodeIntelPanel } from "@/components/lsp/code-intel-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

vi.mock("@pierre/diffs/react", () => ({
  MultiFileDiff: ({
    oldFile,
    newFile,
  }: {
    oldFile: { contents: string };
    newFile: { contents: string };
  }) => <div data-testid="virtual-diff" data-old={oldFile.contents} data-new={newFile.contents} />,
}));

const RANGE = (line: number, start: number, end: number) => ({
  startLine: line,
  startCharacter: start,
  endLine: line,
  endCharacter: end,
  encoding: "utf-8",
});

const CAPS = {
  definition: true,
  references: true,
  hover: true,
  documentSymbols: true,
  workspaceSymbols: true,
  diagnostics: true,
};

function readReply(over: Record<string, unknown>) {
  return {
    source: "lsp",
    language: "rust",
    worktreeRoot: "/w",
    operation: "diagnostics",
    supported: true,
    advertisedCapabilities: CAPS,
    positionEncoding: "utf-16",
    pid: 7,
    locations: [],
    symbols: [],
    diagnostics: [],
    diagnosticsGeneration: null,
    documentVersion: null,
    ...over,
  };
}

function server(over: Record<string, unknown> = {}) {
  return {
    language: "rust",
    serverName: "rust-analyzer",
    installed: true,
    binaryPath: "/bin/rust-analyzer",
    origin: "host_path",
    compatibility: "compatible",
    compatibilityReason: null,
    detectedVersion: "1.0.0",
    requiredRuntime: null,
    runtimeAvailable: true,
    directInstallSupported: false,
    manualGuide: {
      officialUrl: "https://rust-analyzer.github.io/book/installation.html",
      recommendedCommand: "rustup component add rust-analyzer",
      reason: "Install rust-analyzer via rustup",
      rediscoverEndpoint: "/api/lsp/rediscover",
    },
    installState: "installed",
    lastInstallError: null,
    ...over,
  };
}

function status(servers: unknown[]) {
  return {
    enabled: true,
    disabledReason: null,
    policyDisabled: false,
    activeInstances: 0,
    servers,
  };
}

type Handler = (url: string, init: RequestInit | undefined) => Promise<Response> | Response;

function json(body: unknown, statusCode = 200) {
  return new Response(JSON.stringify(body), {
    status: statusCode,
    headers: { "content-type": "application/json" },
  });
}

let calls: { url: string; init: RequestInit | undefined }[] = [];

function stubFetch(handler: Handler) {
  calls = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      calls.push({ url, init });
      return handler(url, init);
    }),
  );
}

function bodies(path: string) {
  return calls
    .filter((c) => c.url.endsWith(path))
    .map((c) => JSON.parse(String(c.init?.body ?? "{}")) as Record<string, unknown>);
}

const CONTENT = 'fn main() {\n    let 이름 = "😀";\n    helper(이름);\n}\n';

function clientWithLsp(state: CapabilityState | null) {
  const base = createMockClient();
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await base.getSnapshot();
      if (!state) return { ...snap, capabilities: undefined };
      return {
        ...snap,
        capabilities: {
          schema: 1,
          items: { ...snap.capabilities?.items, "lsp.manager": state },
        },
      };
    },
  };
}

function renderPanel(
  over: Partial<Parameters<typeof CodeIntelPanel>[0]> = {},
  client = clientWithLsp({ state: "available" }),
) {
  const onNavigate = vi.fn();
  const view = renderWithClient(
    <CodeIntelPanel
      sessionId="s1"
      worktreeRoot="/w"
      path="src/main.rs"
      content={CONTENT}
      contentState="ready"
      onNavigate={onNavigate}
      {...over}
    />,
    client,
  );
  return { onNavigate, ...view };
}

async function openPanel() {
  fireEvent.click(screen.getByRole("button", { name: "코드 분석" }));
}

const NEXT_FILES: Readonly<Record<string, string>> = {
  "src/lib.rs": "pub fn helper() {}\n",
  "README.md": "# demo\n",
};

function SwitchFileHarness({ initialPath = "src/main.rs" }: { initialPath?: string }) {
  const [file, setFile] = useState({ path: initialPath, content: CONTENT });
  return (
    <>
      {Object.entries(NEXT_FILES).map(([path, content]) => (
        <button key={path} type="button" onClick={() => setFile({ path, content })}>
          {`switch to ${path}`}
        </button>
      ))}
      <button
        type="button"
        onClick={() => setFile({ path: "src/app.ts", content: "let a = 1;\n" })}
      >
        switch to src/app.ts
      </button>
      <CodeIntelPanel
        sessionId="harness"
        worktreeRoot="/w"
        path={file.path}
        content={file.content}
        contentState="ready"
        onNavigate={() => {}}
      />
    </>
  );
}

const LSP_AVAILABLE = () => clientWithLsp({ state: "available" });

beforeEach(() => {
  calls = [];
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("CodeIntelPanel", () => {
  it("shows a read-only notice without actions on a remote connection", async () => {
    stubFetch(() => json({ error: { code: "lsp_owner_required", message: "owner" } }, 403));
    renderPanel();
    await openPanel();
    expect(await screen.findByText(/원격 연결에서는 코드 분석을 쓸 수 없습니다/)).toBeTruthy();
    const region = screen.getByRole("region", { name: "코드 분석" });
    expect(within(region).queryByRole("button", { name: "진단 실행" })).toBeNull();
    expect(within(region).queryByRole("button", { name: "다시 확인" })).toBeNull();
  });

  it("shows the install card for a missing server and never installs from the browser", async () => {
    let rediscovered = 0;
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/rediscover")) {
        rediscovered += 1;
        return json(status([server()]));
      }
      return json(
        status([
          server({
            installed: false,
            binaryPath: null,
            compatibility: "not_installed",
            installState: "not_installed",
            detectedVersion: null,
          }),
        ]),
      );
    });
    renderPanel();
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    expect(within(card).getByText("rustup component add rust-analyzer")).toBeTruthy();
    expect(within(card).getByText("/w")).toBeTruthy();
    const link = within(card).getByRole("link", { name: "공식 설치 안내" });
    expect(link.getAttribute("href")).toBe(
      "https://rust-analyzer.github.io/book/installation.html",
    );
    expect(within(card).getByRole("button", { name: "나중에" })).toBeTruthy();
    expect(within(card).getByRole("button", { name: "설치 없이 계속" })).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "다시 확인" }));
    fireEvent.click(within(card).getByRole("button", { name: /다시 확인|확인 중/ }));
    expect(await screen.findByRole("button", { name: "진단 실행" })).toBeTruthy();
    expect(rediscovered).toBe(1);
    expect(calls.some((c) => c.url.includes("/api/lsp/install"))).toBe(false);
  });

  it("previews changes as a virtual diff with buffer diagnostics and zero writes", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(readReply({ diagnostics: [], diagnosticsGeneration: 2 }));
    });
    renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "변경 미리보기" }));
    const box = screen.getByLabelText("미리보기 내용");
    expect((box as HTMLTextAreaElement).value).toBe(CONTENT);
    const draft = CONTENT.replace("helper", "helper2");
    fireEvent.change(box, { target: { value: draft } });
    fireEvent.click(screen.getByRole("button", { name: "미리보기 분석" }));
    expect(await screen.findByText("문제 없음")).toBeTruthy();
    const diff = await screen.findByTestId("virtual-diff");
    expect(diff.getAttribute("data-old")).toBe(CONTENT);
    expect(diff.getAttribute("data-new")).toBe(draft);
    expect(bodies("/api/lsp/query")[0]).toMatchObject({
      operation: "diagnostics",
      bufferText: draft,
    });
    expect(screen.getByText(/파일에 쓰지 않습니다/)).toBeTruthy();
    expect(
      calls.every((c) => c.url.endsWith("/api/lsp/status") || c.url.endsWith("/api/lsp/query")),
    ).toBe(true);
    expect(screen.queryByRole("button", { name: /저장|적용/ })).toBeNull();
  });

  it("drops a late answer from the previous file after switching files", async () => {
    let resolveQuery: ((r: Response) => void) | null = null;
    let aborted = false;
    stubFetch((url, init) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      init?.signal?.addEventListener("abort", () => {
        aborted = true;
      });
      return new Promise<Response>((resolve) => {
        resolveQuery = resolve;
      });
    });
    renderWithClient(<SwitchFileHarness />, LSP_AVAILABLE());
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "이동" }));
    fireEvent.click(screen.getByRole("button", { name: "정의로 이동" }));
    await screen.findByRole("button", { name: "취소" });
    fireEvent.click(screen.getByRole("button", { name: "switch to src/lib.rs" }));
    expect(aborted).toBe(true);
    await act(async () =>
      resolveQuery?.(
        json(
          readReply({
            operation: "definition",
            locations: [{ path: "src/stale.rs", range: RANGE(0, 0, 1) }],
          }),
        ),
      ),
    );
    expect(screen.queryByText(/src\/stale\.rs/)).toBeNull();
    expect(screen.queryByRole("button", { name: "취소" })).toBeNull();
  });

  it("blocks an oversized, stale or unsupported preview", async () => {
    let supported = true;
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(readReply({ supported, diagnostics: [] }));
    });
    renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "변경 미리보기" }));
    const box = screen.getByLabelText("미리보기 내용");
    fireEvent.change(box, { target: { value: "가".repeat(400_000) } });
    expect(screen.getByRole("alert").textContent).toContain("1 MiB");
    expect(screen.getByRole("button", { name: "미리보기 분석" }).hasAttribute("disabled")).toBe(
      true,
    );
    const draft = CONTENT.replace("helper", "helper2");
    fireEvent.change(box, { target: { value: draft } });
    fireEvent.click(screen.getByRole("button", { name: "미리보기 분석" }));
    expect(await screen.findByTestId("virtual-diff")).toBeTruthy();
    fireEvent.change(box, { target: { value: `${draft}// more\n` } });
    expect(screen.getByText(/분석한 뒤 내용이 바뀌었습니다/)).toBeTruthy();
    expect(screen.queryByTestId("virtual-diff")).toBeNull();
    expect(screen.queryByText("문제 없음")).toBeNull();
    supported = false;
    fireEvent.click(screen.getByRole("button", { name: "미리보기 분석" }));
    expect(await screen.findByText(/미리보기 결과를 보여 줄 수 없습니다/)).toBeTruthy();
    expect(screen.queryByText("문제 없음")).toBeNull();
    expect(screen.queryByTestId("virtual-diff")).toBeNull();
  });

  it("approves the pending install with the owner origin and the issued surface", async () => {
    const pendingProposal = {
      proposal: {
        approvalId: "ap-1",
        intentHash: "hash-1",
        version: "2026-03-01",
        source: {
          officialProvider: "rust-lang/rust-analyzer",
          httpsUrl: "https://github.com/rust-lang/rust-analyzer/releases/download/x",
          sha256: "a".repeat(64),
          sizeBytes: 128,
        },
        targetPath: "/tmp/tools/rust-analyzer",
        requiredPermissions: {
          outboundDomain: "github.com",
          writeDir: "/tmp/tools",
          executableMode: "0755",
          toolchainInvocation: false,
          readScope: "project",
        },
        expiresAtMs: 1,
      },
      proposalCard: { surfaceId: "surface-1" },
    };
    stubFetch((url) =>
      url.endsWith("/api/lsp/install/action")
        ? json({ ok: true })
        : json(
            status([
              server({
                installed: false,
                binaryPath: null,
                compatibility: "not_installed",
                detectedVersion: null,
                installState: "pending_approval",
                pendingProposal,
              }),
            ]),
          ),
    );
    renderPanel();
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    fireEvent.click(within(card).getByRole("button", { name: "설치 승인" }));
    await waitFor(() => expect(bodies("/api/lsp/install/action")).toHaveLength(1));
    expect(bodies("/api/lsp/install/action")[0]).toEqual({
      action: "lsp.install.approve",
      surfaceId: "surface-1",
      approvalId: "ap-1",
      intentHash: "hash-1",
      origin: "owner",
    });
  });

  it("offers no approval when the server sends no proposal to this viewer", async () => {
    let state = "pending_approval";
    stubFetch(() =>
      json(
        status([
          server({
            installed: false,
            binaryPath: null,
            compatibility: "not_installed",
            detectedVersion: null,
            installState: state,
          }),
        ]),
      ),
    );
    renderPanel();
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    expect(within(card).getByText("설치 승인 대기")).toBeTruthy();
    expect(within(card).getByRole("status").textContent).toContain(
      "서버가 있는 컴퓨터의 소유자만 승인할 수 있습니다",
    );
    expect(within(card).queryByRole("button", { name: /승인/ })).toBeNull();
    state = "cancelled";
    fireEvent.click(within(card).getByRole("button", { name: "다시 확인" }));
    expect(await within(card).findByText("설치를 취소함")).toBeTruthy();
    expect(within(card).queryByRole("status")).toBeNull();
    expect(calls.some((c) => c.url.includes("/api/lsp/install"))).toBe(false);
  });
});
