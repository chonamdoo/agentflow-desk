import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import {
  ALLOWED_EVIDENCE_MIME_TYPES,
  canonicalizeEvidenceBundle,
  EVIDENCE_BUNDLE_SCHEMA_VERSION,
  EvidenceBundle,
  type EvidenceItem,
  evaluateCompletionWithEvidence,
  fingerprintEvidenceBundle,
  isSafeRelativeEvidencePath,
  MAX_EVIDENCE_BYTES_PER_ITEM,
  MAX_EVIDENCE_ITEMS,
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
  it("parses all five multimodal evidence sources and computes a deterministic SHA-256 fingerprint matching node:crypto", () => {
    const bundleA = makeBundle({
      labels: ["release-check", "qa"],
      items: makeAllModalitiesItems().reverse(),
    });
    const bundleB = makeBundle({
      labels: ["qa", "release-check"],
      items: makeAllModalitiesItems(),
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

    const modified = makeBundle({
      items: makeAllModalitiesItems().map((item, idx) =>
        idx === 0 ? { ...item, sizeBytes: item.sizeBytes + 1 } : item,
      ),
    });
    expect(fingerprintEvidenceBundle(modified)).not.toBe(fpA);
  });

  it("rejects forbidden MIME types (SVG/HTML/JS), mismatched extensions, and invalid source/kind pairs", () => {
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

    const svgWithPngMime = EvidenceBundle.safeParse(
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
    );
    expect(svgWithPngMime.success).toBe(false);

    const htmlWithPlainMime = EvidenceBundle.safeParse(
      makeBundle({
        items: [{ ...baseItem, relativePath: "verify/report.html", mimeType: "text/plain" }],
      }),
    );
    expect(htmlWithPlainMime.success).toBe(false);

    const mismatchedSourceKind = EvidenceBundle.safeParse(
      makeBundle({
        items: [{ ...baseItem, source: "af_verify_gate", kind: "web_video" }],
      }),
    );
    expect(mismatchedSourceKind.success).toBe(false);
  });

  it("rejects path traversal, absolute paths, .agent-flow/.git segments, control/BiDi chars, invalid sha256, and invalid dates", () => {
    const baseItem = makeAllModalitiesItems()[0];
    if (!baseItem) throw new Error("expected base item");

    for (const unsafePath of [
      "../secret.log",
      "verify/../../etc/passwd.log",
      "/etc/passwd.log",
      "C:\\Windows\\win.log",
      "verify\\nested.log",
      "./verify/unit.log",
      "verify//unit.log",
      "verify/unit.log/",
      ".agent-flow/runs/r1/ledger.json",
      "sub/.Agent-Flow/ledger.json",
      ".git/config.log",
      "verify/unit\u0000.log",
      "verify/unit\u202e.log",
      " verify/unit.log",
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
      "sha256:" + "a".repeat(64),
    ]) {
      const parsed = EvidenceBundle.safeParse(
        makeBundle({ items: [{ ...baseItem, sha256: badSha }] }),
      );
      expect(parsed.success, `sha256 ${badSha}`).toBe(false);
    }

    const badDate = EvidenceBundle.safeParse(makeBundle({ createdAt: "2026-02-31T10:00:00Z" }));
    expect(badDate.success).toBe(false);

    const bidiCaption = EvidenceBundle.safeParse(
      makeBundle({ items: [{ ...baseItem, caption: "ok \u202e spoofed" }] }),
    );
    expect(bidiCaption.success).toBe(false);
  });

  it("enforces bounded item counts, size caps, uniqueness, studioId/runId requirement, and strict extra-field rejection", () => {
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

    const exceedsTotalBytes = Array.from({ length: 5 }, (_, i) => ({
      ...baseItem,
      id: `big-${i}`,
      relativePath: `verify/big-${i}.log`,
      sizeBytes: 220 * 1024 * 1024,
    }));
    const totalRes = EvidenceBundle.safeParse(makeBundle({ items: exceedsTotalBytes }));
    expect(totalRes.success).toBe(false);
    if (!totalRes.success) {
      expect(
        totalRes.error.issues.some((issue) => issue.message.includes("Total evidence bundle size")),
      ).toBe(true);
    }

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

  it("enforces non-escalation invariant: EvidenceBundle never grants completion truth without run.done", () => {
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

    const withoutRunDone = evaluateCompletionWithEvidence({
      bundle,
      ledgerEvents: [
        { kind: "run.started" },
        { kind: "verify.passed" },
        { kind: "review.approved" },
      ],
    });
    expect(withoutRunDone).toEqual({
      complete: false,
      authority: "run.done",
      evidencePresent: true,
      reason: "missing_run_done_evidence_is_advisory_only",
    });

    const failedAfterDone = evaluateCompletionWithEvidence({
      bundle,
      ledgerEvents: [{ kind: "run.started" }, { kind: "run.done" }, { kind: "run.failed" }],
    });
    expect(failedAfterDone.complete).toBe(false);

    const withRunDone = evaluateCompletionWithEvidence({
      bundle,
      ledgerEvents: [
        { kind: "run.started" },
        { kind: "verify.passed" },
        { kind: "review.approved" },
        { kind: "run.done" },
      ],
    });
    expect(withRunDone).toEqual({
      complete: true,
      authority: "run.done",
      evidencePresent: true,
      reason: "run_done_recorded",
    });
  });
});
