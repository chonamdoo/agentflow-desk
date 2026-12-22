import { appendFileSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";

import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

test.beforeAll(async () => {
  server = await startE2eServer({ useAfStub: true });
});
test.afterAll(async () => {
  await server?.stop();
});

/** JSON call to the server under test with the install token. */
async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

/** Add a plain folder as a project; new projects go to the end of the unpinned group. */
async function addProject(page: Page, name: string): Promise<{ id: string; path: string }> {
  const folder = join(server.userHome, "order-projects", name);
  mkdirSync(folder, { recursive: true });
  const created = await api<{ project: { id: string; path: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: folder },
  });
  return created.project;
}

/** Ids of the project rows inside a sidebar group, top to bottom. */
const rowIds = (group: Locator) =>
  group
    .locator("[data-project-id]")
    .evaluateAll((rows) => rows.map((r) => r.getAttribute("data-project-id") ?? ""));

/** Drag one project row onto another with the mouse, in small steps like a person would. */
async function dragRow(page: Page, from: Locator, to: Locator) {
  const a = await from.boundingBox();
  const b = await to.boundingBox();
  if (!a || !b) throw new Error("rows are not visible");
  await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
  await page.mouse.down();
  await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2 - 10, { steps: 4 });
  await page.mouse.move(b.x + b.width / 2, b.y + 4, { steps: 12 });
  await page.mouse.up();
}

test("pin a project, reorder by drag, and keep the order after a reload", async ({ page }) => {
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete");
  const { id: alpha } = await addProject(page, "order-alpha");
  const { id: beta } = await addProject(page, "order-beta");
  const { id: gamma } = await addProject(page, "order-gamma");
  await api(page, "POST", "/sessions", {
    projectId: beta,
    role: "agent",
    provider: "claude",
    purpose: "Order child task",
    workKey: `task:e2e-order-child-${Date.now()}`,
  });
  await page.goto(new URL("/", server.url).href);

  const sidebar = page.locator("aside").first();
  const projects = sidebar.getByRole("region", { name: /^(Projects|프로젝트)$/ });
  const pinned = sidebar.getByRole("region", { name: /^(Pinned projects|고정된 프로젝트)$/ });
  const head = (id: string) => sidebar.locator(`[data-project-id="${id}"] > div`).first();
  const ours = async (group: Locator) =>
    (await rowIds(group)).filter((id) => [alpha, beta, gamma].includes(id));

  await test.step("new projects arrive at the bottom in creation order", async () => {
    await expect.poll(() => ours(projects)).toEqual([alpha, beta, gamma]);
  });

  await test.step("pin order-gamma from its row menu", async () => {
    await head(gamma).hover();
    await sidebar.getByRole("button", { name: "order-gamma actions" }).click();
    await page.getByRole("menuitem", { name: "고정", exact: true }).click();
    await expect(pinned).toBeVisible();
    await expect.poll(() => ours(pinned)).toEqual([gamma]);
    await expect.poll(() => ours(projects)).toEqual([alpha, beta]);
  });

  await test.step("drag order-beta above order-alpha", async () => {
    await head(beta).hover();
    await dragRow(page, sidebar.getByRole("button", { name: "Reorder order-beta" }), head(alpha));
    await expect.poll(() => ours(projects)).toEqual([beta, alpha]);
  });

  await test.step("a click still expands a project after dragging", async () => {
    const toggle = head(beta).getByTestId(`sidebar-project-toggle-${beta}`);
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "true");
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
  });

  await test.step("the order and the pin survive a reload", async () => {
    await page.reload();
    await expect(pinned).toBeVisible();
    await expect.poll(() => ours(pinned)).toEqual([gamma]);
    await expect.poll(() => ours(projects)).toEqual([beta, alpha]);
    const listed = await api<{ id: string; pinned: boolean }[]>(page, "GET", "/projects");
    const order = listed.map((p) => p.id).filter((id) => [alpha, beta, gamma].includes(id));
    expect(order).toEqual([gamma, beta, alpha]);
    expect(listed.find((p) => p.id === gamma)?.pinned).toBe(true);
  });

  await test.step("tidy up: unpin so later specs see a plain list", async () => {
    await api(page, "PATCH", `/projects/${gamma}`, { pinned: false });
  });
});

