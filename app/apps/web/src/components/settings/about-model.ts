import type { MobileScope, SetupCheck, SetupStatus, UpdateStatus } from "@codeden/contracts";

export const NOTICE_PUBLIC_PATH = "/THIRD_PARTY_NOTICES.txt";
const NOTICE_REPO_PATH = "app/THIRD_PARTY_NOTICES.txt";
const ABOUT_RETURN_FOCUS_STORAGE_KEY = "af.settings.about.return-focus";

export type AboutItemTone = "ok" | "warn" | "bad" | "neutral";

export interface AboutVersionItem {
  readonly id: string;
  readonly label: string;
  readonly version: string;
  readonly checkedAt: string | null;
  readonly state: AboutItemTone;
  readonly badge: string;
  readonly detail: string;
}

export interface AboutBanner {
  readonly kind: "warn" | "bad" | "info";
  readonly title: string;
  readonly sub: string;
}

export interface AboutEnvironmentInfo {
  readonly serverVersion?: string | null;
  readonly afVersion?: string | null;
  readonly instanceId?: string | null;
  readonly checkedAt?: string | null;
}

export interface AboutProviderRef {
  readonly id: string;
  readonly displayName?: string;
  readonly setupLabel?: string;
}

export interface ResolveAboutVersionsInput {
  readonly isKo: boolean;
  readonly webBundleVersion: string;
  readonly activeHostId: string;
  readonly snapshotHostId?: string | null;
  readonly snapshotServerVersion?: string | null;
  readonly snapshotCheckedAt?: string | null;
  readonly online: boolean;
  readonly connectionLost: boolean;
  readonly hostOriginExpired: boolean;
  readonly readOnly: boolean;
  readonly updateStatus?: UpdateStatus;
  readonly updateHostId?: string | null;
  readonly environmentInfo?: AboutEnvironmentInfo | null;
  readonly environmentHostId?: string | null;
  readonly environmentError?: string | null;
  readonly setupStatus?: SetupStatus;
  readonly setupHostId?: string | null;
  readonly setupError?: string | null;
  readonly registeredProviders?: readonly AboutProviderRef[];
  readonly runnerProviders?: readonly AboutProviderRef[];
}

export interface AboutVersionsViewModel {
  readonly offline: boolean;
  readonly hostReplaced: boolean;
  readonly hostChecking: boolean;
  readonly banner: AboutBanner | null;
  readonly primaryVersionLabel: string;
  readonly secondaryVersionLabel: string;
  readonly serverVersion: string | null;
  readonly webBundleVersion: string;
  readonly versionSplit: boolean;
  readonly items: readonly AboutVersionItem[];
}

