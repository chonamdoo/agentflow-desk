import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SIDE_CHAT_NEEDS_REPLY_REASON } from "@/components/composer/side-chat-command";
import { StartComposer } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { createHttpClient } from "@/lib/api/http-client";
import { createMockClient } from "@/lib/api/mock";
import { HomePage } from "@/routes/home";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("G-54: Home and StartComposer slash commands & skills", () => {
  it("opens slash palette on HomePage, picks a skill via keyboard, and sends /skill:<name>", async () => {
    const send = vi.fn<CodeDenClient["orchestration"]["send"]>(async () => ({
      sessionId: "s-orch-1",
      status: "sent",
    }));
    const listGlobalSlashCommands = vi.fn<NonNullable<CodeDenClient["listGlobalSlashCommands"]>>(
      async () => [
        {
          name: "code-review",
          description: "Review changes against repo standards and spec",
          kind: "skill",
          argumentHint: "[base-ref]",
        },
        {
          name: "react-best-practices",
          description: "React performance guidelines",
          kind: "skill",
        },
      ],
    );
    const baseClient = createMockClient();
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: async () => {
        const s = await baseClient.getSnapshot();
        return {
          ...s,
          sessions: s.sessions.filter((x) => x.role === "agent"),
          roleSessions: { orchestrator: null, pms: {} },
        };
      },
      listGlobalSlashCommands,
      orchestration: { ...baseClient.orchestration, send },
    };

    renderWithClient(<HomePage />, client, { withRouter: true });
    const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;

    fireEvent.change(box, { target: { value: "/", selectionStart: 1 } });
    fireEvent.select(box, { target: { selectionStart: 1 } });

    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(listGlobalSlashCommands).toHaveBeenCalledTimes(1);
    expect(within(listbox).getByText("Commands")).toBeTruthy();
    expect(await within(listbox).findByText("Skills")).toBeTruthy();

    const btwOpt = await within(listbox).findByRole("option", { name: "/btw, command" });
    expect(btwOpt.getAttribute("aria-disabled")).toBe("true");
    expect(btwOpt.textContent).toContain(SIDE_CHAT_NEEDS_REPLY_REASON);

    fireEvent.change(box, { target: { value: "/skill:code", selectionStart: 11 } });
    fireEvent.select(box, { target: { selectionStart: 11 } });

    const reviewOpt = await within(listbox).findByRole("option", {
      name: "/skill:code-review, skill",
    });
    expect(reviewOpt.getAttribute("aria-selected")).toBe("true");

    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => {
      expect(getDraft(useComposerStore.getState(), "role:orchestrator").text).toBe(
        "/skill:code-review ",
      );
    });
    expect(send).not.toHaveBeenCalled();

    fireEvent.change(box, {
      target: { value: "/skill:code-review origin/main", selectionStart: 30 },
    });
    fireEvent.select(box, { target: { selectionStart: 30 } });
    fireEvent.keyDown(box, { key: "Enter" });

    await waitFor(() => {
      expect(send).toHaveBeenCalledWith("orchestrator", null, {
        text: "/skill:code-review origin/main",
        attachments: [],
      });
    });
  });

  it("uses project slash commands in PM StartComposer and refuses /btw non-destructively before first reply", async () => {
    const send = vi.fn<CodeDenClient["orchestration"]["send"]>(async () => ({
      sessionId: "s-pm-1",
      status: "sent",
    }));
    const listProjectSlashCommands = vi.fn<CodeDenClient["listProjectSlashCommands"]>(async () => [
      {
        name: "release-check",
        description: "Run release checklist",
        kind: "command",
      },
    ]);
    const baseClient = createMockClient();
    const client: CodeDenClient = {
      ...baseClient,
      listProjectSlashCommands,
      orchestration: { ...baseClient.orchestration, send },
    };

    renderWithClient(<StartComposer kind="pm" projectId="p-storefront" />, client);
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;

    fireEvent.change(box, { target: { value: "/rel", selectionStart: 4 } });
    fireEvent.select(box, { target: { selectionStart: 4 } });

    const listbox = await screen.findByRole("listbox", { name: "Commands & skills" });
    await within(listbox).findByRole("option", { name: "/release-check, command" });
    expect(listProjectSlashCommands).toHaveBeenCalledWith("p-storefront", expect.any(String));

    fireEvent.change(box, { target: { value: "/btw what is blocked?", selectionStart: 21 } });
    fireEvent.select(box, { target: { selectionStart: 21 } });
    fireEvent.keyDown(box, { key: "Enter" });

    expect(send).not.toHaveBeenCalled();
    expect(getDraft(useComposerStore.getState(), "role:pm:p-storefront").text).toBe(
      "/btw what is blocked?",
    );
  });

  it("ignores Enter pick and submit during Korean IME composition (keyCode 229)", async () => {
    const send = vi.fn<CodeDenClient["orchestration"]["send"]>();
    const baseClient = createMockClient();
    const client: CodeDenClient = {
      ...baseClient,
      listGlobalSlashCommands: vi.fn<NonNullable<CodeDenClient["listGlobalSlashCommands"]>>(
        async () => [{ name: "code-review", description: "Review code", kind: "skill" }],
      ),
      orchestration: { ...baseClient.orchestration, send },
    };

    renderWithClient(<StartComposer kind="orchestrator" projectId={null} />, client);
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;

    fireEvent.change(box, { target: { value: "/code", selectionStart: 5 } });
    fireEvent.select(box, { target: { selectionStart: 5 } });
    await screen.findByRole("listbox", { name: "Commands & skills" });

    fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
    expect(getDraft(useComposerStore.getState(), "role:orchestrator").text).toBe("/code");
    expect(send).not.toHaveBeenCalled();
  });

  it("suggests project files for @ mentions in PM StartComposer via createHttpClient", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof Request ? input.url : "";
      if (url.endsWith("/api/projects/p-storefront/files")) {
        return new Response(
          JSON.stringify({
            root: "/repo/storefront",
            entries: [
              { path: "src", kind: "directory", size: 0 },
              { path: "src/app.ts", kind: "file", sizeBytes: 42 },
            ],
            truncated: false,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ error: { code: "not_found", message: url } }), {
        status: 404,
        headers: { "content-type": "application/json" },
      });
    });
    const baseClient = createMockClient();
    const httpClient = createHttpClient("http://127.0.0.1");
    const client: CodeDenClient = {
      ...baseClient,
      searchProjectMentions: httpClient.searchProjectMentions,
    };

    try {
      renderWithClient(<StartComposer kind="pm" projectId="p-storefront" />, client);
      const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;

      fireEvent.change(box, { target: { value: "@src", selectionStart: 4 } });
      fireEvent.select(box, { target: { selectionStart: 4 } });

      const listbox = await screen.findByRole("listbox", { name: "Files" });
      const fileOption = await within(listbox).findByRole("option", { name: "src/app.ts, file" });
      await within(listbox).findByRole("option", { name: "src, folder" });
      expect(fetchSpy).toHaveBeenCalledWith(
        "http://127.0.0.1/api/projects/p-storefront/files",
        expect.anything(),
      );

      fireEvent.keyDown(box, { key: "ArrowDown" });
      await waitFor(() => {
        expect(fileOption.getAttribute("aria-selected")).toBe("true");
      });
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), "role:pm:p-storefront").text).toBe(
          "@src/app.ts ",
        );
      });
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("keeps @ file mention selection intact when snapshot hydrates provider mid-interaction", async () => {
    const baseClient = createMockClient();
    const initialSnapshot = await baseClient.getSnapshot();
    let resolveSnapshot: (value: typeof initialSnapshot) => void = () => {};
    const snapshotPromise = new Promise<typeof initialSnapshot>((resolve) => {
      resolveSnapshot = resolve;
    });
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = typeof input === "string" ? input : input instanceof Request ? input.url : "";
      if (url.endsWith("/api/projects/p-storefront/files")) {
        return new Response(
          JSON.stringify({
            root: "/repo/storefront",
            entries: [
              { path: "src", kind: "directory", size: 0 },
              { path: "src/app.ts", kind: "file", sizeBytes: 42 },
            ],
            truncated: false,
          }),
          { status: 200, headers: { "content-type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ error: { code: "not_found", message: url } }), {
        status: 404,
        headers: { "content-type": "application/json" },
      });
    });
    const httpClient = createHttpClient("http://127.0.0.1");
    const client: CodeDenClient = {
      ...baseClient,
      getSnapshot: () => snapshotPromise,
      searchProjectMentions: httpClient.searchProjectMentions,
    };

    try {
      renderWithClient(<StartComposer kind="pm" projectId="p-storefront" focusedStart />, client, {
        withRouter: true,
      });
      const box = (await screen.findByRole("textbox", { name: "Message" })) as HTMLTextAreaElement;
      const modelPickerButton = screen.getByRole("button", {
        name: "Provider and model: Auto",
      }) as HTMLButtonElement;
      expect(modelPickerButton.disabled).toBe(true);
      fireEvent.click(modelPickerButton);
      expect(screen.queryByTestId("model-picker")).toBeNull();

      fireEvent.change(box, { target: { value: "@src", selectionStart: 4 } });
      fireEvent.select(box, { target: { selectionStart: 4 } });

      const listbox = await screen.findByRole("listbox", { name: "Files" });
      const fileOption = await within(listbox).findByRole("option", { name: "src/app.ts, file" });

      fireEvent.keyDown(box, { key: "ArrowDown" });
      await waitFor(() => {
        expect(fileOption.getAttribute("aria-selected")).toBe("true");
      });

      await act(async () => {
        resolveSnapshot(initialSnapshot);
        await snapshotPromise;
      });

      await waitFor(() => {
        expect(modelPickerButton.disabled).toBe(false);
      });

      const liveListbox = screen.getByRole("listbox", { name: "Files" });
      const liveOption = within(liveListbox).getByRole("option", { name: "src/app.ts, file" });
      expect(liveOption.getAttribute("aria-selected")).toBe("true");
      fireEvent.keyDown(box, { key: "Enter" });
      await waitFor(() => {
        expect(getDraft(useComposerStore.getState(), "role:pm:p-storefront").text).toBe(
          "@src/app.ts ",
        );
      });

      fireEvent.click(modelPickerButton);
      const picker = await screen.findByTestId("model-picker");
      expect(within(picker).getByRole("button", { name: "Claude Code" })).toBeTruthy();
      expect(within(picker).getByText("Opus")).toBeTruthy();
      expect(within(picker).getByRole("button", { name: "Settings" })).toBeTruthy();
    } finally {
      fetchSpy.mockRestore();
    }
  });
});
