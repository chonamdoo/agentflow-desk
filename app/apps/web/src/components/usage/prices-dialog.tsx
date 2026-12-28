import type { ModelPrice, SnapshotProviderDescriptor } from "@codeden/contracts";
import { Pencil, Tag, Trash2 } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { NumberField } from "@/components/common/number-field";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useSaveUsageSettings, useUsageSettings } from "./api";
import { localToday, PROVIDER_NAMES } from "./format";

const EMPTY_PROVIDERS: readonly SnapshotProviderDescriptor[] = [];

const FIELDS = [
  ["inputPerMTok", "Input"],
  ["outputPerMTok", "Output"],
  ["cacheReadPerMTok", "Cache read"],
  ["cacheWritePerMTok", "Cache write"],
] as const;

/** A price being typed: an empty price box counts as $0. */
type Draft = { provider: string | null; model: string } & Record<
  (typeof FIELDS)[number][0],
  number | null
>;

const emptyDraft: Draft = {
  provider: null,
  model: "",
  inputPerMTok: null,
  outputPerMTok: null,
  cacheReadPerMTok: null,
  cacheWritePerMTok: null,
};

export function PricesDialog() {
  const settings = useUsageSettings();
  const save = useSaveUsageSettings();
  const providers = useOptionalSnapshotData((s) => s.providers ?? EMPTY_PROVIDERS, EMPTY_PROVIDERS);
  const [draft, setDraft] = useState<Draft>(emptyDraft);
  const defaultProvider = providers[0]?.id ?? "";
  const effectiveProvider = draft.provider ?? defaultProvider;
  const current = settings.data?.settings;
  const overrides = current?.prices ?? [];
  const bundled = settings.data?.bundledPrices ?? [];
  const overridden = new Set(overrides.map((p) => `${p.provider}:${p.model}`));

  const savePrices = (prices: ModelPrice[], message: string) => {
    if (!current) return;
    save.mutate(
      { ...current, prices },
      { onSuccess: () => toast.success(message), onError: (e) => toast.error(e.message) },
    );
  };

  const add = () => {
    if (!draft.model.trim()) {
      toast.error("Enter a model id");
      return;
    }
    const providerId = effectiveProvider.trim();
    if (!providerId) {
      toast.error("Enter a provider id");
      return;
    }
    const price: ModelPrice = {
      provider: providerId,
      model: draft.model.trim(),
      inputPerMTok: draft.inputPerMTok ?? 0,
      outputPerMTok: draft.outputPerMTok ?? 0,
      cacheReadPerMTok: draft.cacheReadPerMTok ?? 0,
      cacheWritePerMTok: draft.cacheWritePerMTok ?? 0,
      asOf: localToday(),
    };
    const rest = overrides.filter(
      (p) => !(p.provider === price.provider && p.model === price.model),
    );
    savePrices([...rest, price], `Price for ${price.model} saved`);
    setDraft(emptyDraft);
  };

  const edit = (p: ModelPrice) =>
    setDraft({
      provider: p.provider,
      model: p.model,
      inputPerMTok: p.inputPerMTok,
      outputPerMTok: p.outputPerMTok,
      cacheReadPerMTok: p.cacheReadPerMTok,
      cacheWritePerMTok: p.cacheWritePerMTok,
    });

  const row = (p: ModelPrice, override: boolean) => (
    <TableRow key={`${override ? "o" : "b"}:${p.provider}:${p.model}`}>
      <TableCell className="py-1.5 text-muted-foreground">
        {providers.find((entry) => entry.id === p.provider)?.displayName ??
          PROVIDER_NAMES[p.provider] ??
          p.provider}
      </TableCell>
      <TableCell className="py-1.5 font-mono">
        {p.model}
        {!override && overridden.has(`${p.provider}:${p.model}`) && (
          <span className="ml-1.5 text-2xs text-muted-foreground">(overridden)</span>
        )}
      </TableCell>
      {FIELDS.map(([k]) => (
        <TableCell key={k} className="py-1.5 text-right font-mono tabular-nums">
          ${p[k]}
        </TableCell>
      ))}
      <TableCell className="py-1.5 text-right text-2xs text-muted-foreground">{p.asOf}</TableCell>
      <TableCell className="py-1.5 text-right">
        {override ? (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={`Remove ${p.model} override`}
            onClick={() =>
              savePrices(
                overrides.filter((o) => o !== p),
                "Override removed",
              )
            }
          >
            <Trash2 />
          </Button>
        ) : (
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={`Override ${p.model}`}
            onClick={() => edit(p)}
          >
            <Pencil />
          </Button>
        )}
      </TableCell>
    </TableRow>
  );

  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          aria-label="Prices"
          className="h-8 gap-1.5 text-xs max-sm:size-11 max-sm:px-0"
        >
          <Tag className="size-3.5" aria-hidden="true" />
          <span className="max-sm:sr-only">Prices</span>
        </Button>
      </DialogTrigger>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-3xl">
        <DialogHeader>
          <DialogTitle>Model prices</DialogTitle>
          <DialogDescription>
            USD per million tokens. Estimated costs use these when a provider reports no cost (Codex
            always, Claude never). List prices are bundled with the date they were checked; your
            overrides win.
          </DialogDescription>
        </DialogHeader>
        <div className="well grid grid-cols-3 gap-2 p-3 text-xs md:grid-cols-7">
          <Input
            aria-label="Provider"
            className="h-7"
            value={effectiveProvider}
            onChange={(e) => setDraft({ ...draft, provider: e.target.value })}
            placeholder="provider"
          />
          <Input
            aria-label="Model id"
            className="col-span-2 h-7 font-mono"
            value={draft.model}
            onChange={(e) => setDraft({ ...draft, model: e.target.value })}
            placeholder="model id"
          />
          {FIELDS.map(([k, label]) => (
            <NumberField
              key={k}
              aria-label={`${label} per million tokens`}
              decimal
              optional
              min={0}
              className="h-7"
              value={draft[k]}
              onChange={(v) => setDraft((d) => ({ ...d, [k]: v }))}
              placeholder={label}
            />
          ))}
          <div className="col-span-3 flex justify-end md:col-span-7">
            <Button size="sm" onClick={add} disabled={save.isPending || !current}>
              Save price
            </Button>
          </div>
        </div>
        <Table className="dt">
          <TableHeader>
            <TableRow className="hover:bg-transparent">
              <TableHead>Provider</TableHead>
              <TableHead>Model</TableHead>
              {FIELDS.map(([k, label]) => (
                <TableHead key={k} className="text-right">
                  {label}
                </TableHead>
              ))}
              <TableHead className="text-right">Checked</TableHead>
              <TableHead className="w-8" />
            </TableRow>
          </TableHeader>
          <TableBody>
            {overrides.map((p) => row(p, true))}
            {bundled.map((p) => row(p, false))}
          </TableBody>
        </Table>
      </DialogContent>
    </Dialog>
  );
}
