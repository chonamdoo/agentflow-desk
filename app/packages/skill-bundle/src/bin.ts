#!/usr/bin/env node
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { lockSkillsRepo, verifyLock } from "./lock";
import { MaterializeClientSchema, materializeSkill, verifyMaterialized } from "./materialize";

function readFlag(args: readonly string[], name: string): string | undefined {
  const idx = args.indexOf(name);
  if (idx === -1) return undefined;
  const val = args[idx + 1];
  if (!val || val.startsWith("--")) {
    throw new Error(`Missing value for flag ${name}`);
  }
  return val;
}

function hasFlag(args: readonly string[], name: string): boolean {
  return args.includes(name);
}

function defaultRepoRoot(): string {
  return fileURLToPath(new URL("../../../../", import.meta.url));
}

function main(): void {
  const [, , command, ...rest] = process.argv;

  if (command === "lock") {
    const repoRoot = resolve(readFlag(rest, "--repo-root") ?? defaultRepoRoot());
    const baseCommit = readFlag(rest, "--base-commit");
    const license = readFlag(rest, "--license");
    const toolPolicyRaw = readFlag(rest, "--tool-policy");
    const toolPolicy = toolPolicyRaw
      ? toolPolicyRaw
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean)
      : undefined;
    const result = lockSkillsRepo({
      repoRoot,
      baseCommit,
      defaultLicense: license,
      defaultToolPolicy: toolPolicy,
      writeFiles: true,
    });
    console.log(
      JSON.stringify(
        {
          ok: true,
          lockPath: result.lockPath,
          generatedPath: result.generatedPath,
          skills: result.lock.skills.length,
        },
        null,
        2,
      ),
    );
    return;
  }

  if (command === "materialize") {
    const client = MaterializeClientSchema.parse(readFlag(rest, "--client"));
    const cwd = readFlag(rest, "--cwd");
    if (!cwd) throw new Error("--cwd is required");
    const id = readFlag(rest, "--id");
    const version = readFlag(rest, "--version");
    const configPath = readFlag(rest, "--config");
    const result = materializeSkill({ client, cwd, id, version, configPath });
    console.log(JSON.stringify(result, null, 2));
    return;
  }

  if (command === "verify") {
    if (hasFlag(rest, "--materialized")) {
      const client = MaterializeClientSchema.parse(readFlag(rest, "--client"));
      const cwd = readFlag(rest, "--cwd");
      if (!cwd) throw new Error("--cwd is required");
      const clientVersion = readFlag(rest, "--client-version") ?? null;
      const homeDir = readFlag(rest, "--home");
      const id = readFlag(rest, "--id");
      const version = readFlag(rest, "--version");
      const configPath = readFlag(rest, "--config");
      const result = verifyMaterialized({
        client,
        cwd,
        clientVersion,
        homeDir,
        id,
        version,
        configPath,
      });
      console.log(JSON.stringify(result, null, 2));
      if (!result.ok) {
        process.exit(1);
      }
      return;
    }

    const repoRoot = resolve(readFlag(rest, "--repo-root") ?? defaultRepoRoot());
    const lockPath = readFlag(rest, "--lock");
    const baseLockPath = readFlag(rest, "--base-lock");
    const checkGenerated = !hasFlag(rest, "--skip-generated");
    const result = verifyLock({
      repoRoot,
      lockPath,
      baseLockPath,
      checkGenerated,
    });
    if (!result.ok) {
      console.error(JSON.stringify(result, null, 2));
      process.exit(1);
    }
    console.log(JSON.stringify({ ok: true, releaseCount: result.releaseCount }, null, 2));
    return;
  }

  console.error(
    "Usage: skills <lock | verify [--base-lock <path>] | materialize --client <claude|codex|agy> --cwd <dir> | verify --materialized --client <claude|codex|agy> --cwd <dir>>",
  );
  process.exit(2);
}

main();
