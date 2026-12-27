import type { Session, SnapshotProviderDescriptor } from "@codeden/contracts";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Composer, SessionComposer } from "@/components/composer/composer";
import {
  COMPACT_FOCUS_MAX_BYTES,
  isReservedSlashCommand,
  isSafeSkillSlug,
  isSafeSlashCommandName,
  isValidSlashCommandEntryShape,
  measureCompactFocusBytes,
  normalizeSlashCommandProvider,
  parseCompactSlashDraft,
  RESERVED_SLASH_COMMANDS,
} from "@/components/composer/slash-command-compat";
import { rankCommands } from "@/components/composer/trigger";
import { type SuggestionSource, useSuggestions } from "@/components/composer/use-suggestions";
import { ClientProvider } from "@/lib/api";
import type { CodeDenClient } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function makeProvider(
  id: string,
  aliases: string[] = [],
  compact = true,
): SnapshotProviderDescriptor {
  return {
    id,
    displayName: id,
    aliases,
    installed: true,
    loginCommand: `${id} login`,
    loginDeferredToSession: false,
    supportsMultiAccount: true,
    supportsConcurrentMultiAccount: true,
    supportsIndividualLogout: true,
    authModes: ["host_cli_login"],
    capabilities: { compact, steer: false },
    models: [],
  } as unknown as SnapshotProviderDescriptor;
}

const TEST_PROJECT = {
  id: "proj-1",
  name: "Proj 1",
  path: "/tmp/proj-1",
  archivedAt: null,
  killSwitch: false,
};

function makeSession(id: string, provider: string): Session {
  return {
    id,
    projectId: "proj-1",
    role: "agent",
    title: "Slash test session",
    provider,
    model: null,
    effort: null,
    status: "idle",
    autonomy: "auto",
    scope: {},
    resumeToken: "tok-1",
    createdAt: "2026-12-27T00:00:00.000Z",
    updatedAt: "2026-12-27T00:00:00.000Z",
  } as unknown as Session;
}

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  act(() => useLocaleStore.getState().setLanguage("en"));
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useConnectionStore.setState({ viewOnly: false, hostMode: "normal" });
});

async function renderCompactComposer({
  sessionId,
  sessionProvider = "codex",
  compact = true,
  onSendSuccess,
  onMessageSent,
}: {
  sessionId: string;
  sessionProvider?: string;
  compact?: boolean;
  onSendSuccess?: (projectId: string | null) => void;
  onMessageSent?: () => void;
}) {
  const compactSession = vi.fn<CodeDenClient["compactSession"]>(async () => ({
    status: "idle" as const,
  }));
  const client: CodeDenClient = { ...createMockClient(), compactSession };
  const view = renderWithClient(
    <SessionComposer
      session={makeSession(sessionId, sessionProvider)}
      running={false}
      onSendSuccess={onSendSuccess}
      onMessageSent={onMessageSent}
    />,
    client,
    { withRouter: true },
  );
  const descriptor = makeProvider(
    normalizeSlashCommandProvider(sessionProvider) ?? sessionProvider,
    [],
    compact,
  );
  act(() => {
    view.queryClient.setQueryData(snapshotKey, {
      runner: { providers: [descriptor] },
      projects: [TEST_PROJECT],
      settings: { voice: { dictation: { engine: "browser", language: null } } },
    });
  });
  const box = (await screen.findByRole("combobox", { name: "Message" })) as HTMLTextAreaElement;
  const submit = (text: string) => {
    fireEvent.change(box, { target: { value: text, selectionStart: text.length } });
    fireEvent.keyDown(box, { key: "Enter" });
  };
  return { compactSession, submit, box };
}

