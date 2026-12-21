import type { WorktreeRemovalTarget } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WorktreeRemovalDialog } from "@/components/session/worktree-removal-dialog";
import { ApiRequestError } from "@/lib/api";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

const TARGET: WorktreeRemovalTarget = {
  sessionId: "s-deps",
  projectId: "p-storefront",
  worktreePath: "/workspace/external-review-123",
  origin: "external",
  expectedFingerprint: "b".repeat(64),
};

const sessionFixture = fixtureSessions.find((s) => s.id === "s-deps");
if (!sessionFixture) throw new Error("missing s-deps fixture");

afterEach(() => {
  act(() => {
    useUiStore.getState().setWorktreeRemovalSessionId(null);
    useLocaleStore.getState().setLanguage("en");
  });
});

describe("WorktreeRemovalDialog", () => {
  it("fetches target preview, requires explicit confirmation, and sends strict POST without origin", async () => {
    const client = createMockClient();
    const getTarget = vi.spyOn(client, "getSessionWorktreeRemoval").mockResolvedValueOnce(TARGET);
    const removeWorktree = vi.spyOn(client, "removeSessionWorktree").mockResolvedValueOnce({
      session: {
        ...sessionFixture,
        archivedAt: "2026-12-22T01:00:00.000Z",
        worktreeRemovedAt: "2026-12-22T01:05:00.000Z",
      },
      worktree: { status: "removed", reason: null, message: null },
    });
    const archiveSpy = vi.spyOn(client, "archiveSession");

    renderWithClient(<WorktreeRemovalDialog />, client, { withRouter: true });
    act(() => useUiStore.getState().setWorktreeRemovalSessionId("s-deps"));

    expect((await screen.findByTestId("worktree-removal-path")).textContent).toBe(
      TARGET.worktreePath,
    );
    expect(getTarget).toHaveBeenCalledWith("s-deps");
    expect(screen.getByTestId("worktree-removal-origin").textContent).toBe("Externally registered");

    const submitBtn = screen.getByTestId("worktree-removal-submit-btn") as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("worktree-removal-confirm-checkbox"));
    expect(submitBtn.disabled).toBe(false);

    fireEvent.click(submitBtn);
    await waitFor(() => expect(removeWorktree).toHaveBeenCalledTimes(1));
    expect(removeWorktree).toHaveBeenCalledWith("s-deps", {
      sessionId: TARGET.sessionId,
      projectId: TARGET.projectId,
      worktreePath: TARGET.worktreePath,
      expectedFingerprint: TARGET.expectedFingerprint,
      confirm: true,
    });
    expect(archiveSpy).not.toHaveBeenCalled();
  });

  it("sends zero POST requests when cancelled", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSessionWorktreeRemoval").mockResolvedValueOnce(TARGET);
    const removeWorktree = vi.spyOn(client, "removeSessionWorktree");

    renderWithClient(<WorktreeRemovalDialog />, client, { withRouter: true });
    act(() => useUiStore.getState().setWorktreeRemovalSessionId("s-deps"));

    await screen.findByTestId("worktree-removal-path");
    fireEvent.click(screen.getByTestId("worktree-removal-cancel-btn"));

    await waitFor(() => expect(useUiStore.getState().worktreeRemovalSessionId).toBeNull());
    expect(removeWorktree).not.toHaveBeenCalled();
  });

  it("fails closed on CONTRACTS §49 error codes, discards confirmation, and never calls archiveSession force", async () => {
    const cases: Array<{ status: number; code: string; expected: string }> = [
      {
        status: 400,
        code: "invalid_worktree_removal",
        expected: "The worktree removal confirmation request is invalid.",
      },
      {
        status: 403,
        code: "owner_required",
        expected: "Owner permissions are required.",
      },
      {
        status: 404,
        code: "session_not_found",
        expected: "Session not found.",
      },
      {
        status: 404,
        code: "worktree_missing",
        expected: "The registered worktree directory was not found.",
      },
      {
        status: 409,
        code: "af_worktree_forbidden",
        expected: "This worktree cannot be deleted manually.",
      },
      {
        status: 409,
        code: "worktree_identity_mismatch",
        expected: "The path or worktree changed. Review it again.",
      },
      {
        status: 409,
        code: "worktree_ignored_files",
        expected: "The worktree contains ignored files and cannot be removed.",
      },
      {
        status: 409,
        code: "worktree_open_terminal",
        expected: "Close the open terminal and review again.",
      },
      {
        status: 500,
        code: "worktree_removal_failed",
        expected: "Could not remove the worktree folder. Check its state and try again.",
      },
      {
        status: 503,
        code: "worktree_inspection_failed",
        expected: "Safety inspection could not be completed, so the folder was kept.",
      },
    ];

    for (const entry of cases) {
      const client = createMockClient();
      const getTarget = vi
        .spyOn(client, "getSessionWorktreeRemoval")
        .mockResolvedValueOnce(TARGET)
        .mockResolvedValueOnce({ ...TARGET, expectedFingerprint: "c".repeat(64) });
      vi.spyOn(client, "removeSessionWorktree").mockRejectedValueOnce(
        new ApiRequestError(entry.status, entry.code, entry.code),
      );
      const archiveSpy = vi.spyOn(client, "archiveSession");

      const { unmount } = renderWithClient(<WorktreeRemovalDialog />, client, {
        withRouter: true,
      });
      act(() => useUiStore.getState().setWorktreeRemovalSessionId("s-deps"));

      await screen.findByTestId("worktree-removal-path");
      fireEvent.click(screen.getByTestId("worktree-removal-confirm-checkbox"));
      fireEvent.click(screen.getByTestId("worktree-removal-submit-btn"));

      expect((await screen.findByTestId("worktree-removal-error")).textContent).toContain(
        entry.expected,
      );
      expect(
        (screen.getByTestId("worktree-removal-submit-btn") as HTMLButtonElement).disabled,
      ).toBe(true);
      expect(
        (screen.getByTestId("worktree-removal-review-again-btn") as HTMLButtonElement).disabled,
      ).toBe(false);
      expect(archiveSpy).not.toHaveBeenCalled();

      fireEvent.click(screen.getByTestId("worktree-removal-review-again-btn"));
      await waitFor(() => expect(getTarget).toHaveBeenCalledTimes(2));
      expect(
        (screen.getByTestId("worktree-removal-submit-btn") as HTMLButtonElement).disabled,
      ).toBe(true);

      unmount();
      act(() => useUiStore.getState().setWorktreeRemovalSessionId(null));
    }
  });

  it("hides stale target details when review-again GET fails", async () => {
    const client = createMockClient();
    vi.spyOn(client, "getSessionWorktreeRemoval")
      .mockResolvedValueOnce(TARGET)
      .mockRejectedValueOnce(new ApiRequestError(404, "worktree_missing", "missing"));
    vi.spyOn(client, "removeSessionWorktree").mockRejectedValueOnce(
      new ApiRequestError(409, "worktree_dirty_files", "dirty"),
    );

    renderWithClient(<WorktreeRemovalDialog />, client, { withRouter: true });
    act(() => useUiStore.getState().setWorktreeRemovalSessionId("s-deps"));

    await screen.findByTestId("worktree-removal-path");
    fireEvent.click(screen.getByTestId("worktree-removal-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("worktree-removal-submit-btn"));

    await screen.findByTestId("worktree-removal-error");
    fireEvent.click(screen.getByTestId("worktree-removal-review-again-btn"));

    expect((await screen.findByTestId("worktree-removal-error")).textContent).toContain(
      "The registered worktree directory was not found.",
    );
    expect(screen.queryByTestId("worktree-removal-path")).toBeNull();
  });

  it("disables removal and fails closed when GET preview returns 404 worktree_missing or 403 owner_required", async () => {
    for (const [status, code, text] of [
      [404, "worktree_missing", "The registered worktree directory was not found."],
      [403, "owner_required", "Owner permissions are required."],
    ] as const) {
      const client = createMockClient();
      vi.spyOn(client, "getSessionWorktreeRemoval").mockRejectedValueOnce(
        new ApiRequestError(status, code, code),
      );
      const removeWorktree = vi.spyOn(client, "removeSessionWorktree");

      const { unmount } = renderWithClient(<WorktreeRemovalDialog />, client, {
        withRouter: true,
      });
      act(() => useUiStore.getState().setWorktreeRemovalSessionId("s-deps"));

      expect((await screen.findByTestId("worktree-removal-error")).textContent).toContain(text);
      expect(
        (screen.getByTestId("worktree-removal-submit-btn") as HTMLButtonElement).disabled,
      ).toBe(true);
      expect(removeWorktree).not.toHaveBeenCalled();

      unmount();
      act(() => useUiStore.getState().setWorktreeRemovalSessionId(null));
    }
  });

  it("provides accurate ko and en settings and removal copy", () => {
    expect(translate("ko", "settings.general.worktreesDesc")).toContain("외부에서 등록했거나");
    expect(translate("en", "settings.general.worktreesDesc")).toContain(
      "Externally registered worktrees",
    );
    expect(translate("ko", "worktree.removal.external")).toBe(
      "외부에서 등록한 폴더를 보존했습니다.",
    );
    expect(translate("en", "worktree.removal.external")).toBe(
      "The externally registered folder was kept.",
    );
  });
});
