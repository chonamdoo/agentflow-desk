import type { Session, StartSessionResponse } from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SessionOptions } from "@/components/composer/session-options";
import { ProviderSettings } from "@/components/settings/sections-core";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { sessions as fixtureSessions } from "@/lib/api/mock/fixtures/sessions";
import { NewSessionPage } from "@/routes/new-session";
import { useComposerStore } from "@/stores/composer";
import { useNewSessionStore } from "@/stores/new-session";
import { renderWithClient } from "./utils";

beforeEach(() => {
  localStorage.clear();
  useComposerStore.setState({ drafts: {} });
  useNewSessionStore.setState({ drafts: {}, firstMessages: {} });
});

describe("provider disable UI (#652)", () => {
  it("disables and re-enables a provider in Settings → Providers", async () => {
    const client = createMockClient();
    const update = vi.spyOn(client, "updateSettings");
    renderWithClient(<ProviderSettings />, client, { withRouter: true });

    const toggle = await screen.findByTestId("provider-toggle-opencode");
    expect(toggle.getAttribute("aria-checked")).toBe("true");

    fireEvent.click(toggle);
    await waitFor(() =>
      expect(update).toHaveBeenCalledWith({ providers: { disabled: ["opencode"] } }),
    );
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("false"));
    expect(screen.getByText("Disabled")).toBeTruthy();

    fireEvent.click(toggle);
    await waitFor(() => expect(update).toHaveBeenLastCalledWith({ providers: { disabled: [] } }));
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
  });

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
    fireEvent.change(box, { target: { value: "Build feature" } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
    expect(start.mock.calls[0]?.[0].provider).not.toBe("claude");
    expect(start.mock.calls[0]?.[0].provider).not.toBe("codex");
    expect(start.mock.calls[0]?.[0].provider).toBe("opencode");
  });

  it("does not silently send a saved explicit choice through another provider", async () => {
    const base = createMockClient();
    const start = vi.spyOn(base, "startSession");
    useNewSessionStore.getState().setChoice("p-storefront", { provider: "codex" });
    await base.updateSettings({ providers: { disabled: ["codex"] } });
    renderWithClient(<NewSessionPage projectId="p-storefront" />, base, { withRouter: true });
    await screen.findByText(/selected provider is unavailable/);
    const box = screen.getByRole<HTMLTextAreaElement>("combobox", { name: "Message" });
    fireEvent.change(box, { target: { value: "Keep this draft" } });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("Keep this draft");
    expect(start).not.toHaveBeenCalled();
  });

  it("keeps an existing session's composer working after its provider is disabled", async () => {
    const claudeSession = fixtureSessions.find(
      (s) => s.role === "agent" && s.provider === "claude",
    ) as Session;
    const client = createMockClient();
    await client.updateSettings({ providers: { disabled: ["claude", "codex"] } });
    renderWithClient(<SessionOptions session={claudeSession} running={false} />, client, {
      withRouter: true,
    });

    const trigger = await screen.findByRole("button", { name: /Claude/i });
    expect(trigger).toBeTruthy();
  });
});
