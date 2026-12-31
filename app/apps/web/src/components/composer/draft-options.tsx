import type { ProjectCheck, ProviderAccountWithStatus, ProviderInfo } from "@codeden/contracts";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { isAccountConnected, isBillingInactive } from "@/lib/account-rotation";
import { normalizeAccountFailoverProvider } from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { type DraftChoice, pickModel, type ResolvedDraft } from "@/lib/new-session";
import { ChecksToggle } from "./checks-toggle";
import { getEffortShortcutLabel } from "./effort-shortcut";
import { ModelPicker } from "./model-picker/model-picker";
import { PlanToggle } from "./pickers";
import { WorkspacePicker } from "./workspace-picker";

export function DraftOptions({
  providers,
  accounts,
  projectDefaultAccounts,
  choice,
  resolved,
  checks,
  projectPath,
  sending = false,
  onChange,
}: {
  providers: ProviderInfo[];
  accounts?: readonly ProviderAccountWithStatus[];
  projectDefaultAccounts?: Readonly<Record<string, string | null>>;
  /** The project's checks a new session would freeze. */
  checks: ProjectCheck[];
  choice: DraftChoice;
  resolved: ResolvedDraft;
  /** The project folder, named where the session runs in it. */
  projectPath: string;
  sending?: boolean;
  onChange: (next: DraftChoice) => void;
}) {
  const { t } = useI18n();
  const { provider } = resolved;
  const workspace = resolved.workspace === "repo_root" && <WorkspacePicker path={projectPath} />;
  if (!provider) {
    return (
      <>
        {workspace}
        <span className="px-2 text-xs text-muted-foreground">{t("newSession.noProvider")}</span>
      </>
    );
  }
  const normProvider = normalizeAccountFailoverProvider(provider.id);
  const rawProjectDefault =
    projectDefaultAccounts?.[normProvider] ?? projectDefaultAccounts?.[provider.id] ?? null;
  const defaultAccountId =
    rawProjectDefault &&
    accounts?.some(
      (entry) =>
        entry.account.id === rawProjectDefault &&
        normalizeAccountFailoverProvider(entry.account.providerKind) === normProvider &&
        entry.account.enabled &&
        entry.account.archivedAt === null &&
        !isBillingInactive(entry) &&
        isAccountConnected(entry),
    )
      ? rawProjectDefault
      : null;
  return (
    <>
      <div className="message-settings">{workspace}</div>
      <ModelPicker
        providers={providers}
        accounts={accounts}
        trackAccountSelection
        defaultAccountId={defaultAccountId}
        // The resolved choice, defaults included: what the first send starts.
        value={{
          provider: provider.id,
          ...(resolved.accountId ? { accountId: resolved.accountId } : {}),
          model: resolved.model,
          effort: resolved.effort,
          serviceTier: resolved.serviceTier ?? null,
        }}
        permissions={{
          value: resolved.autonomy,
          readOnlySupported: supportsReadOnly(provider),
          onChange: (autonomy) => onChange({ ...choice, autonomy }),
        }}
        shortcut
        effortShortcutLabel={sending ? null : getEffortShortcutLabel()}
        showServiceTier
        onChange={(next) => onChange(pickModel(choice, next))}
      />
      <div className="message-settings">
        <PlanToggle
          value={resolved.planMode}
          unavailable={
            provider.capabilities.planMode
              ? undefined
              : { provider: provider.displayName, wasOn: choice.planMode, canSwitch: true }
          }
          onChange={(planMode) => onChange({ ...choice, planMode })}
        />
        {checks.length > 0 && resolved.autonomy !== "read_only" && (
          <ChecksToggle
            checks={checks}
            value={{ untilPass: resolved.untilChecksPass, maxRounds: resolved.checkRounds }}
            onChange={(next) =>
              onChange({ ...choice, untilChecksPass: next.untilPass, checkRounds: next.maxRounds })
            }
          />
        )}
      </div>
    </>
  );
}
