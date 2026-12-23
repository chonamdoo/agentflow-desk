import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

const PROGRAM = "#!/bin/sh\nexit 0\n";
const HASH = createHash("sha256").update(PROGRAM).digest("hex");

const CASES = [
  { name: "nothing is configured", ready: false, vars: () => ({}) },
  {
    name: "only the program is configured",
    ready: false,
    vars: (bin: string) => ({ AFDESK_WHISPER_CLI_BIN: bin }),
  },
  {
    name: "the checksum belongs to another file",
    ready: false,
    vars: (bin: string) => ({
      AFDESK_WHISPER_CLI_BIN: bin,
      AFDESK_WHISPER_CLI_SHA256: "0".repeat(64),
    }),
  },
  {
    name: "the program is not there",
    ready: false,
    vars: (bin: string) => ({
      AFDESK_WHISPER_CLI_BIN: `${bin}-missing`,
      AFDESK_WHISPER_CLI_SHA256: HASH,
    }),
  },
  {
    name: "both values match the program",
    ready: true,
    vars: (bin: string) => ({
      AFDESK_WHISPER_CLI_BIN: bin,
      AFDESK_WHISPER_CLI_SHA256: HASH,
    }),
  },
];

for (const { name, ready, vars } of CASES) {
  test(`local dictation says what it needs when ${name}`, async ({ page }) => {
    const server = await startE2eServer({
      env: (base, env) => {
        const bin = join(base, "whisper-cli");
        writeFileSync(bin, PROGRAM, { mode: 0o755 });
        const { AFDESK_WHISPER_CLI_BIN: _b, AFDESK_WHISPER_CLI_SHA256: _s, ...rest } = env;
        return { ...rest, ...vars(bin) };
      },
    });
    try {
      const call = async (method: string, path: string, data: object) => {
        const response = await page.request.fetch(`${server.url}/api/${path}`, {
          method,
          headers: { authorization: `Bearer ${server.token}` },
          data,
        });
        expect(response.ok(), `${path} ${response.status()}`).toBe(true);
      };
      await call("POST", "setup/complete", {});
      await call("PATCH", "settings", {
        appearance: { language: "ko" },
        voice: { dictation: { engine: "local" } },
      });
      await page.goto(server.launchUrl);
      await page.goto(`${server.url}/settings/voice`);
      const guide = page.getByText(/whisper-cli를 설치하고.*위치와 SHA-256.*README/);
      const normal = page.getByText("오디오가 외부로 전송되지 않습니다.");
      await expect(ready ? normal : guide).toBeVisible();
      await expect(ready ? guide : normal).toHaveCount(0);
      await page.reload();
      await expect(ready ? normal : guide).toBeVisible();
      await expect(ready ? guide : normal).toHaveCount(0);
      await expect(
        page.getByTestId("whisper-model-status").getByRole("button", { name: "Download" }),
      ).toHaveCount(ready ? 1 : 0);
      if (process.env.SHOTS)
        await page.screenshot({ path: `${process.env.SHOTS}/${name.replaceAll(" ", "-")}.png` });
    } finally {
      await server.stop();
    }
  });
}
