import type {
  StudioDeliverableWire,
  StudioRecipeWire,
  StudioSessionWire,
  StudioSignOffWire,
  StudioWire,
} from "@/lib/api/studios-wire";
import type { StudioBotRecipeCard, StudioCardItem } from "./studio-hub";
import type {
  StudioCategory,
  StudioDeliverableItem,
  StudioEffortLevel,
  StudioPaletteKey,
  StudioSessionItem,
  StudioSessionStatus,
  StudioSignOffEntry,
  VerificationStatus,
} from "./studio-session-view";
import type { StudioVaultEntry } from "./studio-vault-tab";

const SERVER_CATEGORY_TO_UI: Record<string, StudioCategory> = {
  shorts: "shorts",
  longform: "longform",
  blog_cardnews: "blog_cardnews",
  sns_marketing: "sns_marketing",
  research_ops: "research_ops",
  development: "development",
  youtube: "shorts",
  social: "sns_marketing",
  blog: "blog_cardnews",
  newsletter: "blog_cardnews",
  podcast: "longform",
  commerce: "sns_marketing",
  education: "research_ops",
  custom: "custom",
};

const CATEGORY_TO_PALETTE: Record<StudioCategory, StudioPaletteKey> = {
  shorts: "sunset",
  longform: "ocean",
  blog_cardnews: "forest",
  sns_marketing: "berry",
  research_ops: "slate",
  development: "violet",
  custom: "stone",
};

function mapServerCategoryToUi(raw: string): StudioCategory {
  return SERVER_CATEGORY_TO_UI[raw] ?? "custom";
}

function mapSessionStatus(raw: string): StudioSessionStatus {
  if (
    raw === "idle" ||
    raw === "not_executed" ||
    raw === "running" ||
    raw === "needs_review" ||
    raw === "stopped" ||
    raw === "failed"
  ) {
    return raw;
  }
  return "idle";
}

function mapEffort(raw: string): StudioEffortLevel {
  if (raw === "low" || raw === "medium" || raw === "high") {
    return raw;
  }
  return "medium";
}

function isSignedOffWire(signOff: StudioSignOffWire | undefined): boolean {
  if (!signOff) return false;
  if ("signedOff" in signOff && typeof signOff.signedOff === "boolean") {
    return signOff.signedOff;
  }
  return (
    "decision" in signOff &&
    signOff.decision === "approved" &&
    "confirmedHuman" in signOff &&
    signOff.confirmedHuman === true
  );
}

function mapVerificationStatus(raw: string, verified: boolean): VerificationStatus {
  if (verified || raw === "verified" || raw === "approved" || raw === "signed_off") {
    return "verified";
  }
  if (raw === "recheck_requested") {
    return "recheck_requested";
  }
  return "unverified";
}

function adaptSignOffEntry(entry: StudioSignOffWire, fallbackSha256: string): StudioSignOffEntry {
  if ("signedOff" in entry && typeof entry.signedOff === "boolean") {
    const signedAt = typeof entry.signedOffAt === "string" ? entry.signedOffAt : "";
    const reviewer = typeof entry.reviewer === "string" ? entry.reviewer : "";
    const note = typeof entry.note === "string" && entry.note.length > 0 ? entry.note : undefined;
    return {
      decision: entry.signedOff ? "approved" : "recheck_requested",
      reviewer,
      ...(note ? { note } : {}),
      artifactSha256: fallbackSha256,
      signedAt,
      confirmedHuman: true,
    };
  }
  const decision =
    "decision" in entry && entry.decision === "recheck_requested"
      ? "recheck_requested"
      : "approved";
  const reviewer = typeof entry.reviewer === "string" ? entry.reviewer : "";
  const note = typeof entry.note === "string" && entry.note.length > 0 ? entry.note : undefined;
  const artifactSha256 =
    "artifactSha256" in entry && typeof entry.artifactSha256 === "string"
      ? entry.artifactSha256
      : fallbackSha256;
  const signedAt = "signedAt" in entry && typeof entry.signedAt === "string" ? entry.signedAt : "";
  return {
    decision,
    reviewer,
    ...(note ? { note } : {}),
    artifactSha256,
    signedAt,
    confirmedHuman: true,
  };
}

function adaptStudioSession(session: StudioSessionWire): StudioSessionItem {
  return {
    id: session.id,
    studioId: session.studioId,
    title: session.title,
    status: mapSessionStatus(session.status),
    model: session.model,
    provider: session.provider,
    effort: mapEffort(session.effort),
    contextUsedPct: session.contextUsedPct,
    activeCount: session.activeCount,
    updatedAt: session.updatedAt,
  };
}