function cleanVersion(raw: string | null | undefined): string | null {
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function formatVersionPrefix(version: string): string {
  return /^v/i.test(version) ? version : `v${version}`;
}

function resolveCliLabel(
  id: string,
  check: SetupCheck | undefined,
  providersById: ReadonlyMap<string, AboutProviderRef>,
): string {
  if (check?.label?.trim()) return check.label.trim();
  const ref = providersById.get(id.toLowerCase());
  if (ref?.setupLabel?.trim()) return ref.setupLabel.trim();
  if (ref?.displayName?.trim()) return `${ref.displayName.trim()} CLI`;
  return id;
}

export function resolveAboutVersions(input: ResolveAboutVersionsInput): AboutVersionsViewModel {
  const { isKo, webBundleVersion, activeHostId } = input;
  const offline = !input.online || input.connectionLost || input.hostOriginExpired;
  const activeHostIsNamed = activeHostId !== "local";
  const hasSnapshotHost = input.snapshotHostId !== undefined && input.snapshotHostId !== null;
  const snapshotHostMatched =
    input.snapshotHostId === activeHostId || (!activeHostIsNamed && !hasSnapshotHost);
  const hostReplaced = !offline && hasSnapshotHost && !snapshotHostMatched;
  const hostChecking = !offline && !hasSnapshotHost && activeHostIsNamed;

  const envMatched =
    !offline &&
    !hostReplaced &&
    input.environmentInfo != null &&
    input.environmentHostId === activeHostId &&
    (!activeHostIsNamed || input.environmentInfo.instanceId === activeHostId);

  const updateMatched =
    !offline && !hostReplaced && input.updateStatus != null && input.updateHostId === activeHostId;

  const setupMatched =
    !offline && !hostReplaced && input.setupStatus != null && input.setupHostId === activeHostId;

  const envServerVersion = cleanVersion(envMatched ? input.environmentInfo?.serverVersion : null);
  const updateServerVersion = cleanVersion(updateMatched ? input.updateStatus?.current : null);
  const snapshotServerVersion = cleanVersion(
    snapshotHostMatched ? input.snapshotServerVersion : null,
  );

  let serverVersion: string | null = null;
  let serverCheckedAt: string | null = null;
  if (!offline && !hostReplaced) {
    if (envServerVersion) {
      serverVersion = envServerVersion;
      serverCheckedAt = input.environmentInfo?.checkedAt ?? null;
    } else if (updateServerVersion) {
      serverVersion = updateServerVersion;
      serverCheckedAt = input.updateStatus?.checkedAt ?? null;
    } else if (snapshotServerVersion) {
      serverVersion = snapshotServerVersion;
      serverCheckedAt = input.snapshotCheckedAt ?? null;
    }
  }

  const versionSplit = serverVersion !== null && serverVersion !== webBundleVersion;

  let banner: AboutBanner | null = null;
  if (offline) {
    banner = {
      kind: "bad",
      title: isKo ? "연결이 끊겨 버전을 확인하지 못했어요" : "Cannot verify versions while offline",
      sub: isKo
        ? "이전 서버의 확인 결과는 재사용하지 않아요. 확인하지 못한 항목은 최신 상태로 표시하지 않아요."
        : "Previous server results are not reused. Unverified items are never marked up to date.",
    };
  } else if (hostReplaced) {
    banner = {
      kind: "bad",
      title: isKo
        ? "서버가 교체되어 새 연결을 확인하고 있어요"
        : "Server changed; waiting for fresh verification",
      sub: isKo
        ? "이전 서버의 버전과 명령줄 도구 결과는 버렸어요. 새 서버 응답이 올 때까지 최신으로 표시하지 않아요."
        : "Results from the previous server were discarded and are not shown as current.",
    };
  } else if (versionSplit) {
    banner = {
      kind: "warn",
      title: isKo
        ? "웹 번들과 연결된 서버 버전이 달라요"
        : "Web bundle and connected server versions differ",
      sub: isKo
        ? "브라우저에 로드된 웹 번들과 연결된 서버 버전을 따로 표시해요. 확인하지 못한 도구는 최신으로 표시하지 않아요."
        : "The loaded web bundle and connected server versions are shown separately. Unverified tools are never marked up to date.",
    };
  } else if (input.readOnly) {
    banner = {
      kind: "info",
      title: isKo ? "읽기 전용 기기로 보고 있어요" : "Viewing in read-only mode",
      sub: isKo
        ? "버전·고지·진단 미리보기는 열 수 있어요. 휴대폰 연결 발급·업데이트 변경·기기 승인은 잠겨 있어요."
        : "Versions, notices, and diagnostics preview are readable. Pairing, update edits, and approvals are locked.",
    };
  }

  const items: AboutVersionItem[] = [];

  if (offline) {
    items.push({
      id: "server",
      label: isKo ? "연결 서버 (우선)" : "Connected server (primary)",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: "bad",
      badge: isKo ? "오프라인" : "Offline",
      detail: isKo
        ? "이전 서버 결과는 표시하지 않아요. 연결이 복구된 뒤 다시 확인하세요."
        : "Previous server results are hidden. Reconnect to verify again.",
    });
  } else if (hostReplaced) {
    items.push({
      id: "server",
      label: isKo ? "연결 서버 (우선)" : "Connected server (primary)",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: "bad",
      badge: isKo ? "서버 교체됨" : "Server replaced",
      detail: isKo
        ? "이전 서버 결과는 재사용하지 않아요. 새 서버 응답을 기다리고 있어요."
        : "Results from the previous server are not reused.",
    });
  } else if (serverVersion) {
    items.push({
      id: "server",
      label: isKo ? "연결 서버 (우선)" : "Connected server (primary)",
      version: formatVersionPrefix(serverVersion),
      checkedAt: serverCheckedAt,
      state: "ok",
      badge: isKo ? "연결됨" : "Connected",
      detail: isKo ? "현재 연결된 서버 응답 기준" : "Reported by the connected server",
    });
  } else {
    items.push({
      id: "server",
      label: isKo ? "연결 서버 (우선)" : "Connected server (primary)",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: "neutral",
      badge: hostChecking ? (isKo ? "확인 중" : "Checking") : isKo ? "미확인" : "Unverified",
      detail: hostChecking
        ? isKo
          ? "현재 연결된 서버의 스냅샷을 확인하고 있어요. 최신으로 표시하지 않아요."
          : "Checking snapshot for the connected server."
        : isKo
          ? "서버 버전을 아직 확인하지 못했어요. 최신으로 표시하지 않아요."
          : "Server version has not been verified yet.",
    });
  }

  items.push({
    id: "web-bundle",
    label: isKo ? "웹 번들" : "Web bundle",
    version: formatVersionPrefix(webBundleVersion),
    checkedAt: null,
    state: offline ? "neutral" : versionSplit ? "warn" : "ok",
    badge: isKo ? "웹 번들" : "Web bundle",
    detail: offline
      ? isKo
        ? "브라우저에 로드된 빌드 상수"
        : "Loaded web bundle constant"
      : versionSplit && serverVersion
        ? isKo
          ? `서버 버전 ${formatVersionPrefix(serverVersion)}을 우선 표시해요`
          : `Server ${formatVersionPrefix(serverVersion)} is prioritized`
        : isKo
          ? "현재 브라우저에 로드된 빌드 상수"
          : "Current web bundle constant",
  });

  const setupChecks = setupMatched ? (input.setupStatus?.checks ?? []) : [];
  const setupCheckedAt = setupMatched ? (input.setupStatus?.checkedAt ?? null) : null;
  const afCheck = setupChecks.find((check) => check.id.toLowerCase() === "af");
  const afVersion =
    offline || hostReplaced
      ? null
      : (cleanVersion(envMatched ? input.environmentInfo?.afVersion : null) ??
        cleanVersion(afCheck?.version));

  if (offline || hostReplaced) {
    items.push({
      id: "cli-af",
      label: isKo ? "af 작업 도구" : "af CLI",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: "neutral",
      badge: isKo ? "확인 불가" : "Unavailable",
      detail: isKo
        ? "오프라인 또는 서버 교체 상태에서는 실행 도구 상태를 단정하지 않아요."
        : "CLI status is not assumed while offline or switching servers.",
    });
  } else if (afVersion) {
    items.push({
      id: "cli-af",
      label: isKo ? "af 작업 도구" : "af CLI",
      version: formatVersionPrefix(afVersion),
      checkedAt: (envMatched ? input.environmentInfo?.checkedAt : null) ?? setupCheckedAt ?? null,
      state: "ok",
      badge: isKo ? "설치됨" : "Installed",
      detail: isKo
        ? "서버 환경(tools.lock.json) 응답 기준"
        : "Reported by server environment (tools.lock.json)",
    });
  } else if (input.environmentError) {
    items.push({
      id: "cli-af",
      label: isKo ? "af 작업 도구" : "af CLI",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: "bad",
      badge: isKo ? "확인 실패" : "Check failed",
      detail: isKo
        ? "환경 응답을 읽지 못했어요. 최신 여부를 단정하지 않아요."
        : "Could not read server environment info.",
    });
  } else {
    items.push({
      id: "cli-af",
      label: isKo ? "af 작업 도구" : "af CLI",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: (envMatched ? input.environmentInfo?.checkedAt : null) ?? setupCheckedAt ?? null,
      state: "neutral",
      badge: isKo ? "미확인" : "Unverified",
      detail: isKo
        ? "서버 환경 응답에 af 버전이 없어요. 설치 도움말은 초기 설정에서 확인할 수 있어요."
        : "No af version reported by the server environment.",
    });
  }

  const providersById = new Map<string, AboutProviderRef>();
  if (snapshotHostMatched) {
    for (const provider of input.registeredProviders ?? []) {
      providersById.set(provider.id.toLowerCase(), provider);
    }
    for (const provider of input.runnerProviders ?? []) {
      const key = provider.id.toLowerCase();
      if (!providersById.has(key)) providersById.set(key, provider);
    }
  }

  const summaryById = new Map(
    (updateMatched ? (input.updateStatus?.cliUpdateSummary ?? []) : []).map((entry) => [
      entry.provider.toLowerCase(),
      entry,
    ]),
  );

  const seenCliIds = new Set<string>(["af"]);
  const orderedIds: string[] = [];
  for (const check of setupChecks) {
    const key = check.id.toLowerCase();
    if (!seenCliIds.has(key)) {
      seenCliIds.add(key);
      orderedIds.push(check.id);
    }
  }
  for (const key of providersById.keys()) {
    if (!seenCliIds.has(key)) {
      seenCliIds.add(key);
      orderedIds.push(providersById.get(key)?.id ?? key);
    }
  }
  for (const key of summaryById.keys()) {
    if (!seenCliIds.has(key)) {
      seenCliIds.add(key);
      orderedIds.push(summaryById.get(key)?.provider ?? key);
    }
  }

  const checksById = new Map(setupChecks.map((check) => [check.id.toLowerCase(), check]));

  if (orderedIds.length === 0 && (offline || hostReplaced || input.setupError)) {
    items.push({
      id: "cli-tools",
      label: isKo ? "명령줄 도구" : "Command-line tools",
      version: isKo ? "확인 불가" : "Unavailable",
      checkedAt: null,
      state: input.setupError && !offline && !hostReplaced ? "bad" : "neutral",
      badge:
        input.setupError && !offline && !hostReplaced
          ? isKo
            ? "확인 실패"
            : "Check failed"
          : isKo
            ? "확인 불가"
            : "Unavailable",
      detail:
        offline || hostReplaced
          ? isKo
            ? "오프라인 또는 서버 교체 상태에서는 실행 도구 상태를 단정하지 않아요."
            : "Tool versions cannot be verified while offline or switching servers."
          : isKo
            ? "도구 상태를 확인하지 못했어요. 최신으로 표시하지 않아요."
            : "Tool status could not be verified and is not marked up to date.",
    });
  } else {
    for (const rawId of orderedIds) {
      const key = rawId.toLowerCase();
      const check = checksById.get(key);
      const summary = summaryById.get(key);
      const label = resolveCliLabel(rawId, check, providersById);

      if (offline || hostReplaced) {
        items.push({
          id: `cli-${key}`,
          label,
          version: isKo ? "확인 불가" : "Unavailable",
          checkedAt: null,
          state: "neutral",
          badge: isKo ? "확인 불가" : "Unavailable",
          detail: isKo
            ? "오프라인 또는 서버 교체 상태에서는 실행 도구 상태를 단정하지 않아요."
            : "Not verified while offline or after server change.",
        });
        continue;
      }

      if (input.setupError && !check && !cleanVersion(summary?.currentVersion)) {
        items.push({
          id: `cli-${key}`,
          label,
          version: isKo ? "확인 불가" : "Unavailable",
          checkedAt: null,
          state: "bad",
          badge: isKo ? "확인 실패" : "Check failed",
          detail: isKo
            ? "도구 상태 조회에 실패했어요. 최신 여부를 단정하지 않아요."
            : "Failed to verify tool status.",
        });
        continue;
      }

      if (check && !check.installed) {
        items.push({
          id: `cli-${key}`,
          label,
          version: isKo ? "미설치" : "Not installed",
          checkedAt: setupCheckedAt,
          state: "neutral",
          badge: isKo ? "미설치" : "Not installed",
          detail: isKo
            ? "이 컴퓨터에 실행 파일이 없어요. 설치 도움말은 초기 설정에서 확인할 수 있어요."
            : "Executable not found on this host. See setup help in First-run setup.",
        });
        continue;
      }

      if (check?.state === "error") {
        const failedVer = cleanVersion(check.version) ?? cleanVersion(summary?.currentVersion);
        items.push({
          id: `cli-${key}`,
          label,
          version: failedVer ? formatVersionPrefix(failedVer) : isKo ? "확인 불가" : "Unavailable",
          checkedAt: setupCheckedAt,
          state: "bad",
          badge: isKo ? "확인 실패" : "Check failed",
          detail:
            check.message.trim() ||
            (isKo
              ? "버전 조회 실패 · 최신 여부 미확인"
              : "Version check failed; up-to-date status unverified"),
        });
        continue;
      }

      const detectedVersion = cleanVersion(check?.version) ?? cleanVersion(summary?.currentVersion);
      if (detectedVersion) {
        const hasUpdate =
          summary?.displayState === "update_available" && cleanVersion(summary.latestVersion);
        if (hasUpdate) {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt:
              setupCheckedAt ?? (updateMatched ? (input.updateStatus?.checkedAt ?? null) : null),
            state: "warn",
            badge: isKo ? "업데이트 있음" : "Update available",
            detail: isKo
              ? `${check?.executablePath ? `실행 경로: ${check.executablePath} · ` : ""}새 버전 ${formatVersionPrefix(hasUpdate)} 확인됨`
              : `${check?.executablePath ? `Path: ${check.executablePath} · ` : ""}New version ${formatVersionPrefix(hasUpdate)} available`,
          });
        } else if (summary?.displayState === "unavailable") {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt:
              setupCheckedAt ?? (updateMatched ? (input.updateStatus?.checkedAt ?? null) : null),
            state: "bad",
            badge: isKo ? "확인 실패" : "Check failed",
            detail:
              check?.message?.trim() ||
              (isKo
                ? "업데이트 확인에 실패했어요. 최신 여부를 단정하지 않아요."
                : "Update check failed; up-to-date status unverified."),
          });
        } else if (
          summary?.displayState === "unknown" ||
          summary?.displayState === "unsupported_install_method"
        ) {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt:
              setupCheckedAt ?? (updateMatched ? (input.updateStatus?.checkedAt ?? null) : null),
            state: "neutral",
            badge: isKo ? "미확인" : "Unverified",
            detail:
              check?.message?.trim() ||
              (isKo
                ? "버전은 읽었지만 업데이트 상태는 확인하지 못했어요."
                : "Version read, but update status is unverified."),
          });
        } else if (summary?.displayState === "updating") {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt:
              setupCheckedAt ?? (updateMatched ? (input.updateStatus?.checkedAt ?? null) : null),
            state: "neutral",
            badge: isKo ? "업데이트 중" : "Updating",
            detail:
              check?.message?.trim() ||
              (isKo
                ? "업데이트가 진행 중이라 최신 여부를 단정하지 않아요."
                : "Update is in progress; up-to-date status is unverified."),
          });
        } else if (check?.state === "ok" || (!check && summary?.displayState === "up_to_date")) {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt:
              setupCheckedAt ?? (updateMatched ? (input.updateStatus?.checkedAt ?? null) : null),
            state: "ok",
            badge: isKo ? "확인됨" : "Verified",
            detail: check?.executablePath
              ? isKo
                ? `실행 경로: ${check.executablePath}`
                : `Executable: ${check.executablePath}`
              : check?.message?.trim() ||
                (isKo ? "실행 경로에서 버전 응답 확인" : "Version verified on host"),
          });
        } else {
          items.push({
            id: `cli-${key}`,
            label,
            version: formatVersionPrefix(detectedVersion),
            checkedAt: setupCheckedAt,
            state: "neutral",
            badge: isKo ? "미확인" : "Unverified",
            detail:
              check?.message?.trim() ||
              (isKo
                ? "버전은 읽었지만 최신 여부는 확인하지 못했어요."
                : "Version read, but up-to-date status is unverified."),
          });
        }
        continue;
      }

      items.push({
        id: `cli-${key}`,
        label,
        version: isKo ? "확인 불가" : "Unavailable",
        checkedAt: setupCheckedAt,
        state: "neutral",
        badge: isKo ? "미확인" : "Unverified",
        detail:
          check?.message?.trim() ||
          (isKo
            ? "설치 또는 버전 상태를 확인하지 못했어요. 도움말은 초기 설정에서 확인할 수 있어요."
            : "Install or version status is unverified. See First-run setup for guidance."),
      });
    }
  }

  const primaryVersionLabel = serverVersion
    ? isKo
      ? `서버 ${formatVersionPrefix(serverVersion)}`
      : `Server ${formatVersionPrefix(serverVersion)}`
    : isKo
      ? "서버 확인 불가"
      : "Server unavailable";

  const secondaryVersionLabel = isKo
    ? `웹 번들 ${formatVersionPrefix(webBundleVersion)}`
    : `Web bundle ${formatVersionPrefix(webBundleVersion)}`;

  return {
    offline,
    hostReplaced,
    hostChecking,
    banner,
    primaryVersionLabel,
    secondaryVersionLabel,
    serverVersion,
    webBundleVersion,
    versionSplit,
    items,
  };
}

