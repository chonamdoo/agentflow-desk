import type { Artifact, Session } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FileViewer } from "@/components/ui/file-viewer";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ArtifactsPanel } from "@/components/workbench/artifacts-panel";
import { FilesPanel } from "@/components/workbench/files-panel";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import {
  type FileMetaResponse,
  type FileViewerClient,
  useFileViewerState,
} from "@/lib/file-viewer-api";
import {
  parseSafeChartDocument,
  parseSafeNotebook,
  sanitizeSafeSvgMarkup,
} from "@/lib/file-viewer-parsers";
import { isNarrowSingleScreenDock } from "@/lib/responsive-tier";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const SHA = "a".repeat(64);
const ART_HTML = `tres-${"1".repeat(64)}`;
const ART_CHART = `tres-${"2".repeat(64)}`;
const ART_CSV = `tres-${"3".repeat(64)}`;
const ART_NB = `tres-${"4".repeat(64)}`;
const ART_SVG = `tres-${"5".repeat(64)}`;
const ART_PNG = `tres-${"6".repeat(64)}`;
const ART_BIG = `tres-${"7".repeat(64)}`;
const ART_OTHER = `tres-${"8".repeat(64)}`;

const PNG_1X1_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

const SAMPLE_CHART_JSON = JSON.stringify({
  schema: "nara.report.v1",
  title: "포스터 신청 집계",
  asOf: "2026-05-11 14:10 KST",
  kpis: [
    { label: "총 신청", value: 184, unit: "건", delta: "+42건" },
    { label: "예약 부수", value: 218, unit: "부", baseline: "목표 300부" },
  ],
  channels: [
    { name: "동네 서점 QR", applications: 78, copies: 94, sharePct: 42.4 },
    { name: "뉴스레터 링크", applications: 52, copies: 61, sharePct: 28.3 },
  ],
  posterMix: [
    { name: "A2 리소그래프", copies: 112, sharePct: 51.4 },
    { name: "A3 타이포그래피", copies: 68, sharePct: 31.2 },
  ],
});

const SAMPLE_NOTEBOOK_JSON = JSON.stringify({
  nbformat: 4,
  nbformat_minor: 5,
  metadata: { language_info: { name: "python" } },
  cells: [
    {
      cell_type: "markdown",
      source: [
        "# 집계 검증\n",
        "<script>alert(1)</script>\n",
        "![ext](https://evil.example/a.png)",
      ],
    },
    {
      cell_type: "code",
      execution_count: 1,
      source: ["print('OK 218')\n"],
      outputs: [
        { output_type: "stream", name: "stdout", text: ["OK 218\n"] },
        {
          output_type: "display_data",
          data: {
            "text/html": ["<script>window.__pwned=1</script><div>raw html</div>"],
            "application/javascript": ["alert('xss')"],
            "text/plain": ["fallback summary"],
            "image/png": PNG_1X1_BASE64,
            "image/svg+xml": [
              '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 20"><script>alert(1)</script><rect width="80" height="12" fill="#4477e9"/></svg>',
            ],
          },
          metadata: {},
        },
      ],
    },
  ],
});

const SAMPLE_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80"><rect width="120" height="80" fill="#F6F3EC"/><circle cx="60" cy="40" r="24" fill="#56DBCA"/></svg>';

function makeMeta(overrides: Partial<FileMetaResponse> = {}): FileMetaResponse {
  return {
    exists: true,
    path: "results/file.txt",
    name: "file.txt",
    sizeBytes: 256,
    etag: '"etag-1"',
    viewerKind: "code",
    mimeType: "text/plain",
    isExecutable: false,
    previewable: true,
    maxPreviewBytes: 1024 * 1024,
    ...overrides,
  };
}

