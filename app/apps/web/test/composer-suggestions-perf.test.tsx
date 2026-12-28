import type { SlashCommand } from "@codeden/contracts";
import { act, cleanup, fireEvent, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import type { MentionCandidate } from "@/lib/api/types";
import { startRealtime } from "@/lib/realtime";
import { useComposerStore } from "@/stores/composer";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { readComposerText, setComposerText } from "./composer-test-helpers";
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

function botsResponse(rows: Array<{ botId: string; slug: string; displayName: string }>) {
  return new Response(
    JSON.stringify({
      bots: rows.map((row) => ({ ...row, state: "active" })),
    }),
    { status: 200, headers: { "content-type": "application/json" } },
  );
}

function requestUrl(input: RequestInfo | URL): string {
  return typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
}

function typeIntoComposer(box: HTMLElement, value: string) {
  setComposerText(box, value, { start: value.length, end: value.length });
}

async function flushTimers(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

function createStaticClient(overrides: Partial<CodeDenClient>): CodeDenClient {
  return {
    ...createMockClient(),
    subscribe: () => () => {},
    onConnectionChange: () => () => {},
    ...overrides,
  };
}

describe("Composer suggestions behavior and auth isolation (#3308)", () => {
  beforeEach(() => {
    useComposerStore.setState({ drafts: {} });
    useConnectionStore.setState({
      auth: "ok",
      draftScope: null,
      accountScope: null,
      checkingDrafts: false,
      viewOnly: false,
      hostMode: "normal",
      disconnected: false,
    });
    useComposerDraftAuthEpoch.setState(1);
    act(() => {
      useLocaleStore.getState().setLanguage("en");
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("shows cached lists immediately and updates changed items after stale", async () => {
    vi.useFakeTimers();
    const secondBots = deferred<Response>();
    const secondCommands = deferred<SlashCommand[]>();
    let botsCall = 0;
    let commandsCall = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      botsCall += 1;
      if (botsCall === 1) {
        return botsResponse([
          { botId: "b-alpha", slug: "alpha-bot", displayName: "Alpha Bot" },
          { botId: "b-beta", slug: "beta-bot", displayName: "Beta Bot" },
        ]);
      }
      return secondBots.promise;
    });

    const listSlashCommands = vi.fn<CodeDenClient["listSlashCommands"]>(() => {
      commandsCall += 1;
      if (commandsCall === 1) {
        return Promise.resolve([
          { name: "compact", description: "Compact", kind: "command" },
          { name: "status", description: "Status", kind: "command" },
        ]);
      }
      return secondCommands.promise;
    });

    const client = createStaticClient({
      searchMentions: vi.fn<CodeDenClient["searchMentions"]>(async () => []),
      listSlashCommands,
    });

    renderWithClient(
      <Composer
        draftKey="s-cache"
        source={{ kind: "session", sessionId: "s-cache", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();
    expect(screen.getByRole("option", { name: "Alpha Bot, bot" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "Beta Bot, bot" })).toBeTruthy();
    expect(botsCall).toBe(1);

    typeIntoComposer(box, "/");
    await flushTimers();
    expect(screen.getByRole("option", { name: "/compact, command" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "/status, command" })).toBeTruthy();
    expect(commandsCall).toBe(1);

    await flushTimers(60_001);

    typeIntoComposer(box, "@");
    await flushTimers();
    expect(botsCall).toBe(2);
    expect(screen.getByRole("option", { name: "Alpha Bot, bot" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "Beta Bot, bot" })).toBeTruthy();

    await act(async () => {
      secondBots.resolve(
        botsResponse([
          { botId: "b-alpha", slug: "alpha-bot", displayName: "Alpha Bot" },
          { botId: "b-gamma", slug: "gamma-bot", displayName: "Gamma Bot" },
        ]),
      );
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByRole("option", { name: "Alpha Bot, bot" })).toBeTruthy();
    expect(screen.queryByRole("option", { name: "Beta Bot, bot" })).toBeNull();
    expect(screen.getByRole("option", { name: "Gamma Bot, bot" })).toBeTruthy();

    typeIntoComposer(box, "/");
    await flushTimers();
    expect(commandsCall).toBe(2);
    expect(screen.getByRole("option", { name: "/compact, command" })).toBeTruthy();
    expect(screen.getByRole("option", { name: "/status, command" })).toBeTruthy();

    await act(async () => {
      secondCommands.resolve([
        { name: "compact", description: "Compact", kind: "command" },
        { name: "help", description: "Help", kind: "command" },
      ]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByRole("option", { name: "/compact, command" })).toBeTruthy();
    expect(screen.queryByRole("option", { name: "/status, command" })).toBeNull();
    expect(screen.getByRole("option", { name: "/help, command" })).toBeTruthy();
  });

  it("shows bots while /files is pending and keeps selected bot row", async () => {
    vi.useFakeTimers();
    const filesDeferred = deferred<MentionCandidate[]>();

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      return botsResponse([
        { botId: "b-alpha", slug: "alpha-bot", displayName: "Alpha Bot" },
        { botId: "b-beta", slug: "beta-bot", displayName: "Beta Bot" },
      ]);
    });

    const searchMentions = vi.fn<CodeDenClient["searchMentions"]>(() => filesDeferred.promise);
    const client = createStaticClient({ searchMentions });

    renderWithClient(
      <Composer
        draftKey="s-order"
        source={{ kind: "session", sessionId: "s-order", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();

    const listbox = screen.getByRole("listbox");
    const alphaOption = within(listbox).getByRole("option", { name: "Alpha Bot, bot" });
    const betaOption = within(listbox).getByRole("option", { name: "Beta Bot, bot" });
    expect(searchMentions).toHaveBeenCalledTimes(1);
    expect(within(listbox).queryByRole("option", { name: "README.md, file" })).toBeNull();

    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(betaOption.id);
    expect(betaOption.getAttribute("aria-selected")).toBe("true");

    await act(async () => {
      filesDeferred.resolve([{ path: "README.md", kind: "file" }]);
      await vi.advanceTimersByTimeAsync(0);
    });

    const readmeOption = within(listbox).getByRole("option", { name: "README.md, file" });
    expect(
      within(listbox)
        .getAllByRole("option")
        .map((el) => el.id),
    ).toEqual([alphaOption.id, betaOption.id, readmeOption.id]);
    expect(box.getAttribute("aria-activedescendant")).toBe(betaOption.id);
    expect(betaOption.getAttribute("aria-selected")).toBe("true");
  });

  it("shows loading instead of no matches while waiting for late file results", async () => {
    vi.useFakeTimers();
    const calls: Array<{
      query: string;
      pending: Deferred<MentionCandidate[]>;
    }> = [];
    const searchProjectMentions = vi.fn<CodeDenClient["searchProjectMentions"]>(
      (_projectId, query) => {
        const pending = deferred<MentionCandidate[]>();
        calls.push({ query, pending });
        return pending.promise;
      },
    );
    const client = createStaticClient({ searchProjectMentions });

    renderWithClient(
      <Composer
        draftKey="p-loading"
        source={{ kind: "project", projectId: "p-loading", provider: "fake" }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();

    const listbox = screen.getByRole("listbox");
    expect(within(listbox).getByText("Loading…")).toBeTruthy();
    expect(within(listbox).queryByText("No matches")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");

    await act(async () => {
      calls[0]?.pending.resolve([{ path: "README.md", kind: "file" }]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(within(listbox).getByRole("option", { name: "README.md, file" })).toBeTruthy();

    typeIntoComposer(box, "@readmx");
    await flushTimers();
    expect(within(listbox).getByText("Loading…")).toBeTruthy();
    expect(within(listbox).queryByText("No matches")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");

    await flushTimers(120);
    expect(calls).toHaveLength(2);
    expect(calls[1]?.query).toBe("readmx");
    expect(within(listbox).getByText("Loading…")).toBeTruthy();
    expect(within(listbox).queryByText("No matches")).toBeNull();

    await act(async () => {
      calls[1]?.pending.resolve([]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(within(listbox).queryByText("Loading…")).toBeNull();
    expect(within(listbox).getByText("No matches")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("No matches for @readmx");
  });

  it("keeps initially highlighted file when bots arrive later and inserts it on Enter", async () => {
    vi.useFakeTimers();
    const botsDeferred = deferred<Response>();
    const filesDeferred = deferred<MentionCandidate[]>();

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      return botsDeferred.promise;
    });

    const searchMentions = vi.fn<CodeDenClient["searchMentions"]>(() => filesDeferred.promise);
    const client = createStaticClient({ searchMentions });

    renderWithClient(
      <Composer
        draftKey="s-files-first"
        source={{ kind: "session", sessionId: "s-files-first", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();

    await act(async () => {
      filesDeferred.resolve([{ path: "README.md", kind: "file" }]);
      await vi.advanceTimersByTimeAsync(0);
    });

    const listbox = screen.getByRole("listbox");
    const readmeOption = within(listbox).getByRole("option", { name: "README.md, file" });
    expect(box.getAttribute("aria-activedescendant")).toBe(readmeOption.id);
    expect(readmeOption.getAttribute("aria-selected")).toBe("true");

    await act(async () => {
      botsDeferred.resolve(
        botsResponse([
          { botId: "b-alpha", slug: "alpha-bot", displayName: "Alpha Bot" },
          { botId: "b-beta", slug: "beta-bot", displayName: "Beta Bot" },
        ]),
      );
      await vi.advanceTimersByTimeAsync(0);
    });

    const alphaOption = within(listbox).getByRole("option", { name: "Alpha Bot, bot" });
    const betaOption = within(listbox).getByRole("option", { name: "Beta Bot, bot" });
    const alphaId = alphaOption.id;
    expect(
      within(listbox)
        .getAllByRole("option")
        .map((el) => el.id),
    ).toEqual([alphaId, betaOption.id, readmeOption.id]);
    expect(box.getAttribute("aria-activedescendant")).toBe(readmeOption.id);
    expect(readmeOption.getAttribute("aria-selected")).toBe("true");
    expect(alphaOption.getAttribute("aria-selected")).toBe("false");

    fireEvent.keyDown(box, { key: "Enter" });
    expect(readComposerText(box)).toBe("@README.md ");

    typeIntoComposer(box, "@");
    await flushTimers();
    const reopenedFirst = within(screen.getByRole("listbox")).getAllByRole("option")[0];
    expect(reopenedFirst?.id).toBe(alphaId);
    expect(box.getAttribute("aria-activedescendant")).toBe(alphaId);
  });

  it("moves the highlight to the best command when commands arrive late", async () => {
    vi.useFakeTimers();
    type Commands = Awaited<ReturnType<NonNullable<CodeDenClient["listGlobalSlashCommands"]>>>;
    const commands = deferred<Commands>();
    const client = createStaticClient({ listGlobalSlashCommands: () => commands.promise });
    renderWithClient(
      <Composer
        draftKey="s-commands-late"
        source={{
          kind: "role",
          role: "orchestrator",
          projectId: null,
          provider: "brand-new-local",
        }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "/d");
    await flushTimers();
    expect(within(screen.getByRole("listbox")).queryAllByRole("option")).toHaveLength(0);
    expect(within(screen.getByRole("listbox")).getByText("Loading…")).toBeTruthy();

    await act(async () => {
      commands.resolve([{ name: "deploy", description: "Deploy", kind: "command" }]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(within(screen.getByRole("listbox")).getAllByRole("option")).toHaveLength(1);
    fireEvent.keyDown(box, { key: "Enter" });
    expect(readComposerText(box)).toBe("/deploy ");
  });

  it("starts from the first row when the menu closes, reopens or the query changes", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      return botsResponse([
        { botId: "b-alpha", slug: "alpha-bot", displayName: "Alpha Bot" },
        { botId: "b-beta", slug: "beta-bot", displayName: "Beta Bot" },
      ]);
    });
    const client = createStaticClient({
      searchMentions: vi.fn<CodeDenClient["searchMentions"]>(async () => []),
    });

    renderWithClient(
      <Composer
        draftKey="s-reopen"
        source={{ kind: "session", sessionId: "s-reopen", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    const open = async (value: string) => {
      typeIntoComposer(box, value);
      await flushTimers(120);
    };
    const first = () => screen.getAllByRole("option")[0]?.id;
    const active = () => box.getAttribute("aria-activedescendant");

    for (const [start, between, again] of [
      ["@", "", "@"],
      ["@", "@beta-bot @", "@beta-bot @"],
      ["@b", "@bo", "@b"],
    ] as const) {
      await open(start);
      expect(active(), start).toBe(first());
      fireEvent.keyDown(box, { key: "ArrowDown" });
      expect(active(), `${start} moved`).not.toBe(first());
      await open(between);
      await open(again);
      expect(active(), `${start} then ${again}`).toBe(first());
    }
  });

  it("aborts prior request within 120ms and stays loading on empty filter", async () => {
    vi.useFakeTimers();
    const calls: Array<{
      query: string;
      signal: AbortSignal | undefined;
      pending: Deferred<MentionCandidate[]>;
    }> = [];
    const searchProjectMentions = vi.fn<CodeDenClient["searchProjectMentions"]>(
      (_projectId, query, signal) => {
        const pending = deferred<MentionCandidate[]>();
        calls.push({ query, signal, pending });
        return pending.promise;
      },
    );

    const client = createStaticClient({ searchProjectMentions });

    renderWithClient(
      <Composer
        draftKey="p-debounce"
        source={{ kind: "project", projectId: "p-debounce", provider: "fake" }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();
    expect(calls).toHaveLength(1);
    expect(calls[0]?.query).toBe("");
    expect(calls[0]?.signal?.aborted).toBe(false);

    for (const next of ["@r", "@re", "@rea", "@read", "@readm"]) {
      await flushTimers(20);
      typeIntoComposer(box, next);
    }
    await flushTimers(119);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.signal?.aborted).toBe(true);

    await flushTimers(1);
    expect(calls).toHaveLength(2);
    expect(calls[1]?.query).toBe("readm");
    expect(calls[1]?.signal?.aborted).toBe(false);

    await act(async () => {
      calls[1]?.pending.resolve([{ path: "README.md", kind: "file" }]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByRole("option", { name: "README.md, file" })).toBeTruthy();

    typeIntoComposer(box, "@readmx");
    await flushTimers();
    expect(screen.queryByRole("option", { name: "README.md, file" })).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");

    await flushTimers(120);
    expect(calls).toHaveLength(3);
    expect(calls[2]?.query).toBe("readmx");

    await act(async () => {
      calls[2]?.pending.resolve([]);
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(screen.getByRole("status").textContent).toBe("No matches for @readmx");
  });

  it("skips prefetch on focusOnMount and viewOnly, and prefetches once on user click", async () => {
    vi.useFakeTimers();
    let botsFetchCount = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      botsFetchCount += 1;
      return botsResponse([{ botId: "b-1", slug: "one", displayName: "One Bot" }]);
    });

    const listSlashCommands = vi.fn<CodeDenClient["listSlashCommands"]>(async () => [
      { name: "compact", description: "Compact", kind: "command" },
    ]);
    const client = createStaticClient({ listSlashCommands });

    renderWithClient(
      <Composer
        focusOnMount
        draftKey="s-prefetch"
        source={{ kind: "session", sessionId: "s-prefetch", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    expect(document.activeElement).toBe(box);
    await flushTimers();
    expect(botsFetchCount).toBe(0);
    expect(listSlashCommands).toHaveBeenCalledTimes(0);

    act(() => {
      useConnectionStore.setState({ viewOnly: true });
    });
    fireEvent.pointerDown(box);
    fireEvent.blur(box);
    fireEvent.focus(box);
    fireEvent.click(box);
    await flushTimers();
    expect(botsFetchCount).toBe(0);
    expect(listSlashCommands).toHaveBeenCalledTimes(0);

    act(() => {
      useConnectionStore.setState({ viewOnly: false, checkingDrafts: true });
    });
    fireEvent.pointerDown(box);
    fireEvent.click(box);
    await flushTimers();
    expect(botsFetchCount).toBe(0);
    expect(listSlashCommands).toHaveBeenCalledTimes(0);

    act(() => {
      useConnectionStore.setState({ checkingDrafts: false });
    });
    fireEvent.pointerDown(box);
    fireEvent.click(box);
    await flushTimers();
    expect(botsFetchCount).toBe(1);
    expect(listSlashCommands).toHaveBeenCalledTimes(1);
  });

  it("never reuses one login's file list for another login", async () => {
    const answer = (name: string) =>
      Response.json({
        root: "/work",
        entries: [{ path: name, name, kind: "file", sizeBytes: 1 }],
        truncated: false,
      });
    const replies: Array<() => Response | Promise<Response>> = [];
    const fetched = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const next = replies.shift();
      if (!next) throw new Error("Unexpected file request");
      return next();
    });
    const client = createHttpClient("http://desk.test");
    const paths = async () => (await client.searchMentions("s-1", "")).map((m) => m.path);

    replies.push(() => answer("a.md"));
    expect(await paths()).toEqual(["a.md"]);
    expect(await paths()).toEqual(["a.md"]);
    expect(fetched).toHaveBeenCalledTimes(1);

    useConnectionStore.setState({ accountScope: "account-b" });
    replies.push(() => answer("b.md"));
    expect(await paths()).toEqual(["b.md"]);

    useComposerDraftAuthEpoch.setState(2);
    const slow = deferred<Response>();
    replies.push(() => slow.promise);
    const pending = paths();
    useComposerDraftAuthEpoch.setState(3);
    slow.resolve(answer("late.md"));
    await pending;
    replies.push(() => answer("c.md"));
    expect(await paths()).toEqual(["c.md"]);

    replies.push(() => Response.json({ error: "unauthorized" }, { status: 401 }));
    await expect(client.searchMentions("s-2", "")).rejects.toThrow();
    useConnectionStore.setState({ auth: "ok", accountScope: "account-b" });
    replies.push(() => answer("d.md"));
    expect(await paths()).toEqual(["d.md"]);
  });

  it("hides stale bots on 401/403 after 60s and clears caches on auth change", async () => {
    const baseClient = createMockClient();
    const snapshot = await baseClient.getSnapshot();
    vi.useFakeTimers();
    let botsMode: "okA" | "401" | "okB" | "403" = "okA";
    let phase: "userA" | "userB" | "userC" = "userA";

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      if (botsMode === "401") {
        return new Response(JSON.stringify({ error: "unauthorized" }), {
          status: 401,
          headers: { "content-type": "application/json" },
        });
      }
      if (botsMode === "403") {
        return new Response(JSON.stringify({ error: "forbidden" }), {
          status: 403,
          headers: { "content-type": "application/json" },
        });
      }
      if (botsMode === "okA") {
        return botsResponse([{ botId: "b-a", slug: "secret-a", displayName: "Secret Bot A" }]);
      }
      return botsResponse([{ botId: "b-b", slug: "public-b", displayName: "Public Bot B" }]);
    });

    const client = createStaticClient({
      getSnapshot: vi.fn(async () => snapshot),
      searchMentions: vi.fn<CodeDenClient["searchMentions"]>(async () =>
        phase === "userA"
          ? [{ path: "secret-a.md", kind: "file" }]
          : phase === "userB"
            ? [{ path: "public-b.md", kind: "file" }]
            : [{ path: "public-c.md", kind: "file" }],
      ),
      listSlashCommands: vi.fn<CodeDenClient["listSlashCommands"]>(async () =>
        phase === "userA"
          ? [{ name: "secret-cmd", description: "User A", kind: "command" }]
          : phase === "userB"
            ? [{ name: "public-cmd", description: "User B", kind: "command" }]
            : [{ name: "public-c-cmd", description: "User C", kind: "command" }],
      ),
    });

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
      await flushTimers();
      expect(screen.getByRole("option", { name: "Secret Bot A, bot" })).toBeTruthy();
      expect(screen.getByRole("option", { name: "secret-a.md, file" })).toBeTruthy();

      typeIntoComposer(box, "/");
      await flushTimers();
      expect(screen.getByRole("option", { name: "/secret-cmd, command" })).toBeTruthy();

      botsMode = "401";
      phase = "userB";
      await flushTimers(60_001);
      typeIntoComposer(box, "@");
      await flushTimers();
      expect(useConnectionStore.getState().auth).toBe("unauthorized");
      expect(screen.queryByRole("option", { name: "Secret Bot A, bot" })).toBeNull();
      expect(screen.queryByRole("option", { name: "secret-a.md, file" })).toBeNull();
      for (const prefix of ["composer-bots", "mentions", "commands"]) {
        const stale = queryClient
          .getQueryCache()
          .findAll({ queryKey: [prefix] })
          .filter((query) => query.state.data !== undefined);
        expect(stale).toHaveLength(0);
      }

      botsMode = "okB";
      act(() => {
        useConnectionStore.getState().setAuth("ok");
      });
      typeIntoComposer(box, "@");
      await flushTimers();
      expect(screen.getByRole("option", { name: "Public Bot B, bot" })).toBeTruthy();
      expect(screen.getByRole("option", { name: "public-b.md, file" })).toBeTruthy();

      typeIntoComposer(box, "/");
      await flushTimers();
      expect(screen.getByRole("option", { name: "/public-cmd, command" })).toBeTruthy();

      botsMode = "403";
      await flushTimers(60_001);
      typeIntoComposer(box, "@");
      await flushTimers();
      expect(useConnectionStore.getState().auth).toBe("ok");
      expect(screen.queryByRole("option", { name: "Public Bot B, bot" })).toBeNull();

      botsMode = "okB";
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
      expect(screen.queryByRole("option", { name: "public-b.md, file" })).toBeNull();
      await flushTimers();
      expect(screen.getByRole("option", { name: "public-c.md, file" })).toBeTruthy();
    } finally {
      stopRealtime();
    }
  });

  it("handles unseen provider brand-new-local with empty bots and empty commands", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      return botsResponse([]);
    });

    const listGlobalSlashCommands = vi.fn<NonNullable<CodeDenClient["listGlobalSlashCommands"]>>(
      async () => [],
    );
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(
      async () => [],
    );
    const client = createStaticClient({
      listGlobalSlashCommands,
      listProjectSlashCommands,
      searchProjectMentions: vi.fn<CodeDenClient["searchProjectMentions"]>(async () => []),
    });

    const roleView = renderWithClient(
      <Composer
        draftKey="role-new"
        source={{
          kind: "role",
          role: "orchestrator",
          projectId: null,
          provider: "brand-new-local",
        }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const roleBox = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(roleBox, "@");
    await flushTimers();
    expect(within(screen.getByRole("listbox")).queryAllByRole("option")).toHaveLength(0);
    expect(screen.getByRole("status").textContent).toBe("No matches");

    typeIntoComposer(roleBox, "/");
    await flushTimers();
    expect(listGlobalSlashCommands).toHaveBeenCalledWith(
      "brand-new-local",
      expect.any(AbortSignal),
    );
    expect(
      within(screen.getByRole("listbox"))
        .getAllByRole("option")
        .map((el) => el.getAttribute("aria-label")),
    ).toEqual(["/btw, command", "/side, command"]);
    roleView.unmount();

    renderWithClient(
      <Composer
        draftKey="proj-new"
        source={{ kind: "project", projectId: "p-new", provider: "brand-new-local" }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const projectBox = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(projectBox, "/");
    await flushTimers();
    expect(listProjectSlashCommands).toHaveBeenCalledWith(
      "p-new",
      "brand-new-local",
      expect.any(AbortSignal),
    );
    expect(within(screen.getByRole("listbox")).queryAllByRole("option")).toHaveLength(0);
    expect(screen.getByRole("status").textContent).toBe("No matches");
  });

  it("keeps the selected file visible when 6+ bots arrive late and does not pin highlight to placeholder data after deleting", async () => {
    vi.useFakeTimers();
    const botsDeferred = deferred<Response>();
    const filesDeferred = deferred<MentionCandidate[]>();
    const narrowerFiles = deferred<MentionCandidate[]>();
    let mentionCall = 0;
    const observers = new Map<Element, () => void>();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(private readonly notify: () => void) {}
        observe(target: Element) {
          observers.set(target, this.notify);
        }
        unobserve() {}
        disconnect() {}
      },
    );

    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.getAttribute("role") === "listbox" ? 288 : 48;
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.getAttribute("role") === "listbox") {
        return {
          top: 100,
          bottom: 388,
          left: 0,
          right: 300,
          width: 300,
          height: 288,
          x: 0,
          y: 100,
          toJSON: () => ({}),
        } as DOMRect;
      }
      if (this.getAttribute("role") === "option") {
        const index = Number(this.getAttribute("data-index") ?? 0);
        const list = this.closest('[role="listbox"]');
        const scrollTop = list instanceof HTMLElement ? list.scrollTop : 0;
        const top = 100 + index * 48 - scrollTop;
        return {
          top,
          bottom: top + 48,
          left: 0,
          right: 300,
          width: 300,
          height: 48,
          x: 0,
          y: top,
          toJSON: () => ({}),
        } as DOMRect;
      }
      return {
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
        width: 0,
        height: 0,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      } as DOMRect;
    });

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (!url.endsWith("/api/bots")) throw new Error(`Unexpected fetch: ${url}`);
      return botsDeferred.promise;
    });

    const searchMentions = vi.fn<CodeDenClient["searchMentions"]>(() => {
      mentionCall += 1;
      if (mentionCall === 1) return filesDeferred.promise;
      if (mentionCall === 2) return Promise.resolve([{ path: "README.md", kind: "file" }]);
      return narrowerFiles.promise;
    });
    const client = createStaticClient({ searchMentions });

    renderWithClient(
      <Composer
        draftKey="s-scroll-and-placeholder"
        source={{ kind: "session", sessionId: "s-scroll-and-placeholder", homeMentions: true }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@");
    await flushTimers();

    await act(async () => {
      filesDeferred.resolve([
        { path: "README.md", kind: "file" },
        ...Array.from({ length: 7 }, (_, i) => ({ path: `file-${i}.ts`, kind: "file" as const })),
      ]);
      await vi.advanceTimersByTimeAsync(0);
    });

    const listbox = screen.getByRole("listbox");
    const readmeOption = within(listbox).getByRole("option", { name: "README.md, file" });
    expect(readmeOption.getAttribute("aria-selected")).toBe("true");
    expect(listbox.scrollTop).toBe(0);

    await act(async () => {
      botsDeferred.resolve(
        botsResponse(
          Array.from({ length: 7 }, (_, i) => ({
            botId: `b-${i}`,
            slug: `bot-${i}`,
            displayName: `Bot ${i}`,
          })),
        ),
      );
      await vi.advanceTimersByTimeAsync(0);
    });

    expect(readmeOption.getAttribute("aria-selected")).toBe("true");
    expect(readmeOption.getAttribute("data-index")).toBe("7");
    const content = listbox.firstElementChild;
    if (!content) throw new Error("no list content");
    observers.get(content)?.();
    expect(listbox.scrollTop).toBeGreaterThanOrEqual(96);

    typeIntoComposer(box, "@readme");
    await flushTimers(120);
    expect(within(listbox).getByRole("option", { name: "README.md, file" })).toBeTruthy();

    typeIntoComposer(box, "@readm");
    await flushTimers(120);
    expect(mentionCall).toBe(3);

    await act(async () => {
      narrowerFiles.resolve([
        { path: "ALPHA-readm.md", kind: "file" },
        { path: "README.md", kind: "file" },
      ]);
      await vi.advanceTimersByTimeAsync(0);
    });

    const alphaOption = within(listbox).getByRole("option", { name: "ALPHA-readm.md, file" });
    expect(alphaOption.getAttribute("aria-selected")).toBe("true");
    expect(box.getAttribute("aria-activedescendant")).toBe(alphaOption.id);
  });

  it("enables @bot mention autocomplete for general project sources without git repo gating", async () => {
    vi.useFakeTimers();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = requestUrl(input);
      if (url.endsWith("/api/bots")) {
        return botsResponse([{ botId: "bot-writer", slug: "writer", displayName: "Writer" }]);
      }
      throw new Error(`Unexpected fetch: ${url}`);
    });
    const searchProjectMentions = vi.fn<CodeDenClient["searchProjectMentions"]>(async () => []);
    const client = createStaticClient({ searchProjectMentions });

    renderWithClient(
      <Composer
        draftKey="general-proj-draft"
        source={{
          kind: "project",
          projectId: "proj-general",
          provider: "brand-new-local",
          allowBots: true,
        }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );

    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    typeIntoComposer(box, "@wri");
    await flushTimers();

    const listbox = screen.getByRole("listbox");
    expect(within(listbox).getByRole("option", { name: "Writer, bot" })).toBeTruthy();
  });
});