export interface NoticeEntry {
  readonly id: string;
  readonly group: string;
  readonly name: string;
  readonly version: string;
  readonly license: string;
  readonly source: string | null;
}

export interface UpstreamNoticeBlock {
  readonly title: string;
  readonly summary: string;
}

export interface ParsedThirdPartyNotices {
  readonly valid: boolean;
  readonly jsCount: number;
  readonly rustCount: number;
  readonly upstreamNotices: readonly UpstreamNoticeBlock[];
  readonly entries: readonly NoticeEntry[];
  readonly raw: string;
}

const NOTICES_HEADER = "Nara Third-Party Notices";
const PACKAGE_LINE_RE = /^-\s+(.+?)@([^\s(]+)\s+\((.+)\)(?:\s+-\s+(.+))?$/;

function normalizeNewlines(raw: string): string {
  return raw.replace(/\r\n/g, "\n");
}

function parseThirdPartyNotices(raw: string): ParsedThirdPartyNotices {
  const normalized = normalizeNewlines(raw);
  const trimmedStart = normalized.trimStart();
  if (!trimmedStart.startsWith(NOTICES_HEADER)) {
    return {
      valid: false,
      jsCount: 0,
      rustCount: 0,
      upstreamNotices: [],
      entries: [],
      raw: normalized,
    };
  }

  const lines = normalized.split("\n");
  const upstreamNotices: UpstreamNoticeBlock[] = [];
  const entries: NoticeEntry[] = [];
  let currentGroup = "";
  let jsCount = 0;
  let rustCount = 0;

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i]?.trim() ?? "";
    const nextLine = lines[i + 1]?.trim() ?? "";
    if (line && /^-{5,}$/.test(nextLine)) {
      if (line.startsWith("JavaScript / Node Packages")) {
        currentGroup = "JS / Node";
        const countMatch = /\((\d+)\)/.exec(line);
        if (countMatch) jsCount = Number(countMatch[1]);
        i += 1;
        continue;
      }
      if (line.startsWith("Rust Crates")) {
        currentGroup = "Rust";
        const countMatch = /\((\d+)\)/.exec(line);
        if (countMatch) rustCount = Number(countMatch[1]);
        i += 1;
        continue;
      }
      if (line.endsWith("Notice")) {
        currentGroup = "";
        let copyright = "";
        for (let j = i + 2; j < Math.min(lines.length, i + 10); j += 1) {
          const candidate = lines[j]?.trim() ?? "";
          if (candidate.startsWith("Copyright")) {
            copyright = candidate;
            break;
          }
        }
        upstreamNotices.push({
          title: line,
          summary: copyright || "MIT License",
        });
        i += 1;
        continue;
      }
    }

    if (currentGroup && line.startsWith("- ")) {
      const match = PACKAGE_LINE_RE.exec(line);
      if (match) {
        const name = match[1]?.trim() ?? "";
        const version = match[2]?.trim() ?? "";
        const license = match[3]?.trim() ?? "Unknown";
        const source = match[4]?.trim() || null;
        entries.push({
          id: `${currentGroup}:${name}@${version}:${entries.length}`,
          group: currentGroup,
          name,
          version,
          license,
          source,
        });
      }
    }
  }

  return {
    valid: true,
    jsCount: jsCount || entries.filter((item) => item.group === "JS / Node").length,
    rustCount: rustCount || entries.filter((item) => item.group === "Rust").length,
    upstreamNotices,
    entries,
    raw: normalized,
  };
}