function makeArtifact(overrides: Partial<Artifact> = {}): Artifact {
  return {
    id: ART_HTML,
    kind: "file",
    name: "poster-apply.html",
    mediaType: "text/html",
    path: "artifacts/s1/results/poster-apply.html",
    sizeBytes: 256,
    sha256: SHA,
    projectId: "p1",
    sessionId: "s1",
    threadId: "t1",
    itemId: "m1",
    createdAt: "2026-12-31T01:00:00.000Z",
    ...overrides,
  };
}

function makeHttpLikeClient(origin = "http://localhost:4318"): CodeDenClient {
  const base = createMockClient();
  return {
    ...base,
    kind: "http",
    artifactUrl: (id) => `${origin}/api/artifacts/${encodeURIComponent(id)}`,
  };
}

function jsonRes(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", "cache-control": "no-store" },
  });
}

function AuthViewerHarness({
  projectId,
  path,
  client,
}: {
  projectId: string | null;
  path: string | null;
  client: FileViewerClient;
}) {
  const state = useFileViewerState({ viewerId: "auth-revoke-v1", projectId, path, client });
  return (
    <FileViewer
      status={state.status}
      meta={state.data?.meta}
      textContent={state.data?.textContent}
      previewMarkup={state.data?.previewMarkup}
      objectUrl={state.data?.objectUrl}
      verifiedMime={state.data?.verifiedMime}
      errorMessage={state.errorMessage}
    />
  );
}

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  useConnectionStore.setState({
    auth: "ok",
    hostInstanceId: "host-a",
    accountScope: "acct-a",
    draftScope: null,
    checkingDrafts: false,
  });
  if (typeof HTMLDialogElement !== "undefined") {
    HTMLDialogElement.prototype.showModal = vi.fn(function (this: HTMLDialogElement) {
      this.setAttribute("open", "");
    });
    HTMLDialogElement.prototype.close = vi.fn(function (this: HTMLDialogElement) {
      this.removeAttribute("open");
      this.dispatchEvent(new Event("close"));
    });
  }
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("safe parsers for chart, notebook, and SVG", () => {
  it("parses validated nara.report.v1 chart JSON and rejects non-chart or invalid data", () => {
    const ok = parseSafeChartDocument(SAMPLE_CHART_JSON);
    expect(ok.ok).toBe(true);
    if (!ok.ok) return;
    expect(ok.chart.title).toBe("포스터 신청 집계");
    expect(ok.chart.kpis).toHaveLength(2);
    expect(ok.chart.series).toHaveLength(2);
    expect(ok.chart.breakdown).toHaveLength(2);

    expect(parseSafeChartDocument('[{"id":1}]')).toEqual({ ok: false, reason: "not_chart" });
    expect(parseSafeChartDocument("{broken")).toEqual({ ok: false, reason: "invalid" });
    expect(parseSafeChartDocument("   ")).toEqual({ ok: false, reason: "empty" });
  });

  it("parses saved nbformat 4 notebooks, strips active HTML/JS outputs, and validates images", () => {
    const parsed = parseSafeNotebook(SAMPLE_NOTEBOOK_JSON);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.notebook.cells).toHaveLength(2);
    expect(parsed.notebook.strippedActiveOutputCount).toBeGreaterThanOrEqual(2);
    const codeCell = parsed.notebook.cells[1];
    expect(codeCell?.cellType).toBe("code");
    if (codeCell?.cellType !== "code") return;
    expect(codeCell.outputs.some((o) => o.kind === "stream" && o.text.includes("OK 218"))).toBe(
      true,
    );
    expect(
      codeCell.outputs.some(
        (o) => o.kind === "image" && o.dataUrl.startsWith("data:image/png;base64,"),
      ),
    ).toBe(true);
    expect(codeCell.outputs.some((o) => o.kind === "svg" && !o.dataUrl.includes("script"))).toBe(
      true,
    );

    expect(parseSafeNotebook('{"nbformat":4,"cells":[]}')).toEqual({ ok: false, reason: "empty" });
    expect(parseSafeNotebook('{"not":"notebook"}')).toEqual({ ok: false, reason: "invalid" });

    const spoofedPng = JSON.stringify({
      nbformat: 4,
      cells: [
        {
          cell_type: "code",
          execution_count: 1,
          source: ["x"],
          outputs: [
            {
              output_type: "display_data",
              data: { "image/png": btoa("<script>alert(1)</script>") },
            },
          ],
        },
      ],
    });
    const parsedSpoof = parseSafeNotebook(spoofedPng);
    expect(parsedSpoof.ok).toBe(true);
    if (parsedSpoof.ok) {
      const cell = parsedSpoof.notebook.cells[0];
      expect(cell?.cellType === "code" && cell.outputs.some((o) => o.kind === "image")).toBe(false);
    }
  });

  it("sanitizes SVG by stripping scripts, event handlers, foreignObject, and external refs", () => {
    const dirty =
      '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" onload="alert(1)"><script>alert(2)</script><foreignObject><div>x</div></foreignObject><image href="https://evil.example/track.png"/><rect width="50" height="50" fill="#123456" onclick="evil()"/></svg>';
    const res = sanitizeSafeSvgMarkup(dirty);
    expect(res.ok).toBe(true);
    if (!res.ok) return;
    expect(res.svg).not.toMatch(/script|foreignObject|onload|onclick|evil\.example/i);
    expect(res.svg).toContain("rect");

    expect(sanitizeSafeSvgMarkup("not xml <svg")).toEqual({ ok: false, reason: "invalid" });
    expect(
      sanitizeSafeSvgMarkup('<svg xmlns="http://www.w3.org/2000/svg"><script>1</script></svg>'),
    ).toEqual({ ok: false, reason: "empty" });
  });
});

