import { describe, expect, it } from "vitest";
import {
  ArchiveSessionResponse,
  RemoveSessionWorktreeRequest,
  RemoveSessionWorktreeResponse,
  WorktreeCleanupOutcome,
  WorktreeOrigin,
  WorktreePreservationReason,
  WorktreeRemovalTarget,
} from "../src";
import { sampleSession as sessionFixture } from "./fixtures";

const VALID_FINGERPRINT = "a".repeat(64);

describe("worktree preservation and manual removal contracts (#2327)", () => {
  it("accepts all three WorktreeOrigin values and rejects unknown ones", () => {
    expect(WorktreeOrigin.parse("desk_created")).toBe("desk_created");
    expect(WorktreeOrigin.parse("external")).toBe("external");
    expect(WorktreeOrigin.parse("unknown")).toBe("unknown");
    expect(() => WorktreeOrigin.parse("managed")).toThrow();
  });

  it("accepts all 18 structured WorktreePreservationReason values from CONTRACTS §49.6", () => {
    const reasons = [
      "external_origin",
      "unknown_origin",
      "unapproved_repository",
      "identity_unavailable",
      "identity_mismatch",
      "active_session",
      "open_terminal",
      "dirty_files",
      "ignored_files",
      "git_locked",
      "cleanup_busy",
      "open_handles",
      "unsafe_worktree",
      "missing",
      "inspection_failed",
      "session_unarchived",
      "path_changed",
      "already_removed",
    ] as const;
    for (const reason of reasons) {
      expect(WorktreePreservationReason.parse(reason)).toBe(reason);
    }
    expect(() => WorktreePreservationReason.parse("other_reason")).toThrow();
  });

  it("parses skipped_external with preservation reason in WorktreeCleanupOutcome and ArchiveSessionResponse", () => {
    const outcome = WorktreeCleanupOutcome.parse({
      status: "skipped_external",
      reason: "external_origin",
      message: "This worktree was registered externally and was kept.",
    });
    expect(outcome.status).toBe("skipped_external");
    expect(outcome.reason).toBe("external_origin");

    const response = ArchiveSessionResponse.parse({
      session: {
        ...sessionFixture,
        archivedAt: "2026-12-22T01:00:00.000Z",
        worktreeRemovedAt: null,
      },
      worktree: outcome,
      seq: 42,
    });
    expect(response.worktree.status).toBe("skipped_external");
    expect(response.worktree.reason).toBe("external_origin");
    expect(response.seq).toBe(42);
  });

  it("accepts legacy WorktreeCleanupOutcome without reason", () => {
    const parsed = WorktreeCleanupOutcome.parse({
      status: "removed",
      message: null,
    });
    expect(parsed.reason).toBeUndefined();
  });

  it("validates WorktreeRemovalTarget with lowercase 64-hex expectedFingerprint", () => {
    const target = WorktreeRemovalTarget.parse({
      sessionId: "s-123",
      projectId: "p-456",
      worktreePath: "/workspace/review-123",
      origin: "external",
      expectedFingerprint: VALID_FINGERPRINT,
    });
    expect(target.origin).toBe("external");
    expect(target.expectedFingerprint).toBe(VALID_FINGERPRINT);

    expect(() =>
      WorktreeRemovalTarget.parse({
        sessionId: "s-123",
        projectId: "p-456",
        worktreePath: "/workspace/review-123",
        origin: "external",
        expectedFingerprint: "A".repeat(64),
      }),
    ).toThrow();

    expect(() =>
      WorktreeRemovalTarget.parse({
        sessionId: "s-123",
        projectId: "p-456",
        worktreePath: "/workspace/review-123",
        origin: "external",
        expectedFingerprint: "abc123",
      }),
    ).toThrow();
  });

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

  it("validates RemoveSessionWorktreeResponse with removed status and null reason", () => {
    const res = RemoveSessionWorktreeResponse.parse({
      session: {
        ...sessionFixture,
        archivedAt: "2026-12-22T01:00:00.000Z",
        worktreeRemovedAt: "2026-12-22T01:05:00.000Z",
      },
      worktree: {
        status: "removed",
        reason: null,
        message: null,
      },
    });
    expect(res.worktree.status).toBe("removed");
    expect(res.worktree.reason).toBeNull();
    expect(res.session.worktreeRemovedAt).toBe("2026-12-22T01:05:00.000Z");

    expect(() =>
      RemoveSessionWorktreeResponse.parse({
        session: sessionFixture,
        worktree: {
          status: "skipped_external",
          reason: "external_origin",
          message: null,
        },
      }),
    ).toThrow();
  });
});