describe("slash command validation parity (slash_skill.rs)", () => {
  it("blocks all 7 reserved command heads, empty segments, illegal chars, and oversized segments", () => {
    expect(RESERVED_SLASH_COMMANDS).toEqual([
      "compact",
      "restore",
      "btw",
      "side",
      "side-chat",
      "skill",
      "dry-run",
    ]);
    for (const reserved of RESERVED_SLASH_COMMANDS) {
      expect(isReservedSlashCommand(reserved)).toBe(true);
      expect(isReservedSlashCommand(`${reserved.toUpperCase()}:nested`)).toBe(true);
      expect(isSafeSlashCommandName(reserved)).toBe(false);
    }
    expect(isSafeSkillSlug("a".repeat(64))).toBe(true);
    expect(isSafeSkillSlug("a".repeat(65))).toBe(false);
    expect(isSafeSkillSlug("ok_slug-123")).toBe(true);
    expect(isSafeSkillSlug("")).toBe(false);
    expect(isSafeSkillSlug("bad.slug")).toBe(false);
    expect(isSafeSkillSlug("bad/slug")).toBe(false);

    expect(isSafeSlashCommandName("ops:project-check")).toBe(true);
    expect(isSafeSlashCommandName(`${"a".repeat(64)}:${"b".repeat(63)}`)).toBe(true);
    expect(isSafeSlashCommandName(`${"a".repeat(64)}:${"b".repeat(64)}`)).toBe(false);
    expect(isSafeSlashCommandName("ops::check")).toBe(false);
    expect(isSafeSlashCommandName(":check")).toBe(false);
    expect(isSafeSlashCommandName("ops:")).toBe(false);
    expect(isSafeSlashCommandName("ops:bad.name")).toBe(false);

    expect(isValidSlashCommandEntryShape({ name: "compact", kind: "command" })).toBe(true);
    expect(isValidSlashCommandEntryShape({ name: "btw", kind: "command" })).toBe(true);
    expect(isValidSlashCommandEntryShape({ name: "skill", kind: "command" })).toBe(false);
    expect(isValidSlashCommandEntryShape({ name: "skill:", kind: "skill" })).toBe(false);
    expect(isValidSlashCommandEntryShape({ name: "ops:project-check", kind: "command" })).toBe(
      true,
    );
    expect(isValidSlashCommandEntryShape({ name: "ops::check", kind: "command" })).toBe(false);
    expect(isValidSlashCommandEntryShape({ name: "a".repeat(65), kind: "skill" })).toBe(false);
  });

  it("normalizes official aliases and arbitrary future descriptor aliases without hardcoding", () => {
    const descriptors = [
      makeProvider("claude", ["claude-code"]),
      makeProvider("agy", ["antigravity"]),
      makeProvider("future-provider-z", ["future-z-alias"]),
    ];
    expect(normalizeSlashCommandProvider("claude-code", descriptors)).toBe("claude");
    expect(normalizeSlashCommandProvider("  CLAUDE-CODE ", descriptors)).toBe("claude");
    expect(normalizeSlashCommandProvider("antigravity", descriptors)).toBe("agy");
    expect(normalizeSlashCommandProvider("future-z-alias", descriptors)).toBe("future-provider-z");
    expect(normalizeSlashCommandProvider("claude-code", [])).toBe("claude");
    expect(normalizeSlashCommandProvider("antigravity", [])).toBe("agy");
    expect(normalizeSlashCommandProvider("brand-new-provider", [])).toBe("brand-new-provider");
    expect(normalizeSlashCommandProvider("   ", descriptors)).toBeNull();
  });

  it("filters /skill:l and /l strictly by prefix so non-matching skills are excluded", () => {
    const entries = [
      { name: "lint", kind: "skill" },
      { name: "skill:local-check", kind: "skill" },
      { name: "alpha", kind: "skill" },
      { name: "build-lint", kind: "skill" },
      { name: "lint", kind: "command" },
      { name: "help", kind: "command" },
      { name: "ops:project-check", kind: "command" },
    ];
    expect(rankCommands(entries, "skill:l").map((e) => `${e.kind}:${e.name}`)).toEqual([
      "skill:lint",
      "skill:skill:local-check",
    ]);
    expect(rankCommands(entries, "l").map((e) => `${e.kind}:${e.name}`)).toEqual([
      "skill:lint",
      "skill:skill:local-check",
      "command:lint",
    ]);
    expect(rankCommands(entries, "ops:").map((e) => e.name)).toEqual(["ops:project-check"]);
    expect(rankCommands(entries, "")).toHaveLength(entries.length);
  });
});

