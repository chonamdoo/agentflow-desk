import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { blockProviderClis, serverProviderClis } from "../e2e/support/provider-cli-block";

const PROVIDERS_DIR = resolve(
  import.meta.dirname,
  "../../../../server-rs/crates/af-desk-server/src/providers",
);

function writeProviderSource(dir: string, registered: string[], described: string[]) {
  const lines = registered.map((name) => `    ${name} => ${name}Adapter,`).join("\n");
  writeFileSync(join(dir, "mod.rs"), `supported_providers! {\n${lines}\n}\n`);
  for (const id of described) {
    writeFileSync(
      join(dir, `${id}.rs`),
      `const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {\n    id: "${id}",\n    aliases: &[],\n    binary_name: "${id}-cli",\n};\n`,
    );
  }
}

describe("e2e provider CLI block", () => {
  let runDir = "";

  beforeEach(() => {
    runDir = mkdtempSync(join(tmpdir(), "provider-cli-block-"));
  });

  afterEach(() => {
    rmSync(runDir, { recursive: true, force: true });
  });

  it("puts a failing stub ahead of the installed CLI of every registered provider", () => {
    const clis = serverProviderClis(PROVIDERS_DIR);
    const env = blockProviderClis(runDir, { PATH: "/usr/bin" }, clis, "linux");
    const dir = join(runDir, "blocked-provider-cli");

    expect(env.PATH?.split(delimiter)).toEqual([dir, "/usr/bin"]);
    expect(readdirSync(dir).sort()).toEqual(clis.map((cli) => cli.binaryName).sort());
    for (const { binaryName } of clis) {
      expect(spawnSync(join(dir, binaryName), ["--version"]).status).toBe(1);
    }
  });

  it("blocks a provider it has never seen", () => {
    writeProviderSource(runDir, ["Zephyr"], ["zephyr"]);
    const clis = serverProviderClis(runDir);

    expect(clis).toEqual([{ id: "zephyr", binaryName: "zephyr-cli" }]);
    blockProviderClis(runDir, {}, clis, "linux");
    expect(readdirSync(join(runDir, "blocked-provider-cli"))).toEqual(["zephyr-cli"]);
    expect(blockProviderClis(runDir, {}, clis, "win32").AFDESK_TEST_DISCOVERY_BIN_ZEPHYR).toBe(
      join(runDir, "blocked-provider-cli", "absent"),
    );
  });

  it("fails when the CLI name of a registered provider cannot be read", () => {
    writeProviderSource(runDir, ["Zephyr", "Boreas"], ["zephyr"]);

    expect(() => serverProviderClis(runDir)).toThrow("2 registered, 1 read");
  });

  it("keeps a test's own fake CLIs first and every outside folder behind the stubs", () => {
    const fake = join(runDir, "fake-bin");
    const env = blockProviderClis(
      runDir,
      { PATH: [fake, "/opt/tools", "/usr/bin"].join(delimiter) },
      [],
      "linux",
    );

    expect(env.PATH?.split(delimiter)).toEqual([
      fake,
      join(runDir, "blocked-provider-cli"),
      "/opt/tools",
      "/usr/bin",
    ]);
  });
});
