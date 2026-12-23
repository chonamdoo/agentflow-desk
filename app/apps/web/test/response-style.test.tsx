import {
  AgentConfigDeleteResponse,
  AgentConfigFileContent,
  AgentConfigListResponse,
  AgentConfigWriteResponse,
  defaultSettings,
  RESPONSE_STYLE_MAX_CUSTOM_CHARS,
  Settings,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { EditorView } from "@codemirror/view";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryEditor } from "@/components/agents/memory-editor";
import { GeneralSettings } from "@/components/settings/sections-core";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => {
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("responseStyle and live server-rs snapshot contracts", () => {
  it("parses defaultSettings, live server-rs Snapshot, and settings.updated realtime events", () => {
    expect(defaultSettings().responseStyle).toEqual({ preset: "default", customText: "" });

    const liveSnapshot = Snapshot.parse({
      seq: 12,
      serverVersion: "0.7.12",
      generatedAt: "2026-12-04T10:00:00.000Z",
      settings: {
        appearance: { theme: "dark", language: "ko" },
        responseStyle: { preset: "concise", customText: "짧게 핵심만" },
      },
      projects: [],
      sessions: [],
      archivedSessionCounts: {},
      inbox: [],
      automations: [],
      scheduled: [],
      runner: {
        state: "disconnected",
        runnerId: null,
        version: null,
        lastError: null,
        responsive: null,
        providers: [
          {
            id: "claude",
            displayName: "Claude Code",
            models: [],
            capabilities: {
              reasoningEffort: true,
              discoveryStatus: "ready",
            },
          },
          {
            id: "codex",
            displayName: "Codex",
            models: [
              {
                id: "gpt-5.4",
                label: "GPT-5.4",
                efforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
                defaultEffort: "medium",
              },
            ],
            capabilities: {
              reasoningEffort: true,
              discoveryStatus: "live",
            },
          },
        ],
      },
      runners: [],
    });
    expect(liveSnapshot.runner.responsive).toBe(false);
    expect(liveSnapshot.runner.providers[0]?.capabilities.reasoningEffort).toBe(true);
    expect(liveSnapshot.runner.providers[0]?.capabilities.resume).toBe(false);
    expect(liveSnapshot.runner.providers[1]?.models[0]?.efforts).toEqual([
      "low",
      "medium",
      "high",
      "xhigh",
      "max",
    ]);
    expect(liveSnapshot.settings.responseStyle).toEqual({
      preset: "concise",
      customText: "짧게 핵심만",
    });

    const parsedWs = UiServerMessage.parse({
      type: "events",
      events: [
        {
          seq: 42,
          ts: "2026-12-04T10:00:01.000Z",
          sessionId: null,
          type: "settings.updated",
          payload: {
            settings: Settings.parse({
              responseStyle: { preset: "custom", customText: "항상 결론 먼저" },
            }),
          },
        },
      ],
    });
    expect(parsedWs.type).toBe("events");
    if (parsedWs.type === "events") {
      const payload = parsedWs.events[0]?.payload as {
        settings?: { responseStyle?: { preset: string; customText: string } };
      };
      expect(payload.settings?.responseStyle).toEqual({
        preset: "custom",
        customText: "항상 결론 먼저",
      });
    }
  });
});

describe("ResponseStyleSettingsSection", () => {
  it("patches non-custom presets immediately, defers empty custom PATCH until apply, trims saved customText, and enforces 4000-char limit", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const base = createMockClient();
    const updateSettings = vi.fn(base.updateSettings.bind(base));
    const client = { ...base, updateSettings };

    const { queryClient } = renderWithClient(<GeneralSettings />, client, { withRouter: true });
    await waitFor(() => expect(queryClient.getQueryData(snapshotKey)).toBeDefined());

    const section = await screen.findByTestId("response-style-section");
    expect(within(section).getByRole("heading", { name: "응답 말투" })).toBeTruthy();

    const selector = within(section).getByTestId("response-style-preset-selector");
    const defaultBtn = within(selector).getByRole("button", { name: "쉬운 설명 · 간결체" });
    const conciseBtn = within(selector).getByRole("button", { name: "실용 · 핵심형" });
    const friendlyBtn = within(selector).getByRole("button", { name: "친근 · 협업형" });
    const customBtn = within(selector).getByRole("button", { name: "직접 입력" });
    const noneBtn = within(selector).getByRole("button", { name: "사용 안 함" });

    expect(defaultBtn.getAttribute("aria-pressed")).toBe("true");
    expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
      "기본 · 쉬운 말(ELI5)과 간결한 문장(ASD-STE100)으로 답변합니다.",
    );
    expect(within(section).queryByTestId("response-style-custom-textarea")).toBeNull();

    const example = () => within(section).queryByTestId("response-style-example")?.textContent;
    const inUse = () => within(section).queryByTestId("response-style-in-use")?.textContent;
    expect(example()).toBe("신청 화면에 모집 기간을 넣었어요. 검사 4개도 모두 통과했어요.");
    expect(inUse()).toBe("지금 이 말투를 쓰고 있어요.");

    fireEvent.click(conciseBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "concise" } });
      expect(conciseBtn.getAttribute("aria-pressed")).toBe("true");
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "결론·근거·다음 행동만 군더더기 없이 짧게 답변합니다.",
      );
    });

    fireEvent.click(friendlyBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "friendly" } });
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "부드럽고 협력적인 말투로 맥락과 선택지를 함께 안내합니다.",
      );
      expect(example()).toContain("이어서 안내 글도 고칠까요?");
    });

    fireEvent.click(noneBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({ responseStyle: { preset: "none" } });
      expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
        "별도 말투 지침 없이 모델 기본 말투와 공통 지침만 사용합니다.",
      );
      expect(example()).toBeUndefined();
      expect(inUse()).toBeUndefined();
    });

    const callsBeforeEmptyCustom = updateSettings.mock.calls.length;
    fireEvent.click(customBtn);
    expect(updateSettings.mock.calls.length).toBe(callsBeforeEmptyCustom);
    expect(customBtn.getAttribute("aria-pressed")).toBe("true");
    expect(within(section).getByTestId("response-style-preset-description").textContent).toBe(
      "직접 적은 말투 규칙을 Claude · Codex · Antigravity에 공통 적용합니다.",
    );

    const textarea = (await within(section).findByTestId(
      "response-style-custom-textarea",
    )) as HTMLTextAreaElement;
    const saveBtn = within(section).getByTestId("response-style-save-button") as HTMLButtonElement;
    expect(saveBtn.disabled).toBe(true);
    expect(example()).toBeUndefined();
    expect(inUse()).toBeUndefined();

    fireEvent.change(textarea, {
      target: { value: "  핵심 3줄 요약 후 변경 파일만 목록으로 알려줘.  " },
    });
    await waitFor(() => expect(saveBtn.disabled).toBe(false));

    fireEvent.click(saveBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenCalledWith({
        responseStyle: {
          preset: "custom",
          customText: "핵심 3줄 요약 후 변경 파일만 목록으로 알려줘.",
        },
      });
      expect(saveBtn.disabled).toBe(true);
      expect(inUse()).toBe("지금 이 말투를 쓰고 있어요.");
    });

    fireEvent.change(textarea, { target: { value: "   " } });
    expect(saveBtn.disabled).toBe(true);
    expect(inUse()).toBeUndefined();

    fireEvent.change(textarea, {
      target: { value: "가".repeat(RESPONSE_STYLE_MAX_CUSTOM_CHARS + 1) },
    });
    expect(saveBtn.disabled).toBe(true);
    expect(within(section).getByTestId("response-style-char-count").textContent).toContain("4000");

    fireEvent.click(defaultBtn);
    await waitFor(() => {
      expect(within(section).queryByTestId("response-style-custom-textarea")).toBeNull();
    });

    fireEvent.click(customBtn);
    await waitFor(() => {
      expect(updateSettings).toHaveBeenLastCalledWith({ responseStyle: { preset: "custom" } });
      expect(within(section).getByTestId("response-style-custom-textarea")).toBeTruthy();
    });
  });
});

