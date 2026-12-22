import { Project, type SetAutonomyModeResponse } from "@codeden/contracts";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { httpFactoryApi } from "@/lib/api/factory-api";
import { createFetcher } from "@/lib/api/http";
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

afterEach(() => vi.unstubAllGlobals());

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

  const stored = {
    dailyBudgetUsd: 25,
    maxConcurrentBuilds: 3,
    maxOpenPrs: 2,
    consecutiveFailureLimit: 3,
    maxReviewableLines: 1_000,
    maxReviewableFiles: 50,
    protectedPaths: ["infra/**"],
    trustedAuthors: ["octocat"],
    specApproval: false,
    intakeBatchLimit: 7,
    ciGraceSeconds: 45,
    mainCiWatchSeconds: 900,
  };
  const CONTROLS = [
    ["Spot-check share of automatic merges (%)", "25", { tuning: { spotCheckPercent: 25 } }],
    ["Approve specs before building", null, { limits: { ...stored, specApproval: true } }],
    [
      "Trusted authors",
      "@my-teammate\n-not-a-login!\noctocat",
      { limits: { ...stored, trustedAuthors: ["my-teammate", "octocat"] } },
    ],
    ["Daily budget (USD)", "40", { limits: { ...stored, dailyBudgetUsd: 40 } }],
    ["Per-item cap (USD)", "5", { limits: { ...stored, itemBudgetUsd: 5 } }],
    ["Agents at once", "4", { limits: { ...stored, maxConcurrentBuilds: 4 } }],
    ["PRs open at most", "6", { limits: { ...stored, maxOpenPrs: 6 } }],
    ["Pause after failures", "8", { limits: { ...stored, consecutiveFailureLimit: 8 } }],
    [
      "Protected paths",
      "**/auth/**\n\ninfra/**",
      { limits: { ...stored, protectedPaths: ["**/auth/**", "infra/**"] } },
    ],
    ["Largest change (lines)", "700", { limits: { ...stored, maxReviewableLines: 700 } }],
    ["Most files changed", "12", { limits: { ...stored, maxReviewableFiles: 12 } }],
  ] as const;

  async function openSaved(mode: "software_factory" | "dark_factory") {
    const project = Project.parse({ ...storefront, autonomyMode: mode, factoryLimits: stored });
    const send = vi.fn(async (_url: string, init: RequestInit) => {
      const { limits } = JSON.parse(String(init.body));
      return Response.json({
        ok: true,
        projectId: project.id,
        mode,
        autonomyMode: mode,
        factoryLimits: limits,
      });
    });
    vi.stubGlobal("fetch", send);
    const client = createMockClient();
    client.factory.setMode = httpFactoryApi(createFetcher("http://localhost")).setMode;
    const status = await client.factory.status(project.id);
    vi.spyOn(client.factory, "status").mockResolvedValue({
      ...status,
      tuning: { ...status.tuning, spotCheckPercent: null },
    });
    const onOpenChange = vi.fn();
    renderWithClient(
      <AutonomyDialog project={project} open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    await screen.findByLabelText("Spot-check share of automatic merges (%)");
    return { send, onOpenChange };
  }

  it.each(CONTROLS)("sends %s under the name the server stores", async (label, value, changed) => {
    const success = vi.spyOn(toast, "success").mockReturnValue("t");
    const { send, onOpenChange } = await openSaved("software_factory");
    const control = screen.getByLabelText(label);
    if (value === null) fireEvent.click(control);
    else fireEvent.change(control, { target: { value } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(send).toHaveBeenCalledTimes(1);
    expect(send.mock.calls[0]?.[0]).toBe(`http://localhost/api/projects/${storefront.id}/autonomy`);
    expect(JSON.parse(String(send.mock.calls[0]?.[1].body))).toEqual({
      mode: "software_factory",
      limits: stored,
      tuning: { spotCheckPercent: null },
      ...changed,
    });
    success.mockRestore();
  });

  it.each(["software_factory", "dark_factory"] as const)(
    "shows only controls the server stores in %s",
    async (mode) => {
      await openSaved(mode);
      const editor = screen.getByTestId("limits-editor");
      const shown = [...editor.querySelectorAll("input, select, textarea, [role=switch]")];
      const known = CONTROLS.map(([label]) => within(editor).getByLabelText(label));
      expect(new Set(shown)).toEqual(new Set(known));
      expect(shown).toHaveLength(CONTROLS.length);
      expect(screen.getByRole("dialog").textContent).not.toMatch(
        /auto-merge|merge automatically|deploy|learn from reviews|builder provider|reviewer/i,
      );
    },
  );
});
