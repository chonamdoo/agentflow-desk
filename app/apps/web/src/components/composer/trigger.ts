/** Composer `@` mention and `/` command detection. Pure, so it's easy to test. */

export interface Trigger {
  kind: "mention" | "command";
  /** Text typed after the trigger character. */
  query: string;
  /** Index of the trigger character in the text. */
  start: number;
}

/**
 * Find an active trigger ending at the caret:
 * - `@query` anywhere after whitespace or at the start;
 * - `/query` only at the very start of the message (commands and skills, including plugin
 *   ones such as `/plugin:command`).
 */
export function detectTrigger(text: string, caret: number): Trigger | null {
  const before = text.slice(0, caret);
  const mention = /(^|\s)@([\p{L}\p{M}\p{N}_./\\-]*)$/u.exec(before);
  if (mention) {
    const query = mention[2] ?? "";
    return { kind: "mention", query, start: caret - query.length - 1 };
  }
  const command = /^\/([\w:.-]*)$/.exec(before);
  if (command) return { kind: "command", query: command[1] ?? "", start: 0 };
  const inlineSkill = /(^|\s)\/(skill:[\w.-]*)$/i.exec(before);
  if (inlineSkill) {
    const query = inlineSkill[2] ?? "";
    return { kind: "command", query, start: caret - query.length - 1 };
  }
  return null;
}

export function rankCommands<T extends { name: string; kind?: string }>(
  commands: readonly T[],
  query: string,
): T[] {
  const q = query.toLowerCase();
  const keys = (c: T): string[] => {
    const lower = c.name.toLowerCase();
    if (c.kind === "skill") {
      if (lower.startsWith("skill:")) {
        return [lower, lower.slice("skill:".length)];
      }
      return [lower, `skill:${lower}`];
    }
    return [lower];
  };
  if (!q) return commands.slice();
  return commands.filter((c) => keys(c).some((k) => k.startsWith(q)));
}

/** Replace the trigger with `replacement` and return the new text and caret. */
export function applyTrigger(
  text: string,
  caret: number,
  trigger: Trigger,
  replacement: string,
): { text: string; caret: number } {
  const suffix = text.slice(caret);
  const separator = trigger.kind === "command" && /^\s/.test(suffix) ? "" : " ";
  const next = `${text.slice(0, trigger.start)}${replacement}${separator}${suffix}`;
  return { text: next, caret: trigger.start + replacement.length + 1 };
}
