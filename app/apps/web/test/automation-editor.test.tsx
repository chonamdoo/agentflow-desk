import { type AutomationRun, AutomationTrigger } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { AutomationForm } from "@/components/automations/automation-form";
import {
  type AutomationDraft,
  blankDraft,
  draftProblems,
  toCreateRequest,
  toUpdateRequest,
} from "@/components/automations/draft";
import { ImportDialog, readImportFiles } from "@/components/automations/import-dialog";
import { placeholdersFor, RUN_STATUS, SKIP_REASON } from "@/components/automations/meta";
import { PermissionsField } from "@/components/automations/permissions-field";
import { RunsTable } from "@/components/automations/runs-table";
import { TriggerEditor } from "@/components/automations/trigger-editor";
import { createMockClient } from "@/lib/api/mock";
import { enPages } from "@/lib/i18n/messages/en-pages";
import { AutomationsPage } from "@/routes/automations";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

const toast = vi.hoisted(() =>
  Object.assign(vi.fn(), { success: vi.fn(), error: vi.fn(), warning: vi.fn(), info: vi.fn() }),
);
vi.mock("sonner", () => ({ toast }));

function Harness({ onDraft }: { onDraft: (d: AutomationDraft) => void }) {
  const [draft, setDraft] = useState(blankDraft("auto"));
  return (
    <AutomationForm
      draft={draft}
      onChange={(d) => {
        setDraft(d);
        onDraft(d);
      }}
      projectTimezone="UTC"
      defaultAutonomy="auto"
      docKey="test"
      defaultWorkKey="automation:<name>"
    />
  );
}

describe("the automation editor", () => {
  it("starts on weekdays at 09:00 with a plain summary and the next runs", async () => {
    const onDraft = vi.fn();
    renderWithClient(<Harness onDraft={onDraft} />);
    expect(screen.getByTestId("schedule-summary").textContent).toBe("Every weekday at 09:00");
    expect(screen.getByTestId("cron-preview").textContent).toMatch(/Next: .+·.+·/);
    fireEvent.click(screen.getByRole("button", { name: /Only when I run it/ }));
    expect(onDraft).toHaveBeenLastCalledWith(
      expect.objectContaining({ trigger: { type: "manual" } }),
    );
    expect(screen.queryByTestId("schedule-picker")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /When something happens/ }));
    expect(onDraft.mock.lastCall?.[0].trigger).toEqual({
      type: "event",
      event: "pr.checks_failed",
    });
  });

  it("offers pull request feedback as a trigger with the fields the server sends", () => {
    useLocaleStore.getState().setLanguage("en");
    const trigger = AutomationTrigger.parse({ type: "event", event: "session.pr_feedback" });
    const { unmount } = renderWithClient(
      <TriggerEditor trigger={trigger} onChange={() => {}} projectTimezone="UTC" />,
    );
    expect(screen.getByRole("combobox", { name: "Event" }).textContent).toBe(
      "When a session's pull request needs a fix",
    );
    expect(placeholdersFor(trigger).flatMap((g) => g.items.map((i) => i.token))).toEqual([
      "{{project.name}}",
      "{{date}}",
      "{{time}}",
      "{{category}}",
      "{{url}}",
      "{{prNumber}}",
      "{{headSha}}",
      "{{sessionId}}",
    ]);
    unmount();

    useLocaleStore.getState().setLanguage("ko");
    renderWithClient(<TriggerEditor trigger={trigger} onChange={() => {}} projectTimezone="UTC" />);
    expect(screen.getByRole("combobox", { name: "Event" }).textContent).toBe(
      "세션의 PR에 수정이 필요할 때",
    );
    const koGroup = placeholdersFor(trigger, "ko").find((g) => g.group === "PR 피드백");
    expect(koGroup?.items.map((i) => i.label)).toEqual([
      "수정이 필요한 항목",
      "PR 링크",
      "PR 번호",
      "검사한 커밋",
      "세션 ID",
    ]);
    useLocaleStore.getState().setLanguage("en");
  });

  it("sets permissions and warns about Full", () => {
    const onDraft = vi.fn();
    renderWithClient(<Harness onDraft={onDraft} />);
    const field = screen.getByTestId("permissions-field");
    fireEvent.click(within(field).getByRole("button", { name: /Read-only/ }));
    expect(onDraft.mock.lastCall?.[0].action.autonomy).toBe("read_only");
    fireEvent.click(within(field).getByRole("button", { name: /Full/ }));
    expect(screen.getByText(/even while nobody is watching/)).toBeTruthy();
    expect(within(field).getByRole("button", { name: /Supervised/ }).textContent).toMatch(
      /does not ask/,
    );
  });

  it("disables Read-only for a provider that can't enforce it", () => {
    renderWithClient(
      <PermissionsField value="auto" onChange={() => {}} readOnlySupported={false} />,
    );
    const readOnly = screen.getByRole("button", { name: /Read-only/ }) as HTMLButtonElement;
    expect(readOnly.disabled).toBe(true);
    expect(readOnly.textContent).toMatch(/can't enforce/);
  });

  it("says what is missing and builds create and update requests", () => {
    const draft = blankDraft("read_only");
    expect(draftProblems(draft, "UTC")).toEqual(["Give it a name.", "Write the prompt."]);
    const ready: AutomationDraft = {
      ...draft,
      name: "  Nightly  ",
      action: { type: "start_session", prompt: "Check", autonomy: "read_only" },
      trigger: { type: "cron", expression: " 0 2 * * * " },
    };
    expect(draftProblems(ready, "UTC")).toEqual([]);
    expect(
      draftProblems({ ...ready, trigger: { type: "cron", expression: "nope" } }, "UTC"),
    ).toEqual(["Fix the schedule."]);
    expect(toCreateRequest(ready, "p1", false)).toMatchObject({
      projectId: "p1",
      name: "Nightly",
      trigger: { expression: "0 2 * * *" },
      enabled: false,
    });
    expect(toUpdateRequest({ ...ready, target: "all_projects" }, "p1")).toMatchObject({
      target: { type: "all_projects" },
      workKey: null,
    });
  });
});

