import { AutonomyLevel, type Project } from "@codeden/contracts";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { ImportDialog } from "@/components/automations/import-dialog";
import { AutonomyPicker } from "@/components/composer/pickers";
import { ProjectGithub } from "@/components/github/project-github";
import { ProjectSettings } from "@/components/project/project-settings";
import { AutonomyBadge } from "@/components/thread/autonomy";
import { createMockClient } from "@/lib/api/mock";
import { projects } from "@/lib/api/mock/fixtures/world";
import { enPages } from "@/lib/i18n/messages/en-pages";
import { koPages } from "@/lib/i18n/messages/ko-pages";
import { SettingsPage } from "@/routes/settings";
import { useLocaleStore } from "@/stores/locale";
import { renderWithClient } from "./utils";

afterEach(() => useLocaleStore.setState({ language: "en" }));

it("says the same about each level in settings and in the composer", async () => {
  renderWithClient(
    <>
      <SettingsPage section="autonomy" />
      <AutonomyPicker value="auto" onChange={() => {}} />
    </>,
    createMockClient(),
    { withRouter: true },
  );
  const cards = await screen.findByTestId("autonomy-cards");
  fireEvent.keyDown(screen.getByRole("button", { name: "Permissions" }), { key: "Enter" });
  const items = await screen.findAllByRole("menuitem");
  expect(items).toHaveLength(AutonomyLevel.options.length);
  AutonomyLevel.options.forEach((level, index) => {
    const said = enPages[`composer.levelHint.${level}`];
    expect(cards.querySelector(`[data-autonomy-level="${level}"]`)?.textContent).toContain(said);
    expect(items[index]?.textContent).toContain(said);
  });
});

it("does not say Auto asks, because no level above Supervised does", () => {
  expect(koPages["composer.levelHint.auto"]).toBe(
    "묻지 않고 스스로 진행해요. 무엇을 막는지는 프로바이더마다 달라요.",
  );
  expect(enPages["composer.levelHint.auto"]).toBe(
    "Works on its own without asking. What it blocks depends on the provider.",
  );
});

it("names each level the same way in every other place that shows one", async () => {
  useLocaleStore.setState({ language: "ko" });
  const names = AutonomyLevel.options.map((level) => koPages[`composer.level.${level}`]);
  const base = createMockClient();
  const snapshot = await base.getSnapshot();
  const project = projects.find((p) => p.id === "p-storefront") as Project;
  const template = snapshot.sessions.find((s) => s.role === "agent");
  const client = {
    ...base,
    getSnapshot: async () => ({
      ...snapshot,
      settings: {
        ...snapshot.settings,
        autonomy: { ...snapshot.settings.autonomy, default: "supervised" as const },
      },
      sessions: AutonomyLevel.options.map((autonomy) => ({
        ...(template as NonNullable<typeof template>),
        id: `s-${autonomy}`,
        projectId: project.id,
        status: "idle" as const,
        archivedAt: null,
        autonomy,
      })),
    }),
  };
  renderWithClient(
    <>
      <div data-testid="badges">
        {AutonomyLevel.options.map((level) => (
          <AutonomyBadge key={level} level={level} />
        ))}
      </div>
      <div data-testid="project-settings">
        <ProjectSettings project={{ ...project, autonomy: "auto" }} />
      </div>
      <ImportDialog projectId={project.id} />
      <ProjectGithub project={project} />
    </>,
    client,
    { withRouter: true },
  );
  const badges = await screen.findByTestId("badges");
  expect(Array.from(badges.children, (badge) => badge.textContent)).toEqual(names);
  expect(Array.from(badges.children, (badge) => badge.getAttribute("title"))).toEqual(
    AutonomyLevel.options.map((level) => `권한: ${koPages[`composer.levelHint.${level}`]}`),
  );

  const settings = screen.getByTestId("project-settings");
  await waitFor(() => expect(settings.textContent).toContain("Default: 승인 후 실행,"));
  for (const name of names) expect(within(settings).getByRole("button", { name })).toBeTruthy();
  const keeping = await screen.findByTestId("sessions-keeping-level");
  for (const name of ["읽기 전용", "승인 후 실행", "전체 허용"])
    expect(keeping.textContent).toContain(`(${name})`);
  fireEvent.click(screen.getByTestId("apply-level"));
  const raises = await screen.findByTestId("apply-level-raises");
  expect(raises.textContent).toContain("읽기 전용 → 자동");
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

  const { issues } = await client.github.issues(project.id, "open");
  const issue = issues.find((i) => i.sessionIds.length === 0);
  fireEvent.click(await screen.findByTestId(`issue-start-${issue?.number}`));
  const levels = await screen.findByTestId<HTMLSelectElement>("issue-start-permission");
  await waitFor(() => expect(Array.from(levels.options, (o) => o.textContent)).toEqual(names));
  fireEvent.keyDown(levels, { key: "Escape" });

  fireEvent.click(await screen.findByRole("button", { name: "Import" }));
  const dialog = await screen.findByTestId("import-dialog");
  fireEvent.click(within(dialog).getByRole("button", { name: "Paste" }));
  fireEvent.change(within(dialog).getByLabelText("Automation Markdown"), {
    target: {
      value:
        '---\nname: Notes\ntrigger:\n  type: cron\n  expression: "0 16 * * 5"\nautonomy: full\n---\nDraft notes.',
    },
  });
  fireEvent.click(within(dialog).getByRole("button", { name: "Preview" }));
  const row = await within(dialog).findByTestId("import-preview-row");
  expect(row.textContent).toContain("전체 허용");
  expect(row.textContent).toContain(koPages["composer.levelFullUnattended"]);
  expect(within(dialog).getByText(/would act without asking/).textContent).toContain(
    "use 전체 허용 permissions",
  );
});
