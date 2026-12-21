import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Composer } from "@/components/composer/composer";
import type { CodeDenClient } from "@/lib/api/client";
import { createMockClient } from "@/lib/api/mock";
import { getDraft, useComposerStore } from "@/stores/composer";
import { renderWithClient } from "./utils";

const PROJECT = "p-storefront";
const KEY = "a11y";

function renderComposer(opts?: { hasOverflowOptions?: boolean; options?: ReactNode }) {
  const client: CodeDenClient = {
    ...createMockClient(),
    listProjectSlashCommands: vi.fn(async () => [
      { name: "release", description: "Cut a release", kind: "command" as const },
      { name: "review", description: "Review the diff", kind: "skill" as const },
    ]),
    searchProjectMentions: vi.fn(async () => [
      { path: "README.md", kind: "file" as const },
      { path: "src", kind: "dir" as const },
    ]),
  };
  renderWithClient(
    <Composer
      draftKey={KEY}
      source={{ kind: "project", projectId: PROJECT, provider: "fake" }}
      placeholder="Message the agent"
      options={opts?.options ?? null}
      hasOverflowOptions={opts?.hasOverflowOptions}
      sending={false}
      onSend={vi.fn()}
    />,
    client,
  );
  return screen.getByRole("combobox", { name: "Message" }) as HTMLTextAreaElement;
}

/** The composer's live region for the menu (the only status region it renders). */
const status = () => screen.getByRole("status");

beforeEach(() => {
  useComposerStore.setState({ drafts: {} });
});

