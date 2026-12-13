import {
  type BotLibraryEntry,
  type CompiledPageBundle,
  PAGE_COMPILER_VERSION,
  type PackInstallPreview,
} from "@codeden/contracts/bots";
import { fireEvent, render, screen } from "@testing-library/react";
import { StrictMode } from "react";
import { describe, expect, it, vi } from "vitest";
import { BotLibraryPanel } from "@/components/bots/p45-pages/BotLibraryPanel";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { BotPagesViewer, decodeDataUriToBlob } from "@/components/bots/p45-pages/BotPagesViewer";
import { readPagePreview } from "@/components/bots/p45-pages/page-preview";

const HEX = "a".repeat(64);

it("rejects expired, revoked, mismatched and incomplete previews before rendering", () => {
  const bundle = makeSampleBundle();
  const page = {
    ...bundle,
    currentVersion: bundle.version,
    ownerId: "local-human",
    approvedVersion: null,
    visibility: "private",
    allowedReaders: [],
    shareApprovalId: null,
    shareApprovalDigest: null,
    bundlePath: `pages/${bundle.pageId}`,
    expiresAt: null,
    revokedAt: null,
    createdAt: 1,
    updatedAt: 1,
  };
  const preview = (overrides: object, patch: object = {}) =>
    readPagePreview(
      { page: { ...page, ...overrides }, bundle: { ...bundle, ...patch } },
      bundle.botId,
      bundle.pageId,
      123000,
      { monotonic: 50, wall: 700000 },
    );
  expect(preview({ expiresAt: 133000 })?.displayDeadline?.lifetime).toBe(9001);
  expect(preview({})?.dataSnapshot.columns.map((x) => x.key)).toEqual(["date", "item", "amount"]);
  expect(preview({}, { dataSnapshot: {} })?.dataSnapshot.columns).toEqual([]);
  for (const override of [
    { expiresAt: 1 },
    { expiresAt: 123500 },
    { revokedAt: 10 },
    { botId: "other" },
    { currentVersion: 2 },
    { compiledSha256: "b".repeat(64) },
  ]) {
    expect(preview(override)).toBeNull();
  }
  for (const patch of [
    { sandboxAttr: "allow-scripts" },
    { dataSnapshot: { columns: null } },
    { pageId: "another" },
    { dataSnapshot: null },
  ]) {
    expect(preview({}, patch)).toBeNull();
  }
});

