import { fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FirstRunAfBanner } from "@/components/shell/first-run-af-banner";
import { platform } from "@/lib/platform";
import { renderWithClient } from "./utils";

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

describe("FirstRunAfBanner", () => {
  it("renders PATH export hint and conditional af scope init prompt", async () => {
    vi.spyOn(platform, "firstRunAfNotice").mockResolvedValue({
      stateRoot: "/tmp/af-state",
      currentLink: "/tmp/af-state/install/current",
      pathExportLine: 'export PATH="/tmp/af-state/install/current:$PATH"',
      scopeInitPrompt: "안전한 작업 격리를 위해 터미널에서 af scope init을 한 번 실행해 주세요.",
      toolsResolveError: null,
    });
    const copySpy = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);

    renderWithClient(<FirstRunAfBanner />);

    const banner = await screen.findByTestId("first-run-af-banner");
    expect(banner).toBeTruthy();
    expect(banner.textContent).toContain("터미널에서도 af 명령을 쓰려면 PATH에 추가하세요:");
    expect(screen.getByTestId("first-run-path-hint").textContent).toBe(
      'export PATH="/tmp/af-state/install/current:$PATH"',
    );
    expect(screen.getByTestId("first-run-scope-init").textContent).toContain(
      "af scope init을 한 번 실행해 주세요",
    );

    fireEvent.click(screen.getByRole("button", { name: "Copy PATH command" }));
    expect(copySpy).toHaveBeenCalledWith('export PATH="/tmp/af-state/install/current:$PATH"');

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("first-run-af-banner")).toBeNull();
    expect(window.localStorage.getItem("agentflow.dismissedPathHint")).toBe(
      'export PATH="/tmp/af-state/install/current:$PATH"',
    );
  });

  it("persists PATH hint dismissal across mounts while still rendering scopeInitPrompt or toolsResolveError", async () => {
    const pathExportLine = 'export PATH="/tmp/af-state/install/current:$PATH"';
    const spy = vi.spyOn(platform, "firstRunAfNotice").mockResolvedValue({
      stateRoot: "/tmp/af-state",
      currentLink: "/tmp/af-state/install/current",
      pathExportLine,
      scopeInitPrompt: null,
      toolsResolveError: null,
    });

    const firstMount = renderWithClient(<FirstRunAfBanner />);
    await screen.findByTestId("first-run-af-banner");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("first-run-af-banner")).toBeNull();
    firstMount.unmount();

    const secondMount = renderWithClient(<FirstRunAfBanner />);
    await Promise.resolve();
    expect(screen.queryByTestId("first-run-af-banner")).toBeNull();
    secondMount.unmount();

    spy.mockResolvedValueOnce({
      stateRoot: "/tmp/af-state",
      currentLink: "/tmp/af-state/install/current",
      pathExportLine,
      scopeInitPrompt: "안전한 작업 격리를 위해 터미널에서 af scope init을 한 번 실행해 주세요.",
      toolsResolveError: "af tools resolve exited 1",
    });
    renderWithClient(<FirstRunAfBanner />);
    expect(await screen.findByTestId("first-run-tools-error")).toBeTruthy();
    expect(screen.getByTestId("first-run-scope-init")).toBeTruthy();
    expect(screen.queryByTestId("first-run-path-hint")).toBeNull();
  });

  it("omits scope init prompt when scope.json exists and stays hidden when notice is null", async () => {
    vi.spyOn(platform, "firstRunAfNotice").mockResolvedValueOnce({
      stateRoot: "/tmp/af-state",
      currentLink: "/tmp/af-state/install/current",
      pathExportLine: 'export PATH="/tmp/af-state/install/current:$PATH"',
      scopeInitPrompt: null,
      toolsResolveError: null,
    });

    const first = renderWithClient(<FirstRunAfBanner />);
    await screen.findByTestId("first-run-af-banner");
    expect(screen.queryByTestId("first-run-scope-init")).toBeNull();
    first.unmount();

    vi.spyOn(platform, "firstRunAfNotice").mockResolvedValueOnce(null);
    renderWithClient(<FirstRunAfBanner />);
    await Promise.resolve();
    expect(screen.queryByTestId("first-run-af-banner")).toBeNull();
  });
});