export function filterNoticeEntries(
  entries: readonly NoticeEntry[],
  query: string,
): readonly NoticeEntry[] {
  const normalized = query.trim().normalize("NFC").toLowerCase();
  if (!normalized) return entries;
  const terms = normalized.split(/\s+/).filter(Boolean);
  return entries.filter((entry) => {
    const haystack =
      `${entry.group} ${entry.name}@${entry.version} ${entry.name} ${entry.version} ${entry.license} ${entry.source ?? ""}`
        .normalize("NFC")
        .toLowerCase();
    return terms.every((term) => haystack.includes(term));
  });
}

export function filterNoticeRawLines(raw: string, query: string): string {
  const normalized = query.trim().normalize("NFC").toLowerCase();
  if (!normalized) return raw;
  const terms = normalized.split(/\s+/).filter(Boolean);
  const matching = normalizeNewlines(raw)
    .split("\n")
    .filter((line) => {
      const lower = line.normalize("NFC").toLowerCase();
      return terms.every((term) => lower.includes(term));
    });
  return matching.join("\n");
}

export type WebNoticeFetchOutcome =
  | { readonly kind: "ok"; readonly text: string; readonly versionHeader?: string | null }
  | { readonly kind: "missing"; readonly reason: string }
  | { readonly kind: "error"; readonly reason: string };

