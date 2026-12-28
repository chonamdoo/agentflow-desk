import { searchTerms, type TranscriptSearchHit } from "@codeden/contracts";
import { useNavigate } from "@tanstack/react-router";
import { defaultFilter } from "cmdk";
import { TextSearch } from "lucide-react";
import { StatusDot } from "@/components/common/status-dot";
import { SnippetText } from "@/components/search/snippet-text";
import { CommandGroup, CommandItem } from "@/components/ui/command";
import { ageShort } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useProject, useSession } from "@/lib/queries";
import { hitKindLabel, hitLinkSearch, roleBadge, useTranscriptSearch } from "@/lib/search";

const HIT = "transcript-hit:";
const ALL = "transcript-all:";

/**
 * The palette's filter: transcript rows are already matches (the server searched), so they
 * always show, ranked just below every title match so their group sits under them.
 */
export function paletteFilter(value: string, search: string, keywords?: string[]): number {
  if (value.startsWith(HIT)) return 0.002;
  if (value.startsWith(ALL)) return 0.001;
  return defaultFilter(value, search, keywords);
}

function Badge({ children }: { children: string }) {
  return (
    <span className="shrink-0 rounded-sm border border-border px-1 text-3xs text-muted-foreground">
      {children}
    </span>
  );
}

function HitRow({
  hit,
  terms,
  onSelect,
}: {
  hit: TranscriptSearchHit;
  terms: string[];
  onSelect: () => void;
}) {
  // An older archived session isn't in the snapshot: it is fetched by id.
  const session = useSession(hit.sessionId);
  const project = useProject(session?.projectId);
  const { lang, t } = useI18n();
  const role = session ? roleBadge(session.role) : null;
  return (
    <CommandItem
      value={`${HIT}${hit.sessionId}:${hit.itemId}`}
      onSelect={onSelect}
      className="flex-col items-stretch gap-0.5"
    >
      <div className="flex min-w-0 items-center gap-2.5">
        <span className="flex size-4 shrink-0 items-center justify-center">
          {session ? <StatusDot status={session.status} /> : <TextSearch />}
        </span>
        <span className="min-w-0 truncate">
          {session ? (session.title ?? session.purpose) : "Session"}
        </span>
        {project && (
          <span className="min-w-0 truncate text-xs text-muted-foreground">{project.name}</span>
        )}
        {role && <Badge>{role}</Badge>}
        {session?.archivedAt && <Badge>{t("palette.archived")}</Badge>}
        <span className="flex-1" />
        <span className="shrink-0 text-3xs text-muted-foreground tabular-nums">
          {ageShort(hit.createdAt, lang)}
        </span>
      </div>
      <div className="flex min-w-0 gap-1.5 pl-6.5 text-xs text-muted-foreground">
        <span className="shrink-0 text-muted-foreground/70">{hitKindLabel(hit, lang)}</span>
        <SnippetText text={hit.snippet} terms={terms} className="truncate" />
      </div>
    </CommandItem>
  );
}

export function PaletteTranscripts({ search, close }: { search: string; close: () => void }) {
  const navigate = useNavigate();
  const { data, searching, error, offline, unauthorized } = useTranscriptSearch(search, {
    limit: 5,
  });
  const q = search.trim();
  if (!q || offline || unauthorized) return null;
  const terms = searchTerms(q);

  const open = (hit: TranscriptSearchHit) => {
    close();
    navigate({
      to: "/sessions/$sessionId",
      params: { sessionId: hit.sessionId },
      search: hitLinkSearch(hit),
    });
  };

  const note = error
    ? "Couldn't search transcripts"
    : !data
      ? "Searching transcripts…"
      : data.hits.length === 0 && !searching
        ? "No matches in transcripts"
        : null;

  return (
    <CommandGroup heading="Transcripts">
      {data?.hits.map((hit) => (
        <HitRow
          key={`${hit.sessionId}:${hit.itemId}`}
          hit={hit}
          terms={terms}
          onSelect={() => open(hit)}
        />
      ))}
      {note && <div className="px-2 py-1.5 pl-9 text-xs text-muted-foreground">{note}</div>}
      <CommandItem
        value={`${ALL}${q}`}
        onSelect={() => {
          close();
          navigate({ to: "/search", search: { q } });
        }}
        className="gap-2.5"
      >
        <span className="flex size-4 items-center justify-center text-muted-foreground [&_svg]:size-4">
          <TextSearch />
        </span>
        <span className="min-w-0 truncate">
          Search all transcripts for <span className="font-medium">“{q}”</span>
        </span>
      </CommandItem>
    </CommandGroup>
  );
}
