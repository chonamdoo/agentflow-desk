import { describe, expect, it } from "vitest";
import { type InboxItem, type InboxItemKind, inboxWaitsOnYou } from "../src";
import { sampleInboxItem } from "./fixtures";

describe("api schemas", () => {
  it("holds back from a bulk dismiss only the items that wait on the user (#407)", () => {
    const item = (kind: InboxItemKind, extra: Partial<InboxItem> = {}) => ({
      ...sampleInboxItem,
      kind,
      priority: "normal" as const,
      notify: "factory" as const,
      ...extra,
    });
    for (const kind of [
      "question",
      "approval",
      "spec_approval",
      "setup_change",
      "conflict",
      "triage",
    ] as const) {
      expect(inboxWaitsOnYou(item(kind)), kind).toBe(true);
    }
    for (const kind of [
      "pr_review",
      "run_failed",
      "message",
      "automation_result",
      "spot_check",
      "cleanup_failed",
    ] as const) {
      expect(inboxWaitsOnYou(item(kind)), kind).toBe(false);
      expect(inboxWaitsOnYou(item(kind, { notify: "needs_you" })), kind).toBe(false);
    }
    // High priority for a person: a regression, a paused loop, a decision flagged needsHuman.
    expect(inboxWaitsOnYou(item("run_failed", { priority: "high", notify: "failure" }))).toBe(true);
    expect(inboxWaitsOnYou(item("message", { priority: "high", notify: "needs_you" }))).toBe(true);
    // High priority but the factory's own activity, or low priority for a person: notices.
    expect(inboxWaitsOnYou(item("message", { priority: "high", notify: "factory" }))).toBe(false);
    expect(inboxWaitsOnYou(item("message", { priority: "low", notify: "needs_you" }))).toBe(false);
  });
});
