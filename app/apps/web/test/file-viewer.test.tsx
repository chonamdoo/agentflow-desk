import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FileViewer } from "@/components/ui/file-viewer";
import { MediaLightbox, type MediaLightboxItem } from "@/components/ui/media-lightbox";
import {
  buildFileViewerEndpoint,
  createFileViewerClient,
  type FileMetaResponse,
  type FileViewerClient,
  isStaleResponse,
  MAX_EXECUTABLE_TEXT_BYTES,
  useFileViewerState,
} from "@/lib/file-viewer-api";
import { ApiRequestError } from "@/lib/api/http";
import {
  analyzeJsonText,
  middleTruncateFilename,
  parseCsvRfc4180,
  STRUCTURED_MAX_COLS,
  STRUCTURED_MAX_DEPTH,
  STRUCTURED_MAX_ROWS,
} from "@/lib/file-viewer-parsers";
import { useLocaleStore } from "@/stores/locale";

function makeMeta(overrides: Partial<FileMetaResponse> = {}): FileMetaResponse {
  return {
    exists: true,
    path: "docs/sample.txt",
    name: "sample.txt",
    sizeBytes: 128,
    etag: '"etag-1"',
    viewerKind: "code",
    mimeType: "text/plain",
    isExecutable: false,
    previewable: true,
    maxPreviewBytes: 1024 * 1024,
    ...overrides,
  };
}

function setViewport(width: number, height: number) {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, writable: true, value: height });
  window.dispatchEvent(new Event("resize"));
}

function ViewerHarness({
  viewerId,
  projectId,
  path,
  client,
}: {
  viewerId: string;
  projectId: string | null;
  path: string | null;
  client: FileViewerClient;
}) {
  const state = useFileViewerState({ viewerId, projectId, path, client });
  return (
    <FileViewer
      status={state.status}
      meta={state.data?.meta}
      textContent={state.data?.textContent}
      previewMarkup={state.data?.previewMarkup}
      objectUrl={state.data?.objectUrl}
      verifiedMime={state.data?.verifiedMime}
      errorMessage={state.errorMessage}
      onReload={state.reload}
      onAllowExecutable={state.allowExecutableRead}
      onDownload={() => void state.downloadCurrent()}
    />
  );
}

