import type { Capabilities } from "@codeden/contracts";
import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PersonalActionsPanel } from "@/components/channels/personal-actions-panel";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function makeClientWithCapabilities(items: Capabilities["items"]) {
  const base = createMockClient();
  const baseSnap = base.getSnapshot.bind(base);
  return {
    ...base,
    getSnapshot: async () => {
      const snap = await baseSnap();
      return {
        ...snap,
        capabilities: {
          schema: 1 as const,
          generatedAt: new Date().toISOString(),
          items,
        },
      };
    },
  };
}

describe("Wave 3 capability gates", () => {
  it("blocks personal actions when personal_assist.action is absent", async () => {
    const client = makeClientWithCapabilities({});
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    renderWithClient(<PersonalActionsPanel />, client);
    await screen.findByTestId("personal-actions-unavailable");
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});
