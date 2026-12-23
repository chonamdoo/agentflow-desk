import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { StopAllDialog } from "@/components/shell/stop-all-dialog";
import { createMockClient } from "@/lib/api/mock";
import { useUiStore } from "@/stores/ui";
import { renderWithClient } from "./utils";

afterEach(() => {
  useUiStore.setState({ stopAllOpen: false });
  vi.unstubAllGlobals();
});

describe("stop all on any provider", () => {
  it.each(["claude", "codex", "agy", "acme"])(
    "says what stops and stops while a %s chat is running",
    async (provider) => {
      const bodies: Array<{ active: boolean }> = [];
      vi.stubGlobal(
        "fetch",
        vi.fn(async (url: string, init?: RequestInit) => {
          if (url.endsWith("/api/bots/estop")) {
            bodies.push(JSON.parse(String(init?.body)) as { active: boolean });
            return Response.json({ estop: true, estopEpoch: 1 });
          }
          return Response.json({ bots: [] });
        }),
      );
      const client = createMockClient();
      const snapshot = await client.getSnapshot();
      client.getSnapshot = async () => ({
        ...snapshot,
        sessions: snapshot.sessions.map((session) => ({
          ...session,
          provider,
          status: "running" as const,
        })),
      });
      useUiStore.setState({ stopAllOpen: true });
      renderWithClient(<StopAllDialog live={false} />, client);

      const dialog = await screen.findByTestId("ambient-estop-dialog");
      expect(within(dialog).getByText("Bots")).toBeTruthy();
      expect(within(dialog).getByText("Schedules")).toBeTruthy();
      expect(dialog.textContent).toContain("Answers in chats you started");
      fireEvent.click(within(dialog).getByTestId("ambient-estop-confirm"));
      await waitFor(() => expect(bodies.map((body) => body.active)).toEqual([true]));
    },
  );
});
