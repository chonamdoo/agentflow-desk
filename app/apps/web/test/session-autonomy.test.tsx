import type { Session } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SessionOptions } from "@/components/composer/session-options";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { snapshotKey } from "@/lib/queries";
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

async function pickAutonomy(label: string) {
  const trigger = screen.getByRole("button", { name: "Permissions" });
  fireEvent.keyDown(trigger, { key: "Enter" });
  fireEvent.click(await screen.findByRole("menuitem", { name: new RegExp(label) }));
}

describe("SessionOptions autonomy (§11.2)", () => {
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
