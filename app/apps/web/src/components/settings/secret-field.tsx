import type { AnySecretKey } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { KeyRound, Trash2 } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";

export const secretsKey = ["secrets"] as const;

type SecretTranslate = (key: MessageKey) => string;

export function secretStorageDescription(
  backend: string | undefined,
  t: SecretTranslate,
): string | undefined {
  switch (backend) {
    case "keyring":
      return t("settings.secrets.savedKeychainDesc");
    case "file":
      return t("settings.secrets.savedFileDesc");
    case "memory":
      return t("settings.secrets.savedMemoryDesc");
    default:
      return undefined;
  }
}

export function secretStoragePlaceholder(backend: string | undefined, t: SecretTranslate): string {
  switch (backend) {
    case "keyring":
      return t("settings.secrets.storedPlaceholder");
    case "file":
      return t("settings.secrets.storedFilePlaceholder");
    default:
      return t("settings.secrets.storedGenericPlaceholder");
  }
}

export function withSecretStorage(
  text: string,
  backend: string | undefined,
  t: SecretTranslate,
): string {
  const location =
    backend === "keyring"
      ? t("settings.secrets.locationKeychain")
      : secretStorageDescription(backend, t);
  return location ? `${text} ${location}` : text;
}

/** Which keychain secrets are set (values are never sent to the browser). */
export function useSecrets() {
  const client = useClient();
  return useQuery({ queryKey: secretsKey, queryFn: () => client.secrets.status() });
}

/**
 * An API key field backed by the OS keychain (`/api/secrets`). Shows whether a key is stored,
 * replaces it on save and can remove it. `onChange` runs after either (e.g. re-check engines).
 */
export function SecretField({
  secret,
  label,
  onChange,
}: {
  secret: AnySecretKey;
  label: string;
  onChange?: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const status = useSecrets();
  const isSet =
    status.data?.keys.find((k) => k.key === secret)?.set ??
    status.data?.providerKeys?.find((k) => k.key === secret)?.set ??
    false;
  const [value, setValue] = useState("");
  const done = () => {
    void queryClient.cancelQueries({ queryKey: secretsKey }).then(() => {
      void queryClient.invalidateQueries({ queryKey: secretsKey });
    });
    onChange?.();
  };
  const save = useMutation({
    mutationFn: () => client.secrets.set(secret, value.trim()),
    onSuccess: () => {
      setValue("");
      done();
      const description = secretStorageDescription(status.data?.backend, t);
      if (description) {
        toast.success(t("settings.secrets.savedToast", { label }), { description });
      } else {
        toast.success(t("settings.secrets.savedToast", { label }));
      }
    },
    onError: (e) =>
      toast.error(t("settings.secrets.saveErrorToast", { label }), { description: e.message }),
  });
  const remove = useMutation({
    mutationFn: () => client.secrets.remove(secret),
    onSuccess: () => {
      done();
      toast.success(t("settings.secrets.removedToast", { label }));
    },
  });
  return (
    <div className="flex w-80 max-w-full items-center gap-2">
      <Input
        type="password"
        autoComplete="off"
        aria-label={label}
        value={value}
        onChange={(e) => setValue(e.target.value)}
        placeholder={
          isSet
            ? secretStoragePlaceholder(status.data?.backend, t)
            : t("settings.secrets.pastePlaceholder")
        }
        className="h-8 font-mono text-xs"
      />
      <Button
        size="sm"
        variant="outline"
        disabled={!value.trim() || save.isPending}
        onClick={() => save.mutate()}
      >
        <KeyRound /> {t("settings.secrets.save")}
      </Button>
      {isSet && (
        <Button
          size="icon-sm"
          variant="ghost"
          aria-label={t("settings.secrets.removeAria", { label })}
          onClick={() => remove.mutate()}
        >
          <Trash2 />
        </Button>
      )}
    </div>
  );
}
