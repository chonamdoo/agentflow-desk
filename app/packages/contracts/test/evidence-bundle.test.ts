import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  ALLOWED_EVIDENCE_MIME_TYPES,
  assertEvidenceNeverGrantsCompletion,
  canonicalizeEvidenceBundle,
  EVIDENCE_BUNDLE_SCHEMA_VERSION,
  EvidenceBundle,
  type EvidenceItem,
  fingerprintEvidenceBundle,
  isSafeRelativeEvidencePath,
  MAX_EVIDENCE_BYTES_PER_ITEM,
  MAX_EVIDENCE_ITEMS,
  MAX_EVIDENCE_LABELS,
  MAX_EVIDENCE_TOTAL_BYTES,
  serializeCanonicalEvidenceBundle,
} from "../src/evidence-bundle";

const DIGEST_A = "a".repeat(64);
const DIGEST_B = "b".repeat(64);
const DIGEST_C = "c".repeat(64);
const DIGEST_D = "d".repeat(64);
const DIGEST_E = "e".repeat(64);

function makeAllModalitiesItems(): EvidenceItem[] {
  return [
    {
      id: "gate-unit",
      source: "af_verify_gate",
      kind: "gate_log",
      relativePath: "verify/unit-tests.log",
      mimeType: "text/plain",
      sha256: DIGEST_A,
      sizeBytes: 2048,
      capturedAt: "2026-11-24T10:00:00Z",
      caption: "af verify observed unit gate log",
      metadata: { gateName: "unit", gateStatus: "passed", exitCode: 0, durationMs: 1200 },
    },
    {
      id: "pw-video",
      source: "playwright_web",
      kind: "web_video",
      relativePath: "web/desktop-checkout.webm",
      mimeType: "video/webm",
      sha256: DIGEST_B,
      sizeBytes: 1_500_000,
      capturedAt: "2026-11-24T10:01:00Z",
      metadata: { viewport: "1440x900", durationMs: 4200 },
    },
    {
      id: "mobile-shot",
      source: "mobile_mcp_maestro",
      kind: "mobile_screenshot",
      relativePath: "mobile/ios-home.png",
      mimeType: "image/png",
      sha256: DIGEST_C,
      sizeBytes: 340_000,
      capturedAt: "2026-11-24T10:02:00Z",
      metadata: { device: "iPhone-16-Pro" },
    },
    {
      id: "cli-transcript",
      source: "tmux_cli_e2e",
      kind: "cli_transcript",
      relativePath: "cli/session-01.txt",
      mimeType: "text/plain",
      sha256: DIGEST_D,
      sizeBytes: 8192,
      capturedAt: "2026-11-24T10:03:00Z",
      metadata: { exitCode: 0, durationMs: 850 },
    },
    {
      id: "studio-frame-20",
      source: "studio_contact_sheet",
      kind: "contact_sheet_frame",
      relativePath: "studio/frame-0020.webp",
      mimeType: "image/webp",
      sha256: DIGEST_E,
      sizeBytes: 120_000,
      capturedAt: "2026-11-24T10:04:00Z",
      caption: "34.301s seg 20 contact-sheet frame",
      metadata: { timestampMs: 34_301, frameIndex: 20 },
    },
  ];
}

function makeBundle(patch: Partial<EvidenceBundle> = {}): EvidenceBundle {
  return {
    schemaVersion: EVIDENCE_BUNDLE_SCHEMA_VERSION,
    bundleId: "bundle-run-42",
    runId: "run-42",
    createdAt: "2026-11-24T10:05:00Z",
    completionAuthority: "run.done",
    grantsCompletion: false,
    labels: ["qa", "release-check"],
    items: makeAllModalitiesItems(),
    ...patch,
  };
}

