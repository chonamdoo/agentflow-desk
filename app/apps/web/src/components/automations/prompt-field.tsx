import type { AutomationTrigger } from "@codeden/contracts";
import { Braces, ChevronDown } from "lucide-react";
import { useRef } from "react";
import type { CodeEditorApi } from "@/components/editor/code-editor";
import { CodeEditor } from "@/components/on-demand";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useI18n } from "@/lib/i18n";
import { placeholdersFor } from "./meta";

/** The "Insert placeholder" menu: always-available fields plus the trigger event's. */
function PlaceholderMenu({
  trigger,
  onPick,
  onClosed,
  disabled,
}: {
  trigger: AutomationTrigger;
  onPick: (token: string) => void;
  /** Called instead of focusing the trigger again when the menu closes. */
  onClosed: () => void;
  disabled?: boolean;
}) {
  const { lang, t } = useI18n();
  const groups = placeholdersFor(trigger, lang);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button size="xs" variant="outline" disabled={disabled}>
          <Braces /> {t("automations.form.insertPlaceholder")}{" "}
          <ChevronDown className="opacity-60" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        className="max-h-80 w-72 overflow-y-auto"
        // Put the cursor back in the editor, so typing carries on after the placeholder.
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          onClosed();
        }}
      >
        {groups.map((g, i) => (
          <div key={g.group}>
            {i > 0 && <DropdownMenuSeparator />}
            <DropdownMenuLabel className="text-3xs uppercase tracking-wide text-muted-foreground">
              {g.group}
            </DropdownMenuLabel>
            {g.items.map((p) => (
              <DropdownMenuItem key={p.token} onSelect={() => onPick(p.token)}>
                <span className="flex-1 text-xs">{p.label}</span>
                <code className="font-mono text-3xs text-muted-foreground">{p.token}</code>
              </DropdownMenuItem>
            ))}
          </div>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/**
 * The automation's prompt (or PM message) in a roomy Markdown editor, with an "Insert
 * placeholder" menu that inserts at the cursor. Read-only automations show plain text.
 */
export function PromptField({
  label,
  value,
  onChange,
  trigger,
  disabled,
  docKey,
  placeholder,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  trigger: AutomationTrigger;
  disabled?: boolean;
  docKey: string;
  placeholder: string;
}) {
  const { t } = useI18n();
  const [before, after] = t("automations.form.promptHelp").split("{token}");
  const api = useRef<CodeEditorApi | null>(null);
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-end gap-2">
        <span className="min-w-0 flex-auto text-xs font-medium">{label}</span>
        {!disabled && (
          <PlaceholderMenu
            trigger={trigger}
            onPick={(token) => api.current?.insert(token)}
            onClosed={() => api.current?.focus()}
          />
        )}
      </div>
      <div className="well h-[26rem] overflow-hidden" data-testid="prompt-editor">
        {disabled ? (
          <pre className="h-full overflow-auto p-4 font-mono text-[length:var(--t-ui)] leading-relaxed whitespace-pre-wrap text-muted-foreground scroll-thin">
            {value}
          </pre>
        ) : (
          <CodeEditor
            value={value}
            onChange={onChange}
            path="prompt.md"
            docKey={docKey}
            apiRef={api}
            placeholder={placeholder}
          />
        )}
      </div>
      <p className="text-3xs text-muted-foreground">
        {before}
        <code className="font-mono">{"{{project.name}}"}</code>
        {after}
      </p>
    </div>
  );
}
