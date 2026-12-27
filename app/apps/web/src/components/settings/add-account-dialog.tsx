import {
  type AccountAuthMode,
  type ProviderAccountWithStatus,
  type ProviderInfo,
  type ProviderKind,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import {
  ACCOUNT_ALIAS_MAX_LEN,
  normalizeAccountFailoverProvider,
  validateAccountAlias,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { formatProviderAccountMutationError } from "./provider-accounts";

export function AddAccountDialog({
  open,
  onOpenChange,
  subscriptionLoginSupported = true,
  initialProvider,
  providers,
  existingAccounts = [],
  multiAccountLoginAvailable = true,
  onCreated,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly subscriptionLoginSupported?: boolean;
  readonly initialProvider?: ProviderKind;
  readonly providers?: readonly ProviderInfo[];
  readonly existingAccounts?: readonly ProviderAccountWithStatus[];
  readonly multiAccountLoginAvailable?: boolean;
  readonly onCreated: (created?: ProviderAccountWithStatus) => void;
}) {
  const client = useClient();
  const { t } = useI18n();
  const providerOptions: Array<{ readonly value: ProviderKind; readonly label: string }> =
    providers && providers.length > 0
      ? providers.map((p) => ({ value: p.id, label: p.displayName }))
      : [];
  const [pickedProvider, setPickedProvider] = useState<ProviderKind | null>(null);
  const validPickedProvider =
    pickedProvider !== null && providerOptions.some((opt) => opt.value === pickedProvider)
      ? pickedProvider
      : null;
  const providerKind = validPickedProvider ?? initialProvider ?? providerOptions[0]?.value ?? "";
  const [aliasInput, setAliasInput] = useState("");
  const [aliasError, setAliasError] = useState<string | null>(null);
  const [chosenAuthMode, setChosenAuthMode] = useState<AccountAuthMode | null>(null);
  const requestedAuthMode = chosenAuthMode ?? "subscription_cli";
  const authMode: AccountAuthMode =
    requestedAuthMode === "subscription_cli" && !subscriptionLoginSupported
      ? "api_key"
      : requestedAuthMode;
  const [apiKey, setApiKey] = useState("");
  const [endpointUrl, setEndpointUrl] = useState("");
  const [busy, setBusy] = useState(false);

  const resetFormState = () => {
    setPickedProvider(null);
    setChosenAuthMode(null);
    setAliasError(null);
  };

  const handleOpenChange = (nextOpen: boolean) => {
    if (!nextOpen) {
      resetFormState();
    }
    onOpenChange(nextOpen);
  };

  const effectiveProvider = initialProvider ?? providerKind;
  const normalizedProvider = normalizeAccountFailoverProvider(effectiveProvider);
  const sameProviderAccounts = existingAccounts.filter(
    (entry) =>
      entry.account.archivedAt === null &&
      normalizeAccountFailoverProvider(entry.account.providerKind) === normalizedProvider,
  );
  const descriptor = providers?.find(
    (entry) => normalizeAccountFailoverProvider(entry.id) === normalizedProvider,
  );
  const multiProfileSupported =
    (multiAccountLoginAvailable &&
      (descriptor === undefined ? true : supportsProviderMultiAccount(descriptor.capabilities))) ||
    sameProviderAccounts.length === 0;
  const officialLoginSupported =
    descriptor === undefined ? false : descriptor.capabilities.officialLogin === true;
  const isLocalHttp = effectiveProvider === "ollama" || effectiveProvider === "lmstudio";
  const needsEndpoint = isLocalHttp || effectiveProvider === "openai_compat";
  const defaultPlaceholder = `계정 ${sameProviderAccounts.length + 1}`;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!effectiveProvider) return;
    const validation = validateAccountAlias(aliasInput, null, sameProviderAccounts);
    if (!validation.ok) {
      setAliasError(validation.message);
      return;
    }
    setAliasError(null);
    if (authMode === "api_key" && !isLocalHttp && !apiKey.trim()) {
      toast.error("API 키를 입력하세요.");
      return;
    }
    const resolvedAuthMode: AccountAuthMode = isLocalHttp ? "local_none" : authMode;
    if (resolvedAuthMode === "subscription_cli" && !subscriptionLoginSupported) {
      toast.error(t("providers.subscriptionLoginUnavailable"));
      return;
    }
    if (resolvedAuthMode === "subscription_cli" && !multiProfileSupported) {
      toast.error("이 서비스는 현재 환경에서 다중 프로필 추가를 지원하지 않습니다.");
      return;
    }
    setBusy(true);
    try {
      const created = await client.providerAccounts.create({
        providerKind: effectiveProvider,
        ...(validation.alias ? { label: validation.alias, displayAlias: validation.alias } : {}),
        authMode: resolvedAuthMode,
        ...(resolvedAuthMode === "subscription_cli" ? { profileIsolation: "isolated_dir" } : {}),
        ...(resolvedAuthMode === "api_key" ? { apiKey: apiKey.trim() } : {}),
        ...(needsEndpoint && endpointUrl.trim() ? { endpointUrl: endpointUrl.trim() } : {}),
      });
      setApiKey("");
      setAliasInput("");
      setEndpointUrl("");
      resetFormState();
      onCreated(created);
      onOpenChange(false);
      toast.success(
        resolvedAuthMode === "subscription_cli"
          ? t("providers.addedSubscription")
          : "프로바이더 계정이 추가되었습니다.",
      );
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, t("providers.addFailed")));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="sm:max-w-md" data-testid="add-account-dialog">
        <DialogHeader>
          <DialogTitle>계정 추가</DialogTitle>
          <DialogDescription>{t("providers.addDescription")}</DialogDescription>
        </DialogHeader>
        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-[var(--s3u)]">
          {!subscriptionLoginSupported && (
            <p className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground">
              {t("providers.subscriptionLoginUnavailable")}
            </p>
          )}
          {!initialProvider && (
            <label className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">서비스</span>
              <select
                aria-label="서비스"
                value={providerKind}
                disabled={providerOptions.length === 0}
                onChange={(e) => {
                  const next = e.target.value as ProviderKind;
                  setPickedProvider(next);
                  setAliasError(null);
                  if (next === "ollama" || next === "lmstudio") {
                    setChosenAuthMode("local_none");
                  } else if (next === "openai_compat") {
                    setChosenAuthMode("api_key");
                  } else if (authMode === "local_none") {
                    setChosenAuthMode(null);
                  }
                }}
                className="h-9 w-full rounded-md border border-border bg-background px-[var(--s2_5u)] text-sm text-foreground disabled:opacity-60"
              >
                {providerOptions.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
              {providerOptions.length === 0 && (
                <span
                  role="status"
                  data-testid="add-account-providers-empty"
                  className="block text-xs text-muted-foreground"
                >
                  등록된 서비스 목록을 불러오는 중이거나 선택할 수 있는 서비스가 없습니다.
                </span>
              )}
            </label>
          )}
          <label htmlFor="add-account-label" className="block space-y-[var(--s1u)] text-xs">
            <span className="font-medium text-foreground">별칭 (선택)</span>
            <Input
              id="add-account-label"
              maxLength={ACCOUNT_ALIAS_MAX_LEN}
              value={aliasInput}
              onChange={(e) => {
                setAliasInput(e.target.value);
                if (aliasError) setAliasError(null);
              }}
              placeholder={defaultPlaceholder}
            />
            <span className="block text-xs text-muted-foreground">
              비워 두면 ‘{defaultPlaceholder}’으로 표시합니다. 별칭은 표시 전용이며 로그인이나 계정
              ID에 쓰지 않습니다.
            </span>
            {aliasError && (
              <span role="alert" className="block text-xs text-[var(--failed)]">
                {aliasError}
              </span>
            )}
          </label>
          {!isLocalHttp && (
            <label className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">인증 방식</span>
              <select
                aria-label="인증 방식"
                value={authMode}
                onChange={(e) => setChosenAuthMode(e.target.value as AccountAuthMode)}
                className="h-9 w-full rounded-md border border-border bg-background px-[var(--s2_5u)] text-sm text-foreground"
              >
                <option
                  value="subscription_cli"
                  disabled={
                    !subscriptionLoginSupported || !officialLoginSupported || !multiProfileSupported
                  }
                >
                  공식 CLI 구독 로그인{" "}
                  {!subscriptionLoginSupported
                    ? t("providers.subscriptionLoginUnavailableOption")
                    : !multiProfileSupported
                      ? "(단일 호스트 로그인만 지원)"
                      : "(격리 프로필)"}
                </option>
                <option value="api_key">API 키 (소유자 전용 0600 저장)</option>
              </select>
            </label>
          )}
          {!isLocalHttp && authMode === "subscription_cli" && !multiProfileSupported && (
            <p
              role="status"
              className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
            >
              공식 CLI에서 독립 다중 프로필 격리가 확인되기 전에는 여러 계정을 등록할 수 없습니다.
            </p>
          )}
          {authMode === "api_key" && !isLocalHttp && (
            <label htmlFor="add-account-apikey" className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">API 키</span>
              <Input
                id="add-account-apikey"
                type="password"
                autoComplete="off"
                value={apiKey}
                onChange={(e) => setApiKey(e.target.value)}
                placeholder="저장 후에는 화면에 다시 표시되지 않습니다"
              />
            </label>
          )}
          {needsEndpoint && (
            <label htmlFor="add-account-endpoint" className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">엔드포인트 URL</span>
              <Input
                id="add-account-endpoint"
                value={endpointUrl}
                onChange={(e) => setEndpointUrl(e.target.value)}
                placeholder={isLocalHttp ? "http://127.0.0.1:11434" : "https://api.example.com/v1"}
              />
            </label>
          )}
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => handleOpenChange(false)}>
              취소
            </Button>
            <Button
              type="submit"
              disabled={
                busy ||
                !effectiveProvider ||
                (authMode === "subscription_cli" && !isLocalHttp && !multiProfileSupported)
              }
            >
              {busy ? "추가 중…" : "추가"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
