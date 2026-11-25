import {
  defaultSettings,
  type Settings,
  type SettingsPatch,
  type Snapshot,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { snapshotKey, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";

const fallback = defaultSettings();

/** Current settings plus a patch function (validated server-side by re-parsing). */
export function useSettings(): { settings: Settings; update: (patch: SettingsPatch) => void } {
  const client = useClient();
  const queryClient = useQueryClient();
  const settings = useSnapshotData((s) => s.settings, fallback);
  const m = useMutation({
    mutationFn: (patch: SettingsPatch) => client.updateSettings(patch),
    onSuccess: (next) => {
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => (s ? { ...s, settings: next } : s));
    },
    onError: (e) => toast.error("Setting not saved", { description: e.message }),
  });
  return { settings, update: (patch) => m.mutate(patch) };
}

export function SettingsSection({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: ReactNode;
}) {
  return (
    <section className="mb-7">
      <h2 className="text-[15.5px] font-semibold tracking-[-0.012em]">{title}</h2>
      {description && <p className="mt-1 text-[13px] text-muted-foreground">{description}</p>}
      <div className="mt-3.5 divide-y divide-border rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
        {children}
      </div>
    </section>
  );
}

/** Label + help on the left, control on the right. */
export function SettingRow({
  label,
  help,
  children,
  stacked = false,
}: {
  label: string;
  help?: ReactNode;
  children: ReactNode;
  stacked?: boolean;
}) {
  return (
    <div
      className={cn(
        "gap-4 px-4 py-3.5",
        stacked ? "space-y-3" : "flex items-center justify-between",
      )}
    >
      <div className="min-w-0">
        <div className="text-[13.5px] font-medium">{label}</div>
        {help && (
          <div className="mt-0.5 text-2xs leading-relaxed text-muted-foreground">{help}</div>
        )}
      </div>
      <div className={cn(!stacked && "shrink-0")}>{children}</div>
    </div>
  );
}

/** Compact segmented control. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
}: {
  value: T;
  /** `disabled` options can't be picked; `title` says why on hover. */
  options: { value: T; label: string; disabled?: boolean; title?: string }[];
  onChange: (v: T) => void;
}) {
  return (
    <div className="inline-flex h-8 items-center gap-0.5 rounded-full bg-[var(--sunk,var(--muted))] p-[3px] shadow-[inset_0_0_0_1px_var(--line,var(--border))]">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          aria-pressed={value === o.value}
          disabled={o.disabled}
          title={o.title}
          onClick={() => onChange(o.value)}
          className={cn(
            "h-full rounded-full px-3 text-xs text-muted-foreground transition-colors hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:text-muted-foreground",
            value === o.value &&
              "bg-[var(--s2,var(--card))] font-medium text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_1px_2px_oklch(0_0_0/24%)]",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}