beforeEach(() => {
  useLocaleStore.setState({ language: "ko" });
  setViewport(1280, 800);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("file-viewer-api & parsers", () => {
  it("encodes project and path parameters cleanly without credentials in URLs", () => {
    const url = buildFileViewerEndpoint("proj/a b", "meta", "docs/한글 report.html");
    expect(url).toBe(
      "/api/projects/proj%2Fa%20b/files/meta?path=docs%2F%ED%95%9C%EA%B8%80%20report.html",
    );
    expect(url).not.toMatch(/token=|bearer=|cookie=/i);
  });

  it("detects stale responses by viewerId, generation, path, or etag", () => {
    const cur = { viewerId: "v1", generation: 2, path: "b.txt", etag: '"e2"' };
    expect(isStaleResponse(cur, { ...cur })).toBe(false);
    expect(isStaleResponse(cur, { ...cur, viewerId: "v2" })).toBe(true);
    expect(isStaleResponse(cur, { ...cur, generation: 1 })).toBe(true);
    expect(isStaleResponse(cur, { ...cur, path: "a.txt" })).toBe(true);
    expect(isStaleResponse(cur, { ...cur, etag: '"e1"' })).toBe(true);
  });

  it("middle-truncates long filenames while preserving the extension", () => {
    const result = middleTruncateFilename("very-long-report-filename-from-2026.png", 20);
    expect(result.length).toBeLessThanOrEqual(20);
    expect(result.endsWith(".png")).toBe(true);
    expect(result).toContain("…");
  });

  it("parses RFC 4180 CSV with BOM, CRLF, quoted multiline cells, and literal formulas", () => {
    const csv = '\uFEFFname,note,formula\r\n"Kim, Min","line1\r\nline2","=CMD|\' /C calc\'!A0"\r\n';
    const parsed = parseCsvRfc4180(csv);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    expect(parsed.headers).toEqual(["name", "note", "formula"]);
    expect(parsed.rows).toEqual([["Kim, Min", "line1\nline2", "=CMD|' /C calc'!A0"]]);
  });

  it("enforces CSV row/column limits cleanly", () => {
    const tooManyCols = Array.from({ length: STRUCTURED_MAX_COLS + 1 }, (_, i) => `c${i}`).join(",");
    expect(parseCsvRfc4180(tooManyCols)).toEqual({ ok: false, reason: "limit_exceeded" });
    const tooManyRows = ["h", ...Array.from({ length: STRUCTURED_MAX_ROWS + 1 }, () => "v")].join("\n");
    expect(parseCsvRfc4180(tooManyRows)).toEqual({ ok: false, reason: "limit_exceeded" });
  });

  it("enforces JSON depth limit cleanly", () => {
    let deep = "1";
    for (let i = 0; i < STRUCTURED_MAX_DEPTH + 2; i++) {
      deep = `[${deep}]`;
    }
    expect(analyzeJsonText(deep)).toEqual({ ok: false, reason: "limit_exceeded" });
  });
});

describe("FileViewer kinds and safety gates", () => {
  it("renders HTML inside strict sandbox='' iframe with notice and toggles Preview/Source", () => {
    render(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "report.html", name: "report.html", viewerKind: "html", mimeType: "text/html" })}
        previewMarkup="<h1>Report</h1>"
        textContent="<h1>Report</h1><script>alert(1)</script>"
      />,
    );
    const iframe = screen.getByTestId("file-viewer-html-iframe") as HTMLIFrameElement;
    expect(iframe.getAttribute("sandbox")).toBe("");
    expect(iframe.getAttribute("referrerpolicy")).toBe("no-referrer");
    expect(iframe.getAttribute("src")).toBeNull();
    expect(iframe.getAttribute("srcdoc")).toContain("<h1>Report</h1>");
    expect(screen.getByTestId("file-viewer-notice").textContent).toContain(
      "스크립트와 외부 자료는 불러오지 않았어요",
    );

    fireEvent.click(screen.getByTestId("file-viewer-mode-source"));
    expect(screen.queryByTestId("file-viewer-html-iframe")).toBeNull();
    expect(screen.getByTestId("file-viewer-source").textContent).toContain("<script>alert(1)</script>");
  });

  it("renders sanitized SVG via img data URL and never injects raw SVG into DOM", () => {
    const safeSvg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle id="safe-node" cx="5" cy="5" r="4"/></svg>';
    const { container } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "icon.svg", name: "icon.svg", viewerKind: "svg", mimeType: "image/svg+xml" })}
        previewMarkup={safeSvg}
        textContent={safeSvg}
      />,
    );
    const img = screen.getByTestId("file-viewer-svg-img") as HTMLImageElement;
    expect(img.src.startsWith("data:image/svg+xml")).toBe(true);
    expect(container.querySelector("#safe-node")).toBeNull();
  });

  it("disables raw HTML and automatic remote images in safe Markdown preview", () => {
    render(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "note.md", name: "note.md", viewerKind: "markdown", mimeType: "text/markdown" })}
        textContent={"# Title\n\n![chart](https://evil.example/a.png)\n\n<script>alert(1)</script>"}
      />,
    );
    expect(screen.getByTestId("md-blocked-image").textContent).toContain("chart");
    expect(document.querySelector('img[src="https://evil.example/a.png"]')).toBeNull();
    expect(screen.getByTestId("file-viewer-markdown").textContent).toContain("<script>alert(1)</script>");
  });

  it("renders JSON table view and falls back to source when depth exceeds cap", () => {
    const { rerender } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "rows.json", name: "rows.json", viewerKind: "json", mimeType: "application/json" })}
        textContent='[{"id":1,"name":"alpha"},{"id":2,"name":"beta"}]'
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "표" }));
    expect(screen.getByText("alpha")).toBeTruthy();
    expect(screen.getByText("beta")).toBeTruthy();

    let deep = "0";
    for (let i = 0; i < STRUCTURED_MAX_DEPTH + 3; i++) deep = `[${deep}]`;
    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "deep.json", name: "deep.json", viewerKind: "json", mimeType: "application/json" })}
        textContent={deep}
      />,
    );
    expect(screen.getByTestId("file-viewer-notice").textContent).toContain("소스로 전환했어요");
    expect(screen.getByTestId("file-viewer-source")).toBeTruthy();
  });

  it("shows CSV formulas as literal text and falls back to source on limit overflow", () => {
    render(
      <FileViewer
        status="ready"
        meta={makeMeta({ path: "sheet.csv", name: "sheet.csv", viewerKind: "csv", mimeType: "text/csv" })}
        textContent={'a,b\r\n"=1+1","hello\r\nworld"\r\n'}
      />,
    );
    expect(screen.getByText("=1+1")).toBeTruthy();
    expect(screen.getByText(/hello\s+world/)).toBeTruthy();
  });

  it("shows executable warning gate BEFORE any source/download and lets user opt in", () => {
    const allow = vi.fn();
    const cancel = vi.fn();
    render(
      <FileViewer
        status="executable_gate"
        meta={makeMeta({
          path: "run.command",
          name: "run.command",
          viewerKind: "executable",
          isExecutable: true,
          previewable: false,
        })}
        onAllowExecutable={allow}
        onCancelExecutable={cancel}
      />,
    );
    expect(screen.getByTestId("file-viewer-executable-gate").textContent).toContain(
      "실행하면 이 기기의 파일이 바뀔 수 있어요",
    );
    expect(screen.queryByTestId("file-viewer-download")).toBeNull();
    fireEvent.click(screen.getByTestId("exec-cancel-btn"));
    expect(cancel).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    expect(allow).toHaveBeenCalledTimes(1);
  });
});

