import { NO_SIZE_LIMIT, type Project } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import { describe, expect, it, vi } from "vitest";
import { AutonomyDialog } from "@/components/factory/autonomy-dialog";
import { LimitsEditor } from "@/components/factory/limits-editor";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { modeErrorText } from "@/lib/factory";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const storefront = projects.find((p) => p.id === "p-storefront") as Project;

describe("factory settings in the autonomy dialog", () => {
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
    expect(backlog.closest("fieldset")?.disabled).toBe(true);
    const fixes = screen.getByLabelText("Revise rounds") as HTMLInputElement;
    expect(fixes.disabled).toBe(true);
    const fallback = screen.getByLabelText(
      "When the reviewer's provider is unavailable",
    ) as HTMLSelectElement;
    expect(fallback.closest("fieldset")?.disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Watch main CI (minutes)"), { target: { value: "45" } });
    fireEvent.click(screen.getByRole("button", { name: "Save settings" }));

    await waitFor(() => expect(setMode).toHaveBeenCalled());
    expect(setMode.mock.calls[0]?.[1].limits).toMatchObject({ mainCiWatchSeconds: 2700 });
    const tuning = setMode.mock.calls[0]?.[1].tuning;
    expect(tuning).toMatchObject({
      minBacklog: 2,
      maxFixAttempts: 2,
      watchTimeoutMin: 45,
      discoveryIntervalMin: 360,
      maxIssuesPerRound: 3,
      requireCi: true,
      reviewerFallback: "builder",
      reviewerProvider: "auto",
      reviewerModel: null,
    });
    expect(tuning).not.toHaveProperty("areas");
    expect(tuning).not.toHaveProperty("idleGraceMin");
    success.mockRestore();
  });

  it("shows and updates main CI watch minutes when tuning is absent", () => {
    const onChange = vi.fn();
    renderWithClient(
      <LimitsEditor
        limits={{ ...storefront.factoryLimits, mainCiWatchSeconds: undefined }}
        onChange={onChange}
      />,
    );
    const watch = screen.getByLabelText("Watch main CI (minutes)") as HTMLInputElement;
    expect(watch.value).toBe("120");
    fireEvent.change(watch, { target: { value: "45" } });
    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining({ mainCiWatchSeconds: 2700 }),
    );
  });

  it("keeps help buttons interactive for disabled scout and agent tuning", async () => {
    const client = createMockClient();
    renderWithClient(<AutonomyDialog project={storefront} open onOpenChange={() => {}} />, client, {
      withRouter: true,
    });
    const backlog = (await screen.findByLabelText("Review when fewer than")) as HTMLInputElement;
    await waitFor(() => expect(backlog.value).toBe("2"));
    expect(backlog.closest("fieldset")?.disabled).toBe(true);
    const scoutHint = screen.getByRole("button", {
      name: "About Review when fewer than",
    }) as HTMLButtonElement;
    expect(scoutHint.disabled).toBe(false);
    expect(scoutHint.closest("fieldset")).toBeNull();
    fireEvent.click(scoutHint);
    await waitFor(() =>
      expect(screen.getByRole("tooltip").textContent).toContain("scheduled round"),
    );

    const fallback = screen.getByLabelText(
      "When the reviewer's provider is unavailable",
    ) as HTMLSelectElement;
    expect(fallback.closest("fieldset")?.disabled).toBe(true);
    const agentHint = screen.getByRole("button", {
      name: "About When the reviewer's provider is unavailable",
    }) as HTMLButtonElement;
    expect(agentHint.disabled).toBe(false);
    expect(agentHint.closest("fieldset")).toBeNull();
    fireEvent.click(agentHint);
    await waitFor(() =>
      expect(screen.getByRole("tooltip").textContent).toContain("Unavailable means not installed"),
    );
  });

  it.each([
    [
      "en",
      "Auto-merge is not available in this factory.",
      "The server does not save or apply this setting yet.",
    ],
    [
      "ko",
      "이 공장에서는 자동 머지 기능을 사용할 수 없어요.",
      "서버가 아직 이 설정을 저장하거나 적용하지 않아요.",
    ],
  ] as const)("renders localized factory limit notices for %s", (lang, autoMerge, unsupported) => {
    const previous = useLocaleStore.getState().language;
    useLocaleStore.getState().setLanguage(lang);
    try {
      renderWithClient(<LimitsEditor limits={storefront.factoryLimits} onChange={vi.fn()} />);
      expect(screen.getByText(autoMerge)).toBeTruthy();
      expect(screen.getAllByText(unsupported).length).toBeGreaterThan(0);
      expect(
        modeErrorText(new ApiRequestError(409, "auto_merge_unavailable", "fallback")),
      ).toBe(autoMerge);
    } finally {
      useLocaleStore.getState().setLanguage(previous);
    }
  });
});
