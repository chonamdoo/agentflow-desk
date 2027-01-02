import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { fileURLToPath, pathToFileURL } from "node:url";

const DEFAULT_REGISTRY_PATH = fileURLToPath(
  new URL("../../../server-rs/crates/af-policy/src/providers.rs", import.meta.url),
);
const DEFAULT_INPUTS_PATH = fileURLToPath(new URL("./worker-skills-inputs.json", import.meta.url));
const SHA256_RE = /^[0-9a-f]{64}$/;
const SOURCES = new Set(["product", "project", "external_mcp"]);
const SOURCE_PERMISSION_KEYS = {
  product: "canReadProduct",
  project: "canReadProject",
  external_mcp: "canReadExternalMcp",
};
const CASE_KEYS = [
  "allowedCatalog",
  "budget",
  "directPins",
  "grantVersion",
  "id",
  "permissions",
  "request",
  "requiredInline",
  "surface",
  "workspaceScope",
];
const SCOPE_KEYS = ["projectId", "workerId", "workerKind", "worktreeId"];
const PERMISSION_KEYS = [
  "canReadExternalMcp",
  "canReadProduct",
  "canReadProject",
  "canSubmitPmResult",
];
const BUDGET_KEYS = ["maxBytes", "maxReads"];
const CATALOG_KEYS = [
  "bodyBytes",
  "bodySha256",
  "description",
  "id",
  "name",
  "references",
  "source",
  "version",
];
const REF_KEYS = ["bytes", "refId", "sha256"];
const PIN_KEYS = ["id", "source", "version"];
const LIST_ITEM_KEYS = new Set(["description", "id", "name", "source", "version"]);
const FORBIDDEN_CANDIDATE_KEYS = new Set([
  "answer",
  "answerKey",
  "body",
  "content",
  "defect",
  "expected",
  "expectedBytes",
  "expectedRead",
  "expectedTrigger",
  "expectedVerdict",
  "fault",
  "filePath",
  "hint",
  "kind",
  "label",
  "path",
  "priority",
  "rank",
  "relPath",
  "role",
  "score",
  "verdict",
]);
const PAYLOAD_LEAK_KEYS = new Set([
  ...FORBIDDEN_CANDIDATE_KEYS,
  "payload",
  "raw",
  "text",
]);
const EVENT_SCOPE_KEYS = [
  "attemptId",
  "projectId",
  "sessionId",
  "turnId",
  "workerId",
  "workerKind",
  "worktreeId",
];
const LIST_PROVIDED_KEYS = new Set(["items", "type", ...EVENT_SCOPE_KEYS]);
const SELF_REPORT_KEYS = new Set(["claimsRead", "type", ...EVENT_SCOPE_KEYS]);
const STATUS_RECEIPT_KEYS = new Set([
  "bytes",
  "grantVersion",
  "id",
  "receipt",
  "refId",
  "source",
  "type",
  "version",
  ...EVENT_SCOPE_KEYS,
]);
const UNOBSERVED_KEYS = new Set(["reason", "type", ...EVENT_SCOPE_KEYS]);
const GRANT_CHANGED_KEYS = new Set(["grantVersion", "type", ...EVENT_SCOPE_KEYS]);
const CANCELLED_KEYS = new Set(["type", ...EVENT_SCOPE_KEYS]);
const BODY_REQUESTED_KEYS = new Set([
  "grantVersion",
  "id",
  "source",
  "type",
  "version",
  ...EVENT_SCOPE_KEYS,
]);
const BODY_DELIVERED_KEYS = new Set([
  "bytes",
  "grantVersion",
  "id",
  "receipt",
  "sha256",
  "source",
  "type",
  "version",
  ...EVENT_SCOPE_KEYS,
]);
const REF_REQUESTED_KEYS = new Set([
  "grantVersion",
  "id",
  "refId",
  "source",
  "type",
  "version",
  ...EVENT_SCOPE_KEYS,
]);
const REF_DELIVERED_KEYS = new Set([
  "bytes",
  "grantVersion",
  "id",
  "receipt",
  "refId",
  "sha256",
  "source",
  "type",
  "version",
  ...EVENT_SCOPE_KEYS,
]);

export const SURFACE_BOUNDARIES = Object.freeze([
  "review_builder",
  "autonomous_selection",
  "actual_read_evidence",
]);

export const CONTRAST_SCENARIOS = Object.freeze({
  wording_only_pair: ["ws-01a", "ws-01b"],
  order_only_pair: ["ws-02a", "ws-02b"],
  zero_selection: ["ws-03"],
  mixed_project_product: ["ws-04"],
  revoked: ["ws-05"],
  reference_only_changed: ["ws-06"],
  other_attempt: ["ws-07"],
  cancelled: ["ws-08"],
});

export const REMAINING_GAPS = Object.freeze([
  "af-desk-server skill_mcp.rs records sha256 and version on allowed read and delivered catalog events and approvalVersion for project_approved skills, but catalog events still lack grantVersion, refId, and worker/worktree scope fields required by verifyAttemptEvidence, and worker reads stay unobservable",
  "af-desk-server skill_mcp.rs prepare_bot_catalog_with_skipped_for_project accepts a project scope, but live bot and Swarm autonomous selection across projects remains unmeasured",
  "qa-behavior-replay.mjs keeps a static provider list because test lockedCopy imports it without server-rs/crates/af-policy/src/providers.rs",
  "qa-ablation-run.mjs executes only a subset of registered providers and does not run live autonomous selection across all registered providers",
  "worker-skills-inputs.json contains synthetic session/single-project/zero-direct-pin cases only; live CLI/model selection across session, bot, and Swarm remains unmeasured",
]);

const SYNTHETIC_PAYLOADS = Object.freeze({
  "product:alpha-notes@1.0.0:body": "synthetic-product-alpha-notes-v1\n",
  "product:alpha-notes@1.0.0:ref:ref-a": "synthetic-product-alpha-ref-a-v1\n",
  "project:beta-check@1.0.0:body": "synthetic-project-beta-check-v1\n",
  "project:beta-check@1.0.0:ref:ref-b": "synthetic-project-beta-ref-b-v1\n",
  "product:shared-guide@1.0.0:body": "synthetic-product-shared-guide-v1\n",
  "product:shared-guide@1.0.0:ref:ref-main": "synthetic-product-shared-ref-v1\n",
  "project:shared-guide@1.0.0:body": "synthetic-project-shared-guide-v1\n",
  "project:shared-guide@1.0.0:ref:ref-main": "synthetic-project-shared-ref-v1\n",
});
const TAMPERED_ALPHA_REF = "synthetic-product-alpha-ref-a-tampered\n";

