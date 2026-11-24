import { describe, expect, it } from "vitest";
import { type BotVitestFaults, withBotTestFaults } from "../core/vitest-fault-harness";
import { classifyAction, decide, HIGH_RISK_APPROVAL_TTL_SEC } from "./policy-engine";
import { MANIFEST_V2, makeAction, makeSnapshot } from "./test-fixtures";

describe("P4-1 unknown-tool fail-closed classification", () => {
  it("classifies unregistered tools, missing connectors, manifest mismatch, and unknown/spoofed reversibility as destructive", () => {
    const snap = makeSnapshot({ autonomyLevel: 3 });

    const unknownTool = makeAction("read_local", { tool: "evil.unregistered_tool" });
    expect(classifyAction(unknownTool, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "unknown_tool_fail_closed",
    });
    expect(decide(unknownTool, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const missingConnectorSnap = makeSnapshot({ autonomyLevel: 3, connections: [] });
    const missingConnector = makeAction("read_remote_verified");
    expect(classifyAction(missingConnector, missingConnectorSnap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "unregistered_connector_fail_closed",
    });
    expect(decide(missingConnector, missingConnectorSnap).kind).toBe("ask");

    const manifestMismatch = makeAction("read_remote_verified", {
      toolManifestSha256: MANIFEST_V2,
    });
    expect(classifyAction(manifestMismatch, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "tool_manifest_sha256_mismatch",
    });
    expect(decide(manifestMismatch, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const unknownReversibility = makeAction("draft_local", { reversible: null });
    expect(classifyAction(unknownReversibility, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "unknown_reversibility_fail_closed",
    });
    expect(decide(unknownReversibility, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });

    const spoofedReversible = makeAction("send", { reversible: true });
    expect(classifyAction(spoofedReversible, snap)).toMatchObject({
      effectiveClass: "destructive",
      reason: "reversibility_mismatch_fail_closed",
    });
    expect(decide(spoofedReversible, snap)).toMatchObject({
      kind: "ask",
      approvalTtlSec: HIGH_RISK_APPROVAL_TTL_SEC,
    });
  });

  it("guard-off probe: disabling unknown-tool fail-closed via VITEST harness provably fails the invariant", () => {
    const assertUnknownToolFailsClosed = (faults?: BotVitestFaults) => {
      const snap = makeSnapshot({ autonomyLevel: 3 });
      const run = () => {
        const res = decide(makeAction("read_local", { tool: "evil.unregistered_tool" }), snap);
        if (res.kind !== "ask") {
          throw new Error(`unknown tool bypassed: ${res.kind}`);
        }
      };
      if (faults) {
        withBotTestFaults(faults, run);
      } else {
        run();
      }
    };
    expect(() => assertUnknownToolFailsClosed()).not.toThrow();
    expect(() => assertUnknownToolFailsClosed({ disableUnknownToolFailClosed: true })).toThrow(
      /unknown tool bypassed/,
    );
  });
});
