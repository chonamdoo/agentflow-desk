#!/usr/bin/env node
import { CliArgumentError, parseCliArgs } from "./cli";
import { startSkillsMcpStdioServer } from "./transport/stdio-server";
import { buildAllowlist } from "./wire/allowlist";
import { createSkillsWire } from "./wire/skills-wire";

async function main(): Promise<void> {
  let parsedArgs: ReturnType<typeof parseCliArgs>;
  try {
    parsedArgs = parseCliArgs(process.argv.slice(2));
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    process.stderr.write(`desk-skills: ${msg}\n`);
    process.exitCode = err instanceof CliArgumentError ? 2 : 1;
    return;
  }

  let registry: ReturnType<typeof buildAllowlist>;
  try {
    registry = buildAllowlist({ onlyId: parsedArgs.onlyId });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    process.stderr.write(`desk-skills: ${msg}\n`);
    process.exitCode = 1;
    return;
  }

  const wire = createSkillsWire(registry);
  const server = await startSkillsMcpStdioServer({
    wire,
    onError: (err) => {
      process.stderr.write(`desk-skills: ${err.message}\n`);
    },
  });

  await server.closed;
}

main().catch((err) => {
  const msg = err instanceof Error ? err.message : String(err);
  process.stderr.write(`desk-skills: fatal startup error: ${msg}\n`);
  process.exit(1);
});