describe("the composer's `/` and `@` menu for screen readers", () => {
  it("opens, navigates, dismisses, and inserts `@` and `/` via keyboard", async () => {
    const box = renderComposer();
    box.focus();
    expect(document.activeElement).toBe(box);
    expect(document.querySelector(".message-shortcuts")).toBeNull();
    expect(screen.queryByRole("button", { name: /^@\s*(Mention|멘션)$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^\/\s*(Skills|스킬)$/ })).toBeNull();

    fireEvent.change(box, { target: { value: "Keep this", selectionStart: 9, selectionEnd: 9 } });
    fireEvent.change(box, {
      target: { value: "Keep this @", selectionStart: 11, selectionEnd: 11 },
    });
    expect(document.activeElement).toBe(box);
    const fileList = await screen.findByRole("listbox", { name: "Files" });
    expect(box.getAttribute("aria-expanded")).toBe("true");
    expect(box.getAttribute("aria-controls")).toBe(fileList.id);
    const file = await screen.findByRole("option", { name: "README.md, file" });
    const dir = screen.getByRole("option", { name: "src, folder" });
    expect(box.getAttribute("aria-activedescendant")).toBe(file.id);
    await waitFor(() => expect(status().textContent).toBe("2 results"));

    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(dir.id);
    expect(dir.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.getAttribute("aria-activedescendant")).toBe(file.id);

    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box.getAttribute("aria-expanded")).toBe("false");
    expect(box.hasAttribute("aria-controls")).toBe(false);
    expect(box.hasAttribute("aria-activedescendant")).toBe(false);
    expect(status().textContent).toBe("");
    expect(document.activeElement).toBe(box);

    fireEvent.change(box, {
      target: { value: "Keep this @R", selectionStart: 12, selectionEnd: 12 },
    });
    const reopenedFileList = await screen.findByRole("listbox", { name: "Files" });
    expect(box.getAttribute("aria-controls")).toBe(reopenedFileList.id);
    const reopenedFile = await screen.findByRole("option", { name: "README.md, file" });
    expect(box.getAttribute("aria-activedescendant")).toBe(reopenedFile.id);
    await waitFor(() => expect(status().textContent).toBe("2 results for @R"));

    fireEvent.keyDown(box, { key: "Enter" });
    expect(box.value).toBe("Keep this @README.md ");
    expect(document.activeElement).toBe(box);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box.getAttribute("aria-expanded")).toBe("false");

    fireEvent.change(box, {
      target: { value: "/Keep this @README.md ", selectionStart: 1, selectionEnd: 1 },
    });
    expect(document.activeElement).toBe(box);
    const commandList = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(box.getAttribute("aria-expanded")).toBe("true");
    expect(box.getAttribute("aria-controls")).toBe(commandList.id);
    const command = await screen.findByRole("option", { name: "/release, command" });
    const skill = screen.getByRole("option", { name: "/skill:review, skill" });
    expect(box.getAttribute("aria-activedescendant")).toBe(command.id);
    await waitFor(() => expect(status().textContent).toBe("2 results"));

    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(skill.id);
    expect(skill.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.getAttribute("aria-activedescendant")).toBe(command.id);

    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box.getAttribute("aria-expanded")).toBe("false");
    expect(box.hasAttribute("aria-controls")).toBe(false);
    expect(box.hasAttribute("aria-activedescendant")).toBe(false);
    expect(status().textContent).toBe("");
    expect(document.activeElement).toBe(box);

    fireEvent.change(box, {
      target: { value: "/rKeep this @README.md ", selectionStart: 2, selectionEnd: 2 },
    });
    const reopenedCommandList = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(box.getAttribute("aria-controls")).toBe(reopenedCommandList.id);
    const reopenedCommand = await screen.findByRole("option", { name: "/release, command" });
    expect(box.getAttribute("aria-activedescendant")).toBe(reopenedCommand.id);
    await waitFor(() => expect(status().textContent).toBe("2 results for /r"));

    fireEvent.keyDown(box, { key: "Tab" });
    expect(box.value).toBe("/release Keep this @README.md ");
    expect(box.selectionStart).toBe("/release ".length);
    expect(box.selectionEnd).toBe("/release ".length);
    expect(document.activeElement).toBe(box);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box.getAttribute("aria-expanded")).toBe("false");
  });

  it("names icon controls without toolbar shortcuts and routes narrow overflow through Input tools", async () => {
    renderComposer();
    expect(document.querySelector(".message-shortcuts")).toBeNull();
    expect(screen.queryByRole("button", { name: /^@\s*(Mention|멘션)$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^\/\s*(Skills|스킬)$/ })).toBeNull();

    const attach = screen.getByRole("button", { name: "Attach files" });
    expect(attach.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    const send = screen.getByRole("button", { name: "Send" });
    expect(send.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    expect(screen.getByRole("button", { name: /Dictat/i })).toBeTruthy();
    expect(document.querySelector("button.message-more")).toBeNull();
    expect(screen.queryByRole("button", { name: "More" })).toBeNull();
    cleanup();

    const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
      x: 0,
      y: 0,
      top: 0,
      left: 0,
      bottom: 120,
      right: 360,
      width: 360,
      height: 120,
      toJSON: () => ({}),
    } as DOMRect);
    try {
      renderComposer({
        hasOverflowOptions: true,
        options: (
          <div className="message-settings">
            <button type="button">Permissions</button>
          </div>
        ),
      });
      expect(document.querySelector(".message-shortcuts")).toBeNull();
      expect(document.querySelector("button.message-more")).toBeNull();
      expect(screen.queryByRole("button", { name: "More" })).toBeNull();
      const inputTools = screen.getByRole("button", { name: "Input tools" });
      expect(inputTools.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
      expect(inputTools.getAttribute("aria-expanded")).toBe("false");
      const tools = document.querySelector(".message-tools");
      expect(tools?.getAttribute("data-expanded")).toBe("false");
      fireEvent.keyDown(inputTools, { key: "Enter" });
      expect(await screen.findByRole("menuitem", { name: "Attach files" })).toBeTruthy();
      const moreItem = screen.getByRole("menuitemcheckbox", { name: "More" });
      expect(moreItem.getAttribute("aria-checked")).toBe("false");
      fireEvent.click(moreItem);
      expect(tools?.getAttribute("data-expanded")).toBe("true");
      fireEvent.keyDown(inputTools, { key: "Enter" });
      const expandedMoreItem = await screen.findByRole("menuitemcheckbox", { name: "More" });
      expect(expandedMoreItem.getAttribute("aria-checked")).toBe("true");
      fireEvent.click(expandedMoreItem);
      expect(tools?.getAttribute("data-expanded")).toBe("false");
      fireEvent.keyDown(inputTools, { key: "Enter" });
      expect(
        (await screen.findByRole("menuitemcheckbox", { name: "More" })).getAttribute(
          "aria-checked",
        ),
      ).toBe("false");
    } finally {
      rectSpy.mockRestore();
    }
  });

  it("switches between direct Attach and Input tools at the 556px/557px .message-dock content boundary (#2247)", async () => {
    const observers: Array<{
      callback: ResizeObserverCallback;
      targets: Set<Element>;
      observer: ResizeObserver;
    }> = [];

    class ControlledResizeObserver implements ResizeObserver {
      private readonly targets = new Set<Element>();

      constructor(callback: ResizeObserverCallback) {
        observers.push({ callback, targets: this.targets, observer: this });
      }

      observe(target: Element) {
        this.targets.add(target);
      }

      unobserve(target: Element) {
        this.targets.delete(target);
      }

      disconnect() {
        this.targets.clear();
      }
    }

    const emitResize = (widths: {
      dockContent: number;
      dockBorder: number;
      fieldsetContent: number;
      fieldsetBorder: number;
    }) => {
      act(() => {
        for (const record of observers) {
          const entries: ResizeObserverEntry[] = [];
          for (const target of record.targets) {
            const isDock = target.classList.contains("message-dock");
            const isFieldset = target.classList.contains("message-box");
            if (!isDock && !isFieldset) continue;
            const contentWidth = isDock ? widths.dockContent : widths.fieldsetContent;
            const borderWidth = isDock ? widths.dockBorder : widths.fieldsetBorder;
            entries.push({
              target,
              contentRect: {
                x: 0,
                y: 0,
                top: 0,
                left: 0,
                right: contentWidth,
                bottom: 120,
                width: contentWidth,
                height: 120,
                toJSON: () => ({}),
              } as DOMRectReadOnly,
              contentBoxSize: [{ inlineSize: contentWidth, blockSize: 120 }],
              borderBoxSize: [{ inlineSize: borderWidth, blockSize: 120 }],
              devicePixelContentBoxSize: [{ inlineSize: contentWidth, blockSize: 120 }],
            });
          }
          if (entries.length > 0) {
            record.callback(entries, record.observer);
          }
        }
      });
    };

    vi.stubGlobal("ResizeObserver", ControlledResizeObserver);
    try {
      renderComposer({
        hasOverflowOptions: true,
        options: (
          <div className="message-settings">
            <button type="button">Permissions</button>
          </div>
        ),
      });

      const tools = document.querySelector(".message-tools");

      emitResize({
        dockContent: 557,
        dockBorder: 605,
        fieldsetContent: 528,
        fieldsetBorder: 556,
      });

      expect(screen.getByRole("button", { name: "Attach files" })).toBe(
        document.querySelector("button.message-attach"),
      );
      expect(screen.queryByRole("button", { name: "Input tools" })).toBeNull();
      expect(screen.queryByRole("button", { name: "More" })).toBeNull();
      expect(screen.queryByRole("menuitemcheckbox", { name: "More" })).toBeNull();
      expect(tools?.getAttribute("data-expanded")).toBe("false");

      emitResize({
        dockContent: 556,
        dockBorder: 604,
        fieldsetContent: 580,
        fieldsetBorder: 608,
      });

      expect(screen.queryByRole("button", { name: "Attach files" })).toBeNull();
      const inputTools = screen.getByRole("button", { name: "Input tools" });
      expect(inputTools).toBe(document.querySelector("button.message-attach"));
      expect(inputTools.getAttribute("aria-expanded")).toBe("false");
      expect(tools?.getAttribute("data-expanded")).toBe("false");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      expect(await screen.findByRole("menuitem", { name: "Attach files" })).toBeTruthy();
      expect(inputTools.getAttribute("aria-expanded")).toBe("true");
      const initialMore = screen.getByRole("menuitemcheckbox", { name: "More" });
      expect(initialMore.getAttribute("aria-checked")).toBe("false");

      fireEvent.keyDown(initialMore, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      expect(inputTools.getAttribute("aria-expanded")).toBe("false");
      expect(tools?.getAttribute("data-expanded")).toBe("false");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      const uncheckedMore = await screen.findByRole("menuitemcheckbox", { name: "More" });
      expect(uncheckedMore.getAttribute("aria-checked")).toBe("false");
      fireEvent.click(uncheckedMore);
      expect(tools?.getAttribute("data-expanded")).toBe("true");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      const checkedMore = await screen.findByRole("menuitemcheckbox", { name: "More" });
      expect(checkedMore.getAttribute("aria-checked")).toBe("true");
      fireEvent.keyDown(checkedMore, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      expect(inputTools.getAttribute("aria-expanded")).toBe("false");
      expect(tools?.getAttribute("data-expanded")).toBe("true");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      const expandedMore = await screen.findByRole("menuitemcheckbox", { name: "More" });
      expect(expandedMore.getAttribute("aria-checked")).toBe("true");
      fireEvent.click(expandedMore);
      expect(tools?.getAttribute("data-expanded")).toBe("false");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      const collapsedMore = await screen.findByRole("menuitemcheckbox", { name: "More" });
      expect(collapsedMore.getAttribute("aria-checked")).toBe("false");
      fireEvent.keyDown(collapsedMore, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
      expect(inputTools.getAttribute("aria-expanded")).toBe("false");

      fireEvent.keyDown(inputTools, { key: "Enter" });
      fireEvent.click(await screen.findByRole("menuitemcheckbox", { name: "More" }));
      expect(tools?.getAttribute("data-expanded")).toBe("true");

      emitResize({
        dockContent: 557,
        dockBorder: 605,
        fieldsetContent: 528,
        fieldsetBorder: 556,
      });

      expect(screen.getByRole("button", { name: "Attach files" })).toBe(
        document.querySelector("button.message-attach"),
      );
      expect(screen.queryByRole("button", { name: "Input tools" })).toBeNull();
      expect(screen.queryByRole("menuitemcheckbox", { name: "More" })).toBeNull();
      expect(tools?.getAttribute("data-expanded")).toBe("false");
    } finally {
      cleanup();
      vi.unstubAllGlobals();
    }
  });

  it("is a collapsed list combobox until a trigger is typed", () => {
    const box = renderComposer();
    expect(box.getAttribute("aria-autocomplete")).toBe("list");
    expect(box.getAttribute("aria-expanded")).toBe("false");
    expect(box.hasAttribute("aria-controls")).toBe(false);
    expect(box.hasAttribute("aria-activedescendant")).toBe(false);
    expect(status().textContent).toBe("");
  });

  it("ties the box to the named `/` menu and follows the highlighted option", async () => {
    const box = renderComposer();
    fireEvent.change(box, { target: { value: "/re" } });

    const list = await screen.findByRole("listbox", { name: "Commands & skills" });
    expect(box.getAttribute("aria-expanded")).toBe("true");
    expect(list.id).not.toBe("");
    expect(box.getAttribute("aria-controls")).toBe(list.id);

    // Each option is named by its label and kind, and has an id to point at.
    const release = await screen.findByRole("option", { name: "/release, command" });
    const review = screen.getByRole("option", { name: "/skill:review, skill" });
    expect(release.id).not.toBe("");
    expect(review.id).not.toBe(release.id);
    expect(box.getAttribute("aria-activedescendant")).toBe(release.id);
    await waitFor(() => expect(status().textContent).toBe("2 results for /re"));

    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(review.id);
    expect(review.getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(release.id);
    fireEvent.keyDown(box, { key: "ArrowUp" });
    expect(box.getAttribute("aria-activedescendant")).toBe(review.id);

    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(box.getAttribute("aria-expanded")).toBe("false");
    expect(box.hasAttribute("aria-controls")).toBe(false);
    expect(box.hasAttribute("aria-activedescendant")).toBe(false);
    expect(status().textContent).toBe("");
  });

  it("announces every change of filter and keeps each option's id while the list changes", async () => {
    const box = renderComposer();
    fireEvent.change(box, { target: { value: "/re" } });
    await waitFor(() => expect(status().textContent).toBe("2 results for /re"));
    const release = screen.getByRole("option", { name: "/release, command" });
    const review = screen.getByRole("option", { name: "/skill:review, skill" });
    const ids = { release: release.id, review: review.id };
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(box.getAttribute("aria-activedescendant")).toBe(ids.review);

    // A wider filter with the same count is still announced; the options keep their ids.
    fireEvent.change(box, { target: { value: "/r" } });
    await waitFor(() => expect(status().textContent).toBe("2 results for /r"));
    expect(screen.getByRole("option", { name: "/release, command" }).id).toBe(ids.release);
    expect(screen.getByRole("option", { name: "/skill:review, skill" }).id).toBe(ids.review);
    expect(box.getAttribute("aria-activedescendant")).toBe(ids.release);

    // Narrowed to one, /review moves to the top and keeps its id; the highlight follows it.
    fireEvent.change(box, { target: { value: "/rev" } });
    await waitFor(() => expect(status().textContent).toBe("1 result for /rev"));
    expect(screen.getAllByRole("option").map((o) => o.id)).toEqual([ids.review]);
    expect(box.getAttribute("aria-activedescendant")).toBe(ids.review);

    // Another single match is announced too, and the highlight moves to it.
    fireEvent.change(box, { target: { value: "/rel" } });
    await waitFor(() => expect(status().textContent).toBe("1 result for /rel"));
    expect(screen.getAllByRole("option").map((o) => o.id)).toEqual([ids.release]);
    expect(box.getAttribute("aria-activedescendant")).toBe(ids.release);
  });

  it("announces an empty list as no matches, with nothing highlighted", async () => {
    const box = renderComposer();
    fireEvent.change(box, { target: { value: "/zzz" } });
    await waitFor(() => expect(status().textContent).toBe("No matches for /zzz"));
    expect(box.getAttribute("aria-expanded")).toBe("true");
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    expect(box.hasAttribute("aria-activedescendant")).toBe(false);
  });

  it("names the `@` menu and its rows after what they are, and Enter still inserts", async () => {
    const box = renderComposer();
    fireEvent.change(box, { target: { value: "see @REA" } });
    const list = await screen.findByRole("listbox", { name: "Files" });
    expect(box.getAttribute("aria-controls")).toBe(list.id);
    const file = await screen.findByRole("option", { name: "README.md, file" });
    expect(screen.getByRole("option", { name: "src, folder" })).toBeTruthy();
    expect(box.getAttribute("aria-activedescendant")).toBe(file.id);
    await waitFor(() => expect(status().textContent).toBe("2 results for @REA"));

    fireEvent.keyDown(box, { key: "Enter" });
    expect(getDraft(useComposerStore.getState(), KEY).text).toBe("see @README.md ");
  });
});
