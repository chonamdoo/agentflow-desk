import { act, fireEvent, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StartComposer } from "@/components/orchestration/role-chat";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLocaleStore } from "@/stores/locale";
import { setComposerSelection, setComposerText } from "./composer-test-helpers";
import { renderWithClient } from "./utils";

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
  act(() => useLocaleStore.getState().setLanguage("en"));
});

describe("G-54: Home and StartComposer slash commands & skills", () => {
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
    const box = screen.getByRole("textbox", { name: "Message" });

    setComposerText(box, "/code", { start: 5 });
    setComposerSelection(box, 5);
    await screen.findByRole("listbox", { name: "Commands & skills" });

    fireEvent.keyDown(box, { key: "Enter", keyCode: 229 });
    expect(getDraft(useComposerStore.getState(), "role:orchestrator").text).toBe("/code");
    expect(send).not.toHaveBeenCalled();
  });
});
