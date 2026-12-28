import type { ForkOrigin, ProviderInfo, Session } from "@codeden/contracts";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SessionOptions } from "@/components/composer/session-options";
import { handoffTargetProblem } from "@/components/thread/handoff-dialog";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { providers } from "@/lib/api/mock/fixtures/world";
import { sessionsKeepingLevel } from "@/lib/project-permissions";
import { snapshotKey } from "@/lib/queries";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

afterEach(cleanup);

const REFUSED = "This chat is read-only, so its permissions can't be raised.";
const PROVIDERS = ["claude", "codex", "agy", "acme"];
const HIGHER = ["Supervised", "Auto", "Full"];

const agent = (over: Partial<Session> = {}): Session =>
  makeSession({
    id: "s-chat",
    projectId: "p-storefront",
    role: "agent",
    status: "idle",
    provider: "claude",
    model: "default",
    autonomy: "full",
    purpose: "Check the change",
    workKey: "adhoc:check",
    ...over,
  });

const from = (kind: ForkOrigin["kind"]): ForkOrigin => ({
  sessionId: "s-source",
  checkpoint: null,
  kind,
});

async function openPermissions(session: Session) {
  const client = createMockClient();
  const updateSession = vi.spyOn(client, "updateSession");
  const view = renderWithClient(<SessionOptions session={session} running={false} />, client);
  await waitFor(() => expect(view.queryClient.getQueryData(snapshotKey)).toBeTruthy());
  await waitFor(() =>
    expect(document.querySelector('button[data-composer-picker="model"]')).toBeTruthy(),
  );
  expect(screen.queryByRole("button", { name: "Permissions" })).toBeNull();
  fireEvent.click(
    document.querySelector('button[data-composer-picker="model"]') as HTMLButtonElement,
  );
  const trigger = await screen.findByRole("button", { name: "Permissions" });
  const label = trigger.textContent;
  fireEvent.keyDown(trigger, { key: "Enter" });
  await screen.findByTestId("permissions-menu");
  const item = (name: string) => screen.getByRole("menuitem", { name: new RegExp(`^${name}`) });
  return { label, item, updateSession };
}

describe.each(["side_chat", "review"] as const)("a %s chat stays read-only", (kind) => {
  it.each(PROVIDERS)("offers no higher permission on %s", async (provider) => {
    const { label, item, updateSession } = await openPermissions(
      agent({ provider, forkedFrom: from(kind) }),
    );

    expect(label).toContain("Read-only");
    expect(screen.getByTestId("permissions-menu").textContent).toContain(REFUSED);
    for (const level of HIGHER) {
      expect(item(level).getAttribute("aria-disabled")).toBe("true");
      fireEvent.click(item(level));
    }
    expect(updateSession).not.toHaveBeenCalled();
  });
});

describe.each(["side_chat", "review"] as const)("handing off a %s chat", (kind) => {
  const native = providers.find((p) => p.id === "claude") as ProviderInfo;
  const plain = {
    ...native,
    displayName: "Plain",
    capabilities: { ...native.capabilities, readOnly: false },
  };

  it.each(["full", "read_only"] as const)("saved as %s, asks for another agent", (autonomy) => {
    const chat = agent({ autonomy, forkedFrom: from(kind) });

    expect(handoffTargetProblem(chat, plain)).toBe(
      "Plain can't continue a read-only chat. Pick another agent.",
    );
    expect(handoffTargetProblem(chat, native)).toBeNull();
  });
});

describe("applying a project's level to open chats", () => {
  it("leaves review and side chats out", () => {
    const chats = [
      agent({ id: "normal", autonomy: "auto" }),
      agent({ id: "side", autonomy: "auto", forkedFrom: from("side_chat") }),
      agent({ id: "review", autonomy: "auto", forkedFrom: from("review") }),
    ];

    expect(sessionsKeepingLevel(chats, "p-storefront", "full").map((s) => s.id)).toEqual([
      "normal",
    ]);
  });
});
