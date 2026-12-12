import type { AccountAuthMode, HostDeploymentKind, ProviderKind } from "@codeden/contracts";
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

const PROVIDER_KIND_OPTIONS: Array<{ readonly value: ProviderKind; readonly label: string }> = [
  { value: "claude", label: "Claude" },
  { value: "codex", label: "Codex" },
  { value: "agy", label: "Antigravity (agy)" },
  { value: "opencode", label: "OpenCode" },
  { value: "cursor", label: "Cursor" },
  { value: "gemini", label: "Gemini CLI" },
  { value: "ollama", label: "Ollama (로컬)" },
  { value: "lmstudio", label: "LM Studio (로컬)" },
  { value: "openai_compat", label: "OpenAI 호환 엔드포인트" },
];

export function AddAccountDialog({
  open,
  onOpenChange,
  hostKind,
  onCreated,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly hostKind: HostDeploymentKind;
  readonly onCreated: () => void;
}) {
  const client = useClient();
  const [providerKind, setProviderKind] = useState<ProviderKind>("claude");
  const [label, setLabel] = useState("");
  const [authMode, setAuthMode] = useState<AccountAuthMode>(
    hostKind === "cloud_vm" ? "api_key" : "subscription_cli",
  );
  const [apiKey, setApiKey] = useState("");
  const [endpointUrl, setEndpointUrl] = useState("");
  const [busy, setBusy] = useState(false);

  const isLocalHttp = providerKind === "ollama" || providerKind === "lmstudio";
  const needsEndpoint = isLocalHttp || providerKind === "openai_compat";

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (busy) return;
    const trimmedLabel = label.trim();
    if (!trimmedLabel) {
      toast.error("계정 이름을 입력하세요.");
      return;
    }
    if (authMode === "api_key" && !apiKey.trim()) {
      toast.error("API 키를 입력하세요.");
      return;
    }
    setBusy(true);
    try {
      const resolvedAuthMode: AccountAuthMode = isLocalHttp ? "local_none" : authMode;
      await client.providerAccounts.create({
        providerKind,
        label: trimmedLabel,
        authMode: resolvedAuthMode,
        ...(resolvedAuthMode === "subscription_cli" ? { profileIsolation: "isolated_dir" } : {}),
        ...(authMode === "api_key" && !isLocalHttp ? { apiKey: apiKey.trim() } : {}),
        ...(needsEndpoint && endpointUrl.trim() ? { endpointUrl: endpointUrl.trim() } : {}),
      });
      setApiKey("");
      setLabel("");
      setEndpointUrl("");
      onCreated();
      onOpenChange(false);
      toast.success("프로바이더 계정이 추가되었습니다.");
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "계정을 추가하지 못했습니다.");
    } finally {
      setBusy(false);
    }
  };

  const close = () => {
    if (busy) return;
    setApiKey("");
    setEndpointUrl("");
    setLabel("");
    onOpenChange(false);
  };

  return (
    <Dialog open={open} onOpenChange={(next) => {
      if (!next) close();
    }}>
      <DialogContent className="max-h-[90dvh] overflow-y-auto sm:max-w-md" data-testid="add-account-dialog">
        <DialogHeader>
          <DialogTitle>프로바이더 계정 추가</DialogTitle>
          <DialogDescription>
            새 CLI 로그인 프로필은 격리된 폴더에 저장되며 기존 로그인 상태를 덮어쓰지 않습니다.
          </DialogDescription>
        </DialogHeader>
        <form onSubmit={(e) => void handleSubmit(e)} className="space-y-3">
          {hostKind === "cloud_vm" && (
            <p className="rounded-md border border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
              클라우드 서버 환경에서는 API 키 방식을 권장합니다. 브라우저 기반 CLI 로그인은 로컬
              기기에서 사용하세요.
            </p>
          )}
          <label className="block space-y-1 text-xs">
            <span className="font-medium text-foreground">프로바이더</span>
            <select
              aria-label="프로바이더"
              value={providerKind}
              onChange={(e) => {
                const next = e.target.value as ProviderKind;
                setProviderKind(next);
                setApiKey("");
                setEndpointUrl("");
                if (next === "ollama" || next === "lmstudio") {
                  setAuthMode("local_none");
                } else if (next === "openai_compat") {
                  setAuthMode("api_key");
                } else if (authMode === "local_none") {
                  setAuthMode(hostKind === "cloud_vm" ? "api_key" : "subscription_cli");
                }
              }}
              className="h-9 w-full rounded-md border border-border bg-background px-2.5 text-sm text-foreground"
            >
              {PROVIDER_KIND_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </label>
          <label htmlFor="add-account-label" className="block space-y-1 text-xs">
            <span className="font-medium text-foreground">계정 이름</span>
            <Input
              id="add-account-label"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              placeholder="예: Claude 회사, Codex 보조"
            />
          </label>
          {!isLocalHttp && (
            <label className="block space-y-1 text-xs">
              <span className="font-medium text-foreground">인증 방식</span>
              <select
                aria-label="인증 방식"
                value={authMode}
                onChange={(e) => {
                  setApiKey("");
                  setAuthMode(e.target.value as AccountAuthMode);
                }}
                className="h-9 w-full rounded-md border border-border bg-background px-2.5 text-sm text-foreground"
              >
                <option value="subscription_cli" disabled={hostKind === "cloud_vm"}>
                  CLI 구독 로그인 {hostKind === "cloud_vm" ? "(로컬 전용)" : "(격리 프로필)"}
                </option>
                <option value="api_key">API 키 (소유자 전용 0600 저장)</option>
              </select>
            </label>
          )}
          {authMode === "api_key" && !isLocalHttp && (
            <label htmlFor="add-account-apikey" className="block space-y-1 text-xs">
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
            <label htmlFor="add-account-endpoint" className="block space-y-1 text-xs">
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
            <Button type="button" variant="outline" disabled={busy} onClick={close}>
              취소
            </Button>
            <Button type="submit" disabled={busy}>
              {busy ? "추가 중…" : "추가"}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