describe("slash command menu filtering", () => {
  it("hides reserved command heads, keeps host commands, and inserts skills with a lowercase prefix", async () => {
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(async () => [
      { name: "COMPACT:foo", description: "Reserved", kind: "command" as const },
      { name: "restore:x", description: "Reserved", kind: "command" as const },
      { name: "side-chat:foo", description: "Reserved", kind: "command" as const },
      { name: "dry-run", description: "Reserved", kind: "command" as const },
      { name: "compact", description: "Host command", kind: "command" as const },
      { name: "SKILL:Lint", description: "Prefixed skill", kind: "skill" as const },
    ]);
    const client: CodeDenClient = { ...createMockClient(), listProjectSlashCommands };
    renderWithClient(
      <Composer
        draftKey="reserved-test"
        source={{ kind: "project", projectId: "proj-1", provider: "codex" }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const box = screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
    fireEvent.change(box, { target: { value: "/", selectionStart: 1, selectionEnd: 1 } });
    const list = await screen.findByRole("listbox");
    await within(list).findByRole("option", { name: "/compact, command" });
    expect(
      within(list)
        .getAllByRole("option")
        .map((el) => el.getAttribute("aria-label")),
    ).toEqual(["/compact, command", "/skill:Lint, skill"]);
    fireEvent.mouseDown(within(list).getByRole("option", { name: "/skill:Lint, skill" }));
    expect(box.value).toBe("/skill:Lint ");
  });
});

describe("useSuggestions provider parity and stale guard", () => {
  it("passes normalized provider to session/project/global command endpoints and discards stale responses on switch while preserving mentions", async () => {
    const claudeDeferred =
      deferred<Array<{ name: string; description: string; kind: "command" | "skill" }>>();
    const codexDeferred =
      deferred<Array<{ name: string; description: string; kind: "command" | "skill" }>>();
    const listSlashCommands = vi.fn<CodeDenClient["listSlashCommands"]>(
      (_id, _signal, provider) => {
        if (provider === "claude") return claudeDeferred.promise;
        return codexDeferred.promise;
      },
    );
    const searchMentions = vi.fn<CodeDenClient["searchMentions"]>(async () => [
      { path: "src/app.ts", kind: "file" as const },
    ]);
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      listSlashCommands,
      searchMentions,
    };
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    queryClient.setQueryData(snapshotKey, {
      providers: [
        makeProvider("claude", ["claude-code"]),
        makeProvider("codex"),
        makeProvider("agy", ["antigravity"]),
        makeProvider("future-provider-z", ["future-z-alias"]),
      ],
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>
        <ClientProvider client={client}>{children}</ClientProvider>
      </QueryClientProvider>
    );

    const { result, rerender } = renderHook(
      ({ source, text, caret }: { source: SuggestionSource; text: string; caret: number }) =>
        useSuggestions(source, text, caret),
      {
        wrapper,
        initialProps: {
          source: {
            kind: "session",
            sessionId: "s-1",
            provider: "claude-code",
          } as SuggestionSource,
          text: "@src",
          caret: 4,
        },
      },
    );

    await waitFor(() => expect(searchMentions).toHaveBeenCalledTimes(1));
    rerender({
      source: { kind: "session", sessionId: "s-1", provider: "claude-code" },
      text: "/",
      caret: 1,
    });
    await waitFor(() =>
      expect(listSlashCommands).toHaveBeenCalledWith("s-1", expect.any(AbortSignal), "claude"),
    );

    rerender({
      source: { kind: "session", sessionId: "s-1", provider: "codex" },
      text: "/",
      caret: 1,
    });
    await waitFor(() =>
      expect(listSlashCommands).toHaveBeenCalledWith("s-1", expect.any(AbortSignal), "codex"),
    );

    await act(async () => {
      codexDeferred.resolve([
        { name: "ops:project-check", description: "Nested command", kind: "command" },
        { name: "codex-skill", description: "Codex skill", kind: "skill" },
        { name: "bad::entry", description: "Invalid", kind: "command" },
      ]);
      await codexDeferred.promise;
    });
    await act(async () => {
      claudeDeferred.resolve([
        { name: "stale-claude", description: "Should never overwrite", kind: "command" },
      ]);
      await claudeDeferred.promise;
    });

    await waitFor(() => {
      expect(result.current.items.map((item) => item.insert)).toEqual([
        "/btw",
        "/side",
        "/ops:project-check",
        "/skill:codex-skill",
      ]);
    });
    expect(searchMentions).toHaveBeenCalledTimes(1);
  });

  it("serializes ?provider= on /commands, /projects/:id/commands, /sessions/:id/commands and focus on /compact", async () => {
    const calls: Array<{ url: string; method: string; body: string | null }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      calls.push({
        url,
        method: (init?.method ?? "GET").toUpperCase(),
        body: typeof init?.body === "string" ? init.body : null,
      });
      if (url.includes("/compact")) {
        return new Response(JSON.stringify({ status: "idle" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return new Response(JSON.stringify([]), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    const http = createHttpClient("http://127.0.0.1:4318");
    await http.listGlobalSlashCommands?.("future-provider-z");
    await http.listProjectSlashCommands("proj-1", "agy");
    await http.listSlashCommands("sess-1", undefined, "codex");
    await http.compactSession("sess-1", { focus: "focus on auth migration" });
    await http.compactSession("sess-1");

    expect(calls).toEqual([
      {
        url: "http://127.0.0.1:4318/api/commands?provider=future-provider-z",
        method: "GET",
        body: null,
      },
      {
        url: "http://127.0.0.1:4318/api/projects/proj-1/commands?provider=agy",
        method: "GET",
        body: null,
      },
      {
        url: "http://127.0.0.1:4318/api/sessions/sess-1/commands?provider=codex",
        method: "GET",
        body: null,
      },
      {
        url: "http://127.0.0.1:4318/api/sessions/sess-1/compact",
        method: "POST",
        body: JSON.stringify({ focus: "focus on auth migration" }),
      },
      {
        url: "http://127.0.0.1:4318/api/sessions/sess-1/compact",
        method: "POST",
        body: JSON.stringify({}),
      },
    ]);
  });

  it("normalizes official aliases before calling project commands in Composer", async () => {
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(async () => [
      { name: "ops:project-check", description: "Check project", kind: "command" as const },
      { name: "lint", description: "Lint skill", kind: "skill" as const },
      { name: "alpha", description: "Alpha skill", kind: "skill" as const },
    ]);
    const client: CodeDenClient = { ...createMockClient(), listProjectSlashCommands };
    renderWithClient(
      <Composer
        draftKey="alias-test"
        source={{ kind: "project", projectId: "proj-1", provider: "antigravity" }}
        placeholder="Message"
        options={null}
        sending={false}
        onSend={vi.fn()}
      />,
      client,
    );
    const box = screen.getByRole("combobox", { name: "Message" });
    fireEvent.change(box, { target: { value: "/skill:l", selectionStart: 8, selectionEnd: 8 } });
    await waitFor(() =>
      expect(listProjectSlashCommands).toHaveBeenCalledWith(
        "proj-1",
        "agy",
        expect.any(AbortSignal),
      ),
    );
    const list = await screen.findByRole("listbox");
    expect(
      within(list)
        .getAllByRole("option")
        .map((el) => el.getAttribute("aria-label")),
    ).toEqual(["/skill:lint, skill"]);
  });
});

describe("/compact <focus> parsing and SessionComposer forwarding", () => {
  it("parses leading /compact with optional focus and rejects lookalikes or mid-sentence mentions", () => {
    expect(parseCompactSlashDraft("/compact")).toEqual({ focus: "" });
    expect(parseCompactSlashDraft("  /COMPACT   focus on auth migration  ")).toEqual({
      focus: "focus on auth migration",
    });
    expect(parseCompactSlashDraft("/compacting foo")).toBeNull();
    expect(parseCompactSlashDraft("run /compact foo")).toBeNull();
    expect(measureCompactFocusBytes("가".repeat(171))).toBeGreaterThan(COMPACT_FOCUS_MAX_BYTES);
  });

  it("forwards /compact and /compact <focus> via client.compactSession for any provider and restores draft on error", async () => {
    const compactSession = vi.fn<CodeDenClient["compactSession"]>(async () => ({
      status: "idle" as const,
    }));
    const sendMessage = vi.fn<CodeDenClient["sendMessage"]>(async () => {});
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      compactSession,
      sendMessage,
    };

    for (const provider of ["claude", "codex", "agy", "future-provider-z"]) {
      const sessionId = `s-${provider}`;
      const view = renderWithClient(
        <SessionComposer session={makeSession(sessionId, provider)} running={false} />,
        client,
        { withRouter: true },
      );
      act(() => {
        view.queryClient.setQueryData(snapshotKey, {
          runner: {
            providers: [makeProvider(provider, [], true)],
          },
          projects: [TEST_PROJECT],
          settings: {
            voice: {
              dictation: { engine: "browser", language: null },
            },
          },
        });
      });
      const box = await screen.findByRole("combobox", { name: "Message" });
      fireEvent.change(box, {
        target: { value: "/compact focus on auth migration", selectionStart: 32 },
      });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() =>
        expect(compactSession).toHaveBeenCalledWith(sessionId, {
          focus: "focus on auth migration",
        }),
      );
      expect(sendMessage).not.toHaveBeenCalled();
      expect(getDraft(useComposerStore.getState(), sessionId).text).toBe("");
      view.unmount();
    }
  });

  it("restores draft on compact error and blocks focus exceeding 512 UTF-8 bytes", async () => {
    const compactSession = vi.fn<CodeDenClient["compactSession"]>();
    const base = createMockClient();
    const client: CodeDenClient = {
      ...base,
      compactSession,
    };
    const errSession = makeSession("s-err", "future-provider-z");
    compactSession.mockRejectedValueOnce(new Error("compact rejected"));
    const onSendError = vi.fn();
    const errView = renderWithClient(
      <SessionComposer session={errSession} running={false} onSendError={onSendError} />,
      client,
      { withRouter: true },
    );
    act(() => {
      errView.queryClient.setQueryData(snapshotKey, {
        runner: { providers: [makeProvider("future-provider-z", [], true)] },
        projects: [TEST_PROJECT],
        settings: {
          voice: {
            dictation: { engine: "browser", language: null },
          },
        },
      });
    });
    const errBox = (await screen.findByRole("combobox", {
      name: "Message",
    })) as HTMLTextAreaElement;
    fireEvent.change(errBox, { target: { value: "/compact keep tests", selectionStart: 19 } });
    fireEvent.keyDown(errBox, { key: "Enter" });
    await waitFor(() => expect(onSendError).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(errBox.value).toBe("/compact keep tests"));
    expect(getDraft(useComposerStore.getState(), "s-err").text).toBe("/compact keep tests");

    const hugeFocus = `/compact ${"a".repeat(COMPACT_FOCUS_MAX_BYTES + 1)}`;
    fireEvent.change(errBox, { target: { value: hugeFocus } });
    expect(getDraft(useComposerStore.getState(), "s-err").text).toBe(hugeFocus);
    compactSession.mockClear();
    fireEvent.keyDown(errBox, { key: "Enter" });
    expect(compactSession).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), "s-err").text).toBe(hugeFocus);
  });

  it("does not report a compaction as a delivered message", async () => {
    const onSendSuccess = vi.fn();
    const onMessageSent = vi.fn();
    const { submit } = await renderCompactComposer({
      sessionId: "s-pm-material",
      onSendSuccess,
      onMessageSent,
    });
    submit("/compact keep the decisions");
    await waitFor(() => expect(onMessageSent).toHaveBeenCalledTimes(1));
    expect(onSendSuccess).not.toHaveBeenCalled();
  });

  it("looks up compaction support by the canonical id of an aliased session provider", async () => {
    for (const alias of ["claude-code", "antigravity"]) {
      const { submit, compactSession, box } = await renderCompactComposer({
        sessionId: `s-alias-${alias}`,
        sessionProvider: alias,
        compact: false,
      });
      submit("/compact");
      expect(compactSession).not.toHaveBeenCalled();
      expect(box.value).toBe("/compact");
      cleanup();
    }
  });

  it("keeps the draft and sends nothing on a view-only connection", async () => {
    const error = vi.spyOn(toast, "error");
    const { submit, compactSession, box } = await renderCompactComposer({
      sessionId: "s-view-only",
    });
    act(() => useConnectionStore.setState({ viewOnly: true }));
    submit("/compact keep tests");
    expect(error).toHaveBeenCalledWith("This connection is view only, so this action is disabled.");
    expect(compactSession).not.toHaveBeenCalled();
    expect(box.value).toBe("/compact keep tests");
  });

  it("keeps the draft and sends nothing while the host is locked", async () => {
    const { submit, compactSession, box } = await renderCompactComposer({
      sessionId: "s-locked",
    });
    act(() => useConnectionStore.setState({ hostMode: "quarantine" }));
    submit("/compact keep tests");
    expect(compactSession).not.toHaveBeenCalled();
    expect(box.value).toBe("/compact keep tests");
  });

  it("allows a focus of exactly 512 UTF-8 bytes and blocks 513", async () => {
    const { submit, compactSession, box } = await renderCompactComposer({ sessionId: "s-bytes" });
    const exact = `${"가".repeat(170)}ab`;
    expect(measureCompactFocusBytes(exact)).toBe(512);
    submit(`/compact ${exact}c`);
    expect(compactSession).not.toHaveBeenCalled();
    expect(box.value).toBe(`/compact ${exact}c`);
    submit(`/compact ${exact}`);
    await waitFor(() => expect(compactSession).toHaveBeenCalledWith("s-bytes", { focus: exact }));
  });
});
