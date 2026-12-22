import type { Project, SetAutonomyModeResponse } from "@codeden/contracts";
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

  it("shows only the settings the server enforces and saves them by the server's names", async () => {
    const success = vi.spyOn(toast, "success").mockReturnValue("t");
    const client = createMockClient();
    const setMode = vi.spyOn(client.factory, "setMode");
    const project: Project = {
      ...storefront,
      factoryLimits: { ...storefront.factoryLimits, maxMergesPerDay: 6, allowDeploys: true },
    };
    try {
      renderWithClient(<AutonomyDialog project={project} open onOpenChange={vi.fn()} />, client, {
        withRouter: true,
      });
      const editor = await screen.findByTestId("limits-editor");
      const box = (label: string) => within(editor).getByLabelText(label) as HTMLInputElement;
      expect(box("PRs open at most").value).toBe("2");
      expect(box("Most lines to review").value).toBe("1000");
      expect(box("Most files to review").value).toBe("50");
      expect(editor.textContent).not.toMatch(
        /merge automatically|merge policy|auto-merges|deploy|tokens|scout|revise|watch main|require ci|learn|audit|provider/i,
      );

      await waitFor(() => expect(box("Spot-check share of automatic merges (%)")).toBeTruthy());
      fireEvent.change(box("PRs open at most"), { target: { value: "4" } });
      fireEvent.change(box("Most lines to review"), { target: { value: "300" } });
      fireEvent.change(box("Most files to review"), { target: { value: "12" } });
      fireEvent.change(box("Daily budget (USD)"), { target: { value: "8" } });
      fireEvent.change(box("Per-item cap (USD)"), { target: { value: "3" } });
      fireEvent.change(box("Trusted authors"), {
        target: { value: "@octocat\n-not-a-login!\nmy-teammate" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
      await waitFor(() => expect(setMode).toHaveBeenCalledTimes(1));
      expect(setMode.mock.calls[0]?.[1]).toEqual({
        mode: "dark_factory",
        limits: {
          ...project.factoryLimits,
          autoMerge: false,
          specApproval: false,
          maxOpenPrs: 4,
          maxReviewableLines: 300,
          maxReviewableFiles: 12,
          dailyBudget: { usd: 8 },
          itemBudget: { usd: 3 },
          trustedAuthors: ["octocat", "my-teammate"],
        },
        tuning: { spotCheckPercent: null },
      });
    } finally {
      success.mockRestore();
    }
  });

  it("asks for a dollar budget when only a token budget was saved", async () => {
    const project: Project = {
      ...storefront,
      factoryLimits: { ...storefront.factoryLimits, dailyBudget: { tokens: 5_000_000 } },
    };
    renderWithClient(<AutonomyDialog project={project} open onOpenChange={vi.fn()} />, undefined, {
      withRouter: true,
    });
    const save = (await screen.findByRole("button", {
      name: "Save settings",
    })) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Daily budget (USD)"), { target: { value: "5" } });
    await waitFor(() => expect(save.disabled).toBe(false));
  });
});