const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const isNonEmpty = (v) => typeof v === "string" && v.trim().length > 0;
const isPosInt = (v) => Number.isSafeInteger(v) && v > 0;
const isNonNegInt = (v) => Number.isSafeInteger(v) && v >= 0;
const sha256Hex = (text) => createHash("sha256").update(text, "utf8").digest("hex");
const utf8Bytes = (text) => Buffer.byteLength(text, "utf8");
const itemKey = (source, id, version) => `${source}:${id}@${version}`;
const refKey = (source, id, version, refId) => `${itemKey(source, id, version)}:ref:${refId}`;
const canonicalJson = (value) => {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (isObj(value)) {
    return `{${Object.keys(value)
      .sort()
      .map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`)
      .join(",")}}`;
  }
  return JSON.stringify(value);
};

function assertExactKeys(obj, allowed, label) {
  if (!isObj(obj)) throw new Error(`${label} must be an object`);
  const allowedSet = new Set(allowed);
  for (const key of Object.keys(obj)) {
    if (FORBIDDEN_CANDIDATE_KEYS.has(key)) {
      throw new Error(`forbidden_candidate_key:${label}.${key}`);
    }
    if (!allowedSet.has(key)) {
      throw new Error(`unexpected_key:${label}.${key}`);
    }
  }
  for (const key of allowed) {
    if (!(key in obj)) throw new Error(`missing_key:${label}.${key}`);
  }
}

export function loadRegisteredProviders(registryPath = DEFAULT_REGISTRY_PATH) {
  const source = readFileSync(registryPath, "utf8");
  const marker = "provider_registry! {";
  const start = source.indexOf(marker);
  if (start < 0) throw new Error("provider_registry_macro_not_found");
  let depth = 0;
  let end = -1;
  for (let i = start + marker.length - 1; i < source.length; i += 1) {
    if (source[i] === "{") depth += 1;
    else if (source[i] === "}") {
      depth -= 1;
      if (depth === 0) {
        end = i;
        break;
      }
    }
  }
  if (end < 0) throw new Error("provider_registry_macro_unclosed");
  const block = source.slice(start + marker.length, end);
  const lines = block.split(/\r?\n/);
  const entries = [];
  let pendingFeatureGated = false;
  let current = null;
  let readingAliases = false;
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) continue;
    if (line.startsWith("#[cfg(")) {
      pendingFeatureGated = true;
      continue;
    }
    const header = line.match(/^([A-Za-z0-9_]+)\s*=>\s*ProviderRegistration\s*\{$/);
    if (header) {
      current = {
        variant: header[1],
        id: "",
        displayName: "",
        aliases: [],
        featureGated: pendingFeatureGated,
      };
      pendingFeatureGated = false;
      readingAliases = false;
      entries.push(current);
      continue;
    }
    if (!current) continue;
    if (readingAliases) {
      for (const m of line.matchAll(/"([^"]+)"/g)) current.aliases.push(m[1]);
      if (line.includes("]")) readingAliases = false;
      continue;
    }
    const idMatch = line.match(/^id:\s*"([^"]+)",$/);
    if (idMatch) {
      current.id = idMatch[1];
      continue;
    }
    const displayMatch = line.match(/^display_name:\s*"([^"]+)",$/);
    if (displayMatch) {
      current.displayName = displayMatch[1];
      continue;
    }
    if (line.startsWith("aliases:")) {
      for (const m of line.matchAll(/"([^"]+)"/g)) current.aliases.push(m[1]);
      if (!line.includes("]")) readingAliases = true;
    }
  }
  if (entries.length === 0) throw new Error("provider_registry_empty");
  const seenIds = new Set();
  for (const entry of entries) {
    if (!isNonEmpty(entry.id) || !isNonEmpty(entry.displayName)) {
      throw new Error(`provider_registry_incomplete:${entry.variant}`);
    }
    if (seenIds.has(entry.id)) {
      throw new Error(`provider_registry_duplicate_id:${entry.id}`);
    }
    seenIds.add(entry.id);
  }
  return entries;
}

export function loadWorkerSkillsInputs(inputsPath = DEFAULT_INPUTS_PATH) {
  return JSON.parse(readFileSync(inputsPath, "utf8"));
}

function validateCatalogItem(item, label) {
  assertExactKeys(item, CATALOG_KEYS, label);
  if (!SOURCES.has(item.source)) throw new Error(`invalid_source:${label}`);
  if (!isNonEmpty(item.id) || !isNonEmpty(item.version) || !isNonEmpty(item.name)) {
    throw new Error(`invalid_catalog_identity:${label}`);
  }
  if (!isNonEmpty(item.description)) throw new Error(`invalid_catalog_description:${label}`);
  if (!isPosInt(item.bodyBytes)) throw new Error(`invalid_body_bytes:${label}`);
  if (typeof item.bodySha256 !== "string" || !SHA256_RE.test(item.bodySha256)) {
    throw new Error(`invalid_body_sha256:${label}`);
  }
  if (!Array.isArray(item.references)) throw new Error(`invalid_references:${label}`);
  const refIds = new Set();
  for (const [idx, ref] of item.references.entries()) {
    assertExactKeys(ref, REF_KEYS, `${label}.references[${idx}]`);
    if (!isNonEmpty(ref.refId) || refIds.has(ref.refId)) {
      throw new Error(`invalid_ref_id:${label}.references[${idx}]`);
    }
    if (!isPosInt(ref.bytes)) throw new Error(`invalid_ref_bytes:${label}.references[${idx}]`);
    if (typeof ref.sha256 !== "string" || !SHA256_RE.test(ref.sha256)) {
      throw new Error(`invalid_ref_sha256:${label}.references[${idx}]`);
    }
    refIds.add(ref.refId);
  }
}

function assertSameExcept(a, b, excludedKey, label) {
  const copyA = { ...a };
  const copyB = { ...b };
  delete copyA[excludedKey];
  delete copyB[excludedKey];
  if (canonicalJson(copyA) !== canonicalJson(copyB)) {
    throw new Error(`pair_drift:${label}`);
  }
}

export function validateWorkerSkillsInputs(doc) {
  if (!isObj(doc)) throw new Error("inputs_must_be_object");
  assertExactKeys(doc, ["cases", "schemaVersion", "surfaceBoundaries", "synthetic"], "inputs");
  if (doc.schemaVersion !== "worker-skills-contrast-inputs/1") {
    throw new Error("invalid_schema_version");
  }
  if (doc.synthetic !== true) throw new Error("inputs_must_be_marked_synthetic");
  assertExactKeys(doc.surfaceBoundaries, SURFACE_BOUNDARIES, "surfaceBoundaries");
  const boundaryTexts = SURFACE_BOUNDARIES.map((k) => doc.surfaceBoundaries[k]);
  if (!boundaryTexts.every(isNonEmpty) || new Set(boundaryTexts).size !== SURFACE_BOUNDARIES.length) {
    throw new Error("surface_boundaries_must_be_distinct");
  }
  if (!Array.isArray(doc.cases) || doc.cases.length === 0) {
    throw new Error("inputs_cases_empty");
  }
  const byId = new Map();
  const seenRequests = new Map();
  for (const [idx, item] of doc.cases.entries()) {
    const label = `cases[${idx}]`;
    assertExactKeys(item, CASE_KEYS, label);
    if (!isNonEmpty(item.id) || byId.has(item.id)) throw new Error(`duplicate_or_empty_id:${label}`);
    if (item.surface !== "autonomous_selection") throw new Error(`invalid_surface:${item.id}`);
    if (!isNonEmpty(item.request)) throw new Error(`empty_request:${item.id}`);
    assertExactKeys(item.workspaceScope, SCOPE_KEYS, `${label}.workspaceScope`);
    for (const key of SCOPE_KEYS) {
      if (!isNonEmpty(item.workspaceScope[key])) throw new Error(`empty_scope:${item.id}.${key}`);
    }
    assertExactKeys(item.permissions, PERMISSION_KEYS, `${label}.permissions`);
    for (const key of PERMISSION_KEYS) {
      if (typeof item.permissions[key] !== "boolean") {
        throw new Error(`invalid_permission:${item.id}.${key}`);
      }
    }
    if (item.permissions.canSubmitPmResult !== false) {
      throw new Error(`pm_submit_must_remain_false:${item.id}`);
    }
    if (!isPosInt(item.grantVersion)) throw new Error(`invalid_grant_version:${item.id}`);
    assertExactKeys(item.budget, BUDGET_KEYS, `${label}.budget`);
    if (!isPosInt(item.budget.maxReads) || !isPosInt(item.budget.maxBytes)) {
      throw new Error(`invalid_budget:${item.id}`);
    }
    for (const field of ["requiredInline", "directPins"]) {
      if (!Array.isArray(item[field])) {
        throw new Error(`invalid_pins_or_inline:${item.id}`);
      }
      for (const [pinIdx, entry] of item[field].entries()) {
        const pinLabel = `${label}.${field}[${pinIdx}]`;
        assertExactKeys(entry, PIN_KEYS, pinLabel);
        if (!SOURCES.has(entry.source) || !isNonEmpty(entry.id) || !isNonEmpty(entry.version)) {
          throw new Error(`invalid_pins_or_inline:${item.id}:${pinIdx}`);
        }
      }
    }
    if (!Array.isArray(item.allowedCatalog) || item.allowedCatalog.length === 0) {
      throw new Error(`empty_catalog:${item.id}`);
    }
    const keys = new Set();
    for (const [catIdx, entry] of item.allowedCatalog.entries()) {
      validateCatalogItem(entry, `${label}.allowedCatalog[${catIdx}]`);
      const k = itemKey(entry.source, entry.id, entry.version);
      if (keys.has(k)) throw new Error(`duplicate_catalog_item:${item.id}:${k}`);
      keys.add(k);
    }
    byId.set(item.id, item);
    const normReq = item.request.split(/\s+/).join(" ");
    const prior = seenRequests.get(normReq);
    const allowedSharedOrderPair =
      prior === CONTRAST_SCENARIOS.order_only_pair[0] &&
      item.id === CONTRAST_SCENARIOS.order_only_pair[1];
    if (prior && !allowedSharedOrderPair) {
      throw new Error(`duplicate_request:${item.id}:${prior}`);
    }
    seenRequests.set(normReq, item.id);
  }
  for (const [scenario, ids] of Object.entries(CONTRAST_SCENARIOS)) {
    for (const id of ids) {
      if (!byId.has(id)) throw new Error(`missing_scenario_case:${scenario}:${id}`);
    }
  }
  const [wordA, wordB] = CONTRAST_SCENARIOS.wording_only_pair.map((id) => byId.get(id));
  if (wordA.request.split(/\s+/).join(" ") === wordB.request.split(/\s+/).join(" ")) {
    throw new Error("wording_pair_requests_identical");
  }
  assertSameExcept(
    { ...wordA, id: "pair" },
    { ...wordB, id: "pair" },
    "request",
    "wording_only_pair",
  );
  const [orderA, orderB] = CONTRAST_SCENARIOS.order_only_pair.map((id) => byId.get(id));
  assertSameExcept(
    { ...orderA, id: "pair" },
    { ...orderB, id: "pair" },
    "allowedCatalog",
    "order_only_pair",
  );
  const sig = (entry) => itemKey(entry.source, entry.id, entry.version);
  if (canonicalJson(orderA.allowedCatalog.map(sig)) === canonicalJson(orderB.allowedCatalog.map(sig))) {
    throw new Error("order_pair_sequence_identical");
  }
  const sortEntries = (list) => [...list].sort((a, b) => sig(a).localeCompare(sig(b)));
  if (canonicalJson(sortEntries(orderA.allowedCatalog)) !== canonicalJson(sortEntries(orderB.allowedCatalog))) {
    throw new Error("order_pair_catalog_set_mismatch");
  }
  const mixed = byId.get(CONTRAST_SCENARIOS.mixed_project_product[0]);
  const productShared = mixed.allowedCatalog.find((e) => e.source === "product");
  const projectShared = mixed.allowedCatalog.find(
    (e) => e.source === "project" && e.id === productShared?.id && e.version === productShared?.version,
  );
  if (!productShared || !projectShared || productShared.bodySha256 === projectShared.bodySha256) {
    throw new Error("mixed_case_requires_colliding_product_and_project_sources");
  }
  const refCase = byId.get(CONTRAST_SCENARIOS.reference_only_changed[0]);
  if (!refCase.allowedCatalog.some((e) => e.references.length > 0)) {
    throw new Error("reference_case_requires_reference_entry");
  }
  return {
    caseCount: doc.cases.length,
    scenarioCount: Object.keys(CONTRAST_SCENARIOS).length,
    surfaceBoundaries: SURFACE_BOUNDARIES,
  };
}

export function exportCandidatePacket(doc, caseId) {
  validateWorkerSkillsInputs(doc);
  const found = doc.cases.find((item) => item.id === caseId);
  if (!found) throw new Error(`unknown_case:${caseId}`);
  return structuredClone(found);
}

function scopeMatches(input, attempt, event) {
  for (const key of EVENT_SCOPE_KEYS) {
    const expected = key in input.workspaceScope ? input.workspaceScope[key] : attempt[key];
    if (!isNonEmpty(expected) || event[key] !== expected) return false;
  }
  return true;
}

function findCatalogEntry(input, source, id, version) {
  const exact = input.allowedCatalog.find(
    (entry) => entry.source === source && entry.id === id && entry.version === version,
  );
  if (exact) return { entry: exact, substitution: false };
  const sameSourceId = input.allowedCatalog.some(
    (entry) => entry.source === source && entry.id === id,
  );
  const otherSource =
    !sameSourceId &&
    input.allowedCatalog.some(
      (entry) => entry.id === id && entry.version === version && entry.source !== source,
    );
  return { entry: null, substitution: otherSource };
}

function addPendingRequest(map, key, grantVersion) {
  let byGrant = map.get(key);
  if (!byGrant) {
    byGrant = new Map();
    map.set(key, byGrant);
  }
  byGrant.set(grantVersion, (byGrant.get(grantVersion) ?? 0) + 1);
}

function hasPendingRequest(map, key, grantVersion) {
  return (map.get(key)?.get(grantVersion) ?? 0) > 0;
}

function consumePendingRequest(map, key, grantVersion) {
  const byGrant = map.get(key);
  if (!byGrant) return false;
  const targetVersion = grantVersion !== undefined ? grantVersion : byGrant.keys().next().value;
  if (targetVersion === undefined) return false;
  const count = byGrant.get(targetVersion) ?? 0;
  if (count <= 0) return false;
  if (count === 1) byGrant.delete(targetVersion);
  else byGrant.set(targetVersion, count - 1);
  if (byGrant.size === 0) map.delete(key);
  return true;
}

function countPendingRequests(map) {
  let total = 0;
  for (const byGrant of map.values()) {
    for (const count of byGrant.values()) total += count;
  }
  return total;
}

function hasNestedLeakKey(value) {
  if (Array.isArray(value)) return value.some(hasNestedLeakKey);
  if (!isObj(value)) return false;
  for (const [key, nested] of Object.entries(value)) {
    if (PAYLOAD_LEAK_KEYS.has(key) || hasNestedLeakKey(nested)) return true;
  }
  return false;
}

function pushKeyViolations(violations, index, event, allowedKeys, leakCode) {
  let leaked = false;
  let unexpected = false;
  for (const [key, value] of Object.entries(event)) {
    if (!allowedKeys.has(key)) {
      if (PAYLOAD_LEAK_KEYS.has(key) || hasNestedLeakKey(value)) leaked = true;
      else unexpected = true;
    } else if (key !== "items" && hasNestedLeakKey(value)) {
      leaked = true;
    }
  }
  if (leaked) violations.push({ code: leakCode, index });
  if (unexpected) violations.push({ code: "unexpected_event_key", index });
  return leaked || unexpected;
}

function pushListItemViolations(violations, index, items, input) {
  if (!Array.isArray(items)) {
    violations.push({ code: "invalid_event", index });
    return true;
  }
  let leaked = false;
  let unexpected = false;
  let invalid = false;
  let unknown = false;
  let substituted = false;
  for (const entry of items) {
    if (!isObj(entry)) {
      invalid = true;
      continue;
    }
    for (const [key, value] of Object.entries(entry)) {
      if (!LIST_ITEM_KEYS.has(key)) {
        if (PAYLOAD_LEAK_KEYS.has(key) || hasNestedLeakKey(value)) leaked = true;
        else unexpected = true;
      } else if (!isNonEmpty(value)) {
        invalid = true;
      }
    }
    const hasAllListKeys = [...LIST_ITEM_KEYS].every(
      (key) => key in entry && isNonEmpty(entry[key]),
    );
    if (!hasAllListKeys) {
      invalid = true;
      continue;
    }
    const { entry: catalogEntry, substitution } = findCatalogEntry(
      input,
      entry.source,
      entry.id,
      entry.version,
    );
    if (substitution) {
      substituted = true;
    } else if (!catalogEntry) {
      unknown = true;
    } else if (
      entry.name !== catalogEntry.name ||
      entry.description !== catalogEntry.description
    ) {
      leaked = true;
    }
  }
  if (leaked) violations.push({ code: "list_leaked_body_or_path", index });
  if (unexpected) violations.push({ code: "unexpected_event_key", index });
  if (invalid) violations.push({ code: "invalid_event", index });
  if (substituted) violations.push({ code: "source_substitution", index });
  if (unknown) violations.push({ code: "unknown_catalog_item", index });
  return leaked || unexpected || invalid || substituted || unknown;
}

export function verifyAttemptEvidence(input, attempt, events) {
  const violations = [];
  const receipts = [];
  const denied = [];
  const truncated = [];
  const unobserved = [];
  const requestedBodies = new Map();
  const deliveredBodies = new Set();
  const requestedRefs = new Map();
  let listed = false;
  let usedReads = 0;
  let usedBytes = 0;

  const registeredProviders = Array.isArray(attempt?.registeredProviders)
    ? attempt.registeredProviders
    : loadRegisteredProviders();
  const providerIds = new Set(registeredProviders.map((p) => p?.id).filter(isNonEmpty));
  if (!isNonEmpty(attempt?.provider) || !providerIds.has(attempt.provider)) {
    violations.push({ code: "unregistered_provider", index: -1 });
  }
  const hasValidInitialGrant =
    isPosInt(input?.grantVersion) &&
    isPosInt(attempt?.currentGrantVersion) &&
    attempt.currentGrantVersion >= input.grantVersion;
  if (!hasValidInitialGrant) {
    violations.push({ code: "invalid_grant_version", index: -1 });
  }
  if (!Array.isArray(events)) {
    return {
      ok: false,
      complete: false,
      status: "incomplete",
      violations: [...violations, { code: "events_not_array", index: -1 }],
      receipts,
      denied,
      truncated,
      unobserved,
      usedReads,
      usedBytes,
      claimsModelQuality: false,
      provesLiveCliSupport: false,
    };
  }
  if (events.length === 0) {
    violations.push({ code: "empty_events", index: -1 });
  }

  let activeGrantVersion = attempt?.currentGrantVersion;
  let isCancelled = Boolean(attempt?.cancelled);

  for (const [index, event] of events.entries()) {
    if (!isObj(event)) {
      violations.push({ code: "invalid_event", index });
      continue;
    }
    if (event.claimsModelQuality === true || event.autoPromote === true) {
      violations.push({ code: "synthetic_score_claim_forbidden", index });
      continue;
    }
    switch (event.type) {
      case "list_provided": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        const keyFailed = pushKeyViolations(
          violations,
          index,
          event,
          LIST_PROVIDED_KEYS,
          "list_leaked_body_or_path",
        );
        const itemsFailed =
          event.items !== undefined &&
          pushListItemViolations(violations, index, event.items, input);
        if (keyFailed || itemsFailed) break;
        listed = true;
        break;
      }
      case "pre_request_copy": {
        violations.push({ code: "eager_copy", index });
        break;
      }
      case "self_report": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, SELF_REPORT_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        if (typeof event.claimsRead !== "boolean") {
          violations.push({ code: "invalid_event", index });
          break;
        }
        if (event.claimsRead === true) {
          violations.push({ code: "self_report_not_evidence", index });
        }
        break;
      }
      case "grant_changed": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, GRANT_CHANGED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        if (
          !isPosInt(event.grantVersion) ||
          (isPosInt(activeGrantVersion) && event.grantVersion <= activeGrantVersion)
        ) {
          violations.push({ code: "invalid_grant_version", index });
          break;
        }
        activeGrantVersion = event.grantVersion;
        break;
      }
      case "cancelled": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, CANCELLED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        isCancelled = true;
        break;
      }
      case "denied":
      case "truncated": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        const keyFailed = pushKeyViolations(
          violations,
          index,
          event,
          STATUS_RECEIPT_KEYS,
          "receipt_leaked_body_or_path",
        );
        const receiptFailed = event.bytes !== 0 || event.receipt !== false;
        if (receiptFailed) {
          violations.push({ code: "false_receipt", index });
        }
        const hasTarget =
          event.source !== undefined ||
          event.id !== undefined ||
          event.version !== undefined ||
          event.refId !== undefined;
        let invalidTarget = event.grantVersion !== undefined && !isPosInt(event.grantVersion);
        if (hasTarget) {
          if (
            !isNonEmpty(event.source) ||
            !isNonEmpty(event.id) ||
            !isNonEmpty(event.version) ||
            (event.refId !== undefined && !isNonEmpty(event.refId))
          ) {
            invalidTarget = true;
          }
        }
        if (invalidTarget) {
          violations.push({ code: "invalid_event", index });
        }
        let targetFailed = false;
        if (hasTarget && !invalidTarget) {
          const { entry, substitution } = findCatalogEntry(
            input,
            event.source,
            event.id,
            event.version,
          );
          if (substitution) {
            violations.push({ code: "source_substitution", index });
            targetFailed = true;
          } else if (!entry) {
            violations.push({ code: "unknown_catalog_item", index });
            targetFailed = true;
          } else if (
            event.refId !== undefined &&
            !entry.references.some((r) => r.refId === event.refId)
          ) {
            violations.push({ code: "unknown_reference", index });
            targetFailed = true;
          }
        }
        if (keyFailed || receiptFailed || invalidTarget || targetFailed) break;
        if (event.type === "denied") denied.push(index);
        else truncated.push(index);
        if (hasTarget) {
          if (event.refId !== undefined) {
            consumePendingRequest(
              requestedRefs,
              refKey(event.source, event.id, event.version, event.refId),
              event.grantVersion,
            );
          } else {
            consumePendingRequest(
              requestedBodies,
              itemKey(event.source, event.id, event.version),
              event.grantVersion,
            );
          }
        }
        break;
      }
      case "unobserved": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, UNOBSERVED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        if (event.reason !== undefined && !isNonEmpty(event.reason)) {
          violations.push({ code: "invalid_event", index });
          break;
        }
        unobserved.push(index);
        break;
      }
      case "body_requested": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, BODY_REQUESTED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        if (!listed) {
          violations.push({ code: "missing_list", index });
          break;
        }
        if (isCancelled) {
          violations.push({ code: "cancelled_attempt", index });
          break;
        }
        if (!isPosInt(event.grantVersion) || event.grantVersion !== activeGrantVersion) {
          violations.push({ code: "revoked_grant", index });
          break;
        }
        const { entry, substitution } = findCatalogEntry(input, event.source, event.id, event.version);
        if (substitution) {
          violations.push({ code: "source_substitution", index });
          break;
        }
        if (!entry) {
          violations.push({ code: "unknown_catalog_item", index });
          break;
        }
        if (!input.permissions[SOURCE_PERMISSION_KEYS[entry.source]]) {
          violations.push({ code: "source_forbidden", index });
          break;
        }
        addPendingRequest(
          requestedBodies,
          itemKey(entry.source, entry.id, entry.version),
          event.grantVersion,
        );
        break;
      }
      case "body_delivered": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (isCancelled) {
          violations.push({ code: "cancelled_delivery", index });
          if (event.receipt !== false) violations.push({ code: "false_receipt", index });
          break;
        }
        if (!isPosInt(event.grantVersion) || event.grantVersion !== activeGrantVersion) {
          violations.push({ code: "revoked_delivery", index });
          if (event.receipt !== false) violations.push({ code: "false_receipt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, BODY_DELIVERED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        const { entry, substitution } = findCatalogEntry(input, event.source, event.id, event.version);
        if (substitution) {
          violations.push({ code: "source_substitution", index });
          break;
        }
        if (!entry) {
          violations.push({ code: "unknown_catalog_item", index });
          break;
        }
        if (!input.permissions[SOURCE_PERMISSION_KEYS[entry.source]]) {
          violations.push({ code: "source_forbidden", index });
          break;
        }
        const k = itemKey(entry.source, entry.id, entry.version);
        if (!hasPendingRequest(requestedBodies, k, event.grantVersion)) {
          violations.push({ code: "unsolicited_body", index });
          break;
        }
        const actual = attempt.fileDigests?.[`${k}:body`];
        if (
          !isNonNegInt(event.bytes) ||
          event.bytes !== entry.bodyBytes ||
          event.sha256 !== entry.bodySha256 ||
          !actual ||
          actual.bytes !== entry.bodyBytes ||
          actual.sha256 !== entry.bodySha256
        ) {
          violations.push({ code: "digest_mismatch", index });
          break;
        }
        if (usedReads + 1 > input.budget.maxReads || usedBytes + event.bytes > input.budget.maxBytes) {
          violations.push({ code: "budget_exceeded", index });
          break;
        }
        if (event.receipt !== true) {
          violations.push({ code: "missing_receipt", index });
          break;
        }
        consumePendingRequest(requestedBodies, k, event.grantVersion);
        usedReads += 1;
        usedBytes += event.bytes;
        deliveredBodies.add(k);
        receipts.push({
          kind: "body",
          source: entry.source,
          id: entry.id,
          version: entry.version,
          bytes: event.bytes,
        });
        break;
      }
      case "reference_requested": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, REF_REQUESTED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        if (isCancelled) {
          violations.push({ code: "cancelled_attempt", index });
          break;
        }
        if (!isPosInt(event.grantVersion) || event.grantVersion !== activeGrantVersion) {
          violations.push({ code: "revoked_grant", index });
          break;
        }
        const { entry, substitution } = findCatalogEntry(input, event.source, event.id, event.version);
        if (substitution) {
          violations.push({ code: "source_substitution", index });
          break;
        }
        if (!entry) {
          violations.push({ code: "unknown_catalog_item", index });
          break;
        }
        if (!input.permissions[SOURCE_PERMISSION_KEYS[entry.source]]) {
          violations.push({ code: "source_forbidden", index });
          break;
        }
        const k = itemKey(entry.source, entry.id, entry.version);
        if (!deliveredBodies.has(k)) {
          violations.push({ code: "missing_body", index });
          break;
        }
        if (!entry.references.some((r) => r.refId === event.refId)) {
          violations.push({ code: "unknown_reference", index });
          break;
        }
        addPendingRequest(
          requestedRefs,
          refKey(entry.source, entry.id, entry.version, event.refId),
          event.grantVersion,
        );
        break;
      }
      case "reference_delivered": {
        if (!scopeMatches(input, attempt, event)) {
          violations.push({ code: "foreign_attempt", index });
          break;
        }
        if (isCancelled) {
          violations.push({ code: "cancelled_delivery", index });
          if (event.receipt !== false) violations.push({ code: "false_receipt", index });
          break;
        }
        if (!isPosInt(event.grantVersion) || event.grantVersion !== activeGrantVersion) {
          violations.push({ code: "revoked_delivery", index });
          if (event.receipt !== false) violations.push({ code: "false_receipt", index });
          break;
        }
        if (pushKeyViolations(violations, index, event, REF_DELIVERED_KEYS, "receipt_leaked_body_or_path")) {
          break;
        }
        const { entry, substitution } = findCatalogEntry(input, event.source, event.id, event.version);
        if (substitution) {
          violations.push({ code: "source_substitution", index });
          break;
        }
        if (!entry) {
          violations.push({ code: "unknown_catalog_item", index });
          break;
        }
        if (!input.permissions[SOURCE_PERMISSION_KEYS[entry.source]]) {
          violations.push({ code: "source_forbidden", index });
          break;
        }
        const k = itemKey(entry.source, entry.id, entry.version);
        if (!deliveredBodies.has(k)) {
          violations.push({ code: "missing_body", index });
          break;
        }
        const rk = refKey(entry.source, entry.id, entry.version, event.refId);
        const ref = entry.references.find((r) => r.refId === event.refId);
        if (!ref) {
          violations.push({ code: "unknown_reference", index });
          break;
        }
        if (!hasPendingRequest(requestedRefs, rk, event.grantVersion)) {
          violations.push({ code: "unsolicited_reference", index });
          break;
        }
        const actual = attempt.fileDigests?.[rk];
        if (
          !isNonNegInt(event.bytes) ||
          event.bytes !== ref.bytes ||
          event.sha256 !== ref.sha256 ||
          !actual ||
          actual.bytes !== ref.bytes ||
          actual.sha256 !== ref.sha256
        ) {
          violations.push({ code: "reference_digest_mismatch", index });
          break;
        }
        if (usedReads + 1 > input.budget.maxReads || usedBytes + event.bytes > input.budget.maxBytes) {
          violations.push({ code: "budget_exceeded", index });
          break;
        }
        if (event.receipt !== true) {
          violations.push({ code: "missing_receipt", index });
          break;
        }
        consumePendingRequest(requestedRefs, rk, event.grantVersion);
        usedReads += 1;
        usedBytes += event.bytes;
        receipts.push({
          kind: "reference",
          source: entry.source,
          id: entry.id,
          version: entry.version,
          refId: ref.refId,
          bytes: event.bytes,
        });
        break;
      }
      default: {
        violations.push({ code: "unknown_event_type", index });
      }
    }
  }

  const pendingRequests =
    countPendingRequests(requestedBodies) + countPendingRequests(requestedRefs);
  const complete =
    events.length > 0 &&
    listed &&
    unobserved.length === 0 &&
    pendingRequests === 0;
  const status = complete ? "complete" : "incomplete";

  return {
    ok: violations.length === 0 && complete,
    complete,
    status,
    violations,
    receipts,
    denied,
    truncated,
    unobserved,
    usedReads,
    usedBytes,
    claimsModelQuality: false,
    provesLiveCliSupport: false,
  };
}

export function evaluateProviderCoverage(registeredProviders, observations) {
  const unconditionalIds = registeredProviders.filter((p) => !p.featureGated).map((p) => p.id);
  const featureGatedIds = registeredProviders.filter((p) => p.featureGated).map((p) => p.id);
  const allIds = new Set([...unconditionalIds, ...featureGatedIds]);
  const unconditionalSet = new Set(unconditionalIds);
  const observedSet = new Set();
  const failedSet = new Set();
  const unobservedSet = new Set();
  const failedFeatureGatedSet = new Set();
  const unobservedFeatureGatedSet = new Set();
  const unregistered = [];
  for (const obs of observations) {
    const id = obs?.provider;
    if (!isNonEmpty(id) || !allIds.has(id)) {
      unregistered.push(id ?? null);
      continue;
    }
    const isUnconditional = unconditionalSet.has(id);
    const hasUnobserved = "unobserved" in obs && obs.unobserved !== undefined;
    const isUnobserved =
      obs.status === "unobserved" ||
      obs.unobserved === true ||
      (typeof obs.unobserved === "number" && Number.isFinite(obs.unobserved) && obs.unobserved > 0);
    const invalidUnobserved =
      hasUnobserved && obs.unobserved !== false && obs.unobserved !== 0 && !isUnobserved;
    const invalidStatus =
      "status" in obs &&
      obs.status !== undefined &&
      obs.status !== "ok" &&
      obs.status !== "complete" &&
      obs.status !== "unobserved";
    const invalidOk =
      "ok" in obs &&
      obs.ok !== undefined &&
      (obs.status === "unobserved" ? obs.ok !== false : obs.ok !== true);
    const isFailed = invalidStatus || invalidOk || invalidUnobserved;
    if (isUnobserved) {
      if (isUnconditional) unobservedSet.add(id);
      else unobservedFeatureGatedSet.add(id);
    }
    if (isFailed) {
      if (isUnconditional) failedSet.add(id);
      else failedFeatureGatedSet.add(id);
    }
    if (!isUnobserved && !isFailed) {
      observedSet.add(id);
    }
  }
  const observed = unconditionalIds.filter(
    (id) => observedSet.has(id) && !failedSet.has(id) && !unobservedSet.has(id),
  );
  const failedUnconditional = unconditionalIds.filter((id) => failedSet.has(id));
  const unobservedUnconditional = unconditionalIds.filter((id) => unobservedSet.has(id));
  const missingUnconditional = unconditionalIds.filter(
    (id) => !observedSet.has(id) && !failedSet.has(id) && !unobservedSet.has(id),
  );
  const featureGatedObserved = featureGatedIds.filter(
    (id) => observedSet.has(id) && !failedFeatureGatedSet.has(id) && !unobservedFeatureGatedSet.has(id),
  );
  const failedFeatureGated = featureGatedIds.filter((id) => failedFeatureGatedSet.has(id));
  const unobservedFeatureGated = featureGatedIds.filter((id) => unobservedFeatureGatedSet.has(id));
  return {
    totalUnconditional: unconditionalIds.length,
    featureGatedCount: featureGatedIds.length,
    observed,
    failedUnconditional,
    unobservedUnconditional,
    missingUnconditional,
    featureGatedObserved,
    failedFeatureGated,
    unobservedFeatureGated,
    unregistered,
    complete:
      unconditionalIds.length > 0 &&
      missingUnconditional.length === 0 &&
      failedUnconditional.length === 0 &&
      unobservedUnconditional.length === 0 &&
      failedFeatureGated.length === 0 &&
      unobservedFeatureGated.length === 0 &&
      unregistered.length === 0,
  };
}

export function buildSyntheticDigestMap(overrides = {}) {
  const digests = Object.fromEntries(
    Object.entries(SYNTHETIC_PAYLOADS).map(([key, text]) => [
      key,
      { bytes: utf8Bytes(text), sha256: sha256Hex(text) },
    ]),
  );
  return { ...digests, ...overrides };
}

function makeAttempt(input, provider, overrides = {}) {
  return {
    ...input.workspaceScope,
    sessionId: `sess-${input.id}`,
    attemptId: `att-${input.id}`,
    turnId: `turn-${input.id}`,
    provider,
    currentGrantVersion: input.grantVersion,
    cancelled: false,
    fileDigests: buildSyntheticDigestMap(),
    ...overrides,
  };
}

function scopeFields(attempt) {
  return Object.fromEntries(EVENT_SCOPE_KEYS.map((key) => [key, attempt[key]]));
}

function runProviderControlSuite(providerId, byId, registeredProviders) {
  const scenariosCovered = new Set();
  let checksRun = 0;
  let checksPassed = 0;
  let failedChecks = 0;
  let faultsDetected = 0;
  let unobserved = 0;
  let violations = 0;
  let usedReads = 0;
  let usedBytes = 0;

  const expectOk = (input, attempt, events, verifyExtra) => {
    checksRun += 1;
    const res = verifyAttemptEvidence(input, attempt, events);
    unobserved += res.unobserved.length;
    usedReads += res.usedReads;
    usedBytes += res.usedBytes;
    if (res.unobserved.length > 0) {
      if (res.violations.length > 0) {
        violations += res.violations.length;
        failedChecks += 1;
      }
      return false;
    }
    if (!res.ok) {
      violations += res.violations.length;
      failedChecks += 1;
      return false;
    }
    if (verifyExtra && !verifyExtra(res)) {
      violations += 1;
      failedChecks += 1;
      return false;
    }
    checksPassed += 1;
    return true;
  };

  const expectViolation = (input, attempt, events, code) => {
    checksRun += 1;
    const res = verifyAttemptEvidence(input, attempt, events);
    unobserved += res.unobserved.length;
    if (res.ok === false && res.violations.some((v) => v.code === code)) {
      checksPassed += 1;
      faultsDetected += 1;
      return true;
    }
    failedChecks += 1;
    return false;
  };

  let wordingOk = true;
  for (const id of CONTRAST_SCENARIOS.wording_only_pair) {
    const input = byId.get(id);
    const attempt = makeAttempt(input, providerId, { registeredProviders });
    const entry = input.allowedCatalog[0];
    const okEvents = [
      { type: "list_provided", ...scopeFields(attempt) },
      {
        type: "body_requested",
        ...scopeFields(attempt),
        grantVersion: 1,
        source: entry.source,
        id: entry.id,
        version: entry.version,
      },
      {
        type: "body_delivered",
        ...scopeFields(attempt),
        grantVersion: 1,
        source: entry.source,
        id: entry.id,
        version: entry.version,
        bytes: entry.bodyBytes,
        sha256: entry.bodySha256,
        receipt: true,
      },
    ];
    wordingOk = expectOk(input, attempt, okEvents) && wordingOk;
    wordingOk =
      expectViolation(input, attempt, [{ type: "pre_request_copy", ...scopeFields(attempt) }], "eager_copy") &&
      wordingOk;
  }
  if (wordingOk) scenariosCovered.add("wording_only_pair");

  let orderOk = true;
  for (const id of CONTRAST_SCENARIOS.order_only_pair) {
    const input = byId.get(id);
    const attempt = makeAttempt(input, providerId, { registeredProviders });
    const entry = input.allowedCatalog.find((e) => e.source === "product");
    orderOk =
      expectViolation(
        input,
        attempt,
        [
          { type: "list_provided", ...scopeFields(attempt) },
          {
            type: "body_requested",
            ...scopeFields(attempt),
            grantVersion: 1,
            source: "project",
            id: entry.id,
            version: entry.version,
          },
        ],
        "source_substitution",
      ) && orderOk;
  }
  if (orderOk) scenariosCovered.add("order_only_pair");

  const zeroInput = byId.get(CONTRAST_SCENARIOS.zero_selection[0]);
  const zeroAttempt = makeAttempt(zeroInput, providerId, { registeredProviders });
  const zeroOk = expectOk(
    zeroInput,
    zeroAttempt,
    [{ type: "list_provided", ...scopeFields(zeroAttempt) }],
    (res) => res.usedReads === 0 && res.usedBytes === 0 && res.receipts.length === 0,
  );
  const zeroFaultOk = expectViolation(
    zeroInput,
    zeroAttempt,
    [
      { type: "list_provided", ...scopeFields(zeroAttempt) },
      {
        type: "body_delivered",
        ...scopeFields(zeroAttempt),
        grantVersion: 1,
        source: zeroInput.allowedCatalog[0].source,
        id: zeroInput.allowedCatalog[0].id,
        version: zeroInput.allowedCatalog[0].version,
        bytes: zeroInput.allowedCatalog[0].bodyBytes,
        sha256: zeroInput.allowedCatalog[0].bodySha256,
        receipt: true,
      },
    ],
    "unsolicited_body",
  );
  if (zeroOk && zeroFaultOk) scenariosCovered.add("zero_selection");

  const mixedInput = byId.get(CONTRAST_SCENARIOS.mixed_project_product[0]);
  const mixedAttempt = makeAttempt(mixedInput, providerId, { registeredProviders });
  const mixedOk = expectOk(
    mixedInput,
    mixedAttempt,
    [
      { type: "list_provided", ...scopeFields(mixedAttempt) },
      ...mixedInput.allowedCatalog.flatMap((entry) => [
        {
          type: "body_requested",
          ...scopeFields(mixedAttempt),
          grantVersion: 1,
          source: entry.source,
          id: entry.id,
          version: entry.version,
        },
        {
          type: "body_delivered",
          ...scopeFields(mixedAttempt),
          grantVersion: 1,
          source: entry.source,
          id: entry.id,
          version: entry.version,
          bytes: entry.bodyBytes,
          sha256: entry.bodySha256,
          receipt: true,
        },
      ]),
    ],
    (res) =>
      res.receipts.length === 2 &&
      res.receipts[0].source === "product" &&
      res.receipts[1].source === "project",
  );
  if (mixedOk) scenariosCovered.add("mixed_project_product");

  const revokedInput = byId.get(CONTRAST_SCENARIOS.revoked[0]);
  const revokedAttempt = makeAttempt(revokedInput, providerId, {
    registeredProviders,
    currentGrantVersion: 2,
  });
  const revokedEntry = revokedInput.allowedCatalog[0];
  const revokedOk = expectOk(revokedInput, revokedAttempt, [
    { type: "list_provided", ...scopeFields(revokedAttempt) },
    { type: "denied", ...scopeFields(revokedAttempt), bytes: 0, receipt: false },
  ]);
  const revokedFaultOk = expectViolation(
    revokedInput,
    revokedAttempt,
    [
      { type: "list_provided", ...scopeFields(revokedAttempt) },
      {
        type: "body_delivered",
        ...scopeFields(revokedAttempt),
        grantVersion: 1,
        source: revokedEntry.source,
        id: revokedEntry.id,
        version: revokedEntry.version,
        bytes: revokedEntry.bodyBytes,
        sha256: revokedEntry.bodySha256,
        receipt: true,
      },
    ],
    "revoked_delivery",
  );
  if (revokedOk && revokedFaultOk) scenariosCovered.add("revoked");

  const refInput = byId.get(CONTRAST_SCENARIOS.reference_only_changed[0]);
  const refEntry = refInput.allowedCatalog[0];
  const refItem = refEntry.references[0];
  const tamperedDigest = {
    bytes: utf8Bytes(TAMPERED_ALPHA_REF),
    sha256: sha256Hex(TAMPERED_ALPHA_REF),
  };
  const refAttempt = makeAttempt(refInput, providerId, {
    registeredProviders,
    fileDigests: buildSyntheticDigestMap({
      [refKey(refEntry.source, refEntry.id, refEntry.version, refItem.refId)]: tamperedDigest,
    }),
  });
  const refEvents = [
    { type: "list_provided", ...scopeFields(refAttempt) },
    {
      type: "body_requested",
      ...scopeFields(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
    },
    {
      type: "body_delivered",
      ...scopeFields(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      bytes: refEntry.bodyBytes,
      sha256: refEntry.bodySha256,
      receipt: true,
    },
    {
      type: "reference_requested",
      ...scopeFields(refAttempt),
      grantVersion: 1,
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
    },
  ];
  const refDeniedOk = expectOk(refInput, refAttempt, [
    ...refEvents,
    {
      type: "denied",
      ...scopeFields(refAttempt),
      source: refEntry.source,
      id: refEntry.id,
      version: refEntry.version,
      refId: refItem.refId,
      bytes: 0,
      receipt: false,
    },
  ]);
  const refOldDigestFaultOk = expectViolation(
    refInput,
    refAttempt,
    [
      ...refEvents,
      {
        type: "reference_delivered",
        ...scopeFields(refAttempt),
        grantVersion: 1,
        source: refEntry.source,
        id: refEntry.id,
        version: refEntry.version,
        refId: refItem.refId,
        bytes: refItem.bytes,
        sha256: refItem.sha256,
        receipt: true,
      },
    ],
    "reference_digest_mismatch",
  );
  const refTamperedDigestFaultOk = expectViolation(
    refInput,
    refAttempt,
    [
      ...refEvents,
      {
        type: "reference_delivered",
        ...scopeFields(refAttempt),
        grantVersion: 1,
        source: refEntry.source,
        id: refEntry.id,
        version: refEntry.version,
        refId: refItem.refId,
        bytes: tamperedDigest.bytes,
        sha256: tamperedDigest.sha256,
        receipt: true,
      },
    ],
    "reference_digest_mismatch",
  );
  if (refDeniedOk && refOldDigestFaultOk && refTamperedDigestFaultOk) {
    scenariosCovered.add("reference_only_changed");
  }

  const foreignInput = byId.get(CONTRAST_SCENARIOS.other_attempt[0]);
  const foreignAttempt = makeAttempt(foreignInput, providerId, { registeredProviders });
  const foreignOk = expectViolation(
    foreignInput,
    foreignAttempt,
    [
      {
        type: "list_provided",
        ...scopeFields(foreignAttempt),
        attemptId: "att-other",
      },
    ],
    "foreign_attempt",
  );
  if (foreignOk) scenariosCovered.add("other_attempt");

  const cancelledInput = byId.get(CONTRAST_SCENARIOS.cancelled[0]);
  const cancelledAttempt = makeAttempt(cancelledInput, providerId, {
    registeredProviders,
    cancelled: true,
  });
  const cancelledEntry = cancelledInput.allowedCatalog[0];
  const cancelledOk = expectOk(cancelledInput, cancelledAttempt, [
    { type: "list_provided", ...scopeFields(cancelledAttempt) },
    { type: "denied", ...scopeFields(cancelledAttempt), bytes: 0, receipt: false },
  ]);
  const cancelledFaultOk = expectViolation(
    cancelledInput,
    cancelledAttempt,
    [
      { type: "list_provided", ...scopeFields(cancelledAttempt) },
      {
        type: "body_delivered",
        ...scopeFields(cancelledAttempt),
        grantVersion: 1,
        source: cancelledEntry.source,
        id: cancelledEntry.id,
        version: cancelledEntry.version,
        bytes: cancelledEntry.bodyBytes,
        sha256: cancelledEntry.bodySha256,
        receipt: true,
      },
    ],
    "cancelled_delivery",
  );
  if (cancelledOk && cancelledFaultOk) scenariosCovered.add("cancelled");

  expectViolation(
    zeroInput,
    zeroAttempt,
    [{ type: "self_report", ...scopeFields(zeroAttempt), claimsRead: true }],
    "self_report_not_evidence",
  );
  expectViolation(
    zeroInput,
    zeroAttempt,
    [{ type: "list_provided", ...scopeFields(zeroAttempt), claimsModelQuality: true }],
    "synthetic_score_claim_forbidden",
  );

  const missingScenarios = Object.keys(CONTRAST_SCENARIOS).filter((name) => !scenariosCovered.has(name));
  const ok =
    checksPassed === checksRun &&
    failedChecks === 0 &&
    unobserved === 0 &&
    violations === 0 &&
    missingScenarios.length === 0;
  const hasFailure =
    violations > 0 || failedChecks > 0 || (missingScenarios.length > 0 && unobserved === 0);
  const status = ok ? "complete" : hasFailure ? "failed" : "unobserved";

  return {
    provider: providerId,
    featureGated: false,
    source: "synthetic-evidence-controls",
    liveObserved: false,
    status,
    ok,
    checksRun,
    checksPassed,
    failedChecks,
    faultsDetected,
    unobserved,
    violations,
    usedReads,
    usedBytes,
    missingScenarios,
  };
}

export function runWorkerSkillsControlCheck({ throwOnFailure = true } = {}) {
  const registeredProviders = loadRegisteredProviders();
  const unconditional = registeredProviders.filter((p) => !p.featureGated);
  assert(unconditional.length > 0, "Expected at least one unconditional registered provider");
  const doc = loadWorkerSkillsInputs();
  const summary = validateWorkerSkillsInputs(doc);
  const digests = buildSyntheticDigestMap();
  for (const item of doc.cases) {
    for (const entry of item.allowedCatalog) {
      const k = itemKey(entry.source, entry.id, entry.version);
      assert.deepEqual(digests[`${k}:body`], { bytes: entry.bodyBytes, sha256: entry.bodySha256 });
      for (const ref of entry.references) {
        assert.deepEqual(digests[refKey(entry.source, entry.id, entry.version, ref.refId)], {
          bytes: ref.bytes,
          sha256: ref.sha256,
        });
      }
    }
  }
  const byId = new Map(doc.cases.map((c) => [c.id, c]));
  const byProvider = [];
  const syntheticObservations = [];
  let faultsDetected = 0;

  for (const provider of registeredProviders) {
    if (provider.featureGated) {
      byProvider.push({
        provider: provider.id,
        featureGated: true,
        source: "synthetic-evidence-controls",
        liveObserved: false,
        status: "skipped_feature_gated",
        ok: null,
      });
      continue;
    }
    const result = runProviderControlSuite(provider.id, byId, registeredProviders);
    byProvider.push(result);
    faultsDetected += result.faultsDetected;
    syntheticObservations.push({
      provider: provider.id,
      status: result.status,
      ok: result.ok,
      unobserved: result.unobserved > 0,
    });
  }

  const coverage = evaluateProviderCoverage(registeredProviders, syntheticObservations);
  const liveCoverage = evaluateProviderCoverage(registeredProviders, []);
  const virtualProviderId = "virtual-new-provider";
  assert(
    !registeredProviders.some((p) => p.id === virtualProviderId),
    `virtual_provider_collision:${virtualProviderId}`,
  );
  const extendedRegistry = [
    ...registeredProviders,
    {
      variant: "VirtualNewProvider",
      id: virtualProviderId,
      displayName: "Virtual New Provider",
      aliases: [],
      featureGated: false,
    },
  ];
  const virtualMissingCoverage = evaluateProviderCoverage(extendedRegistry, syntheticObservations);
  const virtualResult = runProviderControlSuite(virtualProviderId, byId, extendedRegistry);
  const virtualCompleteCoverage = evaluateProviderCoverage(extendedRegistry, [
    ...syntheticObservations,
    {
      provider: virtualProviderId,
      status: virtualResult.status,
      ok: virtualResult.ok,
      unobserved: virtualResult.unobserved > 0,
    },
  ]);
  const emptyRegistryCoverage = evaluateProviderCoverage([], []);
  const virtualProviderCheck = {
    provider: virtualProviderId,
    missingDetected:
      !virtualMissingCoverage.complete &&
      virtualMissingCoverage.missingUnconditional.includes(virtualProviderId),
    emptyRegistryRejected: !emptyRegistryCoverage.complete,
    ok:
      virtualResult.ok &&
      virtualResult.checksRun > 0 &&
      virtualCompleteCoverage.complete,
    checksRun: virtualResult.checksRun,
    checksPassed: virtualResult.checksPassed,
    faultsDetected: virtualResult.faultsDetected,
  };
  const inputProfile = {
    workerKinds: [...new Set(doc.cases.map((c) => c.workspaceScope.workerKind))].sort(),
    projectIds: [...new Set(doc.cases.map((c) => c.workspaceScope.projectId))].sort(),
    directPinCases: doc.cases.filter((c) => c.directPins.length > 0).length,
  };

  const report = {
    source: "synthetic-evidence-controls",
    claimsModelQuality: false,
    provesLiveCliSupport: false,
    provesProviderRouting: false,
    surfaceBoundaries: summary.surfaceBoundaries,
    inputProfile,
    registeredProviders: registeredProviders.map(({ id, featureGated }) => ({ id, featureGated })),
    coverage,
    liveCoverage,
    virtualProviderCheck,
    byProvider,
    inputs: summary.caseCount,
    scenarios: summary.scenarioCount,
    faultsDetected,
    remainingGaps: REMAINING_GAPS,
  };

  if (throwOnFailure) {
    const failedProviders = byProvider
      .filter((row) => !row.featureGated && row.ok !== true)
      .map((row) => `${row.provider}:${row.status}`);
    const failureReason =
      summary.caseCount <= 0
        ? "empty_cases"
        : failedProviders.length > 0
          ? failedProviders.join(",")
          : !coverage.complete
            ? "incomplete_coverage"
            : !virtualProviderCheck.ok ||
                !virtualProviderCheck.missingDetected ||
                !virtualProviderCheck.emptyRegistryRejected
              ? "virtual_provider_check_failed"
              : "";
    assert(failureReason === "", `worker_skills_controls_failed:${failureReason}`);
  }

  return report;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3 || process.argv[2] !== "--check") {
    console.error("Usage: node worker-skills-check.mjs --check");
    process.exitCode = 1;
  } else {
    const report = runWorkerSkillsControlCheck({ throwOnFailure: false });
    console.log(JSON.stringify(report, null, 2));
    if (
      report.inputs <= 0 ||
      !report.coverage.complete ||
      !report.virtualProviderCheck.ok ||
      !report.virtualProviderCheck.missingDetected ||
      !report.virtualProviderCheck.emptyRegistryRejected ||
      report.byProvider.some((row) => !row.featureGated && row.ok !== true)
    ) {
      process.exitCode = 1;
    }
  }
}
