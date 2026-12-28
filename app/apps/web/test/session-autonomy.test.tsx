import type { Session } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SessionOptions } from "@/components/composer/session-options";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

const agent = (over: Partial<Session> = {}): Session =>
  makeSession({
    id: "s-checkout",
    projectId: "p-storefront",
    role: "agent",
    status: "running",
    provider: "claude",
    model: "opus",
    purpose: "Fix flaky checkout e2e test",
    workKey: "issue:142",
    ...over,
  });

/** The session as the app renders it: read from the snapshot, which a PATCH updates. */
function FromSnapshot({ id }: { id: string }) {
  const session = useSnapshotData((s) => s.sessions.find((x) => x.id === id), undefined);
  return session ? <SessionOptions session={session} running /> : null;
}

async function openPicker() {
  await waitFor(() =>
    expect(document.querySelector('button[data-composer-picker="model"]')).toBeTruthy(),
  );
  fireEvent.click(
    document.querySelector('button[data-composer-picker="model"]') as HTMLButtonElement,
  );
  return screen.findByRole("button", { name: "Permissions" });
}

async function pickAutonomy(label: string) {
  const trigger = screen.queryByRole("button", { name: "Permissions" }) ?? (await openPicker());
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(label) }));
}

describe("SessionOptions autonomy (§11.2)", () => {
  it("shows the server's level and saves a change with PATCH", async () => {
    const client = createMockClient();
    const updateSession = vi.spyOn(client, "updateSession");
    await client.updateSession("s-checkout", { autonomy: "auto" });
    updateSession.mockClear();
    renderWithClient(<FromSnapshot id="s-checkout" />, client);
    const trigger = await openPicker();
    expect(trigger.textContent).toContain("Auto");
    expect(screen.queryByTestId("model-full-access")).toBeNull();

    toast.success.mockClear();
    await pickAutonomy("Full");
    await waitFor(() =>
      expect(updateSession).toHaveBeenCalledWith("s-checkout", { autonomy: "full" }),
    );
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith("Permissions: Full", {
        id: "session-options-s-checkout",
        description: "Applies from the next tool call.",
      }),
    );
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Permissions" }).textContent).toContain("Full"),
    );
    expect(await screen.findByTestId("model-full-access")).toBeTruthy();
  });

  it("says a running Codex turn keeps its level until the next turn", async () => {
    const client = createMockClient();
    const { queryClient } = renderWithClient(
      <SessionOptions
        session={agent({ provider: "codex", model: "default", autonomy: "auto" })}
        running
      />,
      client,
    );
    await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeTruthy());
    toast.success.mockClear();
    await pickAutonomy("Supervised");
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith("Permissions: Supervised", {
        id: "session-options-s-checkout",
        description: "Applies from the next turn.",
      }),
    );
  });
});
