import { execFileSync } from "node:child_process";
import { appendFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("commit and push from Changes report the result the server gave", async ({ page }) => {
  test.setTimeout(60_000);
  const server = await startE2eServer({ env: withClaudeDiscovery });
  try {
    const git = (...args: string[]) =>
      execFileSync("git", args, { cwd: server.repo, encoding: "utf8" }).trim();
    const remote = join(server.home, "origin.git");
    execFileSync("git", ["init", "-q", "--bare", remote]);
    git("remote", "add", "origin", remote);
    git("checkout", "-q", "-b", "feat/apply-window");

    const call = async <T>(path: string, data: object): Promise<T> => {
      const response = await page.request.post(`${server.url}/api${path}`, {
        headers: { authorization: `Bearer ${server.token}` },
        data,
      });
      expect(response.ok(), `${path} ${response.status()}`).toBe(true);
      return (await response.json()) as T;
    };
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(server.launchUrl);
    await call("/setup/complete", {});
    const { project } = await call<{ project: { id: string } }>("/projects", {
      name: "Commit and push",
      path: server.repo,
      defaultBranch: "main",
    });
    const { session } = await call<{ session: { id: string } }>("/sessions", {
      projectId: project.id,
      provider: "claude",
      model: discoveredModel,
      purpose: "Commit and push",
      role: "agent",
      workKey: "branch:commit-and-push",
      autonomy: "supervised",
      cwd: server.repo,
    });
    appendFileSync(join(server.repo, "README.md"), "\nApplications close on the 20th.\n");

    await page.goto(`${server.url}/sessions/${session.id}`, { waitUntil: "networkidle" });
    await page.keyboard.press("Alt+1");
    const changes = page.getByTestId("diff-panel");
    const commit = changes.getByRole("button", { name: "Commit", exact: true });
    await expect(commit).toBeEnabled();
    await commit.click();
    const dialog = page.getByRole("dialog", { name: /Commit changes|변경 사항 Commit/ });
    await dialog.getByLabel(/Commit message|Commit 메시지/).fill("Say when applications close");
    await dialog.getByRole("button", { name: "Commit", exact: true }).click();

    await expect.poll(() => git("log", "-1", "--format=%s")).toBe("Say when applications close");
    const sha = git("rev-parse", "HEAD");
    const shortSha = sha.slice(0, 7);
    await expect(
      page.getByText(new RegExp(`Committed ${shortSha}|Commit 완료 \\(${shortSha}\\)`)),
    ).toBeVisible();
    await expect(dialog).toBeHidden();
    await expect(page.getByText(/Commit failed|Commit 실패/)).toHaveCount(0);

    await changes.getByRole("button", { name: "Push", exact: true }).click();
    await expect(
      page.getByText(/Pushed feat\/apply-window to origin|origin에 feat\/apply-window Push 완료/),
    ).toBeVisible();
    await expect(page.getByText(/Push failed|Push 실패/)).toHaveCount(0);
    expect(git("ls-remote", "origin", "refs/heads/feat/apply-window")).toContain(sha);
  } finally {
    await server.stop();
  }
});