export type WebNoticeResolutionState = "ok" | "missing" | "unsupported" | "mismatch" | "error";

export type WebNoticeSourceKind = "deployed" | "offline-bundled" | "bundled" | "none";

export interface WebNoticeResolution {
  readonly state: WebNoticeResolutionState;
  readonly sourceKind: WebNoticeSourceKind;
  readonly parsed: ParsedThirdPartyNotices | null;
  readonly pathLabel: string;
  readonly badgeLabel: string;
  readonly summary: string;
  readonly serverMatchVerified: boolean;
}

export function resolveWebNoticeStatus(input: {
  readonly isKo: boolean;
  readonly supported: boolean;
  readonly online: boolean;
  readonly fetched: WebNoticeFetchOutcome | null;
  readonly bundledText: string | null;
  readonly webBundleVersion: string;
  readonly serverVersion: string | null;
}): WebNoticeResolution {
  const { isKo, supported, online, fetched, bundledText, webBundleVersion, serverVersion } = input;
  const serverDiffers = serverVersion !== null && serverVersion !== webBundleVersion;

  if (!supported) {
    return {
      state: "unsupported",
      sourceKind: "none",
      parsed: null,
      pathLabel: NOTICE_PUBLIC_PATH,
      badgeLabel: isKo ? "미지원 환경" : "Unsupported",
      summary: isKo
        ? "현재 실행 환경에서는 수록 고지 파일 열기를 지원하지 않아요. 파일 누락과 구분해 표시해요."
        : "Opening bundled notices is not supported in this runtime environment.",
      serverMatchVerified: false,
    };
  }

  if (fetched?.kind === "missing") {
    return {
      state: "missing",
      sourceKind: "none",
      parsed: null,
      pathLabel: `${NOTICE_PUBLIC_PATH} (${fetched.reason})`,
      badgeLabel: isKo ? "파일 없음" : "Missing file",
      summary: isKo
        ? `배포 경로(${NOTICE_PUBLIC_PATH})에서 고지 파일을 찾지 못했어요. 이전 버전이나 외부 문서로 대신하지 않아요.`
        : `Notice file was not found at ${NOTICE_PUBLIC_PATH}. Previous versions or external docs are not substituted.`,
      serverMatchVerified: false,
    };
  }

  if (online && fetched?.kind === "error") {
    return {
      state: "error",
      sourceKind: "none",
      parsed: null,
      pathLabel: `${NOTICE_PUBLIC_PATH} (${fetched.reason})`,
      badgeLabel: isKo ? "확인 실패" : "Check failed",
      summary: isKo
        ? `배포 경로(${NOTICE_PUBLIC_PATH}) 고지 파일을 읽지 못했어요(${fetched.reason}). 온라인 오류 상태에서 번들 고지로 대신하지 않아요.`
        : `Failed to fetch notices from ${NOTICE_PUBLIC_PATH} (${fetched.reason}). Bundled text is not substituted while online.`,
      serverMatchVerified: false,
    };
  }

  if (fetched?.kind === "ok") {
    const parsedFetched = parseThirdPartyNotices(fetched.text);
    if (!parsedFetched.valid) {
      return {
        state: "missing",
        sourceKind: "none",
        parsed: null,
        pathLabel: `${NOTICE_PUBLIC_PATH} (${isKo ? "고지 형식 아님" : "invalid format"})`,
        badgeLabel: isKo ? "파일 없음" : "Missing file",
        summary: isKo
          ? `배포 경로(${NOTICE_PUBLIC_PATH}) 응답이 오픈소스 고지 파일 형식이 아니에요.`
          : `Response from ${NOTICE_PUBLIC_PATH} is not a valid third-party notices file.`,
        serverMatchVerified: false,
      };
    }

    const declaredVersion = cleanVersion(fetched.versionHeader);
    const versionHeaderMismatch = declaredVersion !== null && declaredVersion !== webBundleVersion;
    const bundledDiffers =
      bundledText !== null &&
      normalizeNewlines(fetched.text).trim() !== normalizeNewlines(bundledText).trim();

    if (versionHeaderMismatch || bundledDiffers) {
      return {
        state: "mismatch",
        sourceKind: "deployed",
        parsed: parsedFetched,
        pathLabel: `${NOTICE_PUBLIC_PATH} (${declaredVersion ?? (isKo ? "빌드 불일치" : "build mismatch")})`,
        badgeLabel: isKo ? "버전 불일치" : "Version mismatch",
        summary: isKo
          ? `배포 경로(${NOTICE_PUBLIC_PATH}) 고지 내용이 현재 웹 번들(${formatVersionPrefix(webBundleVersion)}) 빌드 고지와 달라요. 재배포 전 산출물을 대조해야 해요.`
          : `Notices served at ${NOTICE_PUBLIC_PATH} do not match the current web bundle (${formatVersionPrefix(webBundleVersion)}).`,
        serverMatchVerified: false,
      };
    }

    return {
      state: "ok",
      sourceKind: "deployed",
      parsed: parsedFetched,
      pathLabel: `${NOTICE_PUBLIC_PATH} · ${NOTICE_REPO_PATH}`,
      badgeLabel: isKo
        ? `웹 빌드 ${formatVersionPrefix(webBundleVersion)}`
        : `Web build ${formatVersionPrefix(webBundleVersion)}`,
      summary:
        serverDiffers && serverVersion
          ? isKo
            ? `웹 배포본(${NOTICE_PUBLIC_PATH}, ${formatVersionPrefix(webBundleVersion)}) 고지를 확인했어요. 연결 서버(${formatVersionPrefix(serverVersion)})의 별도 수록 고지는 서버가 제공하지 않아 미확인이에요.`
            : `Verified web distribution notices (${NOTICE_PUBLIC_PATH}, ${formatVersionPrefix(webBundleVersion)}). Connected server (${formatVersionPrefix(serverVersion)}) notices are unverified.`
          : isKo
            ? `현재 웹 배포본(${NOTICE_PUBLIC_PATH})의 오픈소스 고지를 읽기 전용으로 열 수 있어요.`
            : `Read-only open-source notices for the current web build (${NOTICE_PUBLIC_PATH}).`,
      serverMatchVerified: !serverDiffers && serverVersion !== null,
    };
  }

  if (bundledText !== null) {
    const parsedBundled = parseThirdPartyNotices(bundledText);
    if (parsedBundled.valid) {
      return {
        state: "ok",
        sourceKind: online ? "bundled" : "offline-bundled",
        parsed: parsedBundled,
        pathLabel: online
          ? `${NOTICE_REPO_PATH} (${isKo ? "현재 웹 빌드 수록본" : "bundled in web build"})`
          : `${NOTICE_REPO_PATH} (${isKo ? "오프라인 웹 빌드 수록본" : "offline web build bundle"})`,
        badgeLabel: online
          ? isKo
            ? `웹 빌드 ${formatVersionPrefix(webBundleVersion)}`
            : `Web build ${formatVersionPrefix(webBundleVersion)}`
          : isKo
            ? "오프라인 수록본"
            : "Offline bundle",
        summary: !online
          ? isKo
            ? `오프라인 상태에서도 현재 웹 번들(${formatVersionPrefix(webBundleVersion)})에 수록된 고지를 검색할 수 있어요. 서버 버전과의 일치는 온라인 연결 후 확인하세요.`
            : `Offline copy bundled with web build ${formatVersionPrefix(webBundleVersion)}. Reconnect to compare with the server.`
          : serverDiffers && serverVersion
            ? isKo
              ? `현재 웹 빌드(${formatVersionPrefix(webBundleVersion)})에 포함된 ${NOTICE_REPO_PATH} 기준이에요. 연결 서버(${formatVersionPrefix(serverVersion)}) 고지 일치 여부는 미확인이에요.`
              : `Bundled from ${NOTICE_REPO_PATH} for web build ${formatVersionPrefix(webBundleVersion)}. Server (${formatVersionPrefix(serverVersion)}) match is unverified.`
            : isKo
              ? `현재 웹 빌드(${formatVersionPrefix(webBundleVersion)})에 포함된 ${NOTICE_REPO_PATH} 고지를 읽기 전용으로 열 수 있어요.`
              : `Bundled from ${NOTICE_REPO_PATH} for web build ${formatVersionPrefix(webBundleVersion)}.`,
        serverMatchVerified: false,
      };
    }
  }

  return {
    state: "missing",
    sourceKind: "none",
    parsed: null,
    pathLabel: NOTICE_PUBLIC_PATH,
    badgeLabel: isKo ? "파일 없음" : "Missing file",
    summary: isKo
      ? `이 웹 배포본에서 고지 파일(${NOTICE_PUBLIC_PATH})을 읽지 못했어요.`
      : `Could not read ${NOTICE_PUBLIC_PATH} for this web build.`,
    serverMatchVerified: false,
  };
}

