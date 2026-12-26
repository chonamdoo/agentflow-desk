import { HttpEndpointHostSchema, ProviderSecretKey, type Snapshot } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { KeyRound, Plus, X } from "lucide-react";
import { type FormEvent, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ApiRequestError, useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { snapshotKey } from "@/lib/queries";
import {
  SecretField,
  secretStorageDescription,
  secretsKey,
  useSecrets,
  withSecretStorage,
} from "./secret-field";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

export function HttpEndpointHostsSettings() {
  const { settings, updateAsync, isPending } = useSettings();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const hosts = settings.providers.httpEndpointHosts;
  const [hostInput, setHostInput] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [mutating, setMutating] = useState(false);
  const mutatingRef = useRef(false);
  const isMutating = isPending || mutating;

  const getCommittedHosts = (): readonly string[] =>
    queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.providers.httpEndpointHosts ?? hosts;

  const commitHosts = async (nextHosts: string[], onSuccess?: () => void) => {
    if (mutatingRef.current || isPending) return;
    mutatingRef.current = true;
    setMutating(true);
    setError(null);
    try {
      await updateAsync({ providers: { httpEndpointHosts: nextHosts } });
      onSuccess?.();
    } catch (err) {
      setError(err instanceof Error && err.message ? err.message : null);
    } finally {
      mutatingRef.current = false;
      setMutating(false);
    }
  };

  const handleAdd = (event: FormEvent) => {
    event.preventDefault();
    if (mutatingRef.current || isPending) return;
    const candidate = hostInput.trim();
    const parsed = HttpEndpointHostSchema.safeParse(candidate);
    if (!parsed.success) {
      setError(t("settings.httpHosts.invalidError"));
      return;
    }
    const committedHosts = getCommittedHosts();
    if (committedHosts.includes(parsed.data)) {
      setError(t("settings.httpHosts.duplicateError", { host: parsed.data }));
      return;
    }
    setError(null);
    void commitHosts([...committedHosts, parsed.data], () => {
      setHostInput("");
    });
  };

  const handleRemove = (host: string) => {
    if (mutatingRef.current || isPending) return;
    const committedHosts = getCommittedHosts();
    void commitHosts(committedHosts.filter((entry) => entry !== host));
  };

  return (
    <SettingsSection
      testId="http-endpoint-hosts-section"
      title={t("settings.httpHosts.title")}
      description={t("settings.httpHosts.desc")}
    >
      <SettingRow
        label={t("settings.httpHosts.rowLabel")}
        help={
          hosts.length > 0
            ? t("settings.httpHosts.rowCount", { count: hosts.length })
            : t("settings.httpHosts.empty")
        }
        stacked
      >
        <div className="space-y-2">
          {hosts.length > 0 && (
            <ul className="flex flex-wrap gap-1.5" data-testid="http-endpoint-hosts-list">
              {hosts.map((host) => (
                <li
                  key={host}
                  data-testid={`http-endpoint-host-${host}`}
                  className="inline-flex h-7 items-center gap-1.5 rounded-md border border-border px-2 font-mono text-xs"
                >
                  <span>{host}</span>
                  <button
                    type="button"
                    disabled={isMutating}
                    aria-label={t("settings.httpHosts.removeAria", { host })}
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
              onChange={(event) => {
                setHostInput(event.target.value);
                setError(null);
              }}
              placeholder={t("settings.httpHosts.placeholder")}
              aria-label={t("settings.httpHosts.inputAria")}
              aria-invalid={error ? true : undefined}
              data-testid="http-endpoint-host-input"
              className="h-8 w-64 font-mono text-xs"
            />
            <Button
              type="submit"
              variant="outline"
              size="sm"
              disabled={isMutating}
              data-testid="http-endpoint-host-add"
              className="h-8 gap-1 text-xs"
            >
              <Plus className="size-3" aria-hidden />
              {t("settings.httpHosts.add")}
            </Button>
          </form>
          {error && (
            <p
              role="alert"
              data-testid="http-endpoint-host-error"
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

function resolveSecretSaveError(err: unknown, t: (key: MessageKey) => string): string {
  if (err instanceof ApiRequestError) {
    if (err.code === "keychain_unavailable") {
      return t("settings.providerKeys.keychainUnavailable");
    }
    if (err.code === "network") {
      return t("settings.providerKeys.networkError");
    }
  }
  return t("settings.providerKeys.saveError");
}

export function ProviderSecretKeysSettings() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const secrets = useSecrets();
  const providerKeys = secrets.data?.providerKeys ?? [];
  const [slug, setSlug] = useState("");
  const [secretValue, setSecretValue] = useState("");
  const [saving, setSaving] = useState(false);
  const savingRef = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [lastSavedKey, setLastSavedKey] = useState<ProviderSecretKey | null>(null);

  const handleAddKey = async (event: FormEvent) => {
    event.preventDefault();
    if (saving || savingRef.current) return;
    const candidateKey = `provider.${slug.trim()}.apiKey`;
    const parsedKey = ProviderSecretKey.safeParse(candidateKey);
    if (!parsedKey.success) {
      setError(t("settings.providerKeys.invalidSlug"));
      return;
    }
    const rawValue = secretValue.trim();
    if (!rawValue) {
      setError(t("settings.providerKeys.emptyValue"));
      return;
    }
    savingRef.current = true;
    setError(null);
    setLastSavedKey(null);
    setSecretValue("");
    setSaving(true);
    try {
      await client.secrets.set(parsedKey.data, rawValue);
      setSlug("");
      setLastSavedKey(parsedKey.data);
      await queryClient.cancelQueries({ queryKey: secretsKey });
      await queryClient.invalidateQueries({ queryKey: secretsKey });
      const description = secretStorageDescription(secrets.data?.backend, t);
      if (description) {
        toast.success(t("settings.providerKeys.savedToast", { key: parsedKey.data }), {
          description,
        });
      } else {
        toast.success(t("settings.providerKeys.savedToast", { key: parsedKey.data }));
      }
    } catch (err) {
      const description = resolveSecretSaveError(err, t);
      setError(description);
      toast.error(t("settings.providerKeys.saveError"), { description });
    } finally {
      savingRef.current = false;
      setSecretValue("");
      setSaving(false);
    }
  };

  return (
    <SettingsSection
      testId="provider-secret-keys-section"
      title={t("settings.providerKeys.title")}
      description={withSecretStorage(t("settings.providerKeys.desc"), secrets.data?.backend, t)}
    >
      <SettingRow label={t("settings.providerKeys.configuredLabel")} stacked>
        {providerKeys.length === 0 ? (
          <p className="text-2xs text-muted-foreground" data-testid="provider-secret-keys-empty">
            {t("settings.providerKeys.empty")}
          </p>
        ) : (
          <ul className="space-y-2.5" data-testid="provider-secret-keys-list">
            {providerKeys.map((entry) => (
              <li
                key={entry.key}
                data-testid={`provider-secret-row-${entry.key}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border px-3 py-2"
              >
                <div className="flex items-center gap-2">
                  <span className="font-mono text-xs text-foreground">{entry.key}</span>
                  <span className="chip t-2xs">
                    {entry.set
                      ? t("settings.providerKeys.statusSet")
                      : t("settings.providerKeys.statusUnset")}
                  </span>
                </div>
                <SecretField secret={entry.key} label={entry.key} />
              </li>
            ))}
          </ul>
        )}
      </SettingRow>
      <SettingRow
        label={t("settings.providerKeys.addLabel")}
        help={withSecretStorage(t("settings.providerKeys.addHelp"), secrets.data?.backend, t)}
        stacked
      >
        <div className="space-y-2">
          <form onSubmit={handleAddKey} className="flex flex-wrap items-center gap-2">
            <Input
              value={slug}
              disabled={saving}
              onChange={(event) => {
                setSlug(event.target.value);
                setError(null);
                setLastSavedKey(null);
              }}
              placeholder={t("settings.providerKeys.slugPlaceholder")}
              aria-label={t("settings.providerKeys.slugAria")}
              aria-invalid={error ? true : undefined}
              data-testid="provider-secret-slug-input"
              className="h-8 w-52 font-mono text-xs"
            />
            <Input
              type="password"
              autoComplete="off"
              value={secretValue}
              disabled={saving}
              onChange={(event) => {
                setSecretValue(event.target.value);
                setError(null);
                setLastSavedKey(null);
              }}
              placeholder={t("settings.providerKeys.keyPlaceholder")}
              aria-label={t("settings.providerKeys.keyAria")}
              data-testid="provider-secret-value-input"
              className="h-8 w-64 font-mono text-xs"
            />
            <Button
              type="submit"
              size="sm"
              variant="outline"
              disabled={saving}
              data-testid="provider-secret-save-btn"
              className="h-8 gap-1 text-xs"
            >
              <KeyRound className="size-3.5" aria-hidden />
              {t("settings.providerKeys.save")}
            </Button>
          </form>
          {lastSavedKey && !error && (
            <p
              role="status"
              data-testid="provider-secret-saved-status"
              className="text-2xs text-status-done"
            >
              {t("settings.providerKeys.savedToast", { key: lastSavedKey })}
            </p>
          )}
          {error && (
            <p
              role="alert"
              data-testid="provider-secret-error"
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
