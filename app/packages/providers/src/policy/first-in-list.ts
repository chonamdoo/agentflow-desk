import type { RiskAssessment } from "./assessment";
import { locationsThrough, ranLists, withFunctions } from "./blocks";
import { MAX_LOCATIONS } from "./locations";
import { keptWords } from "./ps-assignments";
import { codeScripts, readings, scriptContext, scriptsOf } from "./ran-scripts";
import type { SimpleCommand } from "./shell";
import { type Feed, within } from "./stdin-scripts";
import type { RiskContext } from "./targets";

export type CommandCheck = (
  cmd: SimpleCommand,
  ctx: RiskContext,
  feeds: boolean,
) => RiskAssessment | undefined;

export const TOO_MANY_LOCATIONS: RiskAssessment = {
  risky: true,
  action: "outside_worktree",
  reason: "Changes folders in more ways than can be followed",
  always: true,
};

export function firstInList(
  list: SimpleCommand[],
  given: RiskContext,
  depth: number,
  check: CommandCheck,
  feeds = false,
): RiskAssessment | undefined {
  let heres = [withFunctions(list, given)];
  let head = 0;
  for (const [i, cmd] of list.entries()) {
    if (!cmd.piped) head = i;
    const piped = list[i + 1]?.piped === true;
    const feed = feedOf(list, i, head);
    for (const here of heres) {
      const inside = within(here, cmd, feed);
      for (const nested of cmd.nested) {
        const found = firstInList(nested, inside, depth, check, true);
        if (found) return found;
      }
      for (const ran of ranLists(cmd, inside)) {
        const found = firstInList(ran.list, ran.ctx, depth, check, feeds || piped);
        if (found) return found;
      }
      const scripts = [
        ...scriptsOf(cmd, here, depth, feed),
        ...codeScripts(cmd, here, depth, feed),
      ];
      for (const script of scripts) {
        const into = feeds || piped || script.feeds === true;
        const there = scriptContext(script, cmd, inside);
        for (const inner of readings(script, there)) {
          const found = firstInList(inner, there, depth + 1, check, into);
          if (found) return found;
        }
      }
      for (const one of withKept(cmd)) {
        const found = check(one, here, feeds || piped);
        if (found) return found;
      }
    }
    heres = locationsThrough(cmd, heres);
    if (heres.length > MAX_LOCATIONS) return TOO_MANY_LOCATIONS;
  }
  return undefined;
}

export function feedOf(list: SimpleCommand[], i: number, head: number): Feed {
  return list[i]?.piped ? { source: list[head], filtered: i - 1 !== head } : {};
}

export function withKept(cmd: SimpleCommand): SimpleCommand[] {
  const kept = keptWords(cmd);
  return kept ? [cmd, kept] : [cmd];
}