export interface AboutConnectionRequestInput {
  readonly id: string;
  readonly device: string;
  readonly scope: MobileScope | string;
  readonly expiresAt: string;
}

export interface AboutConnectionRequestView {
  readonly id: string;
  readonly device: string;
  readonly scope: string;
  readonly scopeLabel: string;
  readonly expiresAt: string;
  readonly isExpired: boolean;
  readonly isCodeOnly?: boolean;
}

function formatPairingScopeLabel(scope: string, isKo: boolean): string {
  switch (scope) {
    case "mobile:standard":
      return isKo ? "읽기 + 승인 (mobile:standard)" : "Standard (mobile:standard)";
    case "mobile:readonly":
      return isKo ? "읽기 전용 (mobile:readonly)" : "Read-only (mobile:readonly)";
    case "qa:node":
      return isKo ? "기기 시험용 컴퓨터 (qa:node)" : "QA node (qa:node)";
    case "desktop:attach":
      return isKo ? "데스크톱 연결 (desktop:attach)" : "Desktop attach (desktop:attach)";
    default:
      return scope;
  }
}

export interface AboutActivePairingSummary {
  readonly pairId: string;
  readonly scope: MobileScope;
  readonly expiresAt: string;
}

export function resolveServerActivePairings(input: {
  readonly activePairing?: AboutActivePairingSummary | null;
  readonly activePairings?: readonly AboutActivePairingSummary[];
}): readonly AboutActivePairingSummary[] {
  const source =
    input.activePairings !== undefined
      ? input.activePairings
      : input.activePairing
        ? [input.activePairing]
        : [];
  const result: AboutActivePairingSummary[] = [];
  const seen = new Set<string>();
  for (const active of source) {
    const pairId = active.pairId.trim();
    if (!pairId || seen.has(pairId)) continue;
    seen.add(pairId);
    result.push({ ...active, pairId });
  }
  return result;
}

