import { describe, expect, it } from "vitest";
import { ACTIVE_SESSION_STATUSES, isActiveSession, SessionStatus } from "../src";

describe("ACTIVE_SESSION_STATUSES", () => {
  it("partitions SessionStatus into active vs terminal statuses", () => {
    const active = SessionStatus.options.filter((status) => isActiveSession({ status }));
    expect(active).toEqual([...ACTIVE_SESSION_STATUSES]);
    for (const status of ["idle", "interrupted", "completed", "failed", "stopped"] as const) {
      expect(isActiveSession({ status })).toBe(false);
    }
  });
});
