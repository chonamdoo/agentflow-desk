import { describe, expect, it } from "vitest";
import {
  BotLibraryEntrySchema,
  buildShareApprovalTuple,
  CompiledPageBundleSchema,
  canonicalizeAllowedReaders,
  P45ActionClassSchema,
  PAGE_COMPILER_VERSION,
  PackInstallPreviewSchema,
  PageBlockSpecV1Schema,
  PageShareApprovalInputSchema,
} from "../src/p45-pages";

const HEX_A = "a".repeat(64);
const HEX_B = "b".repeat(64);
const HEX_C = "c".repeat(64);
const HEX_D = "d".repeat(64);

describe("p45-pages contracts (P4.5-3B)", () => {
  it("validates canonical 12 ActionClass values and rejects invented names", () => {
    const valid = [
      "read_local",
      "read_remote_verified",
      "read_remote",
      "draft_local",
      "write_scoped",
      "write_external",
      "send",
      "financial",
      "destructive",
      "bot_contact",
      "credential_fill",
      "af_delegate",
    ];
    for (const v of valid) {
      expect(P45ActionClassSchema.parse(v)).toBe(v);
    }
    expect(P45ActionClassSchema.safeParse("draft_create").success).toBe(false);
    expect(P45ActionClassSchema.safeParse("other").success).toBe(false);
  });

  it("validates PageBlockSpecV1 blocks and canonical 11-field share approval tuple", () => {
    const spec = PageBlockSpecV1Schema.parse({
      schemaVersion: "page_blocks_v1",
      title: "POS Daily Summary",
      blocks: [
        {
          kind: "KpiGrid",
          items: [
            {
              id: "rev",
              label: "Revenue",
              value: 1250,
              unit: "USD",
              aggregateColumn: "amount",
              aggregateOp: "sum",
            },
          ],
        },
        {
          kind: "DataTable",
          columns: [
            { key: "date", label: "Date", dataType: "date", filterable: true, sortable: true },
            {
              key: "amount",
              label: "Amount",
              dataType: "number",
              filterable: true,
              sortable: true,
            },
          ],
        },
        {
          kind: "SvgChart",
          title: "Daily Trend",
          chartType: "bar",
          points: [
            { label: "Mon", value: 400 },
            { label: "Tue", value: 850 },
          ],
        },
        { kind: "Callout", tone: "info", title: "Note", body: "Pinned snapshot verified." },
        { kind: "TabsCssOnly", tabs: [{ id: "t1", label: "Overview", body: "Summary text" }] },
        {
          kind: "SlideDeck",
          aspectRatio: "16/9",
          slides: [{ id: "s1", heading: "Slide 1", body: "Body 1" }],
        },
      ],
    });
    expect(spec.blocks).toHaveLength(6);

    const approval = PageShareApprovalInputSchema.parse({
      pageId: "page-pos-1",
      version: 2,
      baseVersion: 1,
      sourceSha256: HEX_A,
      dataSnapshotSha256: HEX_B,
      compiledSha256: HEX_C,
      assetsSha256: HEX_D,
      styleSha256: "styleHashBase64",
      compilerVersion: PAGE_COMPILER_VERSION,
      visibility: "people",
      allowedReaders: ["user-z", "user-a", "user-z"],
    });
    expect(canonicalizeAllowedReaders(approval.allowedReaders)).toEqual(["user-a", "user-z"]);
    const tuple = buildShareApprovalTuple(approval);
    expect(tuple).toHaveLength(11);
    expect(tuple[10]).toEqual(["user-a", "user-z"]);
  });

  it("enforces strict L0/paused/inert invariants on PackInstallPreview and strict bundle/library schemas", () => {
    const preview = PackInstallPreviewSchema.parse({
      intentId: "intent-1",
      packName: "Cafe POS Analyst",
      sourceFormat: "agent_plugin_manifest",
      bundleSha256: HEX_A,
      previewSha256: HEX_B,
      targetAutonomyLevel: 0,
      routinesPaused: true,
      scriptsInert: true,
      enabledCapabilities: [],
      skillsCount: 12,
      blockers: [],
      lossReport: {
        droppedFields: [],
        droppedMultiAgentTopology: false,
        warnings: [],
      },
    });
    expect(preview.targetAutonomyLevel).toBe(0);

    expect(
      PackInstallPreviewSchema.safeParse({
        ...preview,
        targetAutonomyLevel: 1,
      }).success,
    ).toBe(false);

    expect(
      CompiledPageBundleSchema.safeParse({
        pageId: "p1",
        botId: "b1",
        version: 1,
        compilerVersion: PAGE_COMPILER_VERSION,
        sourceKind: "html_subset",
        title: "Test",
        html: "<div>ok</div>",
        css: "body{margin:0}",
        cspHeader: "default-src 'none'",
        sandboxAttr: "allow-scripts",
        sourceSha256: HEX_A,
        dataSnapshotSha256: HEX_B,
        compiledSha256: HEX_C,
        assetsSha256: HEX_D,
        styleSha256: "abc",
        inertLinks: [],
        dataSnapshot: { columns: [], rows: [], declaredKpis: [] },
        assets: [],
      }).success,
    ).toBe(false);

    const entry = BotLibraryEntrySchema.parse({
      id: "page-1",
      botId: "bot-1",
      category: "pages",
      subtype: "bot_page",
      title: "POS Page",
      integrity: "SEALED",
      expectedSha256: HEX_A,
      observedSha256: HEX_A,
      visibility: "private",
      version: 1,
      updatedAt: 1700000000000,
    });
    expect(entry.integrity).toBe("SEALED");
  });
});
