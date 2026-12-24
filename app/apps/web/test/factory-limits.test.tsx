import { NO_SIZE_LIMIT, type Project, type SetAutonomyModeResponse } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { renderWithClient } from "./utils";

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

function LiveProject({ onOpenChange }: { onOpenChange: (open: boolean) => void }) {
  const [project, setProject] = useState<Project>({ ...storefront, autonomyMode: "assisted" });
  return (
    <>
      <button type="button" onClick={() => setProject({ ...project, autonomyMode: "manual" })}>
        Receive snapshot
      </button>
      <AutonomyDialog project={project} open onOpenChange={onOpenChange} initialMode="manual" />
    </>
  );
}

describe("factory settings in the autonomy dialog", () => {
  it("announces the change even if a live snapshot arrives before the save response", async () => {
    const client = createMockClient();
    const pending = Promise.withResolvers<SetAutonomyModeResponse>();
    const success = vi.spyOn(toast, "success").mockReturnValue("t");
    const onOpenChange = vi.fn();

    const save = vi.spyOn(client.factory, "setMode").mockReturnValue(pending.promise);
    try {
      renderWithClient(<LiveProject onOpenChange={onOpenChange} />, client, { withRouter: true });
      fireEvent.click(await screen.findByRole("button", { name: "Switch to Manual" }));
      await waitFor(() => expect(save).toHaveBeenCalledWith(storefront.id, { mode: "manual" }));
      fireEvent.click(screen.getByText("Receive snapshot"));
      const manual = screen.getByRole("button", { name: /^Manual/, pressed: true });
      expect(within(manual).getByText("Current")).toBeDefined();
      expect(success).not.toHaveBeenCalled();
      expect(onOpenChange).not.toHaveBeenCalled();
      await act(async () => {
        pending.resolve({
          projectId: storefront.id,
          mode: "manual",
          limits: storefront.factoryLimits,
          experimental: false,
        });
        await pending.promise;
      });
      await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
      expect(success).toHaveBeenCalledWith(`${storefront.name} is now in Manual mode`);
    } finally {
      success.mockRestore();
    }
  });

  it("keeps the dialog open with the chosen mode after a rejected switch", async () => {
    const client = createMockClient();
    const error = vi.spyOn(toast, "error").mockReturnValue("t");
    const onOpenChange = vi.fn();
    vi.spyOn(client.factory, "setMode").mockRejectedValue(new Error("Denied"));
    try {
      renderWithClient(
        <AutonomyDialog
          project={storefront}
          open
          onOpenChange={onOpenChange}
          initialMode="manual"
        />,
        client,
        { withRouter: true },
      );
      fireEvent.click(await screen.findByRole("button", { name: "Switch to Manual" }));
      await waitFor(() =>
        expect(error).toHaveBeenCalledWith("Couldn't change the mode", expect.anything()),
      );
      expect(onOpenChange).not.toHaveBeenCalled();
      expect(screen.getByRole("button", { name: /^Manual/, pressed: true })).toBeDefined();
      expect(
        (screen.getByRole("button", { name: "Switch to Manual" }) as HTMLButtonElement).disabled,
      ).toBe(false);
    } finally {
      error.mockRestore();
    }
  });

  it.each([
    ["software_factory", true],
    ["dark_factory", false],
  ] as const)("saves spec approval with the limits in %s as %s", async (mode, expected) => {
    const success = vi.spyOn(toast, "success").mockReturnValue("t");
    const client = createMockClient();
    const save = vi.spyOn(client.factory, "setMode");
    const project: Project = {
      ...storefront,
      autonomyMode: mode,
      factoryLimits: { ...storefront.factoryLimits, specApproval: mode === "dark_factory" },
    };
    try {
      renderWithClient(<AutonomyDialog project={project} open onOpenChange={vi.fn()} />, client, {
        withRouter: true,
      });
      const button = await screen.findByRole("button", { name: "Save settings" });
      const approval = screen.queryByRole("switch", { name: "Approve specs before building" });
      expect(approval !== null).toBe(expected);
      if (approval) fireEvent.click(approval);
      await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(false));
      fireEvent.click(button);
      await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
      expect(save.mock.calls[0]?.[1].limits?.specApproval).toBe(expected);
      expect(save.mock.calls[0]?.[1].tuning ?? {}).not.toHaveProperty("specApproval");
    } finally {
      success.mockRestore();
    }
  });

  it("shows the size limits, saves an empty box as no limit and keeps valid trusted authors", async () => {
    const success = vi.spyOn(toast, "success").mockImplementation(() => "t");
    const client = createMockClient();
    const setMode = vi.spyOn(client.factory, "setMode");
    renderWithClient(<AutonomyDialog project={storefront} open onOpenChange={() => {}} />, client, {
      withRouter: true,
    });

    const lines = (await screen.findByLabelText("Largest change (lines)")) as HTMLInputElement;
    await waitFor(() => expect(lines.value).toBe("1000"));
    await screen.findByLabelText("Revise rounds");
    const files = screen.getByLabelText("Most files changed") as HTMLInputElement;
    expect(files.value).toBe("50");
    expect(files.placeholder).toBe("No limit");
    const openPrs = screen.getByLabelText("PRs open at most") as HTMLInputElement;
    expect(openPrs.value).toBe("2");
    fireEvent.change(openPrs, { target: { value: "9999999999" } });
    fireEvent.blur(openPrs);
    expect(screen.getByText("The most is 4294967295.")).toBeTruthy();
    expect(screen.getByText(/Lockfiles and generated files don't count/)).toBeTruthy();

    fireEvent.change(lines, { target: { value: "" } });
    fireEvent.change(files, { target: { value: "120" } });
    const authors = screen.getByLabelText("Trusted authors") as HTMLTextAreaElement;
    fireEvent.change(authors, { target: { value: "@octocat\n-not-a-login!\nmy-teammate" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));

    await waitFor(() => expect(setMode).toHaveBeenCalled());
    expect(setMode.mock.calls[0]?.[1]).toMatchObject({
      mode: "dark_factory",
      limits: {
        autoMerge: false,
        trustedAuthors: ["octocat", "my-teammate"],
        maxOpenPrs: NO_SIZE_LIMIT,
        maxReviewableLines: NO_SIZE_LIMIT,
        maxReviewableFiles: 120,
      },
      tuning: { requireCi: true },
    });
    success.mockRestore();
  });

  it("edits the scout's backlog threshold and the other knobs without resetting the rest", async () => {
    const success = vi.spyOn(toast, "success").mockImplementation(() => "t");
    const client = createMockClient();
    const setMode = vi.spyOn(client.factory, "setMode");
    renderWithClient(<AutonomyDialog project={storefront} open onOpenChange={() => {}} />, client, {
      withRouter: true,
    });

    const backlog = (await screen.findByLabelText("Review when fewer than")) as HTMLInputElement;
    await waitFor(() => expect(backlog.value).toBe("2"));
    expect(screen.getByText("issues wait for an agent.")).toBeTruthy();
    fireEvent.change(backlog, { target: { value: "0" } });
    expect(screen.getByText("Off: only Run scout now starts a round.")).toBeTruthy();
    // A negative number isn't a threshold: on blur the box is clamped to 0, with a note.
    fireEvent.change(backlog, { target: { value: "-3" } });
    fireEvent.blur(backlog);
    expect(backlog.value).toBe("0");
    expect(screen.getByText("The least is 0.")).toBeTruthy();
    const fixes = screen.getByLabelText("Revise rounds") as HTMLInputElement;
    fireEvent.change(fixes, { target: { value: "4" } });
    fireEvent.blur(fixes);
    expect(fixes.value).toBe("2");
    expect(screen.getByText("The most is 2.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("Watch main CI (minutes)"), { target: { value: "45" } });
    fireEvent.change(screen.getByLabelText("When the reviewer's provider is unavailable"), {
      target: { value: "wait" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));

    await waitFor(() => expect(setMode).toHaveBeenCalled());
    const tuning = setMode.mock.calls[0]?.[1].tuning;
    expect(tuning).toMatchObject({
      minBacklog: 0,
      maxFixAttempts: 2,
      watchTimeoutMin: 45,
      // Unchanged knobs keep their saved values.
      discoveryIntervalMin: 360,
      maxIssuesPerRound: 3,
      requireCi: true,
      reviewerFallback: "wait",
      reviewerProvider: "auto",
      reviewerModel: null,
    });
    // Knobs the editor doesn't show aren't sent, so the server keeps what it has.
    expect(tuning).not.toHaveProperty("areas");
    expect(tuning).not.toHaveProperty("idleGraceMin");
    success.mockRestore();
  });

  it("routes docs builds and the scout to a provider and model of their own (#384)", async () => {
    const success = vi.spyOn(toast, "success").mockImplementation(() => "t");
    const client = createMockClient();
    const setMode = vi.spyOn(client.factory, "setMode");
    renderWithClient(<AutonomyDialog project={storefront} open onOpenChange={() => {}} />, client, {
      withRouter: true,
    });

    const docs = (await screen.findByLabelText("Docs builder provider")) as HTMLSelectElement;
    // The providers come from the runner's list in the snapshot.
    await waitFor(() => expect(docs.querySelector('option[value="claude"]')).toBeTruthy());
    expect(docs.value).toBe("");
    expect(docs.selectedOptions[0]?.textContent).toBe("Same as builders");
    const docsModel = screen.getByLabelText("Docs builder model") as HTMLSelectElement;
    expect(docsModel.disabled).toBe(true);
    fireEvent.change(docs, { target: { value: "claude" } });
    fireEvent.change(docsModel, { target: { value: "haiku" } });

    const scout = screen.getByLabelText("Scout provider") as HTMLSelectElement;
    expect(scout.value).toBe("auto");
    fireEvent.change(scout, { target: { value: "codex" } });
    fireEvent.change(screen.getByLabelText("Scout model"), {
      target: { value: "gpt-6.1-sol-mini" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));

    await waitFor(() => expect(setMode).toHaveBeenCalled());
    expect(setMode.mock.calls[0]?.[1].tuning).toMatchObject({
      docsBuilderProvider: "claude",
      docsBuilderModel: "haiku",
      scoutProvider: "codex",
      scoutModel: "gpt-6.1-sol-mini",
      // Feature and bug builds keep the builder's choice.
      builderProvider: "auto",
      builderModel: null,
    });
    success.mockRestore();
  });
});
