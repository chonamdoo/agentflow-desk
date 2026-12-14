import { describe, expect, it } from "vitest";
import {
  StarterIssueItem,
  StarterIssueRevalidationResponse,
  StarterIssuesListResponse,
} from "../src/starter-issues";

describe("starter-issues wire contracts", () => {
  const sampleItem = {
    repo: "example/sc2-app",
    number: 42,
    title: "Login blank screen $(rm -rf /)",
    state: "open",
    reasonKind: "needs_confirmation",
    lastActivityAt: "2026-12-14T00:00:00Z",
    latestSessionId: "s-42",
    latestSessionTitle: "Check login crash",
    linkedSessionCount: 2,
    linkSource: "session_and_work_item",
  };

  it("parses valid starter-issues list and revalidation payloads from Rust SC1", () => {
    const list = StarterIssuesListResponse.parse({
      status: "ok",
      repo: "example/sc2-app",
      syncedAt: "2026-12-14T00:01:00Z",
      staleAfterSec: 900,
      items: [sampleItem],
    });
    expect(list.status).toBe("ok");
    expect(list.items).toHaveLength(1);
    expect(list.items[0]?.number).toBe(42);
    expect(list.items[0]?.reasonKind).toBe("needs_confirmation");

    const revalOk = StarterIssueRevalidationResponse.parse({
      valid: true,
      status: "ok",
      repo: "example/sc2-app",
      number: 42,
      syncedAt: "2026-12-14T00:01:00Z",
      staleAfterSec: 900,
      item: sampleItem,
    });
    expect(revalOk.valid).toBe(true);
    expect(revalOk.item?.latestSessionId).toBe("s-42");

    const revalClosed = StarterIssueRevalidationResponse.parse({
      valid: false,
      status: "closed",
      repo: "example/sc2-app",
      number: 42,
      syncedAt: "2026-12-14T00:02:00Z",
      staleAfterSec: 900,
      item: null,
    });
    expect(revalClosed.valid).toBe(false);
    expect(revalClosed.status).toBe("closed");
    expect(revalClosed.item).toBeNull();
  });

  it("rejects malformed issue numbers, unknown statuses, and missing required fields", () => {
    expect(() => StarterIssueItem.parse({ ...sampleItem, number: 0 })).toThrow();
    expect(() => StarterIssueItem.parse({ ...sampleItem, number: -5 })).toThrow();
    expect(() => StarterIssueItem.parse({ ...sampleItem, reasonKind: "unknown" })).toThrow();
    expect(() => StarterIssueItem.parse({ ...sampleItem, linkSource: "github" })).toThrow();
    expect(() =>
      StarterIssuesListResponse.parse({
        status: "closed",
        repo: null,
        syncedAt: null,
        staleAfterSec: 900,
        items: [],
      }),
    ).toThrow();
    expect(() =>
      StarterIssueRevalidationResponse.parse({
        valid: "true",
        status: "ok",
        repo: "example/sc2-app",
        number: 42,
        syncedAt: null,
        staleAfterSec: 900,
        item: null,
      }),
    ).toThrow();
  });
});
