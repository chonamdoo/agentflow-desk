import type { CapabilityState } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { CodeIntelPanel } from "@/components/lsp/code-intel-panel";
import { classifyLspFailure, queryLsp } from "@/components/lsp/lsp-api";
import {
  codePointColumnToUtf8,
  lineTextAt,
  utf8ColumnToCodePoint,
} from "@/components/lsp/position";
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

describe("lsp positions", () => {
  it("round-trips Korean and supplementary-plane columns through UTF-8 byte offsets", () => {
    const line = lineTextAt(CONTENT, 1);
    expect(line).toBe('    let 이름 = "😀";');
    expect(codePointColumnToUtf8(line, 8)).toBe(8);
    expect(codePointColumnToUtf8(line, 10)).toBe(14);
    expect(codePointColumnToUtf8(line, 14)).toBe(18);
    expect(codePointColumnToUtf8(line, 15)).toBe(22);
    expect(utf8ColumnToCodePoint(line, 14)).toBe(10);
    expect(utf8ColumnToCodePoint(line, 22)).toBe(15);
    expect(utf8ColumnToCodePoint(line, 20)).toBe(14);
    expect(codePointColumnToUtf8(line, 999)).toBe(new TextEncoder().encode(line).length);
    expect(lineTextAt(CONTENT, 99)).toBe("");
  });
});

describe("lsp query request validation", () => {
  it("returns an error result instead of throwing for an invalid request", async () => {
    stubFetch(() => json({}));
    const result = await queryLsp({
      language: "rust",
      worktreeRoot: "",
      operation: "diagnostics",
      path: "src/main.rs",
    });
    expect(result).toMatchObject({ kind: "error", code: "invalid_lsp_request" });
    expect(calls).toHaveLength(0);
  });

  it("refuses a body over the server's 1 MiB API limit without calling the server", async () => {
    stubFetch(() => json({}));
    const result = await queryLsp({
      language: "rust",
      worktreeRoot: "/w",
      operation: "diagnostics",
      path: "src/main.rs",
      bufferText: "가".repeat(400_000),
    });
    expect(result).toMatchObject({ kind: "error", code: "lsp_request_too_large" });
    expect(calls).toHaveLength(0);
  });
});

describe("lsp failure classification", () => {
  it("separates remote read-only, disabled, missing server and other errors", () => {
    expect(
      classifyLspFailure(403, { code: "lsp_owner_required", message: "", fallback: null }).kind,
    ).toBe("remote_read_only");
    expect(classifyLspFailure(403, { code: "forbidden", message: "", fallback: null }).kind).toBe(
      "remote_read_only",
    );
    expect(
      classifyLspFailure(403, { code: "estop_active", message: "", fallback: null }).kind,
    ).toBe("error");
    expect(
      classifyLspFailure(503, { code: "lsp_disabled", message: "", fallback: "Read/Grep/Glob" })
        .kind,
    ).toBe("disabled");
    expect(
      classifyLspFailure(503, { code: "lsp_not_installed", message: "", fallback: null }).kind,
    ).toBe("not_installed");
    expect(
      classifyLspFailure(503, { code: "lsp_incompatible", message: "ts7", fallback: null }).kind,
    ).toBe("not_installed");
    expect(
      classifyLspFailure(503, { code: "capability_unavailable", message: "", fallback: null }).kind,
    ).toBe("disabled");
    expect(
      classifyLspFailure(504, { code: "lsp_request_timeout", message: "", fallback: null }).kind,
    ).toBe("error");
  });

  it("classifies by error code before status", () => {
    expect(
      classifyLspFailure(404, { code: "document_not_found", message: "", fallback: null }),
    ).toMatchObject({ kind: "error", code: "document_not_found" });
    expect(
      classifyLspFailure(403, { code: "invalid_worktree_root", message: "", fallback: null }),
    ).toMatchObject({ kind: "error", code: "invalid_worktree_root" });
    expect(
      classifyLspFailure(403, { code: "readonly_forbidden", message: "", fallback: null }).kind,
    ).toBe("remote_read_only");
    expect(
      classifyLspFailure(404, { code: "unknown_error", message: "", fallback: null }),
    ).toMatchObject({ kind: "remote_read_only", code: "route_denied" });
    expect(
      classifyLspFailure(413, { code: "payload_too_large", message: "", fallback: null }),
    ).toMatchObject({ kind: "error", code: "lsp_request_too_large" });
  });
});