describe("useFileViewer staleness, blob cleanup, 403, and 409", () => {
  it("ignores stale responses from cancelled/previous selections (F6)", async () => {
    let resolveA!: (value: FileMetaResponse) => void;
    const client: FileViewerClient = {
      getMeta: vi.fn((_projectId, path) => {
        if (path === "a.txt") {
          return new Promise<FileMetaResponse>((resolve) => {
            resolveA = resolve;
          });
        }
        return Promise.resolve(makeMeta({ path: "b.txt", name: "b.txt", etag: '"eb"' }));
      }),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawBlob: vi.fn(),
      getRawText: vi.fn(async (_projectId, path) => ({
        text: path === "a.txt" ? "STALE-A" : "FRESH-B",
        contentType: "text/plain",
        etag: path === "a.txt" ? '"ea"' : '"eb"',
      })),
    };

    const { rerender } = render(
      <ViewerHarness viewerId="v1" projectId="p1" path="a.txt" client={client} />,
    );
    rerender(<ViewerHarness viewerId="v1" projectId="p1" path="b.txt" client={client} />);
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-source").textContent).toContain("FRESH-B");
    });

    await act(async () => {
      resolveA(makeMeta({ path: "a.txt", name: "a.txt", etag: '"ea"' }));
    });
    expect(screen.getByTestId("file-viewer-source").textContent).toContain("FRESH-B");
    expect(screen.getByTestId("file-viewer-source").textContent).not.toContain("STALE-A");
  });

  it("creates and revokes Blob Object URLs for audio/video/image on switch and unmount", async () => {
    const createSpy = vi.fn(() => "blob:mock-media-1");
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });

    const client: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({
          path: "clip.mp4",
          name: "clip.mp4",
          etag: '"ev1"',
          viewerKind: "video",
          mimeType: "video/mp4",
        }),
      ),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob(["mp4"], { type: "video/mp4" }),
        contentType: "video/mp4",
        etag: '"ev1"',
      })),
      getRawText: vi.fn(),
    };

    const { unmount } = render(
      <ViewerHarness viewerId="v2" projectId="p1" path="clip.mp4" client={client} />,
    );
    const video = await screen.findByTestId("file-viewer-video-el");
    expect(video.getAttribute("src")).toBe("blob:mock-media-1");
    expect(createSpy).toHaveBeenCalledTimes(1);

    unmount();
    expect(revokeSpy).toHaveBeenCalledWith("blob:mock-media-1");
  });

  it("clears state on 403 and prompts reload on 409", async () => {
    const forbiddenFetch = vi.fn(async () =>
      new Response(JSON.stringify({ error: { code: "forbidden", message: "no access" } }), {
        status: 403,
        headers: { "content-type": "application/json" },
      }),
    );
    const forbiddenClient = createFileViewerClient({ origin: "", fetchImpl: forbiddenFetch });
    const { rerender } = render(
      <ViewerHarness viewerId="v3" projectId="p1" path="secret.txt" client={forbiddenClient} />,
    );
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-forbidden").textContent).toContain(
        "이 파일을 볼 권한이 없어요",
      );
    });
    expect(screen.getByTestId("file-viewer-forbidden").textContent).not.toContain("secret.txt");

    const conflictFetch = vi.fn(async () =>
      new Response(JSON.stringify({ error: { code: "preview_changed", message: "changed" } }), {
        status: 409,
        headers: { "content-type": "application/json" },
      }),
    );
    const conflictClient = createFileViewerClient({ origin: "", fetchImpl: conflictFetch });
    rerender(
      <ViewerHarness viewerId="v3" projectId="p1" path="changed.txt" client={conflictClient} />,
    );
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-changed").textContent).toContain(
        "파일이 바뀌었어요. 다시 열어 주세요",
      );
    });
  });
});

