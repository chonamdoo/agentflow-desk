import { describe, expect, it } from "vitest";
import { RemoveSessionWorktreeRequest } from "../src";

const VALID_FINGERPRINT = "a".repeat(64);

describe("worktree preservation and manual removal contracts (#2327)", () => {
  it("enforces strict RemoveSessionWorktreeRequest and rejects confirm=false or extra fields", () => {
    const valid = RemoveSessionWorktreeRequest.parse({
      sessionId: "s-123",
      projectId: "p-456",
      worktreePath: "/workspace/review-123",
      expectedFingerprint: VALID_FINGERPRINT,
      confirm: true,
    });
    expect(valid.confirm).toBe(true);

    expect(() =>
      RemoveSessionWorktreeRequest.parse({
        sessionId: "s-123",
        projectId: "p-456",
        worktreePath: "/workspace/review-123",
        expectedFingerprint: VALID_FINGERPRINT,
        confirm: false,
      }),
    ).toThrow();

    for (const extra of [
      { force: true },
      { owned: true },
      { managed: true },
      { origin: "desk_created" },
    ]) {
      expect(() =>
        RemoveSessionWorktreeRequest.parse({
          sessionId: "s-123",
          projectId: "p-456",
          worktreePath: "/workspace/review-123",
          expectedFingerprint: VALID_FINGERPRINT,
          confirm: true,
          ...extra,
        }),
      ).toThrow();
    }
  });
});