function adaptStudioDeliverable(
  deliverable: StudioDeliverableWire,
  fallbackStudioId: string,
): StudioDeliverableItem {
  const isVerified =
    deliverable.verified === true ||
    deliverable.verificationStatus === "verified" ||
    deliverable.verificationStatus === "approved" ||
    deliverable.verificationStatus === "signed_off" ||
    isSignedOffWire(deliverable.signOff);

  const historySource =
    deliverable.signOffHistory.length > 0
      ? deliverable.signOffHistory
      : deliverable.signOff
        ? [deliverable.signOff]
        : [];
  const signOffHistory = historySource.map((entry) => adaptSignOffEntry(entry, deliverable.sha256));

  const resolvedId = deliverable.artifactId ?? deliverable.id ?? "";
  const resolvedFilename = deliverable.filename || deliverable.title || resolvedId;

  return {
    id: resolvedId,
    studioId: deliverable.studioId || fallbackStudioId,
    ...(deliverable.sessionId ? { sessionId: deliverable.sessionId } : {}),
    filename: resolvedFilename,
    kind: deliverable.kind,
    mimeType: deliverable.mimeType,
    sizeBytes: deliverable.sizeBytes,
    sha256: deliverable.sha256,
    verificationStatus: mapVerificationStatus(deliverable.verificationStatus, isVerified),
    verified: isVerified,
    unverifiedReason: deliverable.unverifiedReason ?? null,
    signOffHistory,
    createdAt: deliverable.createdAt,
    updatedAt: deliverable.updatedAt,
  };
}

export function adaptStudiosData(studios: readonly StudioWire[]): {
  cards: StudioCardItem[];
  sessionsByStudio: Record<string, StudioSessionItem[]>;
  deliverables: StudioVaultEntry[];
} {
  const cards: StudioCardItem[] = [];
  const sessionsByStudio: Record<string, StudioSessionItem[]> = {};
  const deliverables: StudioVaultEntry[] = [];

  for (const studio of studios) {
    const uiCategory = mapServerCategoryToUi(studio.category);
    const sessions = studio.sessions.map(adaptStudioSession);
    sessionsByStudio[studio.id] = sessions;
    const activeCount = sessions.reduce(
      (sum, item) => sum + (item.status === "running" ? Math.max(1, item.activeCount) : 0),
      0,
    );
    const preservedTags = studio.tags.includes(studio.category)
      ? studio.tags
      : [studio.category, ...studio.tags];

    cards.push({
      id: studio.id,
      name: studio.name,
      category: uiCategory,
      description: studio.description,
      isTemplate: false,
      thumbnailDataUrl: null,
      thumbnailPalette: CATEGORY_TO_PALETTE[uiCategory],
      channelCount: studio.channelCount,
      activeCount,
      tags: preservedTags,
      lastActiveAt: studio.updatedAt ?? studio.createdAt ?? new Date().toISOString(),
    });

    for (const rawDeliverable of studio.deliverables) {
      deliverables.push({
        deliverable: adaptStudioDeliverable(rawDeliverable, studio.id),
        studioName: studio.name,
        studioCategory: uiCategory,
      });
    }
  }

  return { cards, sessionsByStudio, deliverables };
}

export function adaptStudioRecipes(
  recipes: readonly StudioRecipeWire[],
  storedRecipeIds?: ReadonlySet<string>,
): StudioBotRecipeCard[] {
  const byId = new Map<string, StudioBotRecipeCard>();
  for (const recipe of recipes) {
    const id = (recipe.recipeId ?? recipe.id ?? "").trim();
    if (!id) continue;
    const artifactFilenames = Array.isArray(recipe.artifactTemplates)
      ? recipe.artifactTemplates
          .map((item) => {
            if (typeof item === "string") return item;
            if (item && typeof item === "object" && "filename" in item) {
              const filename = (item as { filename?: unknown }).filename;
              return typeof filename === "string" ? filename : "";
            }
            return "";
          })
          .filter((name) => name.length > 0)
      : [];
    const explicitBuiltIn = recipe.builtIn ?? recipe.isBuiltIn;
    const isBuiltIn =
      typeof explicitBuiltIn === "boolean"
        ? explicitBuiltIn
        : storedRecipeIds !== undefined
          ? !storedRecipeIds.has(id)
          : false;
    byId.set(id, {
      id,
      name: recipe.name || id,
      category: mapServerCategoryToUi(recipe.category),
      description: recipe.description,
      targetPlatforms: recipe.targetPlatforms,
      locales: recipe.locales,
      pipelineStages: recipe.pipelineStages,
      artifactFilenames,
      qaChecks: recipe.qaChecks ?? [],
      isBuiltIn,
    });
  }
  return Array.from(byId.values());
}
