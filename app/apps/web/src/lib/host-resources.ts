import type {
  HostLocalServer,
  HostPressureKind,
  HostResourcesSnapshot,
  HostServerSource,
} from "@/generated/contracts";

export type HostResourcesLocale = "ko" | "en";

export interface FormattedHostPressureAlert {
  readonly kind: HostPressureKind;
  readonly title: string;
  readonly reason?: string;
  readonly metrics: string;
}

const GIB = 1024 ** 3;
const GB = 1_000_000_000;

const SERVER_SOURCE_RANK: Record<HostServerSource, number> = {
  project: 1,
  agent: 2,
  host: 3,
};

function formatOneDecimal(bytes: number, unit: number, lang: HostResourcesLocale): string {
  const rounded = Math.round((bytes / unit) * 10) / 10;
  return rounded.toLocaleString(lang === "ko" ? "ko-KR" : "en-US");
}

function koreanSubjectParticle(text: string): "이" | "가" {
  const trimmed = text.trim();
  if (trimmed.length === 0) return "가";
  const code = trimmed.charCodeAt(trimmed.length - 1) - 44032;
  return code >= 0 && code < 11172 && code % 28 !== 0 ? "이" : "가";
}

function formatDiskFree(resources: HostResourcesSnapshot, lang: HostResourcesLocale): string {
  if (resources.diskFreeBytes === null) return "";
  const size = formatOneDecimal(resources.diskFreeBytes, GB, lang);
  return lang === "ko" ? `남은 공간 ${size} GB` : `${size} GB free`;
}

export function resolveHostPressureKind(
  resources: HostResourcesSnapshot | null | undefined,
): HostPressureKind | null {
  if (!resources) return null;
  if (resources.pressureKind !== null) return resources.pressureKind;
  if (resources.diskLow) return "disk";
  if (resources.overloaded) return "cpu";
  return null;
}

export function withoutHostLoadPressure(resources: HostResourcesSnapshot): HostResourcesSnapshot {
  return { ...resources, overloaded: false, pressureKind: resources.diskLow ? "disk" : null };
}

export function formatHostPressureAlert(
  resources: HostResourcesSnapshot | null | undefined,
  lang: HostResourcesLocale,
  options?: { compact?: boolean },
): FormattedHostPressureAlert | null {
  if (!resources) return null;
  const kind = resolveHostPressureKind(resources);
  if (!kind) return null;
  const compact = Boolean(options?.compact);

  if (kind === "cpu") {
    const rawHost = resources.hostName?.trim() ?? "";
    const name = rawHost.length > 0 ? rawHost : lang === "ko" ? "컴퓨터" : "Computer";
    const title =
      lang === "ko" ? `${name}${koreanSubjectParticle(name)} 바빠요` : `${name} is busy`;
    const reason = compact
      ? undefined
      : resources.waitingTasksCount > 0
        ? lang === "ko"
          ? `작업 ${resources.waitingTasksCount}개가 빈 CPU를 기다리고 있어요`
          : resources.waitingTasksCount === 1
            ? "1 task waiting for CPU"
            : `${resources.waitingTasksCount} tasks waiting for CPU`
        : lang === "ko"
          ? "작업이 평소보다 느릴 수 있어요"
          : "Tasks may run slower than usual";
    const metrics = [
      resources.cpuBusyRatio !== null ? `CPU ${Math.round(resources.cpuBusyRatio * 100)}%` : "",
      resources.waitingTasksCount > 0
        ? lang === "ko"
          ? `대기 ${resources.waitingTasksCount}`
          : `Waiting ${resources.waitingTasksCount}`
        : "",
      resources.diskLow ? formatDiskFree(resources, lang) : "",
    ]
      .filter((part) => part.length > 0)
      .join(" · ");
    return { kind, title, ...(reason ? { reason } : {}), metrics };
  }

  if (kind === "memory") {
    const title = lang === "ko" ? "메모리가 거의 다 찼어요" : "Memory is almost full";
    const usage =
      resources.memoryUsedBytes !== null &&
      resources.memoryTotalBytes !== null &&
      resources.memoryTotalBytes > 0
        ? lang === "ko"
          ? `${formatOneDecimal(resources.memoryUsedBytes, GIB, lang)} / ${formatOneDecimal(resources.memoryTotalBytes, GIB, lang)} GB 사용 중`
          : `${formatOneDecimal(resources.memoryUsedBytes, GIB, lang)} / ${formatOneDecimal(resources.memoryTotalBytes, GIB, lang)} GB used`
        : "";
    const metrics = [usage, resources.diskLow ? formatDiskFree(resources, lang) : ""]
      .filter((part) => part.length > 0)
      .join(" · ");
    return { kind, title, metrics };
  }

  const title = lang === "ko" ? "저장 공간이 부족해요" : "Low disk space";
  const diskFree = formatDiskFree(resources, lang);
  const parts = compact
    ? [diskFree]
    : [diskFree, lang === "ko" ? "빌드가 멈출 수 있어요" : "Builds may stop"];
  return {
    kind,
    title,
    metrics: parts.filter((part) => part.length > 0).join(" · "),
  };
}

export function sortAndFilterHostServers(
  servers: readonly HostLocalServer[],
  options?: { currentProjectId?: string; mobileOnly?: boolean },
): HostLocalServer[] {
  const currentProjectId = options?.currentProjectId;
  const mobileOnly = Boolean(options?.mobileOnly);
  const rank = (server: HostLocalServer): number => {
    if (server.source === "project" && currentProjectId && server.projectId === currentProjectId) {
      return 0;
    }
    return SERVER_SOURCE_RANK[server.source];
  };
  return servers
    .filter((server) => !mobileOnly || server.source === "project")
    .slice()
    .sort((a, b) => rank(a) - rank(b) || a.port - b.port);
}

export function formatHostServerAddress(server: HostLocalServer): string {
  return `${server.host}:${server.port}`;
}

function formatHostServerSourceLabel(source: HostServerSource, lang: HostResourcesLocale): string {
  if (lang === "en") {
    return source === "project" ? "Project" : source === "agent" ? "Agent" : "Host";
  }
  return source === "project" ? "프로젝트" : source === "agent" ? "에이전트" : "호스트";
}

export function formatHostServerSubtitle(
  server: HostLocalServer,
  lang: HostResourcesLocale,
): string {
  const address = formatHostServerAddress(server);
  const label = server.label && server.label !== address ? server.label : "";
  return [formatHostServerSourceLabel(server.source, lang), label]
    .filter((part) => part.length > 0)
    .join(" · ");
}

export function isSafeHttpUrl(url: string): boolean {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "http:" || parsed.protocol === "https:";
  } catch {
    return false;
  }
}
