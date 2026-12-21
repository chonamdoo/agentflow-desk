import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactElement } from "react";
import { describe, expect, it, vi } from "vitest";
import { MobileDeviceInspector } from "@/components/qa/mobile-device-inspector";
import { TooltipProvider } from "@/components/ui/tooltip";
import { ClientProvider, type CodeDenClient } from "@/lib/api";
import { ApiRequestError } from "@/lib/api/http";
import { createMockClient } from "@/lib/api/mock";

function renderInspector(ui: ReactElement, client: CodeDenClient, mobileToolingAvailable: boolean) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });
  const baseSnapshot = client.getSnapshot.bind(client);
  const patchedClient: CodeDenClient = {
    ...client,
    getSnapshot: async () => {
      const snap = await baseSnapshot();
      return {
        ...snap,
        capabilities: {
          schema: 1,
          items: {
            ...(snap.capabilities?.items ?? {}),
            "qa.mobile_tooling": mobileToolingAvailable
              ? { state: "available" as const }
              : { state: "unavailable" as const, reason: "missing_dependency" as const },
          },
        },
      };
    },
  };
  return render(
    <ClientProvider client={patchedClient}>
      <QueryClientProvider client={queryClient}>
        <TooltipProvider>{ui}</TooltipProvider>
      </QueryClientProvider>
    </ClientProvider>,
  );
}