describe("CodeIntelPanel", () => {
  it.each([true, false])(
    "keeps cached server actions hidden until capability confirmation (%s)",
    async (installed) => {
      stubFetch(() => json(status([server()])));
      const { queryClient } = renderPanel(
        {},
        {
          ...clientWithLsp(null),
          getSnapshot: () => Promise.withResolvers<never>().promise,
        },
      );
      queryClient.setQueryData(["lsp-status"], {
        kind: "ready",
        data: status([
          server({ installed, installState: installed ? "installed" : "not_installed" }),
        ]),
      });
      await openPanel();
      expect(screen.getByText("상태 확인 중…")).toBeTruthy();
      expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
      expect(screen.queryByRole("button", { name: /다시 확인/ })).toBeNull();
      expect(calls).toHaveLength(0);
    },
  );

  it("does not call code analysis routes while the lsp.manager capability is turned off", async () => {
    stubFetch(() => json(status([server()])));
    renderPanel({}, clientWithLsp({ state: "unavailable", reason: "disabled" }));
    await openPanel();
    expect(await screen.findByText(/코드 분석이 꺼져 있습니다/)).toBeTruthy();
    expect(calls.filter((c) => c.url.includes("/api/lsp/"))).toEqual([]);
  });

  it("treats a server that does not know lsp.manager as an older Desk server", async () => {
    stubFetch(() => json(status([server()])));
    renderPanel({}, clientWithLsp({ state: "unavailable", reason: "not_built" }));
    await openPanel();
    expect(
      await screen.findByText(/이 Desk 서버 버전은 코드 분석을 지원하지 않습니다/),
    ).toBeTruthy();
    expect(calls.filter((c) => c.url.includes("/api/lsp/"))).toEqual([]);
  });

  it("does not contact the server until the owner opens the panel", async () => {
    stubFetch(() => json(status([server()])));
    renderPanel();
    await act(async () => {});
    expect(calls).toHaveLength(0);
    await openPanel();
    await waitFor(() => expect(calls.some((c) => c.url.endsWith("/api/lsp/status"))).toBe(true));
    expect(calls.some((c) => c.url.endsWith("/api/lsp/query"))).toBe(false);
  });

  it("shows a read-only notice without actions on a remote connection", async () => {
    stubFetch(() => json({ error: { code: "lsp_owner_required", message: "owner" } }, 403));
    renderPanel();
    await openPanel();
    expect(await screen.findByText(/원격 연결에서는 코드 분석을 쓸 수 없습니다/)).toBeTruthy();
    const region = screen.getByRole("region", { name: "코드 분석" });
    expect(within(region).queryByRole("button", { name: "진단 실행" })).toBeNull();
    expect(within(region).queryByRole("button", { name: "다시 확인" })).toBeNull();
  });

  it("reads an uncoded 404 from a server that advertises lsp.manager as an ingress denial", async () => {
    stubFetch(() => new Response("Not found", { status: 404 }));
    renderPanel();
    await openPanel();
    expect(await screen.findByText(/원격 연결에서는 코드 분석을 쓸 수 없습니다/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
  });

  it("fails closed when the snapshot carries no capabilities", async () => {
    stubFetch(() => json(status([server()])));
    renderPanel({}, clientWithLsp(null));
    await openPanel();
    expect(
      await screen.findByText(/이 Desk 서버 버전은 코드 분석을 지원하지 않습니다/),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
    expect(calls.filter((c) => c.url.includes("/api/lsp/"))).toEqual([]);
  });

  it("explains the fallback when the server has code analysis switched off", async () => {
    stubFetch(() =>
      json({ error: { code: "lsp_disabled", message: "off", fallback: "Read/Grep/Glob" } }, 503),
    );
    renderPanel();
    await openPanel();
    expect(await screen.findByText(/코드 분석이 꺼져 있습니다/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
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

  it("labels an incompatible server version and keeps file viewing after continuing without it", async () => {
    stubFetch(() =>
      json(
        status([
          server({
            compatibility: "incompatible",
            compatibilityReason: "rust-analyzer 0.2 is older than the supported range",
            detectedVersion: "0.2.0",
          }),
        ]),
      ),
    );
    renderPanel();
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    expect(within(card).getByText("호환되지 않는 버전")).toBeTruthy();
    expect(within(card).getByText("0.2.0")).toBeTruthy();
    fireEvent.click(within(card).getByRole("button", { name: "설치 없이 계속" }));
    expect(await screen.findByText(/코드 분석 없이 계속합니다/)).toBeTruthy();
    expect(screen.queryByRole("group", { name: "rust-analyzer 설치 안내" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "설치 안내 다시 보기" }));
    expect(await screen.findByRole("group", { name: "rust-analyzer 설치 안내" })).toBeTruthy();
  });

  it("runs diagnostics once per click, shows code-point columns and navigates on select", async () => {
    let release: (() => void) | null = null;
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return new Promise<Response>((resolve) => {
        release = () =>
          resolve(
            json(
              readReply({
                diagnostics: [
                  {
                    path: "src/main.rs",
                    severity: 1,
                    code: "E0425",
                    source: "rustc",
                    message: "cannot find value",
                    range: RANGE(1, 18, 22),
                    generation: 1,
                    documentVersion: 1,
                  },
                ],
              }),
            ),
          );
      });
    });
    const { onNavigate } = renderPanel();
    await openPanel();
    const run = await screen.findByRole("button", { name: "진단 실행" });
    fireEvent.click(run);
    fireEvent.click(run);
    fireEvent.click(run);
    await waitFor(() => expect(bodies("/api/lsp/query")).toHaveLength(1));
    expect(bodies("/api/lsp/query")[0]).toEqual({
      language: "rust",
      worktreeRoot: "/w",
      operation: "diagnostics",
      path: "src/main.rs",
    });
    await act(async () => release?.());
    const item = await screen.findByRole("button", { name: /2행 15열.*cannot find value/ });
    fireEvent.click(item);
    expect(onNavigate).toHaveBeenCalledWith("src/main.rs", 2);
  });

  it("explains a degraded language server in plain words and keeps the fallback", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(
        {
          error: {
            code: "lsp_degraded_oom",
            message: "LSP instance repeatedly exceeded RSS limit and is degraded",
            fallback: "Read/Grep/Glob",
          },
        },
        503,
      );
    });
    renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "진단 실행" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("메모리 한도");
    expect(alert.textContent).toContain("파일 보기와 검색");
    expect(alert.textContent).not.toContain("RSS");
  });

  it("cancels an in-flight request and ignores its late answer", async () => {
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
    renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "진단 실행" }));
    fireEvent.click(await screen.findByRole("button", { name: "취소" }));
    expect(aborted).toBe(true);
    expect(await screen.findByText("요청을 취소했습니다.")).toBeTruthy();
    await act(async () =>
      resolveQuery?.(
        json(
          readReply({
            diagnostics: [
              {
                path: "src/main.rs",
                severity: 1,
                code: null,
                source: null,
                message: "late",
                range: RANGE(0, 0, 1),
                generation: 9,
                documentVersion: null,
              },
            ],
          }),
        ),
      ),
    );
    expect(screen.queryByText(/late/)).toBeNull();
    expect(screen.getByRole("button", { name: "진단 실행" })).toBeTruthy();
  });

  it("sends UTF-8 byte columns for definition and lists results that navigate", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(
        readReply({
          operation: "definition",
          locations: [{ path: "src/lib.rs", range: RANGE(4, 7, 13) }],
        }),
      );
    });
    const { onNavigate } = renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "이동" }));
    fireEvent.change(screen.getByLabelText("행"), { target: { value: "2" } });
    fireEvent.change(screen.getByLabelText("열"), { target: { value: "11" } });
    fireEvent.click(screen.getByRole("button", { name: "정의로 이동" }));
    const result = await screen.findByRole("button", { name: /src\/lib\.rs:5행/ });
    expect(bodies("/api/lsp/query")[0]).toMatchObject({
      operation: "definition",
      path: "src/main.rs",
      line: 1,
      character: 14,
    });
    fireEvent.click(result);
    expect(onNavigate).toHaveBeenCalledWith("src/lib.rs", 5);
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

  it("clears previous results when the file changes", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(
        readReply({
          diagnostics: [
            {
              path: "src/main.rs",
              severity: 2,
              code: null,
              source: null,
              message: "unused variable",
              range: RANGE(0, 0, 1),
              generation: 1,
              documentVersion: null,
            },
          ],
        }),
      );
    });
    renderWithClient(<SwitchFileHarness />, LSP_AVAILABLE());
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "진단 실행" }));
    expect(await screen.findByText(/unused variable/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "switch to src/lib.rs" }));
    await waitFor(() => expect(screen.queryByText(/unused variable/)).toBeNull());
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

  it("sends one rediscover for repeated clicks and drops it after choosing later", async () => {
    let rediscovered = 0;
    let rediscoverAborted = false;
    stubFetch((url, init) => {
      if (url.endsWith("/api/lsp/rediscover")) {
        rediscovered += 1;
        init?.signal?.addEventListener("abort", () => {
          rediscoverAborted = true;
        });
        return new Promise<Response>(() => {});
      }
      return json(
        status([
          server({
            installed: false,
            compatibility: "not_installed",
            installState: "not_installed",
          }),
        ]),
      );
    });
    renderPanel();
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    fireEvent.click(within(card).getByRole("button", { name: "다시 확인" }));
    fireEvent.click(within(card).getByRole("button", { name: /다시 확인|확인 중/ }));
    fireEvent.click(within(card).getByRole("button", { name: /다시 확인|확인 중/ }));
    expect(rediscovered).toBe(1);
    fireEvent.click(within(card).getByRole("button", { name: "나중에" }));
    expect(rediscoverAborted).toBe(true);
  });

  it("remembers continuing without a language server per language", async () => {
    stubFetch(() =>
      json(
        status([
          server({ compatibility: "incompatible", detectedVersion: "0.2.0" }),
          server({
            language: "type_script",
            serverName: "typescript-language-server",
            compatibility: "incompatible",
            detectedVersion: "0.1.0",
          }),
        ]),
      ),
    );
    renderWithClient(<SwitchFileHarness />, LSP_AVAILABLE());
    await openPanel();
    const card = await screen.findByRole("group", { name: "rust-analyzer 설치 안내" });
    fireEvent.click(within(card).getByRole("button", { name: "설치 없이 계속" }));
    expect(await screen.findByText(/코드 분석 없이 계속합니다/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "switch to src/app.ts" }));
    expect(
      await screen.findByRole("group", { name: "typescript-language-server 설치 안내" }),
    ).toBeTruthy();
    expect(screen.queryByText(/코드 분석 없이 계속합니다/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "switch to src/lib.rs" }));
    expect(await screen.findByText(/코드 분석 없이 계속합니다/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "설치 안내 다시 보기" }));
  });

  it("blocks position queries and preview with a reason when only part of the file was read", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(
        readReply({
          diagnostics: [
            {
              path: "src/main.rs",
              severity: 1,
              code: null,
              source: null,
              message: "big file issue",
              range: RANGE(1, 18, 22),
              generation: 1,
              documentVersion: null,
            },
          ],
        }),
      );
    });
    renderPanel({ content: null, contentState: "truncated" });
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "진단 실행" }));
    expect(
      await screen.findByRole("button", { name: /^2행 · 오류 · big file issue/ }),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: "이동" }));
    expect(screen.getByText(/파일이 커서 일부만 읽었습니다/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "정의로 이동" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("button", { name: "참조 찾기" }).hasAttribute("disabled")).toBe(true);
    fireEvent.click(screen.getByRole("tab", { name: "변경 미리보기" }));
    expect(screen.getByText(/파일이 커서 일부만 읽었습니다/)).toBeTruthy();
    expect(screen.queryByLabelText("미리보기 내용")).toBeNull();
    expect(bodies("/api/lsp/query")).toHaveLength(1);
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

  it("moves between analysis tabs with arrow keys and labels the shared tab panel", async () => {
    stubFetch(() => json(status([server()])));
    renderPanel();
    await openPanel();
    const first = await screen.findByRole("tab", { name: "진단" });
    expect(first.getAttribute("tabindex")).toBe("0");
    expect(screen.getByRole("tab", { name: "이동" }).getAttribute("tabindex")).toBe("-1");
    first.focus();
    expect(fireEvent.keyDown(first, { key: "ArrowLeft", altKey: true })).toBe(true);
    expect(fireEvent.keyDown(first, { key: "ArrowRight", metaKey: true })).toBe(true);
    expect(document.activeElement).toBe(first);
    fireEvent.keyDown(first, { key: "ArrowRight" });
    const second = screen.getByRole("tab", { name: "이동" });
    expect(second.getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(second);
    fireEvent.keyDown(second, { key: "End" });
    const last = screen.getByRole("tab", { name: "변경 미리보기" });
    expect(document.activeElement).toBe(last);
    fireEvent.keyDown(last, { key: "ArrowRight" });
    expect(document.activeElement).toBe(screen.getByRole("tab", { name: "진단" }));
    fireEvent.keyDown(document.activeElement as Element, { key: "ArrowLeft" });
    expect(document.activeElement).toBe(last);
    const panel = screen.getByRole("tabpanel");
    expect(last.getAttribute("aria-controls")).toBe(panel.id);
    expect(panel.getAttribute("aria-labelledby")).toBe(last.id);
    expect(within(panel).getByLabelText("미리보기 내용")).toBeTruthy();
  });

  it("tells the owner to approve a pending install in the desktop app, not the browser", async () => {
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
    expect(within(card).getByText("데스크톱 앱 승인 대기")).toBeTruthy();
    expect(within(card).getByRole("status").textContent).toContain(
      "브라우저에서는 승인할 수 없습니다",
    );
    expect(within(card).queryByRole("button", { name: /승인/ })).toBeNull();
    state = "cancelled";
    fireEvent.click(within(card).getByRole("button", { name: "다시 확인" }));
    expect(await within(card).findByText("설치를 취소함")).toBeTruthy();
    expect(within(card).queryByRole("status")).toBeNull();
    expect(calls.some((c) => c.url.includes("/api/lsp/install"))).toBe(false);
  });

  it("names the file that location results came from after switching files", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(
        readReply({
          operation: "references",
          locations: [{ path: "src/main.rs", range: RANGE(2, 4, 10) }],
        }),
      );
    });
    renderWithClient(<SwitchFileHarness />, LSP_AVAILABLE());
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "이동" }));
    fireEvent.click(screen.getByRole("button", { name: "참조 찾기" }));
    const list = await screen.findByRole("list", { name: "참조 결과" });
    expect(within(list).getByRole("button", { name: "src/main.rs:3행 5열" })).toBeTruthy();
    expect(screen.queryByText(/에서 찾은 결과/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "switch to src/lib.rs" }));
    expect(await screen.findByText("src/main.rs에서 찾은 결과")).toBeTruthy();
  });

  it("announces a cancelled request as status, not as an alert", async () => {
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return new Promise<Response>(() => {});
    });
    renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("button", { name: "진단 실행" }));
    fireEvent.click(await screen.findByRole("button", { name: "취소" }));
    expect(screen.getByText("요청을 취소했습니다.").getAttribute("role")).toBe("status");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("queries worktree-scoped status for TypeScript and shows the TS 6 install guide when TS 7 lacks tsserver.js (#1885)", async () => {
    const tsGuide = {
      officialUrl:
        "https://github.com/typescript-language-server/typescript-language-server#installing",
      recommendedCommand:
        'npm install --prefix "$HOME/.local/share/agentflow/typescript-lsp" --ignore-scripts --no-audit --no-fund typescript@6.0.3 typescript-language-server@6.0.2',
      reason:
        "TypeScript 7에는 tsserver.js가 없습니다. Node.js가 있는 환경에서 별도로 설치하고 Desk 서버의 PATH 맨 앞에 $HOME/.local/share/agentflow/typescript-lsp/node_modules/.bin을 추가한 뒤 서버를 다시 시작하세요.",
      rediscoverEndpoint: "/api/lsp/rediscover",
    };
    stubFetch((url) => {
      if (url.includes("/api/lsp/status") || url.includes("/api/lsp/rediscover")) {
        return json(
          status([
            server({
              language: "type_script",
              serverName: "typescript-language-server",
              installed: false,
              compatibility: "incompatible",
              compatibilityReason: "missing_tsserver:typescript_7.0.2",
              detectedVersion: "6.0.2",
              requiredRuntime: "node",
              runtimeAvailable: true,
              installState: "not_installed",
              manualGuide: tsGuide,
            }),
          ]),
        );
      }
      return json(readReply({ language: "type_script" }));
    });
    renderPanel({ path: "src/index.ts", worktreeRoot: "/tmp/ws-ts7" });
    await openPanel();

    const card = await screen.findByRole("group", {
      name: "typescript-language-server 설치 안내",
    });
    expect(within(card).getByText("호환되지 않는 버전")).toBeTruthy();
    expect(
      within(card).getByText(/감지된 TypeScript 7\.0\.2에 tsserver\.js가 없습니다/),
    ).toBeTruthy();
    expect(within(card).getByText(/TypeScript 7에는 tsserver\.js가 없습니다/)).toBeTruthy();
    expect(within(card).getByText(/typescript@6\.0\.3/)).toBeTruthy();
    expect(
      calls.some(
        (c) =>
          c.url.includes("/api/lsp/status?worktreeRoot=") &&
          c.url.includes(encodeURIComponent("/tmp/ws-ts7")),
      ),
    ).toBe(true);
    expect(screen.queryByRole("button", { name: "진단 실행" })).toBeNull();
  });

  it("keeps TypeScript 6.0.3 projects ready without showing the install card (#1885)", async () => {
    stubFetch((url) => {
      if (url.includes("/api/lsp/status")) {
        return json(
          status([
            server({
              language: "type_script",
              serverName: "typescript-language-server",
              installed: true,
              compatibility: "compatible",
              compatibilityReason: null,
              detectedVersion: "6.0.2",
              requiredRuntime: "node",
              runtimeAvailable: true,
              installState: "installed",
            }),
          ]),
        );
      }
      return json(readReply({ language: "type_script" }));
    });
    renderPanel({ path: "src/index.ts", worktreeRoot: "/tmp/ws-ts6" });
    await openPanel();

    expect(await screen.findByRole("button", { name: "진단 실행" })).toBeTruthy();
    expect(
      screen.queryByRole("group", { name: "typescript-language-server 설치 안내" }),
    ).toBeNull();
  });

  it("shows an unsupported notice instead of empty results for document_symbols when supported is false (#1014)", async () => {
    let reply = readReply({
      operation: "document_symbols",
      supported: false,
      symbols: [],
    });
    stubFetch((url) => {
      if (url.endsWith("/api/lsp/status")) return json(status([server()]));
      return json(reply);
    });
    const { onNavigate } = renderPanel();
    await openPanel();
    fireEvent.click(await screen.findByRole("tab", { name: "이동" }));
    fireEvent.click(screen.getByRole("button", { name: "기호 목록" }));
    expect(
      await screen.findByText("이 언어 서버는 기호 목록을 지원하지 않아 결과가 불완전합니다."),
    ).toBeTruthy();
    expect(screen.queryByText("결과 없음")).toBeNull();
    expect(screen.queryByRole("list", { name: "기호 목록" })).toBeNull();

    reply = readReply({
      operation: "document_symbols",
      supported: true,
      symbols: [],
    });
    fireEvent.click(screen.getByRole("button", { name: "기호 목록" }));
    const emptyList = await screen.findByRole("list", { name: "기호 목록" });
    expect(within(emptyList).getByText("결과 없음")).toBeTruthy();
    expect(screen.queryByText(/기호 목록을 지원하지 않아/)).toBeNull();

    reply = readReply({
      operation: "document_symbols",
      supported: true,
      symbols: [
        {
          name: "helper",
          kind: 12,
          path: "src/main.rs",
          range: RANGE(0, 3, 9),
          selectionRange: RANGE(0, 3, 9),
        },
      ],
    });
    fireEvent.click(screen.getByRole("button", { name: "기호 목록" }));
    const list = await screen.findByRole("list", { name: "기호 목록" });
    const item = await within(list).findByRole("button", { name: /helper.*1행 4열/ });
    fireEvent.click(item);
    expect(onNavigate).toHaveBeenCalledWith("src/main.rs", 1);
  });
});
