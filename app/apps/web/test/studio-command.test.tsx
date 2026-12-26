import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { StudioCommandDialog } from "@/components/studios/studio-command-dialog";
import { ApiRequestError } from "@/lib/api/http";

const SAMPLE_STUDIO = {
  id: "studio-1",
  name: "Demo Studio",
  category: "youtube",
  description: "Demo",
  channelCount: 1,
  tags: ["youtube"],
  sessions: [],
  deliverables: [],
  createdAt: "2026-12-21T12:00:00.000Z",
  updatedAt: "2026-12-21T12:00:00.000Z",
};

const SAMPLE_SESSION = {
  id: "sess-1",
  studioId: "studio-1",
  title: "Episode 1",
  status: "running",
  model: "claude-sonnet-4-6",
  provider: "anthropic",
  effort: "medium",
  contextUsedPct: 12,
  activeCount: 1,
  updatedAt: "2026-12-21T12:00:00.000Z",
};

const SAMPLE_DELIVERABLE = {
  id: "art-1",
  artifactId: "art-1",
  studioId: "studio-1",
  sessionId: "sess-1",
  filename: "기준표.md",
  kind: "criteria",
  mimeType: "text/markdown",
  sizeBytes: 120,
  sha256: "a".repeat(64),
  verificationStatus: "approved",
  verified: true,
  unverifiedReason: null,
  signOffHistory: [],
  createdAt: "2026-12-21T12:00:00.000Z",
  updatedAt: "2026-12-21T12:00:00.000Z",
};

describe("StudioCommandDialog", () => {
  it("requires confirmation for mutating verbs, supports cancel, and blocks re-approval on 409 sha256_mismatch", async () => {
    const onMutated = vi.fn();
    const executeStudioBotCommand = vi
      .fn()
      .mockResolvedValueOnce({
        verb: "create",
        mutating: true,
        recipeId: "youtube-shorts-factory",
        studio: SAMPLE_STUDIO,
        locales: ["ko"],
        platforms: ["youtube_shorts"],
      })
      .mockResolvedValueOnce({
        verb: "run",
        mutating: true,
        studioId: "studio-1",
        session: SAMPLE_SESSION,
        artifacts: [SAMPLE_DELIVERABLE],
      })
      .mockRejectedValueOnce(new ApiRequestError(409, "sha256_mismatch", "Digest mismatch"));

    render(
      <StudioCommandDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ executeStudioBotCommand }}
        canRunBotCommand
        onMutated={onMutated}
      />,
    );

    const input = screen.getByTestId("studio-command-input");
    const submit = screen.getByTestId("studio-command-submit");

    fireEvent.change(input, {
      target: { value: "/bot create youtube-shorts-factory Demo Studio" },
    });
    fireEvent.click(submit);
    expect(screen.getByTestId("studio-command-confirm-panel")).toBeTruthy();
    expect(executeStudioBotCommand).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("studio-command-confirm-cancel"));
    expect(screen.queryByTestId("studio-command-confirm-panel")).toBeNull();

    fireEvent.click(submit);
    fireEvent.click(screen.getByTestId("studio-command-confirm-submit"));
    await waitFor(() => {
      expect(onMutated).toHaveBeenCalledTimes(1);
    });

    fireEvent.change(input, { target: { value: "/bot run studio-1 Episode 1" } });
    fireEvent.click(submit);
    fireEvent.click(screen.getByTestId("studio-command-confirm-submit"));
    await waitFor(() => {
      expect(onMutated).toHaveBeenCalledTimes(2);
    });

    fireEvent.change(input, { target: { value: "/bot approve studio-1 art-1" } });
    fireEvent.change(screen.getByTestId("studio-command-sha-input"), {
      target: { value: "b".repeat(64) },
    });
    fireEvent.click(submit);
    fireEvent.click(screen.getByTestId("studio-command-confirm-submit"));

    await waitFor(() => {
      expect(screen.getByTestId("studio-command-error")).toBeTruthy();
    });
    expect((submit as HTMLButtonElement).disabled).toBe(true);
  });

  it("clears pendingConfirm when expectedSha256 or note is edited and displays pinned digest", () => {
    const executeStudioBotCommand = vi.fn();
    render(
      <StudioCommandDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ executeStudioBotCommand }}
        canRunBotCommand
      />,
    );

    fireEvent.change(screen.getByTestId("studio-command-input"), {
      target: { value: "/bot approve studio-1 art-1" },
    });
    const sha1 = "a".repeat(64);
    fireEvent.change(screen.getByTestId("studio-command-sha-input"), {
      target: { value: sha1 },
    });
    fireEvent.change(screen.getByTestId("studio-command-note-input"), {
      target: { value: "initial note" },
    });
    fireEvent.click(screen.getByTestId("studio-command-submit"));

    expect(screen.getByTestId("studio-command-confirm-panel")).toBeTruthy();
    expect(screen.getByTestId("studio-command-confirm-sha").textContent).toContain(sha1);

    fireEvent.change(screen.getByTestId("studio-command-sha-input"), {
      target: { value: "b".repeat(64) },
    });
    expect(screen.queryByTestId("studio-command-confirm-panel")).toBeNull();

    fireEvent.click(screen.getByTestId("studio-command-submit"));
    expect(screen.getByTestId("studio-command-confirm-panel")).toBeTruthy();

    fireEvent.change(screen.getByTestId("studio-command-note-input"), {
      target: { value: "edited note" },
    });
    expect(screen.queryByTestId("studio-command-confirm-panel")).toBeNull();
    expect(executeStudioBotCommand).not.toHaveBeenCalled();
  });

  it("shows not_executed status without claiming the session started", async () => {
    const executeStudioBotCommand = vi.fn().mockResolvedValueOnce({
      verb: "run",
      mutating: true,
      studioId: "studio-1",
      session: {
        ...SAMPLE_SESSION,
        status: "not_executed",
      },
      artifacts: [SAMPLE_DELIVERABLE],
    });

    render(
      <StudioCommandDialog
        open
        onOpenChange={() => {}}
        studiosApi={{ executeStudioBotCommand }}
        canRunBotCommand
      />,
    );

    fireEvent.change(screen.getByTestId("studio-command-input"), {
      target: { value: "/bot run studio-1 Episode 1" },
    });
    fireEvent.click(screen.getByTestId("studio-command-submit"));

    const confirmPanel = screen.getByTestId("studio-command-confirm-panel");
    expect(confirmPanel.textContent).not.toContain("running session");
    expect(confirmPanel.textContent).toContain("Creates a session record");

    fireEvent.click(screen.getByTestId("studio-command-confirm-submit"));

    const resultPanel = await screen.findByTestId("studio-command-result");
    expect(resultPanel.textContent).toContain("not_executed");
    expect(resultPanel.textContent).not.toContain("Session started");
    expect(resultPanel.textContent).toContain("The session has not been executed.");
  });
});
