import { PAGE_COMPILER_VERSION } from "@codeden/contracts/bots";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BotPagesViewer } from "@/components/bots/p45-pages/BotPagesViewer";
import { HtmlResultCard } from "@/components/bots/p45-pages/HtmlResultCard";
import { type HtmlResultPreview, readPagePreview } from "@/components/bots/p45-pages/page-preview";
import { StoredPageNotice } from "@/components/bots/p45-pages/StoredPageNotice";

const HEX = "a".repeat(64);

const SAMPLE_PREVIEW: HtmlResultPreview = {
  schema: "afdesk.html-preview/1",
  supported: true,
  strippedCount: 2,
  truncated: false,
  nodes: [
    { kind: "heading", level: 2, text: "대화 검색 속도" },
    {
      kind: "table",
      headers: ["측정값", "개선 전", "개선 후"],
      rows: [
        ["중앙값", "420 ms", "86 ms"],
        ["가장 느린 5%", "810 ms", "154 ms"],
      ],
    },
    { kind: "paragraph", text: "대화 1만 건 · 같은 검색어로 20회 측정" },
  ],
};

const RAW_HTML =
  '<section><h2>대화 검색 속도</h2><table><tr><th>측정값</th><th>개선 전</th><th>개선 후</th></tr></table><script>alert(1)</script><img src="https://evil.example/a.png"></section>';

describe("HtmlResultCard", () => {
  it("renders server-sanitized nodes, toggles raw source, and expands/restores focus", () => {
    const { container } = render(
      <HtmlResultCard title="search.html" rawSource={RAW_HTML} htmlPreview={SAMPLE_PREVIEW} />,
    );

    expect(screen.getByTestId("html-result-preview")).toBeTruthy();
    expect(screen.getByTestId("html-result-table-scroll")).toBeTruthy();
    expect(screen.getByTestId("html-result-stripped-notice").textContent).toContain("2");
    expect(screen.getByText("대화 검색 속도")).toBeTruthy();
    expect(screen.getByText("420 ms")).toBeTruthy();
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("iframe")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("a")).toBeNull();

    fireEvent.click(screen.getByTestId("html-result-mode-raw"));
    expect(screen.getByTestId("html-result-raw").textContent).toBe(RAW_HTML);

    const expandBtn = screen.getByTestId("html-result-expand-btn");
    fireEvent.click(expandBtn);
    expect(screen.getByTestId("html-result-dialog")).toBeTruthy();
    expect(screen.getByTestId("html-result-raw-expanded").textContent).toBe(RAW_HTML);

    fireEvent.click(screen.getByTestId("html-result-expanded-preview"));
    expect(screen.getByTestId("html-result-preview-expanded")).toBeTruthy();

    fireEvent.keyDown(screen.getByTestId("html-result-dialog"), { key: "Escape" });
    expect(screen.queryByTestId("html-result-dialog")).toBeNull();
    expect(document.activeElement).toBe(expandBtn);
  });

  it("fails closed when server htmlPreview is missing or unsupported", () => {
    const { rerender, container } = render(
      <HtmlResultCard title="blocked.html" rawSource={RAW_HTML} htmlPreview={null} />,
    );
    expect(screen.getByTestId("html-result-unsupported")).toBeTruthy();
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();

    rerender(
      <HtmlResultCard
        title="script.html"
        rawSource="<script>alert(1)</script>"
        htmlPreview={{
          schema: "afdesk.html-preview/1",
          supported: false,
          nodes: [],
          strippedCount: 1,
          truncated: false,
          unsupportedReason: "no_renderable_content",
        }}
      />,
    );
    expect(screen.getByTestId("html-result-unsupported")).toBeTruthy();
    expect(container.querySelector("script")).toBeNull();
  });

  it("parses sibling htmlPreview strictly and keeps report.v1 separate", () => {
    const payload = {
      page: {
        pageId: "pg-html",
        botId: "bot-a",
        ownerId: "local-human",
        title: "search.html",
        sourceKind: "html_subset",
        currentVersion: 1,
        approvedVersion: null,
        compilerVersion: "v1",
        visibility: "private",
        allowedReaders: [],
        shareApprovalId: null,
        shareApprovalDigest: null,
        sourceSha256: HEX,
        dataSnapshotSha256: HEX,
        compiledSha256: HEX,
        assetsSha256: HEX,
        styleSha256: "abc",
        bundlePath: "pages/pg-html",
        expiresAt: null,
        revokedAt: null,
        createdAt: 1,
        updatedAt: 1,
      },
      bundle: {
        pageId: "pg-html",
        title: "search.html",
        sourceKind: "html_subset",
        cspHeader: "default-src 'none'; sandbox",
        blocks: [],
        content: RAW_HTML,
      },
      htmlPreview: SAMPLE_PREVIEW,
    };
    const parsed = readPagePreview(payload, "bot-a", "pg-html", 1000, {
      monotonic: 1,
      wall: 1000,
    });
    expect(parsed?.htmlPreview).toEqual(SAMPLE_PREVIEW);

    const unknownSchema = readPagePreview(
      { ...payload, htmlPreview: { ...SAMPLE_PREVIEW, schema: "afdesk.inline-report/1" } },
      "bot-a",
      "pg-html",
      1000,
      { monotonic: 1, wall: 1000 },
    );
    expect(unknownSchema?.htmlPreview).toBeNull();
  });

  it("renders permission-blocked unauthorized/forbidden notices distinctly and truncated notice", () => {
    const onRetry = vi.fn();
    const onClose = vi.fn();
    const { rerender } = render(
      <StoredPageNotice state="forbidden" onClose={onClose} onRetry={onRetry} />,
    );
    expect(screen.getByTestId("stored-page-forbidden")).toBeTruthy();
    expect(screen.getByText("error · 403")).toBeTruthy();

    rerender(<StoredPageNotice state="unauthorized" onClose={onClose} onRetry={onRetry} />);
    expect(screen.getByTestId("stored-page-unauthorized")).toBeTruthy();
    expect(screen.getByText("error · 401")).toBeTruthy();

    rerender(
      <HtmlResultCard
        title="long.html"
        rawSource={RAW_HTML}
        htmlPreview={{ ...SAMPLE_PREVIEW, truncated: true }}
      />,
    );
    expect(screen.getByTestId("html-result-truncated-notice")).toBeTruthy();

    rerender(
      <BotPagesViewer
        bundle={{
          pageId: "pg-v2",
          botId: "bot-a",
          version: 2,
          compilerVersion: PAGE_COMPILER_VERSION,
          sourceKind: "html_subset",
          title: "v2.html",
          html: RAW_HTML,
          css: "",
          cspHeader: "default-src 'none'",
          sandboxAttr: "",
          sourceSha256: HEX,
          dataSnapshotSha256: HEX,
          compiledSha256: HEX,
          assetsSha256: HEX,
          styleSha256: "abc",
          inertLinks: [],
          dataSnapshot: { columns: [], rows: [], declaredKpis: [] },
          assets: [],
          displayDeadline: null,
          htmlPreview: SAMPLE_PREVIEW,
        }}
      />,
    );
    expect(screen.getByTestId("html-result-card")).toBeTruthy();
    expect(screen.queryByTestId("sandboxed-page-iframe")).toBeNull();
  });
});
