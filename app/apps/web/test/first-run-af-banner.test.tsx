import { fireEvent, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FirstRunAfBanner } from "@/components/shell/first-run-af-banner";
import { platform } from "@/lib/platform";
import { renderWithClient } from "./utils";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("FirstRunAfBanner", () => {
  it("renders PATH export hint and conditional af scope init prompt", async () => {
    vi.spyOn(platform, "firstRunAfNotice").mockResolvedValue({
      stateRoot: "/tmp/af-state",
      currentLink: "/tmp/af-state/install/current",
      pathExportLine: 'export PATH="/tmp/af-state/install/current:$PATH"',
      scopeInitPrompt: "실행 범위 설정을 위해 터미널에서 af scope init 을 한 번 실행하라.",
      toolsResolveError: null,
    });
    const copySpy = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);

    renderWithClient(<FirstRunAfBanner />);

    const banner = await screen.findByTestId("first-run-af-banner");
    expect(banner).toBeTruthy();
    expect(screen.getByTestId("first-run-path-hint").textContent).toBe(
      'export PATH="/tmp/af-state/install/current:$PATH"',
    );
    expect(screen.getByTestId("first-run-scope-init").textContent).toContain(
      "af scope init 을 한 번 실행하라",
    );

    fireEvent.click(screen.getByRole("button", { name: "Copy PATH command" }));
    expect(copySpy).toHaveBeenCalledWith('export PATH="/tmp/af-state/install/current:$PATH"');

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByTestId("first-run-af-banner")).toBeNull();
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
