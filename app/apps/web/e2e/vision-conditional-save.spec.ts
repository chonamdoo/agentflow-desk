import { mkdirSync, readFileSync } from "node:fs";
import {
  createServer,
  request as httpRequest,
  type IncomingMessage,
  type Server,
  type ServerResponse,
} from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

function deferred<T = void>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

interface TimingGateHooks {
  beforeUpstream?: (method: string, path: string) => Promise<void>;
  beforeClientResponse?: (method: string, path: string, status: number) => Promise<void>;
}

async function startTimingProxy(
  targetUrl: string,
  getHooks: () => TimingGateHooks,
): Promise<{ url: string; close: () => Promise<void> }> {
  const upstream = new URL(targetUrl);
  const targetHost = upstream.host;
  const targetOrigin = upstream.origin;

  const server: Server = createServer((clientReq: IncomingMessage, clientRes: ServerResponse) => {
    const method = clientReq.method ?? "GET";
    const reqPath = clientReq.url ?? "/";
    const chunks: Buffer[] = [];
    clientReq.on("data", (chunk: Buffer) => chunks.push(chunk));
    clientReq.on("end", () => {
      void (async () => {
        const body = Buffer.concat(chunks);
        const hooks = getHooks();
        if (hooks.beforeUpstream) {
          await hooks.beforeUpstream(method, reqPath);
        }

        const forwardHeaders: Record<string, string | string[] | undefined> = {
          ...clientReq.headers,
          host: targetHost,
        };
        if (clientReq.headers.origin) {
          forwardHeaders.origin = targetOrigin;
        }
        if (clientReq.headers.referer) {
          forwardHeaders.referer = clientReq.headers.referer.replace(
            /^http:\/\/127\.0\.0\.1:\d+/,
            targetOrigin,
          );
        }

        const upReq = httpRequest(
          {
            hostname: upstream.hostname,
            port: Number(upstream.port),
            path: reqPath,
            method,
            headers: forwardHeaders,
          },
          (upRes) => {
            const resChunks: Buffer[] = [];
            upRes.on("data", (chunk: Buffer) => resChunks.push(chunk));
            upRes.on("end", () => {
              void (async () => {
                const resBody = Buffer.concat(resChunks);
                const status = upRes.statusCode ?? 502;
                const activeHooks = getHooks();
                if (activeHooks.beforeClientResponse) {
                  await activeHooks.beforeClientResponse(method, reqPath, status);
                }
                const outHeaders: Record<string, string | string[] | undefined> = {
                  ...upRes.headers,
                };
                delete outHeaders["transfer-encoding"];
                outHeaders["content-length"] = String(resBody.length);
                if (typeof outHeaders.location === "string") {
                  outHeaders.location = outHeaders.location.replace(
                    targetOrigin,
                    `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
                  );
                }
                clientRes.writeHead(status, outHeaders);
                clientRes.end(resBody);
              })();
            });
          },
        );
        upReq.on("error", (err) => {
          if (!clientRes.headersSent) {
            clientRes.writeHead(502, { "content-type": "text/plain" });
          }
          clientRes.end(err.message);
        });
        if (body.length > 0) upReq.write(body);
        upReq.end();
      })();
    });
  });

  await new Promise<void>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve());
  });
  const port = (server.address() as AddressInfo).port;
  return {
    url: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
      }),
  };
}

async function replaceEditorText(page: Page, text: string) {
  const editor = page.getByTestId("vision-editor").getByRole("textbox");
  await expect(editor).toBeEditable();
  await editor.click();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("Backspace");
  const lines = text.split("\n");
  for (const [idx, line] of lines.entries()) {
    if (idx > 0) await page.keyboard.press("Enter");
    if (line) await page.keyboard.insertText(line);
  }
  await expect.poll(() => editor.locator(".cm-line").allTextContents()).toEqual(lines);
}

async function readEditorText(page: Page): Promise<string> {
  const editor = page.getByTestId("vision-editor").getByRole("textbox");
  const lines = await editor.locator(".cm-line").allTextContents();
  return lines.join("\n");
}

test.describe("Vision conditional save and request generation separation (RD-861)", () => {
  let server: E2eServer;
  let projectId: string;
  let visionRelPath: string;
  let projectBId: string;
  let projectBRepo: string;
  let projectBVisionRelPath: string;

  test.beforeAll(async () => {
    server = await startE2eServer();
    const res = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ name: "RD861 Vision Repo A", path: server.repo }),
    });
    expect(res.ok, `create project A: ${res.status}`).toBe(true);
    const created = (await res.json()) as {
      id?: string;
      visionPath?: string;
      project?: { id: string; visionPath?: string };
    };
    projectId = created.project?.id ?? created.id ?? "";
    expect(projectId).toBeTruthy();
    visionRelPath = created.project?.visionPath ?? created.visionPath ?? ".agent-flow/VISION.md";

    const secondParent = join(server.home, "second-repo-parent");
    mkdirSync(secondParent, { recursive: true });
    projectBRepo = makeTempRepo(secondParent);
    const resB = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ name: "RD861 Vision Repo B", path: projectBRepo }),
    });
    expect(resB.ok, `create project B: ${resB.status}`).toBe(true);
    const createdB = (await resB.json()) as {
      id?: string;
      visionPath?: string;
      project?: { id: string; visionPath?: string };
    };
    projectBId = createdB.project?.id ?? createdB.id ?? "";
    expect(projectBId).toBeTruthy();
    projectBVisionRelPath =
      createdB.project?.visionPath ?? createdB.visionPath ?? ".agent-flow/VISION.md";
  });

  test.afterAll(async () => {
    await server?.stop();
  });

  test("Counterexample 1: delayed GET(A) delivered after PUT(B) succeeds never rolls back open editor", async ({
    browser,
  }) => {
    const visionA = "# Vision A\n\n## Protected areas\n- `src/a/**`";
    const visionB = "# Vision B\n\n## Protected areas\n- `src/b/**`";
    const visionApiPath = `/api/projects/${projectId}/vision`;
    const directVisionUrl = `${server.url}${visionApiPath}`;

    const seedRes = await fetch(directVisionUrl, {
      method: "PUT",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ vision: visionA }),
    });
    expect(seedRes.ok, `seed A: ${seedRes.status}`).toBe(true);

    let hooks: TimingGateHooks = {};
    const proxy = await startTimingProxy(server.url, () => hooks);
    const proxyLaunchUrl = server.launchUrl.replace(server.url, proxy.url);
    const proxyVisionUrl = `${proxy.url}${visionApiPath}`;

    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    try {
      await page.goto(proxyLaunchUrl);
      await page.goto(`${proxy.url}/projects/${projectId}/vision`);
      await expect.poll(() => readEditorText(page)).toBe(visionA);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();

      await replaceEditorText(page, visionB);

      const putHeld = deferred();
      const releasePut = deferred();
      const delayedGetReady = deferred();
      const releaseDelayedGet = deferred();
      let heldGetCount = 0;

      hooks = {
        beforeUpstream: async (method, reqPath) => {
          if (method === "PUT" && reqPath === visionApiPath) {
            putHeld.resolve();
            await releasePut.promise;
          }
        },
        beforeClientResponse: async (method, reqPath) => {
          if (method === "GET" && reqPath === visionApiPath && heldGetCount === 0) {
            heldGetCount += 1;
            delayedGetReady.resolve();
            await releaseDelayedGet.promise;
          }
        },
      };

      await page.getByRole("button", { name: "Review & save" }).click();
      const dialog = page.getByRole("dialog");
      const putResponsePromise = page.waitForResponse(
        (res) => res.url() === proxyVisionUrl && res.request().method() === "PUT",
      );
      await dialog.getByRole("button", { name: "Save to file" }).click();
      await putHeld.promise;

      await page.evaluate(() => {
        window.dispatchEvent(new Event("online"));
      });
      await delayedGetReady.promise;

      releasePut.resolve();
      const putRes = await putResponsePromise;
      expect(putRes.status()).toBe(200);
      const putBody = (await putRes.json()) as { vision: string; rev: string };
      expect(putBody.vision).toBe(visionB);

      await expect(dialog).toHaveCount(0);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();

      const delayedGetDelivered = page.waitForResponse(
        (res) => res.url() === proxyVisionUrl && res.request().method() === "GET",
      );
      releaseDelayedGet.resolve();
      const delayedGetRes = await delayedGetDelivered;
      expect(delayedGetRes.status()).toBe(200);
      const delayedBody = (await delayedGetRes.json()) as { vision: string };
      expect(delayedBody.vision).toBe(visionA);

      hooks = {};
      await page.waitForTimeout(250);

      expect(await readEditorText(page)).toBe(visionB);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(visionB);

      const independentGet = await fetch(directVisionUrl, {
        headers: { authorization: `Bearer ${server.token}` },
      });
      expect(independentGet.ok).toBe(true);
      expect(((await independentGet.json()) as { vision: string }).vision).toBe(visionB);

      const secondTab = await context.newPage();
      await secondTab.goto(`${proxy.url}/projects/${projectId}/vision`);
      await expect.poll(() => readEditorText(secondTab)).toBe(visionB);
      await secondTab.close();

      await page.reload();
      await expect.poll(() => readEditorText(page)).toBe(visionB);
    } finally {
      await context.close();
      await proxy.close();
    }
  });

  test("Counterexample 2: concurrent two-tab PUT accepts exactly one (200) and preserves loser (409) draft", async ({
    browser,
  }) => {
    const baseVision = "# Shared Base\n\n## Goals\n- Keep single source of truth";
    const draftTab1 = "# Tab 1 Edit\n\n## Goals\n- Ship conditional save";
    const draftTab2 = "# Tab 2 Edit\n\n## Goals\n- Preserve loser draft";
    const visionApiPath = `/api/projects/${projectId}/vision`;
    const directVisionUrl = `${server.url}${visionApiPath}`;

    const seedRes = await fetch(directVisionUrl, {
      method: "PUT",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ vision: baseVision }),
    });
    expect(seedRes.ok, `seed base: ${seedRes.status}`).toBe(true);

    let hooks: TimingGateHooks = {};
    const proxy = await startTimingProxy(server.url, () => hooks);
    const proxyLaunchUrl = server.launchUrl.replace(server.url, proxy.url);
    const proxyVisionUrl = `${proxy.url}${visionApiPath}`;

    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const tab1 = await context.newPage();
    const tab2 = await context.newPage();
    try {
      await tab1.goto(proxyLaunchUrl);
      await tab1.goto(`${proxy.url}/projects/${projectId}/vision`);
      await tab2.goto(`${proxy.url}/projects/${projectId}/vision`);

      await expect.poll(() => readEditorText(tab1)).toBe(baseVision);
      await expect.poll(() => readEditorText(tab2)).toBe(baseVision);

      await replaceEditorText(tab1, draftTab1);
      await replaceEditorText(tab2, draftTab2);

      let queuedPuts = 0;
      const bothQueued = deferred();
      const releaseBoth = deferred();

      hooks = {
        beforeUpstream: async (method, reqPath) => {
          if (method === "PUT" && reqPath === visionApiPath) {
            queuedPuts += 1;
            if (queuedPuts === 2) bothQueued.resolve();
            await releaseBoth.promise;
          }
        },
      };

      await tab1.getByRole("button", { name: "Review & save" }).click();
      await tab2.getByRole("button", { name: "Review & save" }).click();

      const resp1Promise = tab1.waitForResponse(
        (res) => res.url() === proxyVisionUrl && res.request().method() === "PUT",
      );
      const resp2Promise = tab2.waitForResponse(
        (res) => res.url() === proxyVisionUrl && res.request().method() === "PUT",
      );

      await tab1.getByRole("dialog").getByRole("button", { name: "Save to file" }).click();
      await tab2.getByRole("dialog").getByRole("button", { name: "Save to file" }).click();

      await bothQueued.promise;
      hooks = {};
      releaseBoth.resolve();

      const [resp1, resp2] = await Promise.all([resp1Promise, resp2Promise]);

      const statuses = [resp1.status(), resp2.status()].sort((a, b) => a - b);
      expect(statuses).toEqual([200, 409]);

      const tab1Won = resp1.status() === 200;
      const winnerTab = tab1Won ? tab1 : tab2;
      const loserTab = tab1Won ? tab2 : tab1;
      const winnerText = tab1Won ? draftTab1 : draftTab2;
      const loserText = tab1Won ? draftTab2 : draftTab1;

      await expect(winnerTab.getByRole("dialog")).toHaveCount(0);
      await expect(
        winnerTab.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();
      await expect.poll(() => readEditorText(winnerTab)).toBe(winnerText);
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(winnerText);

      await expect(loserTab.getByTestId("vision-conflict-banner")).toBeVisible();
      await expect(loserTab.getByRole("dialog")).toHaveCount(0);
      await expect.poll(() => readEditorText(loserTab)).toBe(loserText);

      await loserTab.getByRole("button", { name: "Review & save" }).click();
      const loserDialog = loserTab.getByRole("dialog");
      await expect(loserDialog).toBeVisible();
      await loserDialog.getByRole("button", { name: "Keep editing" }).click();
      await expect(loserDialog).toHaveCount(0);
      await expect.poll(() => readEditorText(loserTab)).toBe(loserText);
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(winnerText);

      const resubmitPromise = loserTab.waitForResponse(
        (res) => res.url() === proxyVisionUrl && res.request().method() === "PUT",
      );
      await loserTab.getByRole("button", { name: "Review & save" }).click();
      await loserTab.getByRole("dialog").getByRole("button", { name: "Save to file" }).click();
      const resubmitRes = await resubmitPromise;
      expect(resubmitRes.status()).toBe(200);
      await expect(
        loserTab.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(loserText);
    } finally {
      await context.close();
      await proxy.close();
    }
  });

  test("Preserved #907 flow: offline draft survives conflicting remote update on reconnect until explicit discard", async ({
    browser,
  }) => {
    const initial = "# Initial Saved\n\n## Protected areas\n- `src/dw1/**`";
    const remote = "# Remote Device Update\n\n## Protected areas\n- `src/remote/**`";
    const localDraft = "# Unsaved Offline Draft\n\n## Protected areas\n- `src/local/**`";
    const visionUrl = `${server.url}/api/projects/${projectId}/vision`;

    const seedRes = await fetch(visionUrl, {
      method: "PUT",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ vision: initial }),
    });
    expect(seedRes.ok, `seed initial: ${seedRes.status}`).toBe(true);

    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    try {
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/projects/${projectId}/vision`);
      await expect.poll(() => readEditorText(page)).toBe(initial);

      await context.setOffline(true);
      try {
        await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
        await replaceEditorText(page, localDraft);

        const remoteRes = await fetch(visionUrl, {
          method: "PUT",
          headers: {
            authorization: `Bearer ${server.token}`,
            "content-type": "application/json",
          },
          body: JSON.stringify({ vision: remote }),
        });
        expect(remoteRes.ok, `remote PUT: ${remoteRes.status}`).toBe(true);
      } finally {
        await context.setOffline(false);
      }

      await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(true);
      await expect(page.getByTestId("vision-conflict-banner")).toBeVisible();
      expect(await readEditorText(page)).toBe(localDraft);
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(remote);

      await page.getByRole("button", { name: "Review & save" }).click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toBeVisible();
      await dialog.getByRole("button", { name: "Keep editing" }).click();
      await expect(dialog).toHaveCount(0);
      await expect.poll(() => readEditorText(page)).toBe(localDraft);
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(remote);

      await page.getByRole("button", { name: "Discard draft and load saved version" }).click();
      await expect.poll(() => readEditorText(page)).toBe(remote);
      await expect(page.getByTestId("vision-conflict-banner")).toHaveCount(0);
      await expect(page.getByRole("button", { name: "Review & save" })).toBeDisabled();
    } finally {
      await context.close();
    }
  });

  test("Project switch counterexample: delayed GET(Project A) delivered after switching to Project B never overwrites B", async ({
    browser,
  }) => {
    const visionA = "# Project A Stale Vision\n\n## Protected areas\n- `src/alpha/**`";
    const visionB = "# Project B Active Vision\n\n## Protected areas\n- `src/beta/**`";
    const apiPathA = `/api/projects/${projectId}/vision`;
    const apiPathB = `/api/projects/${projectBId}/vision`;

    for (const [path, vision] of [
      [apiPathA, visionA],
      [apiPathB, visionB],
    ] as const) {
      const seedRes = await fetch(`${server.url}${path}`, {
        method: "PUT",
        headers: {
          authorization: `Bearer ${server.token}`,
          "content-type": "application/json",
        },
        body: JSON.stringify({ vision }),
      });
      expect(seedRes.ok, `seed ${path}: ${seedRes.status}`).toBe(true);
    }

    let hooks: TimingGateHooks = {};
    const proxy = await startTimingProxy(server.url, () => hooks);
    const proxyLaunchUrl = server.launchUrl.replace(server.url, proxy.url);

    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    try {
      await page.goto(proxyLaunchUrl);

      const getAHeld = deferred();
      const releaseGetA = deferred();
      let heldA = false;
      hooks = {
        beforeClientResponse: async (method, reqPath) => {
          if (method === "GET" && reqPath === apiPathA && !heldA) {
            heldA = true;
            getAHeld.resolve();
            await releaseGetA.promise;
          }
        },
      };

      await page.goto(`${proxy.url}/projects/${projectId}/vision`);
      await getAHeld.promise;

      await page.evaluate((nextPath) => {
        window.history.pushState({}, "", nextPath);
        window.dispatchEvent(new PopStateEvent("popstate"));
      }, `/projects/${projectBId}/vision`);

      await expect(page).toHaveURL(`${proxy.url}/projects/${projectBId}/vision`);
      await expect.poll(() => readEditorText(page)).toBe(visionB);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();

      releaseGetA.resolve();
      hooks = {};
      await page.waitForTimeout(250);

      expect(await readEditorText(page)).toBe(visionB);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();
      expect(readFileSync(join(server.repo, visionRelPath), "utf8")).toBe(visionA);
      expect(readFileSync(join(projectBRepo, projectBVisionRelPath), "utf8")).toBe(visionB);
    } finally {
      await context.close();
      await proxy.close();
    }
  });

  test("Preserved #907 R1 flow: project overview links to empty vision editor, creates file, and persists across reload", async ({
    browser,
  }) => {
    const emptyParent = join(server.home, "empty-vision-repo-parent");
    mkdirSync(emptyParent, { recursive: true });
    const emptyRepo = makeTempRepo(emptyParent);
    const createRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${server.token}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ name: "RD861 Empty Vision Repo", path: emptyRepo }),
    });
    expect(createRes.ok, `create empty project: ${createRes.status}`).toBe(true);
    const created = (await createRes.json()) as {
      id?: string;
      visionPath?: string;
      project?: { id: string; visionPath?: string };
    };
    const emptyProjectId = created.project?.id ?? created.id ?? "";
    const emptyVisionRel =
      created.project?.visionPath ?? created.visionPath ?? ".agent-flow/VISION.md";
    const createdVision = "# Safe Rollout\n\n## Protected areas\n- `src/dw1/**`";

    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await context.newPage();
    try {
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/projects/${emptyProjectId}?tab=settings`);
      await page.locator(`a[href="/projects/${emptyProjectId}/vision"]`).first().click();
      await expect(page).toHaveURL(`${server.url}/projects/${emptyProjectId}/vision`);

      const createBtn = page.getByRole("button", { name: "Create vision file" });
      await expect(createBtn).toBeDisabled();
      await expect(page.getByText(/No vision file yet/)).toBeVisible();

      await replaceEditorText(page, createdVision);
      await expect(page.getByTestId("protected-globs")).toContainText("src/dw1/**");
      await expect(createBtn).toBeEnabled();

      await createBtn.click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toBeVisible();
      await dialog.getByRole("button", { name: "Save to file" }).click();
      await expect(dialog).toHaveCount(0);
      await expect(
        page.getByTestId("vision-editor").getByText("Saved", { exact: true }),
      ).toBeVisible();
      expect(readFileSync(join(emptyRepo, emptyVisionRel), "utf8")).toBe(createdVision);

      await page.reload();
      await expect.poll(() => readEditorText(page)).toBe(createdVision);
      await expect(page.getByTestId("protected-globs")).toContainText("src/dw1/**");
      await expect(page.getByRole("button", { name: "Review & save" })).toBeDisabled();
    } finally {
      await context.close();
    }
  });
});
