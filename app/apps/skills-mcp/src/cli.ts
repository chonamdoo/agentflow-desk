export interface ParsedCliArgs {
  readonly onlyId?: string;
}

export class CliArgumentError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "CliArgumentError";
  }
}

const VALID_SKILL_ID_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;

export function parseCliArgs(argv: readonly string[]): ParsedCliArgs {
  let onlyId: string | undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === undefined) continue;
    if (arg !== "--only") {
      throw new CliArgumentError(`Unsupported argument '${arg}'. Only --only <id> is accepted.`);
    }
    if (onlyId !== undefined) {
      throw new CliArgumentError("--only may be specified at most once.");
    }
    const next = argv[i + 1];
    if (next === undefined || next.startsWith("-") || !VALID_SKILL_ID_RE.test(next)) {
      throw new CliArgumentError("--only requires a valid skill id.");
    }
    onlyId = next;
    i += 1;
  }

  return onlyId === undefined ? {} : { onlyId };
}