it("renders stored v1 page_blocks_v1 and html_subset inertly with empty-state distinction", () => {
  const basePage = {
    pageId: "page-v1",
    botId: "bot-cafe",
    ownerId: "local-human",
    title: "Stored View",
    currentVersion: 1,
    approvedVersion: null,
    visibility: "private",
    allowedReaders: [],
    shareApprovalId: null,
    shareApprovalDigest: null,
    bundlePath: "pages/page-v1",
    compiledSha256: HEX,
    sourceSha256: HEX,
    dataSnapshotSha256: HEX,
    assetsSha256: HEX,
    styleSha256: "abc",
    compilerVersion: "v1",
    expiresAt: null,
    revokedAt: null,
    createdAt: 1,
    updatedAt: 1,
  };
  const htmlPreview = readPagePreview(
    {
      page: { ...basePage, sourceKind: "html_subset" },
      bundle: {
        pageId: "page-v1",
        title: "Stored View",
        sourceKind: "html_subset",
        cspHeader: "default-src 'none'; sandbox",
        blocks: [],
        content:
          "<section><p>Safe text</p><a><script>hidden()</script></a><img src='/bad'></section>",
      },
    },
    "bot-cafe",
    "page-v1",
    123000,
    { monotonic: 1, wall: 1 },
  );
  expect(htmlPreview).not.toBeNull();
  if (!htmlPreview) throw new Error("expected html preview");
  const first = render(<BotPagesViewer bundle={htmlPreview} />);
  const stored = screen.getByTestId("stored-page-content");
  expect(stored.textContent).toContain("Safe text");
  expect(stored.textContent).not.toContain("hidden()");
  expect(stored.querySelectorAll("script,a,img,iframe").length).toBe(0);
  first.unmount();

  const hiddenOnlyPreview = readPagePreview(
    {
      page: { ...basePage, sourceKind: "html_subset" },
      bundle: {
        pageId: "page-v1",
        title: "Stored View",
        sourceKind: "html_subset",
        cspHeader: "default-src 'none'; sandbox",
        blocks: [],
        content: "<section> </section><a><script>hidden()</script></a>",
      },
    },
    "bot-cafe",
    "page-v1",
    123000,
    { monotonic: 1, wall: 1 },
  );
  expect(hiddenOnlyPreview).not.toBeNull();
  if (!hiddenOnlyPreview) throw new Error("expected hidden-only preview");
  const second = render(<BotPagesViewer bundle={hiddenOnlyPreview} />);
  expect(screen.getByTestId("stored-page-content").textContent).toContain(
    "아직 표시할 내용이 없습니다.",
  );
  second.unmount();

  const blocksWithInvalidHtml = readPagePreview(
    {
      page: { ...basePage, sourceKind: "html_subset" },
      bundle: {
        pageId: "page-v1",
        title: "Stored View",
        sourceKind: "html_subset",
        cspHeader: "default-src 'none'; sandbox",
        blocks: [{ kind: "Callout", tone: "info", title: "Bad", body: "Should reject" }],
        content: "<p>hello</p>",
      },
    },
    "bot-cafe",
    "page-v1",
    123000,
    { monotonic: 1, wall: 1 },
  );
  expect(blocksWithInvalidHtml).toBeNull();

  const optionalFieldsPreview = readPagePreview(
    {
      page: { ...basePage, sourceKind: "page_blocks_v1" },
      bundle: {
        pageId: "page-v1",
        title: "Stored View",
        sourceKind: "page_blocks_v1",
        cspHeader: "default-src 'none'; sandbox",
        blocks: [
          { kind: "KpiGrid", items: [{ id: "k1", label: "Orders", value: 7 }] },
          { kind: "SlideDeck", slides: [{ id: "s1", heading: "Summary", body: "On track" }] },
          {
            kind: "DataTable",
            columns: [{ key: "count", label: "Total", dataType: "number" }],
          },
        ],
        content: null,
      },
    },
    "bot-cafe",
    "page-v1",
    123000,
    { monotonic: 1, wall: 1 },
  );
  expect(optionalFieldsPreview).not.toBeNull();
  if (!optionalFieldsPreview) throw new Error("expected optional-fields preview");
  const third = render(<BotPagesViewer bundle={optionalFieldsPreview} />);
  const thirdContent = screen.getByTestId("stored-page-content");
  expect(thirdContent.querySelectorAll("h3,small").length).toBe(0);
  expect(thirdContent.textContent).toContain("Orders: 7");
  expect(thirdContent.textContent).toContain("Summary");
  expect(thirdContent.textContent).toContain("Total");
  third.unmount();
});