const RELEASE = `---
name: Release notes draft
trigger:
  type: cron
  expression: "0 16 * * 5"
autonomy: full
---
Draft the release notes for {{project.name}}.`;

describe("importing automations", () => {
  it("reads .md files as text and a .zip as base64, within the limits", async () => {
    const md = new File([RELEASE], "release.md", { type: "text/markdown" });
    const zip = new File([new Uint8Array([80, 75, 5, 6])], "all.zip", { type: "application/zip" });
    const source = await readImportFiles([md, zip]);
    expect(source.files).toEqual([{ name: "release.md", content: RELEASE }]);
    expect(source.zipBase64).toBe(btoa(String.fromCharCode(80, 75, 5, 6)));
    await expect(readImportFiles([zip, zip])).rejects.toThrow(/one .zip/);
    const big = new File(["x".repeat(200 * 1024)], "big.md");
    await expect(readImportFiles([big])).rejects.toThrow(/too large/);
  });

  it("previews pasted Markdown, warns about Full and imports it off", async () => {
    const client = createMockClient();
    renderWithClient(<ImportDialog projectId="p-storefront" />, client);
    fireEvent.click(screen.getByRole("button", { name: "Import" }));
    const dialog = await screen.findByTestId("import-dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Paste" }));
    fireEvent.change(within(dialog).getByLabelText("Automation Markdown"), {
      target: { value: RELEASE },
    });
    fireEvent.click(within(dialog).getByRole("button", { name: "Preview" }));
    const row = await within(dialog).findByTestId("import-preview-row");
    expect(row.textContent).toContain("Release notes draft");
    expect(row.textContent).toContain("Every Friday at 16:00");
    expect(row.textContent).toContain("Full");
    expect(row.textContent).toContain(
      `${enPages["composer.levelFullUnattended"]} Check the prompt before you switch it on.`,
    );
    expect(within(dialog).getByText(/would act without asking/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", { name: /Import 1 of 1, off/ }));
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith("Imported 1 automation, all off", {
        description: undefined,
      }),
    );
    const list = await client.automations.list("p-storefront");
    const imported = list.automations.find((i) => i.automation.name === "Release notes draft");
    expect(imported?.automation).toMatchObject({ enabled: false, createdBy: "import" });
  });
});