export function buildVisibleConnectionRequests(input: {
  readonly activePairing?: AboutActivePairingSummary | null;
  readonly activePairings?: readonly AboutActivePairingSummary[];
  readonly extraRequests?: readonly AboutConnectionRequestInput[];
  readonly dismissedIds: ReadonlySet<string>;
  readonly nowMs: number;
  readonly isKo: boolean;
}): readonly AboutConnectionRequestView[] {
  const combined: AboutConnectionRequestInput[] = [];
  const seen = new Set<string>();
  const codeOnlyIds = new Set<string>();

  for (const active of resolveServerActivePairings(input)) {
    seen.add(active.pairId);
    codeOnlyIds.add(active.pairId);
    combined.push({
      id: active.pairId,
      device: input.isKo
        ? `발급된 페어링 코드 · 기기 미확인 (${active.pairId})`
        : `Issued pairing code · device unknown (${active.pairId})`,
      scope: active.scope,
      expiresAt: active.expiresAt,
    });
  }

  for (const req of input.extraRequests ?? []) {
    if (seen.has(req.id)) continue;
    seen.add(req.id);
    combined.push(req);
  }

  return combined
    .filter((req) => !input.dismissedIds.has(req.id))
    .map((req) => {
      const parsedExpiry = Date.parse(req.expiresAt);
      const isExpired = Number.isFinite(parsedExpiry) && input.nowMs >= parsedExpiry;
      return {
        id: req.id,
        device: req.device,
        scope: req.scope,
        scopeLabel: formatPairingScopeLabel(req.scope, input.isKo),
        expiresAt: req.expiresAt,
        isExpired,
        isCodeOnly: codeOnlyIds.has(req.id),
      };
    });
}

let inMemoryReturnFocusId: string | null = null;

export function rememberAboutReturnFocus(elementId: string): void {
  inMemoryReturnFocusId = elementId;
  if (typeof window === "undefined") return;
  try {
    window.sessionStorage.setItem(ABOUT_RETURN_FOCUS_STORAGE_KEY, elementId);
  } catch {
    return;
  }
}

export function consumeAboutReturnFocus(): string | null {
  let target = inMemoryReturnFocusId;
  inMemoryReturnFocusId = null;
  if (typeof window !== "undefined") {
    try {
      const stored = window.sessionStorage.getItem(ABOUT_RETURN_FOCUS_STORAGE_KEY);
      if (stored) {
        if (!target) target = stored;
        window.sessionStorage.removeItem(ABOUT_RETURN_FOCUS_STORAGE_KEY);
      }
    } catch {
      return target;
    }
  }
  return target;
}
