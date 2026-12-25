import { waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { LiveEffects } from "@/components/shell/live-effects";
import { createMockClient } from "@/lib/api/mock";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

describe("Shell and page controls", () => {
  it("syncs server settings.appearance.language in LiveEffects without looping", async () => {
    const base = createMockClient();
    const client = {
      ...base,
      getSnapshot: async () => {
        const snap = await base.getSnapshot();
        return {
          ...snap,
          settings: {
            ...snap.settings,
            appearance: { ...snap.settings.appearance, language: "ko" as const },
          },
        };
      },
    };

    renderWithClient(<LiveEffects />, client, { withRouter: true });

    await waitFor(() => {
      expect(useLocaleStore.getState().language).toBe("ko");
      expect(document.documentElement.lang).toBe("ko");
    });
  });
});
