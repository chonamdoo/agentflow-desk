import { Check, Folder, Home, Search } from "lucide-react";
import { type KeyboardEvent, type ReactElement, useRef, useState } from "react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

interface Choice {
  id: string;
  name: string;
}

function normalize(text: string) {
  return text.normalize("NFC").toLowerCase().trim();
}

export function ProjectChooser({
  projects,
  selectedId,
  title,
  children,
  onSelect,
  onHome,
}: {
  projects: readonly Choice[];
  selectedId?: string | null;
  title: string;
  children: ReactElement;
  onSelect: (projectId: string) => void;
  onHome?: () => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const term = normalize(query);
  const matches = open && term ? projects.filter((p) => normalize(p.name).includes(term)) : projects;
  const names = new Map<string, number>();
  if (open) {
    for (const project of matches) names.set(project.name, (names.get(project.name) ?? 0) + 1);
  }
  const move = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229 || event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
    const items = list.current?.querySelectorAll("button");
    if (!items?.length) return;
    const typing = event.target === search.current;
    const index = typing ? -1 : Array.prototype.indexOf.call(items, event.target);
    const last = items.length - 1;
    if (typing && event.key === "Enter" && term) {
      event.preventDefault();
      if (matches.length === 1 && matches[0]) {
        setOpen(false);
        onSelect(matches[0].id);
      } else items[0]?.focus();
      return;
    }
    if (typing && query && (event.key === "Home" || event.key === "End")) return;
    let next: number;
    switch (event.key) {
      case "ArrowDown": next = Math.min(last, index + 1); break;
      case "ArrowUp": next = typing ? last : index - 1; break;
      case "Home": next = 0; break;
      case "End": next = last; break;
      default: return;
    }
    event.preventDefault();
    (next < 0 ? search.current : items[next])?.focus();
  };
  const row = "flex min-h-12 w-full items-center gap-3 rounded-[var(--r-md)] px-3 py-2 text-left text-sm font-medium hover:bg-s2 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring aria-pressed:bg-s3 aria-pressed:text-[var(--ember)]";
  return (
    <Dialog open={open} onOpenChange={(next) => {
      if (next) setQuery("");
      setOpen(next);
    }}>
      <DialogTrigger asChild>{children}</DialogTrigger>
      <DialogContent className="flex max-h-[90dvh] flex-col gap-3 sm:max-w-[440px]" onKeyDown={move}>
        <DialogTitle className="pr-8">{title}</DialogTitle>
        <div className="relative shrink-0">
          <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-fg3" />
          <Input
            ref={search}
            type="search"
            aria-label={t("home.searchProjects")}
            placeholder={t("home.searchProjects")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            className="h-11 pl-9"
          />
        </div>
        <DialogDescription aria-live="polite" className="text-xs">
          {matches.length ? t("home.projectCount", { count: matches.length }) : t("search.noMatchesTitle")}
        </DialogDescription>
        <div ref={list} className="min-h-0 max-h-96 overflow-y-auto overscroll-contain scroll-thin">
          {onHome && !term && (
            <button type="button" className={row} aria-pressed={selectedId === null} onClick={() => {
              setOpen(false);
              onHome();
            }}>
              <Home className="size-4" /> {t("home.all")}
              {selectedId === null && <Check className="ml-auto size-4" />}
            </button>
          )}
          {open && matches.map((project) => (
            <button
              type="button"
              key={project.id}
              data-testid={`project-choice-${project.id}`}
              aria-pressed={selectedId === undefined ? undefined : project.id === selectedId}
              className={cn(row, "[overflow-wrap:anywhere]")}
              onClick={() => {
                setOpen(false);
                onSelect(project.id);
              }}
            >
              <Folder className="size-4 shrink-0" />
              <span className="min-w-0">
                {project.name}
                {(names.get(project.name) ?? 0) > 1 && (
                  <span className="block font-mono text-xs text-fg3">{project.id}</span>
                )}
              </span>
              {project.id === selectedId && <Check className="ml-auto size-4 shrink-0" />}
            </button>
          ))}
        </div>
      </DialogContent>
    </Dialog>
  );
}