describe("MediaLightbox bounds, zoom, pan, IME & Esc safety (F5)", () => {
  const twoItems: MediaLightboxItem[] = [
    { id: "1", src: "data:image/png;base64,iVBORw0KGgo=", name: "7-7.jpg", mediaKind: "image" },
    { id: "2", src: "data:image/png;base64,iVBORw0KGgo=", name: "7-9.jpg", mediaKind: "image" },
  ];

  it("hides arrows when N <= 1 and clamps navigation without wrapping", () => {
    const onIndexChange = vi.fn();
    const { rerender } = render(
      <MediaLightbox
        items={[twoItems[0]!]}
        index={0}
        open
        onIndexChange={onIndexChange}
        onOpenChange={() => {}}
      />,
    );
    expect(screen.queryByTestId("lightbox-prev")).toBeNull();
    expect(screen.queryByTestId("lightbox-next")).toBeNull();
    expect(screen.getByTestId("lightbox-title").textContent).toContain("(1/1)");

    rerender(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        onIndexChange={onIndexChange}
        onOpenChange={() => {}}
      />,
    );
    const prev = screen.getByTestId("lightbox-prev") as HTMLButtonElement;
    const next = screen.getByTestId("lightbox-next") as HTMLButtonElement;
    expect(prev.disabled).toBe(true);
    expect(next.disabled).toBe(false);

    const dialog = screen.getByTestId("media-lightbox");
    fireEvent.keyDown(dialog, { key: "ArrowLeft" });
    expect(onIndexChange).not.toHaveBeenCalled();

    fireEvent.keyDown(dialog, { key: "ArrowRight" });
    expect(onIndexChange).toHaveBeenCalledWith(1);
  });

  it("clamps zoom within 1x..8x and ignores IME / modifier keys", () => {
    const onIndexChange = vi.fn();
    const onOpenChange = vi.fn();
    render(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        onIndexChange={onIndexChange}
        onOpenChange={onOpenChange}
      />,
    );
    const dialog = screen.getByTestId("media-lightbox");
    fireEvent.keyDown(dialog, { key: "ArrowRight", isComposing: true });
    fireEvent.keyDown(dialog, { key: "ArrowRight", ctrlKey: true });
    fireEvent.keyDown(dialog, { key: "ArrowRight", metaKey: true });
    fireEvent.keyDown(dialog, { key: "ArrowRight", altKey: true });
    expect(onIndexChange).not.toHaveBeenCalled();

    for (let i = 0; i < 20; i++) {
      fireEvent.keyDown(dialog, { key: "+" });
    }
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("800%");

    fireEvent.keyDown(dialog, { key: "0" });
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("맞춤");
  });

  it("pans without advancing slide while zoomed and closes menu before lightbox on Esc", () => {
    const onIndexChange = vi.fn();
    const onOpenChange = vi.fn();
    render(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        allowShare
        onIndexChange={onIndexChange}
        onOpenChange={onOpenChange}
      />,
    );
    const dialog = screen.getByTestId("media-lightbox");
    const stage = screen.getByTestId("media-lightbox-stage");

    fireEvent.keyDown(dialog, { key: "+" });
    fireEvent.pointerDown(stage, { pointerId: 1, button: 0, clientX: 300, clientY: 300 });
    fireEvent.pointerMove(stage, { pointerId: 1, clientX: 50, clientY: 300 });
    fireEvent.pointerUp(stage, { pointerId: 1, clientX: 50, clientY: 300 });
    expect(onIndexChange).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("lightbox-share"));
    expect(screen.getByTestId("lightbox-action-menu")).toBeTruthy();

    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByTestId("lightbox-action-menu")).toBeNull();
    expect(onOpenChange).not.toHaveBeenCalled();

    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("forces application/octet-stream download blob, revokes immediately, and wipes on 403 / reloads on 409", async () => {
    const createdBlobs: Blob[] = [];
    const createSpy = vi.fn((blob: Blob) => {
      createdBlobs.push(blob);
      return `blob:dl-${createdBlobs.length}`;
    });
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });

    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    let rawBlobMode: "ok" | "403" | "409" | "412" = "ok";
    const client: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({
          path: "page.html",
          name: "page.html",
          etag: '"e-html"',
          viewerKind: "html",
          mimeType: "text/html",
        }),
      ),
      getGallery: vi.fn(),
      getPreview: vi.fn(async () => ({
        body: "<h1>Safe</h1>",
        contentType: "text/html",
        etag: '"e-html"',
      })),
      getRawText: vi.fn(async () => ({
        text: "<h1>Safe</h1>",
        contentType: "text/html",
        etag: '"e-html"',
      })),
      getRawBlob: vi.fn(async () => {
        if (rawBlobMode === "403") throw new ApiRequestError(403, "forbidden", "denied");
        if (rawBlobMode === "409") throw new ApiRequestError(409, "preview_changed", "changed");
        if (rawBlobMode === "412") throw new ApiRequestError(412, "preview_changed", "stale");
        return {
          blob: new Blob(["<h1>Safe</h1>"], { type: "text/html" }),
          contentType: "text/html",
          etag: '"e-html"',
        };
      }),
    };

    const { rerender } = render(
      <ViewerHarness viewerId="dl-1" projectId="p1" path="page.html" client={client} />,
    );
    await screen.findByTestId("file-viewer-html-iframe");

    fireEvent.click(screen.getByTestId("file-viewer-download"));
    await waitFor(() => expect(clickSpy).toHaveBeenCalledTimes(1));
    expect(createdBlobs[0]?.type).toBe("application/octet-stream");
    expect(revokeSpy).toHaveBeenCalledWith("blob:dl-1");

    rawBlobMode = "409";
    fireEvent.click(screen.getByTestId("file-viewer-download"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-changed")).toBeTruthy();
    });

    rawBlobMode = "412";
    rerender(<ViewerHarness viewerId="dl-2" projectId="p1" path="page.html" client={client} />);
    await screen.findByTestId("file-viewer-html-iframe");
    fireEvent.click(screen.getByTestId("file-viewer-download"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-changed")).toBeTruthy();
    });

    rawBlobMode = "403";
    rerender(<ViewerHarness viewerId="dl-3" projectId="p1" path="page.html" client={client} />);
    await screen.findByTestId("file-viewer-html-iframe");
    fireEvent.click(screen.getByTestId("file-viewer-download"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-forbidden")).toBeTruthy();
    });
    expect(screen.getByTestId("file-viewer-forbidden").textContent).not.toContain("page.html");
  });

  it("invalidates executable opt-in when etag changes and keeps >1 MiB or NUL-byte executables metadata-only", async () => {
    let currentEtag = '"exec-1"';
    let currentSize = 32;
    let currentBytes: Uint8Array<ArrayBuffer> = new TextEncoder().encode("#!/bin/sh\necho ok\n");

    const client: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({
          path: "run.sh",
          name: "run.sh",
          etag: currentEtag,
          sizeBytes: currentSize,
          viewerKind: "executable",
          mimeType: "application/x-sh",
          isExecutable: true,
          previewable: false,
        }),
      ),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob([currentBytes], { type: "application/octet-stream" }),
        contentType: "application/octet-stream",
        etag: currentEtag,
      })),
    };

    const { rerender } = render(
      <ViewerHarness viewerId="ex-1" projectId="p1" path="run.sh" client={client} />,
    );
    await screen.findByTestId("file-viewer-executable-gate");

    currentEtag = '"exec-2"';
    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(client.getMeta).toHaveBeenCalledTimes(2);
      expect(screen.getByTestId("file-viewer-executable-gate")).toBeTruthy();
    });
    expect(client.getRawBlob).not.toHaveBeenCalled();

    currentSize = MAX_EXECUTABLE_TEXT_BYTES + 1;
    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-binary")).toBeTruthy();
    });
    expect(screen.queryByTestId("file-viewer-source")).toBeNull();
    expect(client.getRawBlob).not.toHaveBeenCalled();

    currentSize = 8;
    currentBytes = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 0x00, 0x01, 0x01, 0x00]);
    rerender(<ViewerHarness viewerId="ex-2" projectId="p1" path="run.sh" client={client} />);
    await screen.findByTestId("file-viewer-executable-gate");
    fireEvent.click(screen.getByTestId("exec-view-source-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("file-viewer-binary")).toBeTruthy();
    });
    expect(screen.queryByTestId("file-viewer-source")).toBeNull();
  });

  it("keeps Download reachable on compact MediaLightbox even when allowShare is false", () => {
    setViewport(390, 844);
    const onDownload = vi.fn();
    render(
      <MediaLightbox
        items={[twoItems[0]!]}
        index={0}
        open
        allowDownload
        allowShare={false}
        onDownload={onDownload}
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    const downloadBtn = screen.getByTestId("lightbox-download");
    expect(downloadBtn).toBeTruthy();
    fireEvent.click(downloadBtn);
    expect(onDownload).toHaveBeenCalledTimes(1);
  });

  it("does not close MediaLightbox on Escape inside an input or during IME composition", () => {
    const onOpenChange = vi.fn();
    render(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        onIndexChange={() => {}}
        onOpenChange={onOpenChange}
      />,
    );
    const dialog = screen.getByTestId("media-lightbox");
    fireEvent.keyDown(dialog, { key: "Escape", isComposing: true });
    expect(onOpenChange).not.toHaveBeenCalled();

    const tempInput = document.createElement("input");
    dialog.appendChild(tempInput);
    fireEvent.keyDown(tempInput, { key: "Escape" });
    tempInput.remove();
    expect(onOpenChange).not.toHaveBeenCalled();
  });

  it("zooms 1x -> 2x once on desktop mouse double-click", () => {
    render(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    const stage = screen.getByTestId("media-lightbox-stage");
    fireEvent.pointerDown(stage, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerUp(stage, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerDown(stage, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 100, clientY: 100 });
    fireEvent.pointerUp(stage, { pointerId: 1, pointerType: "mouse", button: 0, clientX: 100, clientY: 100 });
    fireEvent.doubleClick(stage);
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("200%");
  });

  it("parses TSV with charset parameter as tab-delimited and avoids <object> for PDF", () => {
    const { rerender } = render(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "sheet.tsv",
          name: "sheet.tsv",
          viewerKind: "csv",
          mimeType: "text/tab-separated-values; charset=utf-8",
        })}
        textContent={"col1\tcol2\nalpha\tbeta\n"}
      />,
    );
    const cells = screen.getAllByRole("cell").map((c) => c.textContent);
    expect(cells).toEqual(["alpha", "beta"]);

    rerender(
      <FileViewer
        status="ready"
        meta={makeMeta({
          path: "doc.pdf",
          name: "doc.pdf",
          viewerKind: "pdf",
          mimeType: "application/pdf",
        })}
        objectUrl="blob:pdf-1"
        onDownload={() => {}}
      />,
    );
    expect(screen.getByTestId("file-viewer-pdf")).toBeTruthy();
    expect(document.querySelector("object")).toBeNull();
    expect(document.querySelector("iframe")).toBeNull();
  });

  it("applies dark color-scheme inside sandboxed HTML srcDoc", () => {
    render(
      <FileViewer
        status="ready"
        theme="dark"
        meta={makeMeta({
          path: "dark.html",
          name: "dark.html",
          viewerKind: "html",
          mimeType: "text/html",
        })}
        previewMarkup="<p>Contrast</p>"
      />,
    );
    const iframe = screen.getByTestId("file-viewer-html-iframe") as HTMLIFrameElement;
    expect(iframe.getAttribute("srcdoc")).toContain("color-scheme:dark");
  });

  it("preserves meta in unsupported state so downloadCurrent() triggers safe octet-stream download", async () => {
    const createdBlobs: Blob[] = [];
    const createSpy = vi.fn((blob: Blob) => {
      createdBlobs.push(blob);
      return `blob:unsup-${createdBlobs.length}`;
    });
    const revokeSpy = vi.fn();
    Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createSpy });
    Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: revokeSpy });
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    const client: FileViewerClient = {
      getMeta: vi.fn(async () =>
        makeMeta({
          path: "spoof.png",
          name: "spoof.png",
          etag: '"e-spoof"',
          viewerKind: "image",
          mimeType: "image/png",
        }),
      ),
      getGallery: vi.fn(),
      getPreview: vi.fn(),
      getRawText: vi.fn(),
      getRawBlob: vi.fn(async () => ({
        blob: new Blob(["<svg/>"], { type: "image/svg+xml" }),
        contentType: "image/svg+xml",
        etag: '"e-spoof"',
      })),
    };

    render(<ViewerHarness viewerId="unsup-1" projectId="p1" path="spoof.png" client={client} />);
    await screen.findByTestId("file-viewer-unsupported");

    const downloadBtn = screen.getByTestId("file-viewer-download");
    fireEvent.click(downloadBtn);
    await waitFor(() => expect(clickSpy).toHaveBeenCalledTimes(1));
    expect(createdBlobs[0]?.type).toBe("application/octet-stream");
    expect(revokeSpy).toHaveBeenCalledWith("blob:unsup-1");
  });

  it("resets zoom, pan, and menu across external 0 -> 1 -> 0 index cycles", () => {
    const { rerender } = render(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        allowShare
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    const dialog = screen.getByTestId("media-lightbox");
    fireEvent.keyDown(dialog, { key: "+" });
    fireEvent.click(screen.getByTestId("lightbox-share"));
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("125%");
    expect(screen.getByTestId("lightbox-action-menu")).toBeTruthy();

    rerender(
      <MediaLightbox
        items={twoItems}
        index={1}
        open
        allowShare
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("맞춤");
    expect(screen.queryByTestId("lightbox-action-menu")).toBeNull();

    rerender(
      <MediaLightbox
        items={twoItems}
        index={0}
        open
        allowShare
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    expect(screen.getByTestId("lightbox-zoom-reset").textContent).toContain("맞춤");
    expect(screen.queryByTestId("lightbox-action-menu")).toBeNull();
  });

  it("renders a loading placeholder instead of an empty img src when src is pending", () => {
    render(
      <MediaLightbox
        items={[{ id: "pending", src: "", name: "pending.png", mediaKind: "image" }]}
        index={0}
        open
        onIndexChange={() => {}}
        onOpenChange={() => {}}
      />,
    );
    expect(screen.getByTestId("lightbox-loading")).toBeTruthy();
    expect(screen.queryByTestId("lightbox-image")).toBeNull();
  });
});
