import type { StartSessionResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { NewSessionPage } from "@/routes/new-session";
import { useComposerStore } from "@/stores/composer";
import { useNewSessionStore } from "@/stores/new-session";
import { setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

describe("provider disable UI (#652)", () => {
  it("excludes disabled providers from the New session picker and falls back to an enabled provider", async () => {
    const start = vi.fn<CodeDenClient["startSession"]>(
      async (): Promise<StartSessionResponse> => ({ status: "started", sessionId: "s-new" }),
    );
    const base = createMockClient();
    await base.updateSettings({ providers: { disabled: ["claude", "codex"] } });
    renderWithClient(
      <NewSessionPage projectId="p-storefront" />,
      { ...base, startSession: start },
      {
        withRouter: true,
      },
    );

    await screen.findByTestId("new-session");
    const box = screen.getByRole("combobox", { name: "Message" });
    setComposerText(box, "Build feature");
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0].provider).not.toBe("claude");
    expect(start.mock.calls[0]?.[0].provider).not.toBe("codex");
    expect(start.mock.calls[0]?.[0].provider).toBe("opencode");
  });
});