describe("FileViewer 6-format preview, copy, expand/restore, and edge states", () => {
  it("renders chart JSON preview with interactive selection, source toggle, copy, and expand/restore", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "poster-channel-chart.json",
          name: "poster-channel-chart.json",
          viewerKind: "json",
          mimeType: "application/json",
        })}
        textContent={SAMPLE_CHART_JSON}
      />,
    );

    expect(screen.getByTestId("file-viewer-chart")).toBeTruthy();
    expect(screen.getByText("184건")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /뉴스레터 링크/ }));
    expect(screen.getByTestId("file-viewer-chart-note").textContent).toContain("뉴스레터 링크");

    fireEvent.click(screen.getByTestId("file-viewer-copy"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(SAMPLE_CHART_JSON));

    const expandBtn = screen.getByTestId("file-viewer-expand");
    fireEvent.click(expandBtn);
    const dialog = screen.getByTestId("file-viewer-expand-dialog");
    expect(within(dialog).getByTestId("file-viewer-chart")).toBeTruthy();

    fireEvent.click(within(dialog).getByTestId("file-viewer-restore"));
    expect(screen.queryByTestId("file-viewer-expand-dialog")).toBeNull();
    expect(document.activeElement).toBe(expandBtn);

    fireEvent.click(screen.getByTestId("file-viewer-mode-source"));
    expect(screen.getByTestId("file-viewer-source").textContent).toContain("nara.report.v1");
    const findInput = screen.getByTestId("file-viewer-find-input");
    fireEvent.change(findInput, { target: { value: "포스터" } });
    expect(screen.getByTestId("file-viewer-find-count").textContent).toContain("1 /");
  });

  it("renders saved .ipynb notebook safely without executing code or injecting HTML", () => {
    const { container } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "poster-analysis.ipynb",
          name: "poster-analysis.ipynb",
          viewerKind: "code",
          mimeType: "text/plain",
        })}
        textContent={SAMPLE_NOTEBOOK_JSON}
      />,
    );

    expect(screen.getByTestId("file-viewer-notebook")).toBeTruthy();
    expect(screen.getByTestId("file-viewer-notice").textContent).toContain(
      "코드는 실행하지 않아요",
    );
    expect(screen.getByTestId("notebook-stripped-output-notice")).toBeTruthy();
    expect(screen.getAllByText(/OK 218/).length).toBeGreaterThanOrEqual(2);
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector('img[src="https://evil.example/a.png"]')).toBeNull();

    fireEvent.click(screen.getByTestId("file-viewer-mode-source"));
    expect(screen.getByTestId("file-viewer-source").textContent).toContain('"nbformat":4');
  });

  it("supports SVG zoom, copy, and expand while keeping raster PNG without text source/copy", () => {
    const { rerender } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "poster-v2.svg",
          name: "poster-v2.svg",
          viewerKind: "svg",
          mimeType: "image/svg+xml",
        })}
        previewMarkup={SAMPLE_SVG}
        textContent={SAMPLE_SVG}
      />,
    );

    expect(screen.getByTestId("file-viewer-svg-img")).toBeTruthy();
    expect(screen.getByTestId("file-viewer-mode-source")).toBeTruthy();
    expect(screen.getByTestId("file-viewer-copy")).toBeTruthy();
    expect(screen.getByTestId("file-viewer-expand")).toBeTruthy();
    fireEvent.click(screen.getByTestId("file-viewer-svg-zoom-in"));
    expect(screen.getByTestId("file-viewer-svg-zoom-reset").textContent).toContain("125%");

    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "photo.png",
          name: "photo.png",
          viewerKind: "image",
          mimeType: "image/png",
        })}
        objectUrl="blob:photo-1"
        onOpenLightbox={() => {}}
      />,
    );

    expect(screen.getByTestId("file-viewer-image")).toBeTruthy();
    expect(screen.queryByTestId("file-viewer-mode-source")).toBeNull();
    expect(screen.queryByTestId("file-viewer-copy")).toBeNull();
    expect(screen.queryByTestId("file-viewer-expand")).toBeNull();
    expect(screen.getByTestId("file-viewer-open-lightbox")).toBeTruthy();
  });

  it("closes expanded dialog immediately when status transitions to forbidden and handles empty/damaged outputs", () => {
    const { rerender } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "note.md",
          name: "note.md",
          viewerKind: "markdown",
          mimeType: "text/markdown",
        })}
        textContent="# Hello"
      />,
    );

    fireEvent.click(screen.getByTestId("file-viewer-expand"));
    expect(screen.getByTestId("file-viewer-expand-dialog")).toBeTruthy();

    rerender(<FileViewer status="forbidden" meta={null} textContent={null} />);
    expect(screen.queryByTestId("file-viewer-expand-dialog")).toBeNull();
    expect(screen.getByTestId("file-viewer-forbidden")).toBeTruthy();

    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "empty.csv",
          name: "empty.csv",
          viewerKind: "csv",
          mimeType: "text/csv",
        })}
        textContent="   "
      />,
    );
    expect(screen.getByTestId("file-viewer-empty")).toBeTruthy();

    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "broken.ipynb",
          name: "broken.ipynb",
          viewerKind: "code",
          mimeType: "text/plain",
        })}
        textContent="{not-json"
      />,
    );
    expect(screen.getByTestId("file-viewer-damaged-notice")).toBeTruthy();
    expect(screen.getByTestId("file-viewer-source")).toBeTruthy();
  });

  it("detects .tsv extension even with generic text/plain mime and renders structured htmlPreview safely", () => {
    const { rerender, container } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "sheet.tsv",
          name: "sheet.tsv",
          viewerKind: "csv",
          mimeType: "text/plain",
        })}
        textContent={"채널\t건수\n서점\t78\n"}
      />,
    );
    expect(screen.getByTestId("file-viewer-csv")).toBeTruthy();
    expect(screen.getByText("서점")).toBeTruthy();
    expect(screen.getByText("78")).toBeTruthy();

    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "poster.html",
          name: "poster.html",
          viewerKind: "html",
          mimeType: "text/html",
        })}
        textContent="<h1>포스터</h1><script>alert(1)</script>"
        htmlPreview={{
          schema: "afdesk.html-preview/1",
          supported: true,
          strippedCount: 1,
          truncated: false,
          nodes: [{ kind: "heading", level: 1, text: "포스터" }],
        }}
      />,
    );
    expect(screen.getByTestId("file-viewer-html-structured")).toBeTruthy();
    expect(screen.getByText("포스터")).toBeTruthy();
    expect(container.querySelector("iframe")).toBeNull();
    expect(container.querySelector("script")).toBeNull();
  });

  it("never shows false copied state when clipboard write and fallback both fail", async () => {
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: vi.fn(async () => Promise.reject(new Error("denied"))) },
    });
    const execSpy = vi.fn(() => false);
    Object.defineProperty(document, "execCommand", {
      configurable: true,
      value: execSpy,
    });

    render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "note.md",
          name: "note.md",
          viewerKind: "markdown",
          mimeType: "text/markdown",
        })}
        textContent="# Copy test"
      />,
    );

    const copyBtn = screen.getByTestId("file-viewer-copy");
    fireEvent.click(copyBtn);
    await waitFor(() => expect(execSpy).toHaveBeenCalled());
    expect(copyBtn.textContent).toContain("복사");
    expect(copyBtn.textContent).not.toContain("복사됨");
  });
});

