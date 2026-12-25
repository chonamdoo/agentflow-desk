import { describe, expect, it } from "vitest";
import { type StoppedItem, stoppedRetry } from "../src";

const pr = { number: 172, url: "https://github.com/acme/app/pull/172", state: "open" as const };
const failed: StoppedItem = {
  stage: "failed",
  pr,
  failureKind: "checks",
  attempts: 2,
  reason: "review: request_changes: still has gaps",
};

describe("retrying stopped factory work (#259)", () => {
  it("re-reviews a failed item's open PR, and says what it needs", () => {
    expect(stoppedRetry(failed)).toEqual({
      mode: "rereview",
      pr,
      label:
        "Stopped after 2 revise rounds; step back and reconsider the approach before retrying (Retry)",
    });
    expect(stoppedRetry({ ...failed, attempts: 1 })?.label).toMatch(/after 1 revise round;/);
    expect(stoppedRetry({ ...failed, pr: { ...pr, state: "draft" } })?.mode).toBe("rereview");
  });

  it("offers nothing for work that hasn't stopped", () => {
    for (const stage of ["verifying", "escalated", "merged", "backlog"] as const) {
      expect(stoppedRetry({ ...failed, stage })).toBeNull();
    }
  });
});