describe("automations v2.1 design surfaces and refusal skip styling", () => {
  it("renders .ph header, 3-layer .tgl switches, .lst/.lrow list, trigger .chip filters, and achromatic .btn.action CTA", async () => {
    const client = createMockClient();
    const { container } = renderWithClient(
      <AutomationsPage projectId="p-storefront" tab="automations" />,
      client,
      { withRouter: true },
    );

    const newCta = await screen.findByRole("link", { name: /New automation/ });
    expect(container.querySelector("header.ph")).toBeTruthy();
    expect(newCta.className).toContain("btn");
    expect(newCta.className).toContain("action");

    const switchesBar = await screen.findByTestId("automation-switches");
    const layerSwitches = within(switchesBar).getAllByRole("switch");
    expect(layerSwitches).toHaveLength(2);
    for (const sw of layerSwitches) {
      expect(sw.className).toContain("tgl");
    }

    const list = await screen.findByTestId("automations-list");
    expect(list.className).toContain("lst");
    const rows = await within(list).findAllByTestId("automation-row");
    expect(rows.length).toBeGreaterThan(0);
    for (const row of rows) {
      expect(row.className).toContain("lrow");
      const rowSwitch = within(row).getByRole("switch");
      expect(rowSwitch.className).toContain("tgl");
    }

    const triggerFilters = screen.getByTestId("trigger-type-filters");
    for (const label of ["Schedule", "Event", "Manual"]) {
      const chip = within(triggerFilters).getByRole("button", { name: label });
      expect(chip.className).toContain("chip");
    }
  });

  it("renders tabular .dt runs table and styles all 8 skip reasons strictly with --refusal, never --failed", async () => {
    expect(RUN_STATUS.skipped.tone).toBe("refusal");
    const skipReasonKeys = Object.keys(SKIP_REASON) as NonNullable<AutomationRun["skipReason"]>[];
    expect(skipReasonKeys).toHaveLength(8);

    const client = createMockClient();
    const skippedRuns: AutomationRun[] = skipReasonKeys.map((reason, idx) => ({
      id: `skip-${reason}`,
      automationId: "auto-deps",
      projectId: "p-storefront",
      status: "skipped",
      triggeredBy: "cron",
      startedBy: { kind: "automation", id: "auto-deps" },
      scope: { projectId: "p-storefront" },
      progress: null,
      sessionId: null,
      error: null,
      workKey: "automation:deps",
      purpose: "Dependency check",
      skipReason: reason,
      startedAt: new Date(Date.UTC(2026, 10, 25, 10, idx)).toISOString(),
      finishedAt: new Date(Date.UTC(2026, 10, 25, 10, idx)).toISOString(),
    }));
    vi.spyOn(client.automations, "runs").mockResolvedValue(skippedRuns);

    const { container } = renderWithClient(<RunsTable projectId="p-storefront" />, client, {
      withRouter: true,
    });

    const table = await waitFor(() => {
      const el = container.querySelector("table.dt");
      expect(el).toBeTruthy();
      return el as HTMLTableElement;
    });

    const rows = await within(table).findAllByTestId("run-row");
    expect(rows).toHaveLength(8);
    for (const row of rows) {
      expect(row.getAttribute("data-status")).toBe("skipped");
      expect(row.getAttribute("data-tone")).toBe("refusal");
      expect(row.innerHTML).not.toContain("--failed");
      expect(row.innerHTML).not.toContain("text-status-failed");
      const reasonEl = row.querySelector("[data-skip-reason]");
      expect(reasonEl?.getAttribute("data-tone")).toBe("refusal");
      expect(reasonEl?.className).toContain("--refusal");
    }

    const legend = screen.getByTestId("skip-reasons-legend");
    const badges = legend.querySelectorAll(".badge[data-skip-reason]");
    expect(badges).toHaveLength(8);
    for (const badge of badges) {
      expect(badge.getAttribute("data-tone")).toBe("refusal");
      expect((badge as HTMLElement).style.getPropertyValue("--tone")).toBe("var(--refusal)");
      expect(badge.className).not.toContain("failed");
    }
  });
});
