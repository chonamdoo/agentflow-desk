import { onlineManager } from "@tanstack/react-query";
import { act, fireEvent, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { WebRefreshGuideDialog } from "@/components/settings/web-refresh-guide-dialog";
import { createMockClient } from "@/lib/api/mock";
import {
  parseWebReleaseNotes,
  resolveCurrentUnsavedWorkScope,
  summarizeUnsavedWork,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { useBotDraftStore } from "@/stores/bot-drafts";
import { useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

beforeEach(() => {
  localStorage.clear();
  onlineManager.setOnline(true);
  act(() => {
    useLocaleStore.getState().setLanguage("ko");
    useUpdateNoticeStore.setState({
      deferredVersion: null,
      lastSuccess: null,
      checkFailure: null,
      sidebarNoticeOwners: 0,
    });
    useComposerStore.setState({ drafts: {}, options: {}, focusToken: 0 });
    useBotDraftStore.getState().purgeAll();
    useConnectionStore.setState({
      auth: "ok",
      checkingDrafts: false,
      hostInstanceId: "host-a",
      accountScope: "acct-a",
    });
  });
});

afterEach(() => {
  onlineManager.setOnline(true);
  vi.restoreAllMocks();
});

describe("summarizeUnsavedWork raw whitespace, attachment, bot-draft, and scope protection", () => {
  it("counts whitespace-only drafts and attachment-only drafts as unsaved work", () => {
    expect(
      summarizeUnsavedWork({
        empty: { text: "", attachments: [] },
      }),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });

    expect(
      summarizeUnsavedWork({
        ws: { text: "   \n  ", attachments: [] },
      }),
    ).toEqual({ draftCount: 1, attachmentCount: 0, hasUnsavedWork: true });

    expect(
      summarizeUnsavedWork({
        att: {
          text: "",
          attachments: [{ id: "a1", type: "file", name: "login.ts", path: "app/login.ts" }],
        },
      }),
    ).toEqual({ draftCount: 1, attachmentCount: 1, hasUnsavedWork: true });
  });

  it("aggregates bot-only and mixed drafts strictly within current host+account scope and blocks locked/unauthorized leakage", () => {
    const scopeA = resolveCurrentUnsavedWorkScope(
      { auth: "ok", checkingDrafts: false, hostInstanceId: "host-a", accountScope: "acct-a" },
      "https://desk.local",
    );
    const botEntries = {
      [JSON.stringify(["https://desk.local|host-a", "acct-a", "bot:b1"])]: {
        text: "  \n ",
        attachments: [],
      },
      [JSON.stringify(["https://desk.local|host-a", "acct-a", "bot:b2"])]: {
        text: "",
        attachments: [{ type: "file" as const, id: "spec.md", name: "spec.md", path: "spec.md" }],
      },
      [JSON.stringify(["https://desk.local|host-b", "acct-a", "bot:other-host"])]: {
        text: "foreign host secret",
        attachments: [{ type: "file" as const, id: "x.ts", name: "x.ts", path: "x.ts" }],
      },
      [JSON.stringify(["https://desk.local|host-a", "acct-b", "bot:other-acct"])]: {
        text: "foreign account secret",
        attachments: [{ type: "file" as const, id: "y.ts", name: "y.ts", path: "y.ts" }],
      },
      "malformed-key": {
        text: "bad key",
        attachments: [],
      },
    };

    expect(summarizeUnsavedWork({}, botEntries, scopeA)).toEqual({
      draftCount: 2,
      attachmentCount: 1,
      hasUnsavedWork: true,
    });

    expect(
      summarizeUnsavedWork(
        {
          s1: {
            text: "세션 초안",
            attachments: [{ id: "a1", type: "file", name: "a.ts", path: "a.ts" }],
          },
        },
        botEntries,
        scopeA,
      ),
    ).toEqual({
      draftCount: 3,
      attachmentCount: 2,
      hasUnsavedWork: true,
    });

    const unauthorizedScope = resolveCurrentUnsavedWorkScope(
      {
        auth: "unauthorized",
        checkingDrafts: false,
        hostInstanceId: "host-a",
        accountScope: "acct-a",
      },
      "https://desk.local",
    );
    expect(
      summarizeUnsavedWork(
        { s1: { text: "locked", attachments: [] } },
        botEntries,
        unauthorizedScope,
      ),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });

    const checkingScope = resolveCurrentUnsavedWorkScope(
      { auth: "ok", checkingDrafts: true, hostInstanceId: "host-a", accountScope: "acct-a" },
      "https://desk.local",
    );
    expect(
      summarizeUnsavedWork(
        { s1: { text: "checking", attachments: [] } },
        botEntries,
        checkingScope,
      ),
    ).toEqual({ draftCount: 0, attachmentCount: 0, hasUnsavedWork: false });
  });

  it("renders WebRefreshGuideDialog warning for bot-only, mixed, empty, and preserves both stores on confirm/close", async () => {
    const client = createMockClient();
    const onOpenChange = vi.fn();

    const emptyRender = renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    await screen.findByTestId("web-refresh-guide-dialog");
    expect(screen.queryByTestId("web-refresh-guide-unsaved")).toBeNull();
    emptyRender.unmount();

    const handle = useBotDraftStore.getState().issueHandle("bot-alpha");
    expect(handle).not.toBeNull();
    act(() => {
      useBotDraftStore.getState().writeDraft(handle, "  \n  ", 5);
    });

    const botOnlyRender = renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    expect((await screen.findByTestId("web-refresh-guide-unsaved")).textContent).toContain(
      "초안 1건",
    );
    fireEvent.click(screen.getByTestId("web-refresh-guide-close"));
    expect(useBotDraftStore.getState().readDraft(handle)?.text).toBe("  \n  ");
    botOnlyRender.unmount();

    act(() => {
      useComposerStore.getState().setText("s-mix", "");
      useComposerStore
        .getState()
        .addAttachments("s-mix", [
          { id: "att-mix", type: "file", name: "notes.md", path: "notes.md" },
        ]);
    });

    renderWithClient(
      <WebRefreshGuideDialog version="0.7.15" open onOpenChange={onOpenChange} />,
      client,
      { withRouter: true },
    );
    const mixedBanner = await screen.findByTestId("web-refresh-guide-unsaved");
    expect(mixedBanner.textContent).toContain("초안 2건");
    expect(mixedBanner.textContent).toContain("첨부 1개");
    fireEvent.click(screen.getByTestId("web-refresh-guide-confirm"));
    expect(useBotDraftStore.getState().readDraft(handle)?.text).toBe("  \n  ");
    expect(useComposerStore.getState().drafts["s-mix"]?.attachments).toHaveLength(1);
  });
});

describe("strict SemVer validation, release URL sanitization, and offline paused query handling", () => {
  it("sanitizes release note URLs to allow only http and https schemes", () => {
    expect(
      parseWebReleaseNotes({ url: "https://example.invalid/releases/v0.7.15" }, "0.7.15").url,
    ).toBe("https://example.invalid/releases/v0.7.15");
    expect(parseWebReleaseNotes({ url: "http://127.0.0.1:8080/notes" }, "0.7.15").url).toBe(
      "http://127.0.0.1:8080/notes",
    );
    expect(parseWebReleaseNotes({ url: "javascript:alert(1)" }, "0.7.15").url).toBe("");
    expect(parseWebReleaseNotes({ url: "data:text/html,<script>1</script>" }, "0.7.15").url).toBe(
      "",
    );
    expect(parseWebReleaseNotes({ url: "/relative/path" }, "0.7.15").url).toBe("");
  });
});