test("AF registration defines the project order and an empty registry hides SQLite rows", async ({
  page,
}) => {
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete");
  const first = await addProject(page, "af-alpha");
  const second = await addProject(page, "af-zeta");
  const legacy = await addProject(page, "sqlite-only");
  await api(page, "PATCH", `/projects/${first.id}`, { pinned: true });
  const { sessionId } = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId: first.id,
    role: "agent",
    provider: "claude",
    purpose: "AF registration child task",
    workKey: `task:e2e-registration-child-${Date.now()}`,
  });
  const register = async (path: string) => {
    const result = await api<{ registration: { project: { id: string } } }>(
      page,
      "POST",
      "/af/project-add",
      { path },
    );
    return result.registration.project.id;
  };
  const secondAfId = await register(`${second.path}/`);
  const firstAfId = await register(first.path);
  const registered = [secondAfId, firstAfId];
  expect(firstAfId).not.toBe(first.id);

  await page.goto(server.url);
  const sidebar = page.locator("aside").first();
  const projects = sidebar.getByRole("region", { name: /^(Projects|프로젝트)$/ });
  await expect.poll(() => rowIds(projects)).toEqual(registered);
  await expect(sidebar.locator(`[data-project-id="${legacy.id}"]`)).toHaveCount(0);
  const listIds = async () =>
    (await api<{ id: string }[]>(page, "GET", "/projects")).map((project) => project.id);
  type Session = { id: string; projectId: string };
  const snapshot = () =>
    api<{ projects: { id: string }[]; sessions: Session[] }>(page, "GET", "/snapshot");
  const projectDetail = (id: string) =>
    api<{ id: string; path: string; pinned: boolean }>(page, "GET", `/projects/${id}`);
  expect(await listIds()).toEqual(registered);
  const repeated = await api<{ project: { id: string }; created: boolean }>(
    page,
    "POST",
    "/projects",
    { path: `${second.path}/.` },
  );
  expect(repeated).toMatchObject({ created: false, project: { id: secondAfId } });
  const diagnostics = await api<{ projectId: string }>(
    page,
    "GET",
    `/projects/${secondAfId}/config-diagnostics`,
  );
  expect(diagnostics.projectId).toBe(secondAfId);
  const ordered = await api<{ projects: { id: string }[] }>(page, "PUT", "/projects/order", {
    projectIds: [firstAfId, secondAfId],
  });
  expect(ordered.projects.map((project) => project.id)).toEqual(registered);
  const active = await snapshot();
  expect(active.projects.map((project) => project.id)).toEqual(registered);
  expect(active.sessions.find((session) => session.id === sessionId)?.projectId).toBe(firstAfId);
  expect(await projectDetail(firstAfId)).toMatchObject({ path: first.path, pinned: true });
  const filtered = await api<Session[]>(page, "GET", `/sessions?projectId=${firstAfId}`);
  expect(filtered).toContainEqual(expect.objectContaining({ id: sessionId, projectId: firstAfId }));
  const path = `/sessions/${sessionId}`;
  const publicProject = { projectId: firstAfId, scope: { projectId: firstAfId } };
  const changed = await api<Session>(page, "PATCH", path, { title: "Registered task" });
  expect(changed).toMatchObject({ ...publicProject, id: sessionId, title: "Registered task" });
  const accountId = "qa-registry";
  await api(page, "POST", "/provider-accounts", {
    id: accountId,
    label: accountId,
    providerKind: "claude",
    authMode: "subscription_cli",
    profileIsolation: "isolated_dir",
    profileDir: `profiles/${accountId}`,
    enabled: true,
  });
  const switched = await api<{ session: Session }>(page, "POST", `${path}/switch-account`, {
    accountId,
  });
  expect(switched.session).toMatchObject({ ...publicProject, id: sessionId, accountId });
  for (const action of ["fork", "side-chat"]) {
    const result = await api<{ session: Session }>(page, "POST", `${path}/${action}`, {});
    expect(result.session).toMatchObject(publicProject);
    expect(result.session.id).not.toBe(sessionId);
  }
  for (const action of ["archive", "unarchive"]) {
    const result = await api<{ session: Session }>(page, "POST", `${path}/${action}`, {});
    expect(result.session).toMatchObject({ ...publicProject, id: sessionId });
  }
  const text = "registeredTranscript1225";
  await api(page, "POST", `${path}/messages`, { text });
  await expect
    .poll(async () => {
      const detail = await api<{ turns: { status: string }[] }>(page, "GET", path);
      return detail.turns.at(-1)?.status;
    })
    .toBe("completed");
  const search = async (id: string) => {
    const query = new URLSearchParams({ projectId: id, q: text });
    const { hits } = await api<{ hits: { sessionId: string }[] }>(
      page,
      "GET",
      `/search/transcripts?${query}`,
    );
    return hits.map((hit) => hit.sessionId);
  };
  expect(await search(firstAfId)).toEqual([sessionId]);
  expect(await search(first.id)).toEqual([sessionId]);
  expect(await search(secondAfId)).toEqual([]);
  const updated = await api<{ id: string; pinned: boolean }>(
    page,
    "PATCH",
    `/projects/${firstAfId}`,
    {
      pinned: false,
    },
  );
  expect(updated).toMatchObject({ id: firstAfId, pinned: false });
  expect((await projectDetail(first.id)).pinned).toBe(false);
  await api(page, "PATCH", `/projects/${first.id}`, { pinned: true });
  expect((await projectDetail(firstAfId)).pinned).toBe(true);
  expect(await listIds()).toEqual(registered);

  await api(page, "POST", "/af/project-remove", { id: firstAfId });
  await expect.poll(listIds).toEqual([secondAfId]);
  await expect.poll(() => rowIds(sidebar)).toEqual([secondAfId]);
  await expect
    .poll(() => projectDetail(first.id))
    .toMatchObject({
      id: first.id,
      archivedAt: expect.any(String),
    });
  expect(await register(first.path)).toBe(firstAfId);
  await expect.poll(listIds).toEqual(registered);
  await expect.poll(() => rowIds(sidebar)).toEqual(registered);
  expect(await projectDetail(firstAfId)).toMatchObject({
    id: firstAfId,
    pinned: true,
    archivedAt: null,
  });
  expect(await search(firstAfId)).toEqual([sessionId]);

  writeFileSync(
    join(server.afStateDir, "board.json"),
    JSON.stringify({ schema: "af-board/1", projects: [] }),
  );
  appendFileSync(
    join(server.afStateDir, "events.log"),
    `${JSON.stringify({ event: "projects_removed" })}\n`,
  );
  await expect.poll(listIds).toEqual([]);
  expect((await snapshot()).projects).toEqual([]);
  await expect.poll(() => rowIds(sidebar)).toEqual([]);
  expect((await projectDetail(legacy.id)).id).toBe(legacy.id);
  expect(await projectDetail(first.id)).toMatchObject({
    id: first.id,
    path: first.path,
    pinned: true,
  });
  const child = await api<{ session: Session }>(page, "GET", `/sessions/${sessionId}/snapshot`);
  expect(child.session).toMatchObject({ id: sessionId, projectId: first.id });
  expect(await search(first.id)).toEqual([sessionId]);
  expect(await search(firstAfId)).toEqual([]);
});