describe("ArtifactsPanel safe preview, server attribution, session switch, and auth revocation", () => {
  it("shows only server-attributed session artifacts and previews HTML/chart/notebook/SVG/CSV/too-large inside panel", async () => {
    const openSpy = vi.spyOn(window, "open").mockImplementation(() => null);
    const artifacts: Artifact[] = [
      makeArtifact({ id: ART_HTML, name: "poster-apply.html", mediaType: "text/html" }),
      makeArtifact({ id: ART_CHART, name: "chart.json", mediaType: "application/json" }),
      makeArtifact({ id: ART_NB, name: "analysis.ipynb", mediaType: "application/x-ipynb+json" }),
      makeArtifact({ id: ART_SVG, name: "poster.svg", mediaType: "image/svg+xml" }),
      makeArtifact({ id: ART_CSV, name: "rows.csv", mediaType: "text/csv" }),
      makeArtifact({
        id: ART_BIG,
        name: "huge.csv",
        mediaType: "text/csv",
        sizeBytes: 10 * 1024 * 1024,
      }),
      makeArtifact({
        id: ART_OTHER,
        name: "foreign.md",
        mediaType: "text/markdown",
        sessionId: "s2",
      }),
    ];

    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?sessionId=s1")) {
        return jsonRes(artifacts);
      }
      if (url.includes(`/api/artifacts/${ART_HTML}?view=html-preview`)) {
        return jsonRes({
          artifactId: ART_HTML,
          sessionId: "s1",
          itemId: "m1",
          title: "poster-apply.html",
          rawSource: "<h1>신청</h1><script>alert(1)</script>",
          htmlPreview: {
            schema: "afdesk.html-preview/1",
            supported: true,
            strippedCount: 1,
            truncated: false,
            nodes: [{ kind: "heading", level: 1, text: "신청" }],
          },
        });
      }
      if (url.includes(`/api/artifacts/${ART_CHART}`)) {
        return new Response(SAMPLE_CHART_JSON, {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        });
      }
      if (url.includes(`/api/artifacts/${ART_NB}`)) {
        return new Response(SAMPLE_NOTEBOOK_JSON, {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        });
      }
      if (url.includes(`/api/artifacts/${ART_SVG}`)) {
        return new Response(
          '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 40"><script>alert(1)</script><rect width="20" height="20"/></svg>',
          { status: 200, headers: { "content-type": "application/octet-stream" } },
        );
      }
      if (url.includes(`/api/artifacts/${ART_CSV}`)) {
        return new Response("a,b\n=SUM(1),42\n", {
          status: 200,
          headers: { "content-type": "application/octet-stream" },
        });
      }
      return jsonRes({}, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <ClientProvider client={makeHttpLikeClient()}>
        <QueryClientProvider client={queryClient}>
          <ArtifactsPanel sessionId="s1" />
        </QueryClientProvider>
      </ClientProvider>,
    );

    const panel = await screen.findByTestId("artifacts-panel");
    expect(await within(panel).findByText("poster-apply.html")).toBeTruthy();
    expect(within(panel).queryByText("foreign.md")).toBeNull();

    fireEvent.click(within(panel).getByText("poster-apply.html"));
    expect(await screen.findByTestId("file-viewer-html-structured")).toBeTruthy();
    expect(openSpy).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId(`artifact-strip-${ART_CHART}`));
    expect(await screen.findByTestId("file-viewer-chart")).toBeTruthy();

    fireEvent.click(screen.getByTestId(`artifact-strip-${ART_NB}`));
    expect(await screen.findByTestId("file-viewer-notebook")).toBeTruthy();

    fireEvent.click(screen.getByTestId(`artifact-strip-${ART_SVG}`));
    const svgImg = (await screen.findByTestId("file-viewer-svg-img")) as HTMLImageElement;
    expect(svgImg.src).not.toContain("script");

    fireEvent.click(screen.getByTestId(`artifact-strip-${ART_CSV}`));
    expect(await screen.findByTestId("file-viewer-csv")).toBeTruthy();
    expect(screen.getByText("=SUM(1)")).toBeTruthy();

    fireEvent.click(screen.getByTestId(`artifact-strip-${ART_BIG}`));
    expect(await screen.findByTestId("file-viewer-too-large")).toBeTruthy();
    expect(openSpy).not.toHaveBeenCalled();
  });

  it("ignores late responses across session switch and wipes preview + blob URLs on auth revocation", async () => {
    const createSpy = vi.fn(() => "blob:art-png-1");
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });

    let resolveLate!: (res: Response) => void;
    const fetchMock = vi.fn((input: RequestInfo | URL) => {
      const url = String(input);
      if (url.includes("/api/artifacts?sessionId=s1")) {
        return Promise.resolve(
          jsonRes([
            makeArtifact({ id: ART_CSV, name: "slow.csv", mediaType: "text/csv", sessionId: "s1" }),
            makeArtifact({
              id: ART_PNG,
              name: "shot.png",
              kind: "image",
              mediaType: "image/png",
              sessionId: "s1",
            }),
          ]),
        );
      }
      if (url.includes("/api/artifacts?sessionId=s2")) {
        return Promise.resolve(
          jsonRes([
            makeArtifact({ id: ART_CHART, name: "s2.csv", mediaType: "text/csv", sessionId: "s2" }),
          ]),
        );
      }
      if (url.includes(`/api/artifacts/${ART_CSV}`)) {
        return new Promise<Response>((resolve) => {
          resolveLate = resolve;
        });
      }
      if (url.includes(`/api/artifacts/${ART_PNG}`)) {
        return Promise.resolve(
          new Response(new Uint8Array([0x89, 0x50, 0x4e, 0x47]), {
            status: 200,
            headers: { "content-type": "image/png" },
          }),
        );
      }
      return Promise.resolve(jsonRes({}, 404));
    });
    vi.stubGlobal("fetch", fetchMock);

    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const client = makeHttpLikeClient();
    const { rerender } = render(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ArtifactsPanel sessionId="s1" />
        </QueryClientProvider>
      </ClientProvider>,
    );

    fireEvent.click(await screen.findByText("slow.csv"));
    await screen.findByTestId("file-viewer-loading");

    rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ArtifactsPanel sessionId="s2" />
        </QueryClientProvider>
      </ClientProvider>,
    );
    expect(await screen.findByText("s2.csv")).toBeTruthy();

    await act(async () => {
      resolveLate(new Response("k,v\nLEAKED,1\n", { status: 200 }));
    });
    expect(screen.queryByText("LEAKED")).toBeNull();

    rerender(
      <ClientProvider client={client}>
        <QueryClientProvider client={queryClient}>
          <ArtifactsPanel sessionId="s1" />
        </QueryClientProvider>
      </ClientProvider>,
    );
    fireEvent.click(await screen.findByText("shot.png"));
    await screen.findByTestId("file-viewer-image");
    expect(createSpy).toHaveBeenCalledTimes(1);

    act(() => {
      useConnectionStore.getState().setAuth("unauthorized");
    });
    await waitFor(() => {
      expect(screen.queryByTestId("file-viewer-image")).toBeNull();
    });
    expect(revokeSpy).toHaveBeenCalledWith("blob:art-png-1");
  });
});

