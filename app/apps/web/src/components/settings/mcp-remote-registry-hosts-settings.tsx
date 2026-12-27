import { HttpEndpointHostSchema, type Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import { type FormEvent, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ApiRequestError } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { snapshotKey } from "@/lib/queries";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { useOwnerSettingsAccess } from "./use-owner-settings-access";

export function McpRemoteRegistryHostsSettings() {
  const { settings, updateAsync, isPending } = useSettings();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const access = useOwnerSettingsAccess();
  const disconnected = useClientDisconnected();
  const hosts = settings.mcp.remoteRegistryHosts;
  const [hostInput, setHostInput] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const mutatingRef = useRef(false);
  const readOnly = access !== "owner";
  const isLocked = readOnly || disconnected || isPending || mutating;

  const getCommittedHosts = (): readonly string[] =>
    queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.mcp.remoteRegistryHosts ?? hosts;

  const commitHosts = async (nextHosts: string[], onSuccess?: () => void) => {
    if (mutatingRef.current || readOnly || disconnected || isPending) return;
    mutatingRef.current = true;
    setMutating(true);
    setError(null);
    try {
      await updateAsync({ mcp: { remoteRegistryHosts: nextHosts } });
      onSuccess?.();
    } catch (err) {
      if (err instanceof ApiRequestError && err.code === "owner_required") {
        setError(t("settings.mcpHosts.ownerOnly"));
      } else {
        setError(
          err instanceof Error && err.message ? err.message : t("settings.mcpHosts.saveError"),
        );
      }
    } finally {
      mutatingRef.current = false;
      setMutating(false);
    }
  };

  const handleAdd = (event: FormEvent) => {
    event.preventDefault();
    if (isLocked || mutatingRef.current) return;
    const candidate = hostInput.trim();
    const parsed = HttpEndpointHostSchema.safeParse(candidate);
    if (!parsed.success) {
      setError(t("settings.mcpHosts.invalidError"));
      return;
    }
    const committedHosts = getCommittedHosts();
    if (committedHosts.includes(parsed.data)) {
      setError(t("settings.mcpHosts.duplicateError", { host: parsed.data }));
      return;
    }
    setError(null);
    void commitHosts([...committedHosts, parsed.data], () => {
      setHostInput("");
    });
  };

  const handleRemove = (host: string) => {
    if (isLocked || mutatingRef.current) return;
    const committedHosts = getCommittedHosts();
    void commitHosts(committedHosts.filter((entry) => entry !== host));
  };

  return (
    <SettingsSection
      testId="mcp-remote-registry-hosts-section"
      title={t("settings.mcpHosts.title")}
      description={t("settings.mcpHosts.desc")}
    >
      <SettingRow
        label={t("settings.mcpHosts.rowLabel")}
        help={
          hosts.length > 0
            ? t("settings.mcpHosts.rowCount", { count: hosts.length })
            : t("settings.mcpHosts.empty")
        }
        stacked
      >
        <div className="space-y-2">
          {hosts.length > 0 && (
            <ul className="flex flex-wrap gap-1.5" data-testid="mcp-remote-registry-hosts-list">
              {hosts.map((host) => (
                <li
                  key={host}
                  data-testid={`mcp-remote-registry-host-${host}`}
                  className="inline-flex h-8 items-center gap-1.5 rounded-md border border-border px-2 font-mono text-xs"
                >
                  <span>{host}</span>
                  <button
                    type="button"
                    disabled={isLocked}
                    aria-label={t("settings.mcpHosts.removeAria", { host })}
                    onClick={() => handleRemove(host)}
                    className="rounded text-muted-foreground hover:text-foreground disabled:cursor-not-allowed disabled:opacity-50"
                  >
                    <X className="size-3" aria-hidden />
                  </button>
                </li>
              ))}
            </ul>
          )}
          <form onSubmit={handleAdd} className="flex flex-wrap items-center gap-1.5">
            <Input
              value={hostInput}
              disabled={isLocked}
              onChange={(event) => {
                setHostInput(event.target.value);
                setError(null);
              }}
              placeholder={t("settings.mcpHosts.placeholder")}
              aria-label={t("settings.mcpHosts.inputAria")}
              aria-invalid={error ? true : undefined}
              data-testid="mcp-remote-registry-host-input"
              className="h-8 w-64 font-mono text-xs"
            />
            <Button
              type="submit"
              variant="outline"
              size="sm"
              disabled={isLocked}
              data-testid="mcp-remote-registry-host-add"
              className="h-8 gap-1 text-xs"
            >
              <Plus className="size-3" aria-hidden />
              {t("settings.mcpHosts.add")}
            </Button>
          </form>
          {readOnly && access !== "checking" && (
            <p
              role="status"
              data-testid="mcp-remote-registry-hosts-lock"
              className="text-2xs text-muted-foreground"
            >
              {t("settings.mcpHosts.ownerOnly")}
            </p>
          )}
          {disconnected && (
            <p
              role="status"
              data-testid="mcp-remote-registry-hosts-offline"
              className="text-2xs text-muted-foreground"
            >
              {t("settings.mcpHosts.disconnected")}
            </p>
          )}
          {error && (
            <p
              role="alert"
              data-testid="mcp-remote-registry-host-error"
              className="text-2xs text-destructive"
            >
              {error}
            </p>
          )}
        </div>
      </SettingRow>
    </SettingsSection>
  );
}