describe("Unified Multimodal EvidenceBundle contract (P2-B5)", () => {
  it("parses all five multimodal evidence sources, normalizes timestamps and tie-breaker ordering, and matches node:crypto SHA-256", () => {
    const bundleA = makeBundle({
      createdAt: "2026-11-24T10:05:00Z",
      labels: ["release-check", "qa"],
      items: makeAllModalitiesItems().reverse(),
    });
    const bundleB = makeBundle({
      createdAt: "2026-11-24T10:05:00.000Z",
      labels: ["qa", "release-check"],
      items: makeAllModalitiesItems().map((item) => ({
        ...item,
        capturedAt: item.capturedAt.replace("Z", ".000Z"),
      })),
    });

    expect(EvidenceBundle.parse(bundleA).items).toHaveLength(5);
    expect(ALLOWED_EVIDENCE_MIME_TYPES).toEqual([
      "image/png",
      "image/jpeg",
      "image/webp",
      "video/mp4",
      "video/webm",
      "text/plain",
      "application/json",
    ]);

    const canonA = canonicalizeEvidenceBundle(bundleA);
    const canonB = canonicalizeEvidenceBundle(bundleB);
    expect(canonA).toEqual(canonB);
    expect(canonA.labels).toEqual(["qa", "release-check"]);

    const serializedA = serializeCanonicalEvidenceBundle(bundleA);
    const serializedB = serializeCanonicalEvidenceBundle(bundleB);
    expect(serializedA).toBe(serializedB);

    const fpA = fingerprintEvidenceBundle(bundleA);
    const fpB = fingerprintEvidenceBundle(bundleB);
    expect(fpA).toBe(fpB);

    const nodeSha256 = createHash("sha256").update(serializedA, "utf8").digest("hex");
    expect(fpA).toBe(nodeSha256);

    const baseItem = makeAllModalitiesItems()[0];
    if (!baseItem) throw new Error("expected base item");
    const sameSourceCanon = canonicalizeEvidenceBundle(
      makeBundle({
        items: [
          { ...baseItem, id: "gate-b", relativePath: "verify/z.log" },
          { ...baseItem, id: "gate-a", relativePath: "verify/a.log" },
        ],
      }),
    );
    expect(sameSourceCanon.items.map((item) => item.relativePath)).toEqual([
      "verify/a.log",
      "verify/z.log",
    ]);

    const modified = makeBundle({
      items: makeAllModalitiesItems().map((item, idx) =>
        idx === 0 ? { ...item, sizeBytes: item.sizeBytes + 1 } : item,
      ),
    });
    expect(fingerprintEvidenceBundle(modified)).not.toBe(fpA);
  });

  it("rejects forbidden MIME types (SVG/HTML/JS), mismatched extensions, source/kind mismatches, and kind/MIME mismatches", () => {
    const baseItem = makeAllModalitiesItems()[0];
    if (!baseItem) throw new Error("expected base item");

    for (const badMime of [
      "image/svg+xml",
      "text/html",
      "application/javascript",
      "application/xhtml+xml",
      "application/pdf",
    ]) {
      const parsed = EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, mimeType: badMime as EvidenceItem["mimeType"] }],
        }),
      );
      expect(parsed.success, `MIME ${badMime} must be rejected`).toBe(false);
    }

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [
            {
              ...baseItem,
              source: "mobile_mcp_maestro",
              kind: "mobile_screenshot",
              relativePath: "mobile/evil.svg",
              mimeType: "image/png",
            },
          ],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, relativePath: "verify/report.html", mimeType: "text/plain" }],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, source: "af_verify_gate", kind: "web_video" }],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [
            {
              ...baseItem,
              source: "playwright_web",
              kind: "web_video",
              relativePath: "web/fake-video.json",
              mimeType: "application/json",
            },
          ],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [
            {
              ...baseItem,
              source: "mobile_mcp_maestro",
              kind: "mobile_screenshot",
              relativePath: "mobile/wrong.webm",
              mimeType: "video/webm",
            },
          ],
        }),
      ).success,
    ).toBe(false);
  });

  it("rejects path traversal, absolute/Windows/ADS/reserved paths, trailing-dot/space/HFS+/.agent-flow/.git bypasses, control/BiDi/zero-width chars, invalid sha256, and invalid dates", () => {
    const baseItem = makeAllModalitiesItems()[0];
    if (!baseItem) throw new Error("expected base item");

    const overlongPath = `${"a".repeat(253)}.log`;
    expect(overlongPath.length).toBeGreaterThan(256);

    for (const unsafePath of [
      "../secret.log",
      "verify/../../etc/passwd.log",
      "/etc/passwd.log",
      "C:/Windows/win.log",
      "C:\\Windows\\win.log",
      "verify\\nested.log",
      "./verify/unit.log",
      "verify//unit.log",
      "verify/unit.log/",
      ".agent-flow/runs/r1/ledger.json",
      "sub/.Agent-Flow/ledger.json",
      ".agent-flow./ledger.json",
      ".git/config.log",
      ".git./config.log",
      ".git /config.log",
      ".g\u200cit/config.log",
      ".g\u206ait/config.log",
      ".git\u206f/x.log",
      "GIT~1/config.log",
      "AGENT-~1/ledger.json",
      "verify/a:b.log",
      "CON.log",
      "CON .log",
      "COM\u00b9.log",
      "verify/NUL.txt",
      "verify/com1.log",
      "verify/unit\u0000.log",
      "verify/unit\u0085.log",
      "verify/unit\u061c.log",
      "verify/unit\u200b.log",
      "verify/unit\u2028.log",
      "verify/unit\u202e.log",
      "verify/unit\u2066.log",
      "verify/unit\ufeff.log",
      " verify/unit.log",
      overlongPath,
    ]) {
      expect(isSafeRelativeEvidencePath(unsafePath), `path ${unsafePath}`).toBe(false);
      const parsed = EvidenceBundle.safeParse(
        makeBundle({ items: [{ ...baseItem, relativePath: unsafePath }] }),
      );
      expect(parsed.success, `bundle with path ${unsafePath}`).toBe(false);
    }

    for (const badSha of [
      "A".repeat(64),
      "a".repeat(63),
      "a".repeat(65),
      `${"a".repeat(63)}g`,
      `sha256:${"a".repeat(64)}`,
    ]) {
      const parsed = EvidenceBundle.safeParse(
        makeBundle({ items: [{ ...baseItem, sha256: badSha }] }),
      );
      expect(parsed.success, `sha256 ${badSha}`).toBe(false);
    }

    expect(
      EvidenceBundle.safeParse(makeBundle({ createdAt: "2026-02-31T10:00:00Z" })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ createdAt: "2026-11-24T10:00:00+09:00" })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ createdAt: "2026-11-24T10:00:00.0001Z" })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({ items: [{ ...baseItem, capturedAt: "2026-02-30T10:00:00Z" }] }),
      ).success,
    ).toBe(false);
    expect(EvidenceBundle.safeParse(makeBundle({ bundleId: "bad id!" })).success).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ items: [{ ...baseItem, id: "-bad-id" }] })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse({ ...makeBundle(), schemaVersion: "evidence-bundle/99" }).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ items: [{ ...baseItem, sizeBytes: -1 }] })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ items: [{ ...baseItem, sizeBytes: 1.5 }] })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { gateStatus: "unknown" as "passed" } }],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { gateName: " unit " } }],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { device: "bad\u206adevice" } }],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { frameIndex: 1_000_001 } }],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { timestampMs: -1 } }],
        }),
      ).success,
    ).toBe(false);

    for (const badCaption of [
      " untrimmed",
      "untrimmed ",
      "ok \u0085 c1",
      "ok \u061c alm",
      "ok \u200b zwsp",
      "ok \u2028 lsep",
      "ok \u202e spoofed",
      "ok \u2066 isolate",
      "ok \ufeff bom",
    ]) {
      expect(
        EvidenceBundle.safeParse(makeBundle({ items: [{ ...baseItem, caption: badCaption }] }))
          .success,
        `caption ${JSON.stringify(badCaption)}`,
      ).toBe(false);
    }
  });

  it("enforces bounded item/label counts, size caps, uniqueness, metadata strictness, studioId/runId requirement, and extra-field rejection", () => {
    const baseItem = makeAllModalitiesItems()[0];
    if (!baseItem) throw new Error("expected base item");

    expect(EvidenceBundle.safeParse(makeBundle({ items: [] })).success).toBe(false);

    const tooManyItems = Array.from({ length: MAX_EVIDENCE_ITEMS + 1 }, (_, i) => ({
      ...baseItem,
      id: `item-${i}`,
      relativePath: `verify/log-${i}.log`,
    }));
    expect(EvidenceBundle.safeParse(makeBundle({ items: tooManyItems })).success).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({ items: [{ ...baseItem, sizeBytes: MAX_EVIDENCE_BYTES_PER_ITEM + 1 }] }),
      ).success,
    ).toBe(false);

    const perItemForTotalTest = Math.floor(MAX_EVIDENCE_TOTAL_BYTES / 5) + 1024 * 1024;
    expect(perItemForTotalTest).toBeLessThanOrEqual(MAX_EVIDENCE_BYTES_PER_ITEM);
    const exceedsTotalBytes = Array.from({ length: 5 }, (_, i) => ({
      ...baseItem,
      id: `big-${i}`,
      relativePath: `verify/big-${i}.log`,
      sizeBytes: perItemForTotalTest,
    }));
    const totalRes = EvidenceBundle.safeParse(makeBundle({ items: exceedsTotalBytes }));
    expect(totalRes.success).toBe(false);
    if (!totalRes.success) {
      expect(
        totalRes.error.issues.some((issue) => issue.message.includes("Total evidence bundle size")),
      ).toBe(true);
    }

    expect(EvidenceBundle.safeParse(makeBundle({ labels: ["qa", "qa"] })).success).toBe(false);
    expect(EvidenceBundle.safeParse(makeBundle({ labels: ["INVALID LABEL"] })).success).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          labels: Array.from({ length: MAX_EVIDENCE_LABELS + 1 }, (_, i) => `label-${i}`),
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [
            {
              ...baseItem,
              metadata: { gateName: "unit", unknownMeta: 1 } as EvidenceItem["metadata"],
            },
          ],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { exitCode: 999 } }],
        }),
      ).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [{ ...baseItem, metadata: { viewport: "wide" } }],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [baseItem, { ...baseItem, relativePath: "verify/other.log" }],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(
        makeBundle({
          items: [
            baseItem,
            { ...baseItem, id: "gate-unit-2", relativePath: "VERIFY/UNIT-TESTS.LOG" },
          ],
        }),
      ).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse(makeBundle({ runId: undefined, studioId: undefined })).success,
    ).toBe(false);
    expect(
      EvidenceBundle.safeParse(makeBundle({ runId: undefined, studioId: "studio-1" })).success,
    ).toBe(true);

    expect(
      EvidenceBundle.safeParse({
        ...makeBundle(),
        injectedField: true,
      }).success,
    ).toBe(false);
  });

  it("enforces non-escalation and non-interference: EvidenceBundle never grants completion truth or blocks af run.done authority", () => {
    expect(
      EvidenceBundle.safeParse({
        ...makeBundle(),
        grantsCompletion: true,
      }).success,
    ).toBe(false);

    expect(
      EvidenceBundle.safeParse({
        ...makeBundle(),
        completionAuthority: "evidence_bundle",
      }).success,
    ).toBe(false);

    const bundle = makeBundle();

    expect(assertEvidenceNeverGrantsCompletion({ afRunDone: false, bundle })).toEqual({
      afRunDone: false,
      authority: "run.done",
      evidenceGrantsCompletion: false,
      evidenceValid: true,
      effectiveComplete: false,
    });

    expect(assertEvidenceNeverGrantsCompletion({ afRunDone: true, bundle })).toEqual({
      afRunDone: true,
      authority: "run.done",
      evidenceGrantsCompletion: false,
      evidenceValid: true,
      effectiveComplete: true,
    });

    expect(
      assertEvidenceNeverGrantsCompletion({
        afRunDone: true,
        bundle: { invalid: true },
      }),
    ).toEqual({
      afRunDone: true,
      authority: "run.done",
      evidenceGrantsCompletion: false,
      evidenceValid: false,
      effectiveComplete: true,
    });

    expect(assertEvidenceNeverGrantsCompletion({ afRunDone: false, bundle: null })).toEqual({
      afRunDone: false,
      authority: "run.done",
      evidenceGrantsCompletion: false,
      evidenceValid: false,
      effectiveComplete: false,
    });
  });
});
