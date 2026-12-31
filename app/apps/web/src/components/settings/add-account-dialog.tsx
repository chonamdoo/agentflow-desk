import {
  type AccountAuthMode,
  type ProviderAccountWithStatus,
  type ProviderInfo,
  type ProviderKind,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { isDirectApiHarness } from "@codeden/contracts/bots";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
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
import type { ProviderContract } from "@/lib/api/diagnostics-api";
import {
  accountBadgeMark,
  normalizeAccountFailoverProvider,
  publicAccountName,
  validateRequiredAccountName,
} from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { formatProviderAccountMutationError } from "./provider-accounts";

export interface ProviderAuthSupport {
  readonly allowsCliLogin: boolean;
  readonly allowsApiKey: boolean;
  readonly allowsLocalNone: boolean;
  readonly needsEndpoint: boolean;
}

function normalizeContractKey(raw: string): string {
  return normalizeAccountFailoverProvider(raw.replaceAll("-", "_"));
}

export function findProviderContract(
  contracts: readonly ProviderContract[] | undefined,
  providerId: string,
): ProviderContract | undefined {
  if (!contracts || !providerId) return undefined;
  const target = normalizeContractKey(providerId);
  return contracts.find(
    (contract) =>
      normalizeContractKey(contract.id) === target ||
      contract.aliases.some((alias) => normalizeContractKey(alias) === target),
  );
}

export function resolveProviderAuthSupport(
  contract: ProviderContract | undefined,
  descriptor: ProviderInfo | undefined,
): ProviderAuthSupport {
  const officialLogin = descriptor?.capabilities.officialLogin === true;
  if (contract) {
    return {
      allowsCliLogin:
        contract.auth.allowsCliLogin && (descriptor === undefined ? true : officialLogin),
      allowsApiKey: contract.auth.allowsApiKey,
      allowsLocalNone: contract.auth.allowsUnauthenticatedLocal,
      needsEndpoint: contract.class === "local_http" || contract.class === "external_http",
    };
  }
  return {
    allowsCliLogin: officialLogin,
    allowsApiKey: true,
    allowsLocalNone: false,
    needsEndpoint: false,
  };
}

function isCliOptionEnabled(
  support: ProviderAuthSupport,
  subscriptionLoginSupported: boolean,
  multiProfileSupported: boolean,
): boolean {
  return support.allowsCliLogin && subscriptionLoginSupported && multiProfileSupported;
}

function defaultAuthModeFor(
  support: ProviderAuthSupport,
  cliOptionEnabled: boolean,
): AccountAuthMode {
  if (support.allowsLocalNone) return "local_none";
  if (cliOptionEnabled) return "subscription_cli";
  if (support.allowsApiKey) return "api_key";
  return "subscription_cli";
}

export function AddAccountDialog({
  open,
  onOpenChange,
  subscriptionLoginSupported = true,
  initialProvider,
  providers,
  contracts,
  contractsStatus = "ready",
  onRetryContracts,
  existingAccounts = [],
  multiAccountLoginAvailable = true,
  onCreated,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly subscriptionLoginSupported?: boolean;
  readonly initialProvider?: ProviderKind;
  readonly providers?: readonly ProviderInfo[];
  readonly contracts?: readonly ProviderContract[];
  readonly contractsStatus?: "loading" | "ready" | "error";
  readonly onRetryContracts?: () => void;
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
  const [nameTried, setNameTried] = useState(false);
  const [isComposing, setIsComposing] = useState(false);
  const composingRef = useRef(false);
  const nameInputRef = useRef<HTMLInputElement>(null);
  const [chosenAuthMode, setChosenAuthMode] = useState<AccountAuthMode | null>(null);
  const [apiKey, setApiKey] = useState("");
  const [endpointUrl, setEndpointUrl] = useState("");
  const [busy, setBusy] = useState(false);

  const resetFormState = () => {
    setPickedProvider(null);
    setChosenAuthMode(null);
    setAliasInput("");
    setNameTried(false);
    setIsComposing(false);
    composingRef.current = false;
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
  const contract = findProviderContract(contracts, effectiveProvider);
  const authSupport = resolveProviderAuthSupport(contract, descriptor);
  const supportsAdditionalLogin =
    multiAccountLoginAvailable &&
    (descriptor === undefined || supportsProviderMultiAccount(descriptor.capabilities));
  const multiProfileSupported = supportsAdditionalLogin || sameProviderAccounts.length === 0;
  const cliOptionEnabled = isCliOptionEnabled(
    authSupport,
    subscriptionLoginSupported,
    multiProfileSupported,
  );
  const chosenAuthSupported =
    chosenAuthMode === "subscription_cli"
      ? cliOptionEnabled
      : chosenAuthMode === "api_key"
        ? authSupport.allowsApiKey
        : chosenAuthMode === "local_none"
          ? authSupport.allowsLocalNone
          : false;
  const authMode: AccountAuthMode =
    chosenAuthMode !== null && chosenAuthSupported
      ? chosenAuthMode
      : defaultAuthModeFor(authSupport, cliOptionEnabled);
  const isLocalOnly =
    authSupport.allowsLocalNone && !authSupport.allowsCliLogin && !authSupport.allowsApiKey;
  const resolvedAuthMode: AccountAuthMode = isLocalOnly ? "local_none" : authMode;
  const needsEndpoint = authSupport.needsEndpoint;
  const contractsReady = contractsStatus === "ready";
  const descriptorReady =
    providers === undefined || descriptor !== undefined || contract?.auth.allowsCliLogin === false;
  const missingProviderInfo = Boolean(effectiveProvider) && contractsReady && !descriptorReady;
  const unsupportedProvider = Boolean(providers?.length) && !contract && !descriptor;
  const authReady = Boolean(effectiveProvider) && descriptorReady && contractsReady;
  const selectedAuthSupported =
    resolvedAuthMode === "subscription_cli"
      ? cliOptionEnabled
      : resolvedAuthMode === "api_key"
        ? authSupport.allowsApiKey
        : authSupport.allowsLocalNone;
  const nameValidation = validateRequiredAccountName(aliasInput, sameProviderAccounts);
  const showNameError = !isComposing && !nameValidation.ok && (aliasInput.length > 0 || nameTried);
  const nameHint = (() => {
    if (isComposing) return "이 계정을 구분할 이름을 14자 이내로 입력해 주세요.";
    if (!nameValidation.ok) {
      return showNameError
        ? nameValidation.message
        : "이 계정을 구분할 이름을 14자 이내로 입력해 주세요.";
    }
    const mk = accountBadgeMark(nameValidation.name);
    const sameMarkCount = sameProviderAccounts.filter(
      (entry) => accountBadgeMark(publicAccountName(entry)) === mk,
    ).length;
    if (sameProviderAccounts.length === 0) {
      return `모델 선택기에서 '${nameValidation.name}' 이름으로 표시돼요.`;
    }
    return sameMarkCount > 0
      ? "앞 글자가 같은 계정이 있어 입력창 배지에 번호를 붙여 구분해요."
      : `아이콘에 표시할 글자 · ${mk}`;
  })();

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (composingRef.current) return;
    if (!authReady || !selectedAuthSupported) return;
    const validation = validateRequiredAccountName(aliasInput, sameProviderAccounts);
    if (!validation.ok) {
      setNameTried(true);
      nameInputRef.current?.focus();
      return;
    }
    if (resolvedAuthMode === "api_key" && !apiKey.trim()) {
      toast.error("API 키를 입력하세요.");
      return;
    }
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
        label: validation.name,
        ...(isDirectApiHarness(effectiveProvider.toLowerCase().replaceAll("_", "-"))
          ? {}
          : { displayAlias: validation.name }),
        authMode: resolvedAuthMode,
        ...(resolvedAuthMode === "subscription_cli"
          ? {
              profileIsolation:
                descriptor?.capabilities.isolatedMultiProfile === false
                  ? "host_default"
                  : "isolated_dir",
            }
          : {}),
        ...(resolvedAuthMode === "api_key" ? { apiKey: apiKey.trim() } : {}),
        ...(needsEndpoint && endpointUrl.trim() ? { endpointUrl: endpointUrl.trim() } : {}),
      });
      setApiKey("");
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
          <DialogTitle className="flex items-center gap-[var(--s2u)]">
            {effectiveProvider && <ProviderMark provider={effectiveProvider} className="size-4" />}
            <span>계정 추가</span>
          </DialogTitle>
          <DialogDescription>{t("providers.addDescription")}</DialogDescription>
        </DialogHeader>
        <form noValidate onSubmit={(e) => void handleSubmit(e)} className="space-y-[var(--s3u)]">
          {contractsStatus === "loading" && (
            <p
              role="status"
              data-testid="add-account-contracts-loading"
              className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
            >
              지원 인증 방식을 불러오는 중입니다…
            </p>
          )}
          {missingProviderInfo && (
            <p
              role="status"
              data-testid={
                unsupportedProvider
                  ? "add-account-provider-unsupported"
                  : "add-account-provider-loading"
              }
              className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
            >
              {unsupportedProvider ? t("providers.addUnsupported") : t("providers.addLoading")}
            </p>
          )}
          {contractsStatus === "error" && (
            <div
              role="alert"
              data-testid="add-account-contracts-error"
              className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--failed)]"
            >
              <span>지원 인증 방식을 불러오지 못했습니다.</span>
              {onRetryContracts && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="add-account-contracts-retry"
                  onClick={onRetryContracts}
                >
                  다시 시도
                </Button>
              )}
            </div>
          )}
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
                  const nextNorm = normalizeAccountFailoverProvider(next);
                  const nextDesc = providers?.find(
                    (entry) => normalizeAccountFailoverProvider(entry.id) === nextNorm,
                  );
                  const nextSameProviderCount = existingAccounts.filter(
                    (entry) =>
                      entry.account.archivedAt === null &&
                      normalizeAccountFailoverProvider(entry.account.providerKind) === nextNorm,
                  ).length;
                  const nextMultiProfileSupported =
                    (multiAccountLoginAvailable &&
                      (nextDesc === undefined
                        ? true
                        : supportsProviderMultiAccount(nextDesc.capabilities))) ||
                    nextSameProviderCount === 0;
                  const nextSupport = resolveProviderAuthSupport(
                    findProviderContract(contracts, next),
                    nextDesc,
                  );
                  setPickedProvider(next);
                  setNameTried(false);
                  setChosenAuthMode(
                    defaultAuthModeFor(
                      nextSupport,
                      isCliOptionEnabled(
                        nextSupport,
                        subscriptionLoginSupported,
                        nextMultiProfileSupported,
                      ),
                    ),
                  );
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
          <div className="block space-y-[var(--s1u)] text-xs">
            <label htmlFor="add-account-label" className="font-medium text-foreground">
              계정 이름 (필수)
            </label>
            <Input
              ref={nameInputRef}
              id="add-account-label"
              required
              autoComplete="off"
              autoCapitalize="off"
              spellCheck={false}
              aria-required="true"
              aria-invalid={showNameError}
              aria-describedby="add-account-name-hint"
              value={aliasInput}
              onCompositionStart={() => {
                composingRef.current = true;
                setIsComposing(true);
              }}
              onCompositionEnd={(e) => {
                composingRef.current = false;
                setIsComposing(false);
                setAliasInput(e.currentTarget.value);
              }}
              onChange={(e) => {
                setAliasInput(e.target.value);
              }}
              placeholder="예) 업무용"
            />
            <span
              id="add-account-name-hint"
              role={showNameError ? "alert" : "status"}
              className={
                showNameError
                  ? "block text-xs text-[var(--failed)]"
                  : "block text-xs text-muted-foreground"
              }
            >
              {nameHint}
            </span>
          </div>
          {authReady && !isLocalOnly && (
            <label className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">인증 방식</span>
              <select
                aria-label="인증 방식"
                value={authMode}
                onChange={(e) => setChosenAuthMode(e.target.value as AccountAuthMode)}
                className="h-9 w-full rounded-md border border-border bg-background px-[var(--s2_5u)] text-sm text-foreground"
              >
                {authSupport.allowsLocalNone && (
                  <option value="local_none">로컬 (인증 없음)</option>
                )}
                <option value="subscription_cli" disabled={!cliOptionEnabled}>
                  공식 CLI 구독 로그인{" "}
                  {!authSupport.allowsCliLogin
                    ? "(미지원)"
                    : !subscriptionLoginSupported
                      ? t("providers.subscriptionLoginUnavailableOption")
                      : !multiProfileSupported
                        ? "(단일 호스트 로그인만 지원)"
                        : "(격리 프로필)"}
                </option>
                {authSupport.allowsApiKey && (
                  <option value="api_key">API 키 (소유자 전용 0600 저장)</option>
                )}
              </select>
            </label>
          )}
          {authReady &&
            resolvedAuthMode === "subscription_cli" &&
            authSupport.allowsCliLogin &&
            !multiProfileSupported && (
              <p
                role="status"
                className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground"
              >
                공식 CLI에서 독립 다중 프로필 격리가 확인되기 전에는 여러 계정을 등록할 수 없습니다.
              </p>
            )}
          {authReady && resolvedAuthMode === "api_key" && authSupport.allowsApiKey && (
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
          {authReady && needsEndpoint && (
            <label htmlFor="add-account-endpoint" className="block space-y-[var(--s1u)] text-xs">
              <span className="font-medium text-foreground">엔드포인트 URL</span>
              <Input
                id="add-account-endpoint"
                value={endpointUrl}
                onChange={(e) => setEndpointUrl(e.target.value)}
                placeholder={
                  authSupport.allowsLocalNone
                    ? "http://127.0.0.1:11434"
                    : "https://api.example.com/v1"
                }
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
                busy || isComposing || !nameValidation.ok || !authReady || !selectedAuthSupported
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
