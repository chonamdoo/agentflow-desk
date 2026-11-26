import type {
  McpCatalogEntry,
  McpMarketplaceCategory,
  McpMarketplaceInstallView,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { PlugZap, RefreshCw, Search, Settings2, ShieldCheck, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { type BotOptionItem, McpInstallDrawer } from "./McpInstallDrawer";

const CATEGORY_OPTIONS: readonly { id: McpMarketplaceCategory | "all"; label: string }[] = [
  { id: "all", label: "전체" },
  { id: "dev_code", label: "개발·코드" },
  { id: "docs_knowledge", label: "문서·지식" },
  { id: "collab_messenger", label: "협업·메신저" },
  { id: "data_db", label: "데이터·DB" },
  { id: "browser_qa", label: "브라우저·QA" },
  { id: "cloud_infra", label: "클라우드·인프라" },
];

export interface McpMarketplaceViewProps {
  readonly bots?: readonly BotOptionItem[];
}

export function McpMarketplaceView({ bots = [] }: McpMarketplaceViewProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const [category, setCategory] = useState<McpMarketplaceCategory | "all">("all");
  const [search, setSearch] = useState("");
  const [selectedEntry, setSelectedEntry] = useState<McpCatalogEntry | null>(null);
  const [selectedExisting, setSelectedExisting] = useState<McpMarketplaceInstallView | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const catalogQuery = useQuery({
    queryKey: ["mcp-marketplace", "catalog"],
    queryFn: () => client.mcpMarketplace.catalog(),
  });

  const installsQuery = useQuery({
    queryKey: ["mcp-marketplace", "installs"],
    queryFn: () => client.mcpMarketplace.installs(),
  });

  const refreshAll = async () => {
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "catalog"] }),
      queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] }),
    ]);
  };

  const toggleMutation = useMutation({
    mutationFn: ({ installId, enabled }: { installId: string; enabled: boolean }) =>
      client.mcpMarketplace.toggleInstall(installId, { enabled }),
    onSuccess: (res) => {
      setActionError(null);
      setStatusMessage(`${res.install.titleKo} ${res.install.enabled ? "활성화됨" : "비활성화됨"}`);
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => setActionError(err instanceof Error ? err.message : String(err)),
  });

  const testMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.testInstall(installId),
    onSuccess: (res) => {
      setActionError(null);
      setStatusMessage(
        res.result.ok
          ? `${res.install.titleKo} 연결 확인됨 (${res.result.toolCount}개 도구)`
          : `${res.install.titleKo} 연결 오류: ${res.result.error}`,
      );
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => setActionError(err instanceof Error ? err.message : String(err)),
  });

  const uninstallMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.uninstall(installId),
    onSuccess: () => {
      setActionError(null);
      setStatusMessage("MCP 서버를 제거했습니다.");
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => setActionError(err instanceof Error ? err.message : String(err)),
  });

  const entries = catalogQuery.data?.entries ?? [];
  const installs = installsQuery.data?.installs ?? [];

  const filteredEntries = useMemo(() => {
    const q = search.trim().toLowerCase();
    return entries.filter((entry) => {
      if (category !== "all" && entry.category !== category) {
        return false;
      }
      if (!q) return true;
      return (
        entry.name.toLowerCase().includes(q) ||
        entry.titleKo.toLowerCase().includes(q) ||
        entry.summaryKo.toLowerCase().includes(q) ||
        entry.publisher.toLowerCase().includes(q) ||
        entry.tags.some((t) => t.toLowerCase().includes(q))
      );
    });
  }, [entries, category, search]);

  return (
    <div className="flex flex-col gap-5" data-testid="mcp-marketplace-view">
      <div className="card flex flex-wrap items-center justify-between gap-3 p-4">
        <div>
          <h2 className="text-sm font-bold text-fg">MCP 마켓플레이스</h2>
          <p className="mt-0.5 text-xs text-fg3">
            검증된 공식 MCP 도구만 버전 고정과 암호화 키 저장으로 연결합니다.
          </p>
        </div>
        <Button
          type="button"
          size="sm"
          variant="outline"
          disabled={catalogQuery.isFetching || installsQuery.isFetching}
          onClick={() => void refreshAll()}
        >
          <RefreshCw className="mr-1.5 size-3.5" />
          새로고침
        </Button>
      </div>

      {actionError || catalogQuery.error || installsQuery.error ? (
        <div
          className="rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3 py-2 text-xs text-[var(--failed)]"
          data-testid="mcp-marketplace-error"
        >
          {actionError ??
            catalogQuery.error?.message ??
            installsQuery.error?.message ??
            "오류가 발생했습니다."}
        </div>
      ) : null}

      {statusMessage ? (
        <div className="well px-3 py-2 text-xs text-fg2" data-testid="mcp-marketplace-status">
          {statusMessage}
        </div>
      ) : null}

      {installs.length > 0 ? (
        <section className="card flex flex-col gap-3 p-4" data-testid="mcp-installed-section">
          <h3 className="text-xs font-bold text-fg2">설치된 MCP 서버 ({installs.length})</h3>
          <div className="flex flex-col gap-2">
            {installs.map((install) => {
              const catEntry = entries.find((e) => e.id === install.catalogId) ?? null;
              return (
                <div
                  key={install.installId}
                  data-testid={`mcp-installed-row-${install.installId}`}
                  className="well flex flex-wrap items-center justify-between gap-3 p-3"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-xs font-semibold text-fg">{install.titleKo}</span>
                      <span className="badge text-2xs">{install.enabled ? "활성" : "비활성"}</span>
                      <span className="badge text-2xs">
                        {install.lastTestOk === true
                          ? `정상 · ${install.lastToolCount ?? 0}도구`
                          : install.lastTestOk === false
                            ? "연결 오류"
                            : "미점검"}
                      </span>
                    </div>
                    <div className="mt-1 truncate font-mono text-2xs text-fg3">
                      {install.pinnedVersion}
                    </div>
                    {install.lastTestError ? (
                      <div className="mt-1 text-2xs text-[var(--failed)]">
                        {install.lastTestError}
                      </div>
                    ) : null}
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      disabled={testMutation.isPending}
                      onClick={() => testMutation.mutate(install.installId)}
                    >
                      <PlugZap className="mr-1 size-3" />
                      연결 테스트
                    </Button>
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      disabled={toggleMutation.isPending}
                      onClick={() =>
                        toggleMutation.mutate({
                          installId: install.installId,
                          enabled: !install.enabled,
                        })
                      }
                    >
                      {install.enabled ? "끄기" : "켜기"}
                    </Button>
                    {catEntry ? (
                      <Button
                        type="button"
                        size="xs"
                        variant="ghost"
                        onClick={() => {
                          setSelectedEntry(catEntry);
                          setSelectedExisting(install);
                        }}
                      >
                        <Settings2 className="mr-1 size-3" />
                        설정
                      </Button>
                    ) : null}
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      disabled={uninstallMutation.isPending}
                      onClick={() => uninstallMutation.mutate(install.installId)}
                    >
                      <Trash2 className="mr-1 size-3 text-[var(--failed)]" />
                      제거
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      ) : null}

      <div className="flex flex-col gap-3">
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-fg4" />
          <Input
            data-testid="mcp-marketplace-search"
            className="pl-8"
            value={search}
            placeholder="MCP 이름·도구·제공사 검색"
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>

        <div className="flex flex-wrap gap-1.5" role="tablist" aria-label="MCP 카테고리">
          {CATEGORY_OPTIONS.map((opt) => {
            const active = category === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                data-testid={`mcp-cat-${opt.id}`}
                onClick={() => setCategory(opt.id)}
                className={
                  active ? "chip border-fg/30 bg-s3 font-semibold text-fg" : "chip bg-s2 text-fg3"
                }
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        {filteredEntries.length === 0 ? (
          <div className="well p-4 text-xs text-fg3" data-testid="mcp-marketplace-empty">
            {entries.length === 0
              ? "카탈로그가 비어 있습니다. 새로고침을 눌러 주세요."
              : "검색 조건에 맞는 MCP 서버가 없습니다."}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2" data-testid="mcp-catalog-grid">
            {filteredEntries.map((entry) => {
              const existing = installs.find((i) => i.catalogId === entry.id) ?? null;
              return (
                <div
                  key={entry.id}
                  data-testid={`mcp-card-${entry.id}`}
                  className="card flex flex-col justify-between gap-3 p-4"
                >
                  <div className="flex flex-col gap-2">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-bold text-fg">{entry.titleKo}</span>
                        <code className="rounded-full border border-line bg-s2 px-2 py-0.5 font-mono text-3xs text-fg3">
                          {entry.transport === "streamable-http" ? "http" : entry.transport}
                        </code>
                      </div>
                      <span className="badge text-2xs">
                        <ShieldCheck className="size-3" />
                        {entry.trustTier === "verified_official"
                          ? "공식 검증"
                          : entry.trustTier === "verified_partner"
                            ? "파트너 검증"
                            : "버전 고정"}
                      </span>
                    </div>
                    <p className="text-xs text-fg2">{entry.summaryKo}</p>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="badge text-2xs">
                        {entry.riskTier === "read_only"
                          ? "읽기 전용"
                          : "외부 변경 포함 · 승인 필요"}
                      </span>
                      <span className="badge text-2xs">
                        {entry.hostCompat === "both"
                          ? "공용"
                          : entry.hostCompat === "local_mac"
                            ? "로컬 맥북"
                            : "클라우드 VM"}
                      </span>
                      <span className="badge text-2xs">
                        {entry.requiredSecrets.length === 0 ? "키 불필요" : "자격 증명 필요"}
                      </span>
                    </div>
                  </div>
                  <div className="flex items-center justify-between gap-2 pt-1">
                    <span className="text-2xs text-fg3">{entry.publisher}</span>
                    <button
                      type="button"
                      data-testid={`mcp-install-open-${entry.id}`}
                      className={
                        existing
                          ? "rounded-lg border border-line2 bg-s2 px-3 py-1.5 text-xs font-semibold text-fg hover:bg-s3"
                          : "btn action px-3 py-1.5 text-xs"
                      }
                      onClick={() => {
                        setSelectedEntry(entry);
                        setSelectedExisting(existing);
                      }}
                    >
                      {existing ? "설치됨 · 설정" : "미리보기 · 설치"}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <McpInstallDrawer
        entry={selectedEntry}
        existingInstall={selectedExisting}
        bots={bots}
        onClose={() => {
          setSelectedEntry(null);
          setSelectedExisting(null);
        }}
        onInstalled={(installed) => {
          setStatusMessage(`${installed.titleKo} 설치가 완료되었습니다.`);
          void refreshAll();
        }}
      />
    </div>
  );
}