describe("MobileDeviceInspector", () => {
  it("fails closed with 0 requests when qa.mobile_tooling capability is missing", async () => {
    const client = createMockClient();
    const listMobileDevices = vi.fn(client.qa.mobile.listMobileDevices);
    const customClient = {
      ...client,
      qa: {
        ...client.qa,
        mobile: {
          ...client.qa.mobile,
          listMobileDevices,
        },
      },
    };

    renderInspector(
      <MobileDeviceInspector projectId="proj-1" afRun="run-1" sessionScope="local_owner" />,
      customClient,
      false,
    );

    expect(screen.getByTestId("mobile-inspector-capability-blocked")).toBeTruthy();
    expect(listMobileDevices).not.toHaveBeenCalled();
  });

  it("blocks iOS inspection explicitly with 0 inspection requests", async () => {
    const client = createMockClient();
    const getMobileHierarchy = vi.fn(client.qa.mobile.getMobileHierarchy);
    const customClient = {
      ...client,
      qa: {
        ...client.qa,
        mobile: {
          ...client.qa.mobile,
          getMobileHierarchy,
        },
      },
    };

    renderInspector(
      <MobileDeviceInspector projectId="proj-1" afRun="run-1" sessionScope="local_owner" />,
      customClient,
      true,
    );

    await waitFor(() => {
      expect(screen.getByTestId("mobile-inspector-device-select")).toBeTruthy();
    });

    fireEvent.change(screen.getByTestId("mobile-inspector-device-select"), {
      target: { value: "ios:sim-ios-1" },
    });

    expect(screen.getByTestId("mobile-inspector-ios-blocked").textContent).toContain(
      "iOS simulator inspection is not built yet",
    );
    expect(
      (screen.getByTestId("mobile-inspector-hierarchy-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("mobile-inspector-baseline-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByTestId("mobile-inspector-compare-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByTestId("mobile-inspector-action-submit") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(
      (screen.getByTestId("mobile-inspector-framestats-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(getMobileHierarchy).not.toHaveBeenCalled();
  });

  it("disables mutating device actions when sessionScope is read-only or unauthorized", async () => {
    const client = createMockClient();
    renderInspector(
      <MobileDeviceInspector projectId="proj-1" afRun="run-1" sessionScope="unauthorized" />,
      client,
      true,
    );

    await waitFor(() => {
      expect(screen.getByTestId("mobile-inspector-readonly-notice")).toBeTruthy();
      expect(screen.getByTestId("mobile-inspector-device-select")).toBeTruthy();
    });
    expect(
      (screen.getByTestId("mobile-inspector-baseline-btn") as HTMLButtonElement).disabled,
    ).toBe(true);
    expect((screen.getByTestId("mobile-inspector-compare-btn") as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByTestId("mobile-inspector-action-submit") as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it("inspects hierarchy, populates selector, surfaces ambiguous_selector and baseline_not_found, and resets on device change", async () => {
    const client = createMockClient();
    const performMobileElementAction = vi.fn(async () => {
      throw new ApiRequestError(409, "ambiguous_selector", "Multiple nodes matched");
    });
    const compareMobileBaseline = vi.fn(async () => {
      throw new ApiRequestError(404, "baseline_not_found", "No baseline captured");
    });
    const customClient = {
      ...client,
      qa: {
        ...client.qa,
        mobile: {
          ...client.qa.mobile,
          performMobileElementAction,
          compareMobileBaseline,
        },
      },
    };

    renderInspector(
      <MobileDeviceInspector projectId="proj-1" afRun="run-1" sessionScope="local_owner" />,
      customClient,
      true,
    );

    await waitFor(() => {
      expect(
        (screen.getByTestId("mobile-inspector-hierarchy-btn") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    fireEvent.click(screen.getByTestId("mobile-inspector-hierarchy-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("mobile-inspector-node-0")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("mobile-inspector-node-0"));
    expect(
      (screen.getByTestId("mobile-inspector-selector-resource-id") as HTMLInputElement).value,
    ).toBe("com.example.app:id/continue_btn");

    fireEvent.click(screen.getByTestId("mobile-inspector-action-submit"));
    await waitFor(() => {
      expect(screen.getByTestId("mobile-inspector-error").textContent).toContain(
        "ambiguous_selector",
      );
    });

    fireEvent.click(screen.getByTestId("mobile-inspector-compare-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("mobile-inspector-error").textContent).toContain(
        "baseline_not_found",
      );
    });

    fireEvent.change(screen.getByTestId("mobile-inspector-device-select"), {
      target: { value: "ios:sim-ios-1" },
    });
    expect(screen.queryByTestId("mobile-inspector-hierarchy-list")).toBeNull();
    expect(screen.queryByTestId("mobile-inspector-error")).toBeNull();
  });

  it("discards stale in-flight hierarchy responses and resets package inputs when switching devices", async () => {
    const client = createMockClient();
    const pending: {
      resolve?: (value: Awaited<ReturnType<typeof client.qa.mobile.getMobileHierarchy>>) => void;
    } = {};
    const getMobileHierarchy = vi.fn(
      () =>
        new Promise<Awaited<ReturnType<typeof client.qa.mobile.getMobileHierarchy>>>((resolve) => {
          pending.resolve = resolve;
        }),
    );
    const customClient = {
      ...client,
      qa: {
        ...client.qa,
        mobile: {
          ...client.qa.mobile,
          getMobileHierarchy,
        },
      },
    };

    renderInspector(
      <MobileDeviceInspector projectId="proj-1" afRun="run-1" sessionScope="local_owner" />,
      customClient,
      true,
    );

    await waitFor(() => {
      expect(
        (screen.getByTestId("mobile-inspector-hierarchy-btn") as HTMLButtonElement).disabled,
      ).toBe(false);
    });

    fireEvent.change(screen.getByTestId("mobile-inspector-framestats-package"), {
      target: { value: "com.example.stale" },
    });
    expect(
      (screen.getByTestId("mobile-inspector-framestats-package") as HTMLInputElement).value,
    ).toBe("com.example.stale");

    fireEvent.click(screen.getByTestId("mobile-inspector-hierarchy-btn"));
    await waitFor(() => {
      expect(getMobileHierarchy).toHaveBeenCalledTimes(1);
    });

    fireEvent.change(screen.getByTestId("mobile-inspector-device-select"), {
      target: { value: "ios:sim-ios-1" },
    });
    expect(
      (screen.getByTestId("mobile-inspector-framestats-package") as HTMLInputElement).value,
    ).toBe("");

    pending.resolve?.({
      deviceId: "emulator-5554",
      nodeCount: 1,
      truncated: false,
      nodes: [
        {
          text: "Stale button",
          contentDesc: "Stale",
          resourceId: "com.example.stale:id/btn",
          className: "android.widget.Button",
          packageName: "com.example.stale",
          bounds: { left: 0, top: 0, right: 10, bottom: 10, centerX: 5, centerY: 5 },
          clickable: true,
          enabled: true,
          focused: false,
          scrollable: false,
        },
      ],
      isAfRunDone: false,
    });
    await Promise.resolve();
    await Promise.resolve();

    expect(screen.queryByTestId("mobile-inspector-hierarchy-list")).toBeNull();
    expect(screen.getByTestId("mobile-inspector-ios-blocked")).toBeTruthy();
  });
});
