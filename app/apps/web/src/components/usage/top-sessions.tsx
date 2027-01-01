import type { UsageSessionRow } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { GitMerge, GitPullRequest } from "lucide-react";
import { ProviderMark } from "@/components/common/bits";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { money, tokensOrUnknown } from "./format";

const SOURCE_LABELS: Record<UsageSessionRow["source"], string> = {
  user: "You",
  orchestrator: "Orchestrator",
  pm: "PM",
  automation: "Automation",
  factory: "Factory",
  utility: "Utility",
};

/** Sessions ranked by cost, each linking to its transcript. */
export function TopSessionsTable({
  sessions,
  empty = "No sessions in this range.",
  limit = 10,
}: {
  sessions: UsageSessionRow[];
  empty?: string;
  limit?: number;
}) {
  const { lang } = useI18n();
  if (sessions.length === 0) {
    return <p className="py-8 text-center text-xs text-muted-foreground">{empty}</p>;
  }
  return (
    <Table className="dt" data-testid="top-sessions">
      <TableHeader>
        <TableRow className="hover:bg-transparent">
          <TableHead>Session</TableHead>
          <TableHead>Model</TableHead>
          <TableHead>Started by</TableHead>
          <TableHead className="text-right">Turns</TableHead>
          <TableHead className="text-right">Tokens</TableHead>
          <TableHead className="text-right">Cost</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {sessions.slice(0, limit).map((s) => (
          <TableRow key={s.sessionId}>
            <TableCell className="max-w-80">
              <Link
                to="/sessions/$sessionId"
                params={{ sessionId: s.sessionId }}
                className="nara-focus-inset t-ui block truncate rounded-[var(--r-sm)] text-[var(--fg)] hover:underline"
              >
                {s.title}
              </Link>
              <span className="flex items-center gap-1.5 text-3xs text-fg4">
                {s.projectName ?? (s.role === "orchestrator" ? "Orchestrator" : "No project")}
                <span className="opacity-50">·</span>
                {ago(s.lastAt, lang)}
                {s.pr && (
                  <span className="inline-flex items-center gap-0.5">
                    <span className="opacity-50">·</span>
                    {s.pr.state === "merged" ? (
                      <GitMerge className="size-3 text-[var(--done)]" />
                    ) : (
                      <GitPullRequest className="size-3" />
                    )}
                    #{s.pr.number}
                  </span>
                )}
              </span>
            </TableCell>
            <TableCell>
              <span className="inline-flex items-center gap-1.5 font-mono text-3xs text-fg3">
                <ProviderMark provider={s.provider} className="size-3.5" />
                {s.model}
              </span>
            </TableCell>
            <TableCell className="text-fg3">{SOURCE_LABELS[s.source]}</TableCell>
            <TableCell className="num text-fg2">{s.turns}</TableCell>
            <TableCell className="num text-fg2">
              {tokensOrUnknown(s.tokens, s.unknownTokenTurns)}
            </TableCell>
            <TableCell className="num font-medium">{money(s.costUsd, s.estimated)}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}