describe("FilesPanel notebook wiring, useFileViewerState auth revocation, and narrow 680px breakpoint", () => {
  it("opens .ipynb files through FileViewer notebook preview in FilesPanel", async () => {
    const session: Session = makeSession({
      id: "s-nb",
      projectId: "p-storefront",
      role: "agent",
      status: "running",
      provider: "claude",
      purpose: "Inspect notebook",
      workKey: "nb",
      cwd: "/repo/storefront",
      worktreePath: null,
      branch: "main",
      baseBranch: null,
      rootThreadId: "t-nb",
    });
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return { ...snap, sessions: [...snap.sessions, session] };
      },
      listFiles: async () => ({
        root: "/repo/storefront",
        entries: [{ path: "analysis.ipynb", kind: "file", sizeBytes: 512, isExecutable: false }],
        truncated: false,
      }),
    };
    const fileViewerClient: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({
          path: "analysis.ipynb",
          name: "analysis.ipynb",
          viewerKind: "code",
          mimeType: "text/plain",
        }),
      ),
      getGallery: vi.fn(async () => ({ dir: "", items: [], truncated: false })),
      getPreview: vi.fn(),
      getRawBlob: vi.fn(),
      getRawText: vi.fn(async () => ({
        text: SAMPLE_NOTEBOOK_JSON,
        contentType: "text/plain",
        etag: '"etag-1"',
      })),
    };

    const view = renderWithClient(<div />, client);
    view.rerender(
      <ClientProvider client={client} fileViewerClient={fileViewerClient}>
        <QueryClientProvider client={view.queryClient}>
          <TooltipProvider>
            <FilesPanel sessionId={session.id} />
          </TooltipProvider>
        </QueryClientProvider>
      </ClientProvider>,
    );

    const tree = await screen.findByTestId("files-tree");
    fireEvent.click(within(tree).getByRole("button", { name: "analysis.ipynb" }));
    expect(await screen.findByTestId("file-viewer-notebook")).toBeTruthy();
  });

  it("wipes active FileViewer content and revokes blob URLs when auth becomes unauthorized", async () => {
    const createSpy = vi.fn(() => "blob:fv-auth-1");
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });

    const fvClient: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({ path: "pic.png", name: "pic.png", viewerKind: "image", mimeType: "image/png" }),
      ),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob(["png"], { type: "image/png" }),
        contentType: "image/png",
        etag: '"etag-1"',
      })),
    };

    render(<AuthViewerHarness projectId="p1" path="pic.png" client={fvClient} />);
    await screen.findByTestId("file-viewer-image");

    act(() => {
      useConnectionStore.getState().setAuth("unauthorized");
    });
    expect(await screen.findByTestId("file-viewer-forbidden")).toBeTruthy();
    expect(revokeSpy).toHaveBeenCalledWith("blob:fv-auth-1");
  });

  it("uses single-screen dock mode at or below 680px and wide panel above 680px", () => {
    expect(isNarrowSingleScreenDock(680, false)).toBe(true);
    expect(isNarrowSingleScreenDock(640, false)).toBe(true);
    expect(isNarrowSingleScreenDock(720, false)).toBe(false);
    expect(isNarrowSingleScreenDock(1100, false)).toBe(false);
    expect(isNarrowSingleScreenDock(900, true)).toBe(true);
  });
});