function makeSampleBundle(overrides?: Partial<CompiledPageBundle>): CompiledPageBundle {
  return {
    pageId: "page-pos-1",
    botId: "bot-cafe",
    version: 1,
    compilerVersion: PAGE_COMPILER_VERSION,
    sourceKind: "page_blocks_v1",
    title: "Cafe POS Daily",
    html: "<!DOCTYPE html><html><body><p>Sandboxed</p></body></html>",
    css: "body{margin:0}",
    cspHeader:
      "default-src 'none'; img-src data: blob:; style-src 'sha256-abc'; font-src 'none'; connect-src 'none'; frame-ancestors 'none'; form-action 'none'",
    sandboxAttr: "",
    sourceSha256: HEX,
    dataSnapshotSha256: HEX,
    compiledSha256: HEX,
    assetsSha256: HEX,
    styleSha256: "abc",
    inertLinks: [],
    dataSnapshot: {
      dateColumn: "date",
      columns: [
        { key: "date", label: "Date", dataType: "date", filterable: true, sortable: true },
        { key: "item", label: "Item", dataType: "string", filterable: true, sortable: true },
        { key: "amount", label: "Amount", dataType: "number", filterable: true, sortable: true },
      ],
      rows: [
        { date: "2026-11-20", item: "Espresso", amount: 150 },
        { date: "2026-11-21", item: "Latte", amount: 200 },
        { date: "2026-11-22", item: "Matcha", amount: 300 },
      ],
      declaredKpis: [
        {
          id: "rev-ok",
          label: "Total Revenue",
          column: "amount",
          op: "sum",
          expectedValue: 650,
          tolerance: 0.01,
        },
        {
          id: "rev-bad",
          label: "Tampered Revenue",
          column: "amount",
          op: "sum",
          expectedValue: 999,
          tolerance: 0.01,
        },
      ],
    },
    assets: Array.from({ length: 8 }, (_, idx) => ({
      assetId: `slide-${idx + 1}`,
      mimeType: "image/png" as const,
      sha256: HEX,
      byteLength: 1024,
      dataUri: "data:image/png;base64,iVBORw0KGgo=",
    })),
    ...overrides,
  };
}

