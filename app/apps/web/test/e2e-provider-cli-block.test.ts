import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { blockProviderClis, serverProviderClis } from "../e2e/support/provider-cli-block";

function writeProviderSource(cratesDir: string, adapters: string[], rows: string[]) {
  const adapterDir = join(cratesDir, "af-desk-server/src/providers");
  const registryDir = join(cratesDir, "af-policy/src");
  mkdirSync(adapterDir, { recursive: true });
  mkdirSync(registryDir, { recursive: true });
  const listed = adapters.map((name) => `    ${name} => ${name}Adapter,`).join("\n");
  writeFileSync(join(adapterDir, "mod.rs"), `supported_providers! {\n${listed}\n}\n`);
  for (const id of rows) {
    writeFileSync(join(adapterDir, `${id}.rs`), `    binary_name: "${id}-cli",\n`);
  }
  const registry = rows.map(
    (id) => `    ${id} => ProviderRegistration {\n        id: "${id}",\n    },`,
  );
  writeFileSync(
    join(registryDir, "providers.rs"),
    `provider_registry! {\n${registry.join("\n")}\n}\n`,
  );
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
    const clis = serverProviderClis();
    const env = blockProviderClis(runDir, { PATH: "/usr/bin" }, clis, "linux");
    const dir = join(runDir, "blocked-provider-cli");

    expect(env.PATH?.split(delimiter)).toEqual([dir, "/usr/bin"]);
    expect(readdirSync(dir).sort()).toEqual([...clis.binaryNames].sort());
    for (const binaryName of clis.binaryNames) {
      expect(spawnSync(join(dir, binaryName), ["--version"]).status).toBe(1);
    }
  });

  it("blocks a provider it has never seen", () => {
    writeProviderSource(runDir, ["Zephyr"], ["zephyr"]);
    const clis = serverProviderClis(runDir);

    expect(clis).toEqual({ ids: ["zephyr"], binaryNames: ["zephyr-cli"] });
    blockProviderClis(runDir, {}, clis, "linux");
    expect(readdirSync(join(runDir, "blocked-provider-cli"))).toEqual(["zephyr-cli"]);
    expect(blockProviderClis(runDir, {}, clis, "win32").AFDESK_TEST_DISCOVERY_BIN_ZEPHYR).toBe(
      join(runDir, "blocked-provider-cli", "absent"),
    );
  });

  it("fails when a registered provider's CLI cannot be read", () => {
    writeProviderSource(runDir, ["Zephyr", "Boreas"], ["zephyr"]);

    expect(() => serverProviderClis(runDir)).toThrow("2 adapters, 1 CLI names, 1 ids");
  });

  it("ignores cfg(test) modules while keeping real binary_name after cfg(test) methods", () => {
    writeProviderSource(runDir, ["Zephyr"], ["zephyr"]);
    writeFileSync(
      join(runDir, "af-desk-server/src/providers/mod.rs"),
      [
        "supported_providers! {",
        "    Zephyr => ZephyrAdapter,",
        "}",
        "#[cfg(test)]",
        "pub(crate) mod tests {",
        '    fn fixture() { let _ = Adapter { binary_name: "next-cli" }; }',
        "}",
        "",
      ].join("\n"),
    );
    writeFileSync(
      join(runDir, "af-desk-server/src/providers/zephyr.rs"),
      [
        "impl ZephyrAdapter {",
        "    #[cfg(test)]",
        "    pub(super) fn helper() -> bool { true }",
        "}",
        '    binary_name: "zephyr-cli",',
        "",
      ].join("\n"),
    );

    expect(serverProviderClis(runDir)).toEqual({ ids: ["zephyr"], binaryNames: ["zephyr-cli"] });
  });

  it("keeps a test's own fake CLIs first and every outside folder behind the stubs", () => {
    const fake = join(runDir, "fake-bin");
    const env = blockProviderClis(
      runDir,
      { PATH: [runDir, fake, "/opt/tools", "/usr/bin"].join(delimiter) },
      { ids: [], binaryNames: [] },
      "linux",
    );

    expect(env.PATH?.split(delimiter)).toEqual([
      runDir,
      fake,
      join(runDir, "blocked-provider-cli"),
      "/opt/tools",
      "/usr/bin",
    ]);
  });
});
