import { execFileSync } from "node:child_process";
import { rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { expect, type Locator, type Page } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./server";

export const NARROW = { width: 320, height: 740 } as const;
export const WIDE = { width: 1280, height: 900 } as const;
const THEMES = ["light", "dark"] as const;

export interface WorkAssistServer extends E2eServer {
  holdFile: string;
  editFile: string;
}

export async function startWorkAssistServer(
  extraEnv: Record<string, string> = {},
  adjustEnv: (base: string, env: NodeJS.ProcessEnv) => NodeJS.ProcessEnv = (_base, env) => env,
): Promise<WorkAssistServer> {
  let holdFile = "";
  let editFile = "";
  const server = await startE2eServer({
    env: (base, env) => {
      holdFile = join(base, "hold-turn");
      editFile = join(base, "edit-turn");
      const script = join(base, "work-assist-provider.mjs");
      writeFileSync(
        script,
        `import { existsSync, mkdirSync, unlinkSync, writeFileSync } from "node:fs";
const out = (v) => process.stdout.write(JSON.stringify(v) + "\\n");
if (!process.argv.includes("--version")) {
  out({ type: "thread.started", thread_id: "work-assist-" + process.pid });
  while (existsSync(${JSON.stringify(holdFile)})) {
    await new Promise((done) => setTimeout(done, 200));
  }
  if (existsSync(${JSON.stringify(editFile)})) {
    if (!process.cwd().startsWith(${JSON.stringify(`${base}/`)})) throw new Error("Expected a test project");
    unlinkSync("README.md");
    mkdirSync("migrations", { recursive: true });
    writeFileSync("migrations/0001_init.sql", "create table demo (id integer);\\n");
    mkdirSync(".github/workflows", { recursive: true });
    writeFileSync(".github/workflows/ci.yml", "name: ci\\non: push\\n");
    const changes = [
      { path: "README.md", kind: "delete", diff: "-# Demo repo" },
      { path: "migrations/0001_init.sql", kind: "add", diff: "+create table demo (id integer);" },
      { path: ".github/workflows/ci.yml", kind: "add", diff: "+name: ci\\n+on: push" },
    ];
    out({ type: "item.completed", item: { id: "f1", type: "file_change", status: "completed", changes } });
  }
  out({ type: "item.completed", item: { id: "m1", type: "agent_message", text: "WORK_ASSIST_REPLY" } });
  out({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } });
}
`,
      );
      const bin = join(base, "af-bin", "work-assist-provider");
      writeFileSync(bin, `#!/bin/sh\nexec '${process.execPath}' '${script}' "$@"\n`, {
        mode: 0o755,
      });
      return adjustEnv(base, {
        ...env,
        ...extraEnv,
        AFDESK_TEST: "1",
        AFDESK_TEST_PROVIDER_BIN: bin,
      });
    },
  });
  return { ...server, holdFile, editFile };
}

export async function stopWorkAssistServer(server: WorkAssistServer | undefined) {
  if (!server) return;
  rmSync(server.holdFile, { force: true });
  await server.stop();
}

export async function api(
  page: Page,
  server: WorkAssistServer,
  method: string,
  path: string,
  data?: unknown,
) {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${server.token}` },
    data,
  });
  expect(res.ok(), `${method} ${path}: ${await res.text()}`).toBe(true);
  return res.json();
}

export async function openProject(page: Page, server: WorkAssistServer) {
  await page.goto(server.launchUrl);
  await api(page, server, "POST", "/setup/complete", {});
  await api(page, server, "PATCH", "/settings", {
    appearance: { language: "ko", theme: "light" },
  });
  const { project } = (await api(page, server, "POST", "/projects", {
    source: { type: "local", path: server.repo },
  })) as { project: { id: string } };
  return project.id;
}

export async function sessionOf(page: Page, server: WorkAssistServer, id: string) {
  const detail = await api(page, server, "GET", `/sessions/${id}`);
  return detail.session as { cwd: string; status: string };
}

export function addWorktree(server: WorkAssistServer, name: string) {
  const path = join(dirname(server.repo), name);
  execFileSync("git", ["worktree", "add", "-q", "-b", name, path], {
    cwd: server.repo,
    stdio: "ignore",
  });
  return path;
}

export async function createSession(
  page: Page,
  server: WorkAssistServer,
  projectId: string,
  text: string,
  worktreePath?: string,
) {
  const { sessionId } = (await api(page, server, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "codex",
    input: { text },
    ...(worktreePath ? { worktreePath } : {}),
  })) as { sessionId: string };
  return sessionId;
}

export async function waitForReply(page: Page, server: WorkAssistServer, sessionId: string) {
  await expect
    .poll(
      async () => JSON.stringify(await api(page, server, "GET", `/sessions/${sessionId}/snapshot`)),
      { timeout: 30_000 },
    )
    .toContain("WORK_ASSIST_REPLY");
  await expect
    .poll(async () => (await sessionOf(page, server, sessionId)).status)
    .not.toBe("running");
}

async function applyTheme(page: Page, server: WorkAssistServer, theme: "light" | "dark") {
  await api(page, server, "PATCH", "/settings", { appearance: { theme } });
  await expect(page.locator("html")).toHaveClass(
    theme === "dark" ? /(^|\s)dark(\s|$)/ : /^(?!.*(^|\s)dark(\s|$))/,
  );
}

export async function measureMatrix(
  page: Page,
  server: WorkAssistServer,
  name: string,
  open: () => Promise<Locator>,
  evidenceDir: string,
  check?: () => Promise<void>,
) {
  for (const viewport of [NARROW, WIDE]) {
    for (const theme of THEMES) {
      await page.setViewportSize(viewport);
      const target = await open();
      await applyTheme(page, server, theme);
      await target.scrollIntoViewIfNeeded();
      await expect(target).toBeVisible();
      const measured = await target.evaluate((element) => {
        const box = element.getBoundingClientRect();
        const clipped = [element, ...element.querySelectorAll("*")].filter((node) => {
          const el = node as HTMLElement;
          const style = getComputedStyle(el);
          if (style.display === "inline" || el.clientWidth <= 1) return false;
          return el.scrollWidth > el.clientWidth + 1;
        }).length;
        return {
          pageOverflow: document.documentElement.scrollWidth - window.innerWidth,
          left: Math.round(box.left),
          right: Math.round(box.right),
          width: Math.round(box.width),
          height: Math.round(box.height),
          clipped,
        };
      });
      console.log(`[measure] ${name} ${viewport.width} ${theme} ${JSON.stringify(measured)}`);
      expect(measured.pageOverflow).toBeLessThanOrEqual(0);
      expect(measured.left).toBeGreaterThanOrEqual(0);
      expect(measured.right).toBeLessThanOrEqual(viewport.width);
      expect(measured.clipped).toBe(0);
      await check?.();
      await page.screenshot({
        path: join(evidenceDir, `${name}-${viewport.width}-${theme}.png`),
      });
    }
  }
}