describe("P4.5-3B Web UI Components (E2-clean)", () => {
  it('renders sandbox="" iframe under StrictMode, decodes asset bytes, updates active carousel preview, and revokes all blobs on unmount', () => {
    const created: string[] = [];
    const createdBlobs: Blob[] = [];
    const revoked: string[] = [];
    const blobApi = {
      createObjectURL: (blob: Blob) => {
        const u = `blob:test/${created.length + 1}`;
        created.push(u);
        createdBlobs.push(blob);
        return u;
      },
      revokeObjectURL: (u: string) => {
        revoked.push(u);
      },
    };

    const decoded = decodeDataUriToBlob("data:image/png;base64,iVBORw0KGgo=", "image/png");
    expect(decoded).not.toBeNull();
    expect(decoded?.size).toBe(8);

    const { unmount } = render(
      <StrictMode>
        <BotPagesViewer bundle={makeSampleBundle()} blobApi={blobApi} />
      </StrictMode>,
    );

    const iframe = screen.getByTestId("sandboxed-page-iframe");
    expect(iframe.getAttribute("sandbox")).toBe("");
    expect(screen.getByTestId("kpi-check-rev-ok").textContent).toContain("KPI_VERIFIED");
    expect(screen.getByTestId("kpi-check-rev-bad").textContent).toContain("KPI_MISMATCH");

    expect(screen.getByTestId("projected-row-count").textContent).toBe("Showing 3 of 3");
    fireEvent.change(screen.getByLabelText("Filter rows"), { target: { value: "Latte" } });
    expect(screen.getByTestId("projected-row-count").textContent).toBe("Showing 1 of 1");

    const carouselEl = screen.getByTestId("carousel-window-items");
    expect(carouselEl.querySelectorAll("span").length).toBe(5);
    expect(carouselEl.getAttribute("data-active-asset")).toBe("slide-1");
    const firstUrl = carouselEl.getAttribute("data-preview-url");
    expect(firstUrl).toBeTruthy();
    expect(createdBlobs[0]?.size).toBe(8);

    fireEvent.click(screen.getByRole("button", { name: "Next Slide" }));
    expect(carouselEl.getAttribute("data-active-asset")).toBe("slide-2");
    const secondUrl = carouselEl.getAttribute("data-preview-url");
    expect(secondUrl).toBeTruthy();
    expect(secondUrl).not.toBe(firstUrl);

    unmount();
    expect(revoked.length).toBe(created.length);
    expect(new Set(revoked)).toEqual(new Set(created));
  });

  it("caps BotLibraryPanel rendered rows to 50 based on filtered results and filters by Pages/Files/Apps and integrity", () => {
    const entries: BotLibraryEntry[] = Array.from({ length: 65 }, (_, i) => ({
      id: `item-${i}`,
      botId: "bot-cafe",
      category: i % 3 === 0 ? "pages" : i % 3 === 1 ? "files" : "apps",
      subtype: i % 3 === 0 ? "bot_page" : i % 3 === 1 ? "deliverable" : "workflow",
      title: `Artifact ${i}`,
      integrity: i === 0 ? "TAMPERED" : i % 2 === 0 ? "SEALED" : "DRAFT",
      expectedSha256: HEX,
      observedSha256: i === 0 ? "b".repeat(64) : HEX,
      updatedAt: 1000 + i,
      tamperReason: i === 0 ? "compiled_html_hash_mismatch" : undefined,
    }));

    const onSelect = vi.fn();
    render(<BotLibraryPanel entries={entries} onSelectEntry={onSelect} />);
    expect(screen.getByTestId("bot-library-list").querySelectorAll("li").length).toBe(50);
    expect(screen.getByTestId("library-row-cap-notice")).toBeTruthy();

    fireEvent.change(screen.getByLabelText("Integrity filter"), { target: { value: "TAMPERED" } });
    expect(screen.getByTestId("bot-library-list").querySelectorAll("li").length).toBe(1);
    expect(screen.queryByTestId("library-row-cap-notice")).toBeNull();
    fireEvent.click(screen.getByText("Artifact 0"));
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("blocks BotPackInstallerModal when blockers exist, resets confirmation on preview change, and renders duplicate warnings safely", () => {
    const preview: PackInstallPreview = {
      intentId: "intent-42",
      packName: "Content Studio Pack",
      sourceFormat: "botmrr_markdown",
      bundleSha256: HEX,
      previewSha256: "b".repeat(64),
      targetAutonomyLevel: 0,
      routinesPaused: true,
      scriptsInert: true,
      enabledCapabilities: [],
      skillsCount: 5,
      blockers: [],
      lossReport: {
        droppedFields: ["rooms"],
        droppedMultiAgentTopology: true,
        warnings: [
          "Multi-agent rooms dropped for single-bot preview",
          "Multi-agent rooms dropped for single-bot preview",
        ],
      },
    };
    const onConfirm = vi.fn();
    const onCancel = vi.fn();
    const { rerender } = render(
      <BotPackInstallerModal preview={preview} onConfirmInstall={onConfirm} onCancel={onCancel} />,
    );

    const confirmBtn = screen.getByRole("button", {
      name: "안전 모드로 추가",
    }) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);
    expect(screen.getByTestId("loss-report-topology")).toBeTruthy();
    expect(screen.getByTestId("loss-report-warnings").querySelectorAll("li").length).toBe(2);

    fireEvent.click(screen.getByRole("checkbox"));
    expect(confirmBtn.disabled).toBe(false);
    fireEvent.click(confirmBtn);
    expect(onConfirm).toHaveBeenCalledWith("intent-42");

    rerender(
      <BotPackInstallerModal
        preview={{ ...preview, intentId: "intent-43", previewSha256: "c".repeat(64) }}
        onConfirmInstall={onConfirm}
        onCancel={onCancel}
      />,
    );
    expect((screen.getByRole("checkbox") as HTMLInputElement).checked).toBe(false);
    expect(
      (screen.getByRole("button", { name: "안전 모드로 추가" }) as HTMLButtonElement).disabled,
    ).toBe(true);

    rerender(
      <BotPackInstallerModal
        preview={{ ...preview, blockers: ["stdio_mcp_forbidden"] }}
        onConfirmInstall={onConfirm}
        onCancel={onCancel}
      />,
    );
    expect(
      (screen.getByRole("button", { name: "안전 모드로 추가" }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(screen.getByTestId("install-blockers").textContent).toContain("stdio_mcp_forbidden");
  });
});
