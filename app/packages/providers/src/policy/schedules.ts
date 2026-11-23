import { type RiskAssessment, risky } from "./assessment";

const SHOWS = /^-[lVT]$/;
const VALUED = /^-[uc]$/;

export function crontabChange(bin: string, args: readonly string[]): RiskAssessment | undefined {
  if (bin !== "crontab") return undefined;
  const words = args.filter((a, i) => !VALUED.test(a) && !VALUED.test(args[i - 1] ?? ""));
  if (words.some((a) => SHOWS.test(a))) return undefined;
  return risky("outside_worktree", "Changes the user's crontab, which runs commands later");
}
