import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { TailscaleEnvironmentInfo } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { readAfVersion } from "../src/af/host-posture";

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function stateRoot(lock?: unknown): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-posture-"));
  dirs.push(dir);
  if (lock !== undefined) writeFileSync(join(dir, "tools.lock.json"), JSON.stringify(lock));
  return dir;
}

describe("readAfVersion", () => {
  it("reports the pinned af version", async () => {
    const root = stateRoot({ schema: 1, af: { path: "/x/af", sha256: "0", version: "1.97.0" } });
    expect(await readAfVersion(async () => root)).toBe("1.97.0");
  });

  it("is undefined when unknown instead of guessing", async () => {
    expect(await readAfVersion(async () => stateRoot())).toBeUndefined();
    expect(await readAfVersion(async () => null)).toBeUndefined();
    expect(await readAfVersion(async () => stateRoot({ af: { version: 7 } }))).toBeUndefined();
    expect(
      await readAfVersion(async () => {
        throw new Error("no root");
      }),
    ).toBeUndefined();
  });

  it("fits the environment contract, which carries no execution grade", () => {
    const base = {
      schema: 1,
      environmentId: "env-1",
      serverVersion: "0.9.0",
      tailscaleIngress: true,
    };
    expect(TailscaleEnvironmentInfo.parse(base)).toEqual(base);
    const parsed = TailscaleEnvironmentInfo.parse({ ...base, afVersion: "1.97.0", grade: "A" });
    expect(parsed.afVersion).toBe("1.97.0");
    expect("grade" in parsed).toBe(false);
  });
});
