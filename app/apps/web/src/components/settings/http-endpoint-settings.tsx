import { HttpEndpointHostSchema, ProviderSecretKey } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { KeyRound, Plus, X } from "lucide-react";
import { type FormEvent, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { SecretField, secretsKey, useSecrets } from "./secret-field";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

export function HttpEndpointHostsSettings() {
  const { settings, update } = useSettings();
  const { t } = useI18n();
  const hosts = settings.providers.httpEndpointHosts;
  const [hostInput, setHostInput] = useState("");
  const [error, setError] = useState<string | null>(null);

  const handleAdd = (event: FormEvent) => {
    event.preventDefault();
    const candidate = hostInput.trim();
    const parsed = HttpEndpointHostSchema.safeParse(candidate);
    if (!parsed.success) {
      setError(t("settings.httpHosts.invalidError"));
      return;
    }
    if (hosts.includes(parsed.data)) {
      setError(t("settings.httpHosts.duplicateError", { host: parsed.data }));
      return;
    }
    update({ providers: { httpEndpointHosts: [...hosts, parsed.data] } });
    setHostInput("");
    setError(null);
  };

  const handleRemove = (host: string) => {
    update({ providers: { httpEndpointHosts: hosts.filter((entry) => entry !== host) } });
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
                    aria-label={t("settings.httpHosts.removeAria", { host })}
                    onClick={() => handleRemove(host)}
                    className="rounded text-muted-foreground hover:text-foreground"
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

export function ProviderSecretKeysSettings() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const secrets = useSecrets();
  const providerKeys = secrets.data?.providerKeys ?? [];
  const [slug, setSlug] = useState("");
  const [secretValue, setSecretValue] = useState("");
  const [error, setError] = useState<string | null>(null);

  const saveNewKey = useMutation({
    mutationFn: async (input: { key: ProviderSecretKey; value: string }) => {
      await client.secrets.set(input.key, input.value);
      return input.key;
    },
    onSuccess: (savedKey) => {
      setSlug("");
      setSecretValue("");
      setError(null);
      void queryClient.cancelQueries({ queryKey: secretsKey }).then(() => {
        void queryClient.invalidateQueries({ queryKey: secretsKey });
      });
      toast.success(t("settings.providerKeys.savedToast", { key: savedKey }), {
        description:
          secrets.data?.backend === "memory"
            ? t("settings.secrets.savedMemoryDesc")
            : t("settings.secrets.savedKeychainDesc"),
      });
    },
    onError: (err) => {
      toast.error(t("settings.providerKeys.saveError"), { description: err.message });
    },
  });

  const handleAddKey = (event: FormEvent) => {
    event.preventDefault();
    const candidateKey = `provider.${slug.trim()}.apiKey`;
    const parsedKey = ProviderSecretKey.safeParse(candidateKey);
    if (!parsedKey.success) {
      setError(t("settings.providerKeys.invalidSlug"));
      return;
    }
    const trimmedValue = secretValue.trim();
    if (!trimmedValue) {
      setError(t("settings.providerKeys.emptyValue"));
      return;
    }
    setError(null);
    saveNewKey.mutate({ key: parsedKey.data, value: trimmedValue });
  };

  return (
    <SettingsSection
      testId="provider-secret-keys-section"
      title={t("settings.providerKeys.title")}
      description={t("settings.providerKeys.desc")}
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
        help={t("settings.providerKeys.addHelp")}
        stacked
      >
        <div className="space-y-2">
          <form onSubmit={handleAddKey} className="flex flex-wrap items-center gap-2">
            <Input
              value={slug}
              onChange={(event) => {
                setSlug(event.target.value);
                setError(null);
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
              onChange={(event) => {
                setSecretValue(event.target.value);
                setError(null);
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
              disabled={saveNewKey.isPending}
              data-testid="provider-secret-save-btn"
              className="h-8 gap-1 text-xs"
            >
              <KeyRound className="size-3.5" aria-hidden />
              {t("settings.providerKeys.save")}
            </Button>
          </form>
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
