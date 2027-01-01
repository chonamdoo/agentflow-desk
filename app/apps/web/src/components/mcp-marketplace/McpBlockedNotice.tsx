import { useI18n } from "@/lib/i18n";
import { useProviderChoices } from "@/lib/provider-choices";

export function McpBlockedNotice({ providers }: { providers: readonly string[] }) {
  const { t } = useI18n();
  const choices = useProviderChoices({});
  if (providers.length === 0) return null;
  return (
    <p role="status" className="break-words text-2xs text-needs">
      {t("mcp.custom.sseBlocked", { providers: providers.map(choices.label).join(" · ") })}
    </p>
  );
}
