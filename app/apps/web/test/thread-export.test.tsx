import type { Session } from "@codeden/contracts";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ThreadHeader } from "@/components/thread/thread-header";
import { createMockClient } from "@/lib/api/mock";
import { makeSession } from "@/lib/api/mock/fixtures/helpers";
import { platform } from "@/lib/platform";
import { renderWithClient } from "./utils";

const sampleSession = (): Session =>
  makeSession({
    id: "s-export-1",
    projectId: "p-app",
    role: "agent",
    purpose: "Export session transcript",
    workKey: "work:s-export-1",
    title: "Export Session",
    provider: "claude",
    model: "claude-sonnet-4-5",
    status: "idle",
  });

describe("ThreadHeader full thread export (UX #5)", () => {
  it("copies and downloads full thread as JSON via exportSession", async () => {
    const user = userEvent.setup();
    const client = createMockClient();
    const exportSession = vi.fn(async () => ({
      fileName: "export-session-2026-12-08.md",
      markdown: "# Export Session\n\n## Turn 1\n\nHello\n",
      jsonFileName: "export-session-2026-12-08.json",
      json: {
        schemaVersion: 1,
        session: { id: "s-export-1" },
        turns: [{ id: "turn-1", items: [] }],
      },
    }));
    client.exportSession = exportSession;
    const writeSpy = vi.spyOn(platform, "writeClipboard").mockResolvedValue(true);

    const createObjectUrl = vi.fn(() => "blob:mock-export");
    const revokeObjectUrl = vi.fn();
    vi.stubGlobal("URL", {
      ...URL,
      createObjectURL: createObjectUrl,
      revokeObjectURL: revokeObjectUrl,
    });
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});

    try {
      renderWithClient(<ThreadHeader session={sampleSession()} running={false} />, client, {
        withRouter: true,
      });

      const moreBtn = await screen.findByRole("button", { name: "More" });
      await user.click(moreBtn);
      await user.click(await screen.findByTestId("thread-copy-json"));

      await waitFor(() => expect(exportSession).toHaveBeenCalledWith("s-export-1"));
      await waitFor(() => expect(writeSpy).toHaveBeenCalled());
      const copiedText = writeSpy.mock.calls[0]?.[0] ?? "";
      expect(JSON.parse(copiedText)).toMatchObject({
        schemaVersion: 1,
        session: { id: "s-export-1" },
      });

      await user.click(await screen.findByRole("button", { name: "More" }));
      await user.click(await screen.findByTestId("thread-download-json"));
      await waitFor(() => expect(createObjectUrl).toHaveBeenCalled());
      expect(clickSpy).toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
      writeSpy.mockRestore();
      clickSpy.mockRestore();
    }
  });
});
