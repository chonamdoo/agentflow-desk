import type { AgentConfigScope, LoadedHooks } from "@codeden/contracts";
import { AlertTriangle } from "lucide-react";
import type { ReactNode } from "react";
import { hookSummary } from "@/components/agents/agent-config-labels";
import { type MessageKey, type MessageParams, t as translateGlobal } from "@/lib/i18n";

export type TranslateFn = (key: MessageKey, params?: MessageParams) => string;

const HOOK_SCOPE_KEYS: Record<AgentConfigScope, MessageKey> = {
  user: "details.loaded.scope.user",
  project: "details.loaded.scope.project",
  local: "details.loaded.scope.local",
};

export interface LoadedRow {
  key: string;
  label: string;
  plainLabel?: boolean;
  detail?: string;
  sub?: string;
  title?: string;
  dim?: boolean;
  state?: { label: string; dot: string };
}

export function hookRows(
  loaded: LoadedHooks,
  translate: TranslateFn = translateGlobal,
): LoadedRow[] {
  const off = loaded.disabledBy !== null;
  const allLabel = translate("details.loaded.hooksAll");
  const disabledTip = translate("details.loaded.hooksDisabledTip");
  return loaded.hooks.map((h, i) => ({
    key: `${h.file}:${h.event}:${h.groupIndex ?? i}:${h.handlerIndex ?? i}`,
    label: `${h.event} · ${h.matcher || allLabel}`,
    detail: translate(HOOK_SCOPE_KEYS[h.scope]),
    sub:
      h.handler.type === "command"
        ? hookSummary(h.handler)
        : `${h.handler.type}: ${hookSummary(h.handler)}`,
    title: `${h.file}${off ? `\n${disabledTip}` : ""}`,
    dim: off,
  }));
}

export function hookNotices(
  loaded: LoadedHooks,
  translate: TranslateFn = translateGlobal,
): ReactNode {
  const items: Array<{ key: string; tone: "warn" | "error"; text: ReactNode }> = [];
  const winner = loaded.disabledBy;
  if (winner) {
    items.push({
      key: "off",
      tone: "warn",
      text: (
        <>
          {translate("details.loaded.hooksOffBefore")}
          <Path file={winner} />
          {translate("details.loaded.hooksOffAfter")}
        </>
      ),
    });
  }
  for (const s of loaded.sources) {
    if (s.error) {
      items.push({ key: `error:${s.file}`, tone: "error", text: s.error });
    } else if (s.disableAllHooks && s.file !== winner) {
      items.push({
        key: `sets:${s.file}`,
        tone: "warn",
        text: winner ? (
          <>
            <Path file={s.file} />
            {translate("details.loaded.hooksAlsoDisabledAfter")}
          </>
        ) : (
          <>
            <Path file={s.file} />
            {translate("details.loaded.hooksOverriddenAfter")}
          </>
        ),
      });
    }
  }
  if (items.length === 0) return null;
  return (
    <div className="space-y-1 border-b border-border px-3 py-1.5">
      {items.map((n) => (
        <p
          key={n.key}
          className={`flex gap-1.5 text-3xs ${n.tone === "error" ? "text-status-failed" : "text-status-waiting"}`}
        >
          <AlertTriangle className="mt-px size-3 shrink-0" />
          <span className="min-w-0 break-words">{n.text}</span>
        </p>
      ))}
    </div>
  );
}

function Path({ file }: { file: string }) {
  return (
    <span className="font-mono" title={file}>
      {file}
    </span>
  );
}
