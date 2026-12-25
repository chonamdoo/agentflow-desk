import { act, cleanup, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import type { MentionCandidate } from "@/lib/api/types";
import { startRealtime } from "@/lib/realtime";
import { useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

interface Deferred<T> {
  readonly promise: Promise<T>;
  readonly resolve: (value: T) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function typeIntoComposer(box: HTMLTextAreaElement, value: string) {
  fireEvent.change(box, {
    target: { value, selectionStart: value.length, selectionEnd: value.length },
  });
}

describe("Composer suggestions auth isolation (#3308)", () => {
  beforeEach(() => {
    useComposerStore.setState({ drafts: {} });
    useConnectionStore.setState({
      auth: "ok",
      draftScope: null,
      accountScope: null,
      checkingDrafts: false,
      hostMode: "normal",
      disconnected: false,
    });
    useComposerDraftAuthEpoch.setState(1);
    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("evicts cached suggestion lists when auth or account changes", async () => {
    let phase: "userA" | "userB" | "userC" = "userA";
    const userBBots = deferred<Response>();
    const userBFiles = deferred<MentionCandidate[]>();
    const userBCommands = deferred<Array<{ name: string; description: string; kind: "command" }>>();
    const userCBots = deferred<Response>();
    const userCFiles = deferred<MentionCandidate[]>();
    const userCCommands = deferred<Array<{ name: string; description: string; kind: "command" }>>();

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      if (phase === "userA") {
        return new Response(
          JSON.stringify({
            bots: [
              { botId: "b-a", slug: "secret-a", displayName: "Secret Bot A", state: "active" },
            ],
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return phase === "userB" ? userBBots.promise : userCBots.promise;
    });

    const baseClient = createMockClient();
    const snapshot = await baseClient.getSnapshot();
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: vi.fn(async () => snapshot),
      searchMentions: vi.fn<CodeDenClient["searchMentions"]>(() =>
        phase === "userA"
          ? Promise.resolve([{ path: "secret-a.md", kind: "file" }])
          : phase === "userB"
            ? userBFiles.promise
            : userCFiles.promise,
      ),
      listSlashCommands: vi.fn<CodeDenClient["listSlashCommands"]>(() =>
        phase === "userA"
          ? Promise.resolve([{ name: "secret-cmd", description: "User A", kind: "command" }])
          : phase === "userB"
            ? userBCommands.promise
            : userCCommands.promise,
      ),
    };

    const { queryClient } = renderWithClient(
      <Composer
        draftKey="s-auth"
        source={{ kind: "session", sessionId: "s-auth", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const stopRealtime = startRealtime(client, queryClient);

    try {
      const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
      typeIntoComposer(box, "@");
      await screen.findByRole("option", { name: "Secret Bot A, bot" });
      await screen.findByRole("option", { name: "secret-a.md, file" });

      typeIntoComposer(box, "/");
      await screen.findByRole("option", { name: "/secret-cmd, command" });

      phase = "userB";
      act(() => {
        useConnectionStore.getState().setAuth("unauthorized");
      });
      for (const prefix of ["composer-bots", "mentions", "commands"]) {
        const stale = queryClient
          .getQueryCache()
          .findAll({ queryKey: [prefix] })
          .filter((query) => query.state.data !== undefined);
        expect(stale).toHaveLength(0);
      }

      act(() => {
        useConnectionStore.getState().setAuth("ok");
      });

      typeIntoComposer(box, "@");
      expect(screen.queryByRole("option", { name: "Secret Bot A, bot" })).toBeNull();
      expect(screen.queryByRole("option", { name: "secret-a.md, file" })).toBeNull();

      await act(async () => {
        userBBots.resolve(
          new Response(
            JSON.stringify({
              bots: [
                { botId: "b-b", slug: "public-b", displayName: "Public Bot B", state: "active" },
              ],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
        userBFiles.resolve([{ path: "public-b.md", kind: "file" }]);
        await Promise.resolve();
      });

      await screen.findByRole("option", { name: "Public Bot B, bot" });
      await screen.findByRole("option", { name: "public-b.md, file" });
      expect(screen.queryByRole("option", { name: "Secret Bot A, bot" })).toBeNull();
      expect(screen.queryByRole("option", { name: "secret-a.md, file" })).toBeNull();

      typeIntoComposer(box, "/");
      expect(screen.queryByRole("option", { name: "/secret-cmd, command" })).toBeNull();

      await act(async () => {
        userBCommands.resolve([{ name: "public-cmd", description: "User B", kind: "command" }]);
        await Promise.resolve();
      });
      await screen.findByRole("option", { name: "/public-cmd, command" });
      expect(screen.queryByRole("option", { name: "/secret-cmd, command" })).toBeNull();

      phase = "userC";
      act(() => {
        useConnectionStore.getState().setAccountScope("user-c");
      });
      for (const prefix of ["composer-bots", "mentions", "commands"]) {
        const stale = queryClient
          .getQueryCache()
          .findAll({ queryKey: [prefix] })
          .filter((query) => query.state.data !== undefined);
        expect(stale).toHaveLength(0);
      }
      expect(screen.queryByRole("option", { name: "/public-cmd, command" })).toBeNull();

      typeIntoComposer(box, "@");
      expect(screen.queryByRole("option", { name: "Public Bot B, bot" })).toBeNull();
      expect(screen.queryByRole("option", { name: "public-b.md, file" })).toBeNull();
    } finally {
      stopRealtime();
    }
  });
});