describe("Empty INSTRUCTIONS.md live server-rs contract and editor UI", () => {
  it("parses real server-rs agent-config list, read, write, and delete payloads", () => {
    const listed = AgentConfigListResponse.parse({
      files: [
        {
          root: "agentflow",
          path: "INSTRUCTIONS.md",
          role: "primary",
          provider: "all",
          scope: "user",
          kind: "instructions",
          name: "INSTRUCTIONS.md",
          description: "전역 공통 지침 (Claude · Codex · Antigravity 자동 적용)",
          exists: false,
          isDefault: false,
          absolutePath: "/tmp/af/INSTRUCTIONS.md",
          projectId: null,
          modifiedAt: null,
        },
        {
          root: "claude",
          path: "CLAUDE.md",
          role: "legacy",
          provider: "claude",
          scope: "user",
          kind: "memory",
          name: "CLAUDE.md",
          exists: true,
          absolutePath: "/Users/test/.claude/CLAUDE.md",
          projectId: null,
          modifiedAt: null,
        },
        {
          root: "codex",
          path: "AGENTS.md",
          role: "legacy",
          provider: "codex",
          scope: "user",
          kind: "memory",
          name: "AGENTS.md",
          exists: false,
          absolutePath: "/Users/test/.codex/AGENTS.md",
          projectId: null,
          modifiedAt: null,
        },
      ],
      autoMemoryDir: null,
    });
    expect(listed.files).toHaveLength(3);
    expect(listed.files[0]?.path).toBe("INSTRUCTIONS.md");
    expect(listed.files[1]?.root).toBe("claude");
    expect(listed.files[2]?.root).toBe("codex");

    const content = AgentConfigFileContent.parse({
      root: "agentflow",
      path: "INSTRUCTIONS.md",
      absolutePath: "/tmp/af/INSTRUCTIONS.md",
      exists: false,
      isDefault: false,
      content: "",
      sha256: null,
    });
    expect(content.content).toBe("");
    expect(content.exists).toBe(false);

    const written = AgentConfigWriteResponse.parse({ ok: true, sha256: "abc123" });
    expect("ok" in written && written.sha256).toBe("abc123");

    const deleted = AgentConfigDeleteResponse.parse({ ok: true, deleted: true });
    expect(deleted.deleted).toBe(true);
    expect(deleted.backupPath).toBeNull();
  });

  it("displays empty INSTRUCTIONS.md alongside claude/codex roots and saves with Rust { ok, sha256 } response", async () => {
    act(() => useLocaleStore.getState().setLanguage("ko"));
    const client = createMockClient();
    const listed = AgentConfigListResponse.parse({
      files: [
        {
          root: "agentflow",
          path: "INSTRUCTIONS.md",
          role: "primary",
          provider: "all",
          scope: "user",
          kind: "instructions",
          name: "INSTRUCTIONS.md",
          description: "전역 공통 지침",
          exists: false,
          isDefault: false,
          absolutePath: "/tmp/af/INSTRUCTIONS.md",
          projectId: null,
          modifiedAt: null,
        },
        {
          root: "claude",
          path: "CLAUDE.md",
          role: "legacy",
          provider: "claude",
          scope: "user",
          kind: "memory",
          name: "CLAUDE.md",
          exists: true,
          absolutePath: "/Users/test/.claude/CLAUDE.md",
          projectId: null,
          modifiedAt: null,
        },
        {
          root: "codex",
          path: "AGENTS.md",
          role: "legacy",
          provider: "codex",
          scope: "user",
          kind: "memory",
          name: "AGENTS.md",
          exists: false,
          absolutePath: "/Users/test/.codex/AGENTS.md",
          projectId: null,
          modifiedAt: null,
        },
      ],
      autoMemoryDir: null,
    });

    vi.spyOn(client.agentConfig, "list").mockResolvedValue(listed);
    vi.spyOn(client.agentConfig, "read").mockResolvedValue(
      AgentConfigFileContent.parse({
        root: "agentflow",
        path: "INSTRUCTIONS.md",
        absolutePath: "/tmp/af/INSTRUCTIONS.md",
        exists: false,
        content: "",
        sha256: null,
      }),
    );
    vi.spyOn(client.agentConfig, "diff").mockResolvedValue({
      absolutePath: "/tmp/af/INSTRUCTIONS.md",
      exists: false,
      patch: "--- a/INSTRUCTIONS.md\n+++ b/INSTRUCTIONS.md\n@@ -0,0 +1 @@\n+- 테스트 먼저 실행\n",
      additions: 1,
      deletions: 0,
      changed: true,
    });
    const writeSpy = vi
      .spyOn(client.agentConfig, "write")
      .mockResolvedValue(AgentConfigWriteResponse.parse({ ok: true, sha256: "sha-saved-1" }));

    renderWithClient(<MemoryEditor projectId={null} />, client);

    const commonGroup = await screen.findByTestId("config-group-common");
    expect(within(commonGroup).getByText("공통 지침")).toBeTruthy();
    expect(within(commonGroup).getByTestId("instructions-row-empty").textContent).toBe("비어 있음");
    expect(screen.getByRole("button", { name: /CLAUDE\.md/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /AGENTS\.md/ })).toBeTruthy();

    const editor = screen.getByTestId("config-file-editor");
    expect(within(editor).getByTestId("instructions-empty-badge").textContent).toBe("비어 있음");
    const hint = await within(editor).findByTestId("instructions-empty-hint");
    expect(hint.textContent).toContain("INSTRUCTIONS.md");
    expect(hint.textContent).toContain("응답 말투");
    expect(editor.textContent).not.toContain("기본 내장");
    expect(editor.textContent).not.toContain("기본 응답 지침");

    await waitFor(() => expect(editor.querySelector(".cm-editor")).toBeTruthy());
    const view = EditorView.findFromDOM(editor.querySelector(".cm-editor") as HTMLElement);
    expect(view?.state.doc.toString()).toBe("");

    view?.dispatch({ changes: { from: 0, insert: "- 테스트 먼저 실행\n" } });
    const reviewBtn = within(editor).getByRole("button", {
      name: "Review & save",
    }) as HTMLButtonElement;
    await waitFor(() => {
      expect(within(editor).queryByTestId("instructions-empty-hint")).toBeNull();
      expect(reviewBtn.disabled).toBe(false);
    });

    fireEvent.click(reviewBtn);
    const confirmSave = (await screen.findByRole("button", {
      name: "Save to file",
    })) as HTMLButtonElement;
    await waitFor(() => expect(confirmSave.disabled).toBe(false));
    fireEvent.click(confirmSave);

    await waitFor(() => {
      expect(writeSpy).toHaveBeenCalledWith({
        root: "agentflow",
        projectId: undefined,
        path: "INSTRUCTIONS.md",
        content: "- 테스트 먼저 실행\n",
        expectedSha256: null,
      });
      expect(reviewBtn.disabled).toBe(true);
    });
  });
});
