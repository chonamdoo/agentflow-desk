import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { extname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = fileURLToPath(new URL(".", import.meta.url));
const APP_ROOT = resolve(SCRIPT_DIR, "..");

const CLOSED_SLOTS_FILE = "apps/web/src/components/nara/closed-slots.tsx";

const REQUIRED_CLOSED_SLOT_INTERFACES = [
  "NaraApprovalWarningSlotProps",
  "NaraPmTaskRowSlotProps",
  "NaraConfirmModalSlotProps",
  "NaraThreadScheduleRowSlotProps",
  "NaraAttentionToastSlotProps",
];

const FORBIDDEN_SLOT_PROP_NAMES = new Set(["children", "className", "style"]);
const FORBIDDEN_SLOT_TYPE_NAMES = new Set([
  "ReactNode",
  "ReactElement",
  "Element",
  "ComponentType",
  "JSX",
]);

const PROTECTED_RULES = [
  {
    role: "approval-warning",
    files: [
      {
        path: "apps/web/src/components/inbox/approval-review-detail.tsx",
        requiredSlot: "NaraApprovalWarningSlot",
      },
      {
        path: "apps/web/src/components/inbox/inbox-entry.tsx",
        requiredSlot: "NaraApprovalWarningSlot",
      },
      {
        path: "apps/web/src/routes/inbox.tsx",
        requiredSlot: "NaraApprovalWarningSlot",
      },
      {
        path: "apps/web/src/components/thread/cards/approval-card.tsx",
        requiredSlot: "NaraApprovalWarningSlot",
      },
    ],
    forbiddenImports: new Set(["SecurityWarningBanner", "InvisibleCharsWarning"]),
    forbiddenJsx: new Set(["SecurityWarningBanner", "InvisibleCharsWarning"]),
    forbidRawRoleAlert: true,
    forbidScrollClasses: false,
    forbidDuplicateHeading: null,
    scopedFunctionCheck: null,
  },
  {
    role: "pm-task-row",
    files: [
      {
        path: "apps/web/src/components/orchestration/pm-work-tasks-panel.tsx",
        requiredSlot: "NaraPmTaskRowSlot",
      },
    ],
    forbiddenImports: new Set(),
    forbiddenJsx: new Set(),
    forbidRawRoleAlert: false,
    forbidScrollClasses: false,
    forbidDuplicateHeading: null,
    scopedFunctionCheck: {
      functionName: "WorkTaskRow",
      requiredSlot: "NaraPmTaskRowSlot",
      forbiddenJsx: new Set(["Button", "Badge", "Card", "UnblockLink"]),
      forbidRawRoleAlert: true,
    },
  },
  {
    role: "confirm-modal",
    files: [
      {
        path: "apps/web/src/components/thread/delete-session-dialog.tsx",
        requiredSlot: "NaraConfirmModalSlot",
      },
    ],
    forbiddenImports: new Set([
      "AlertDialog",
      "AlertDialogContent",
      "Card",
      "Badge",
      "SecurityWarningBanner",
    ]),
    forbiddenJsx: new Set([
      "AlertDialog",
      "AlertDialogContent",
      "Card",
      "Badge",
      "SecurityWarningBanner",
    ]),
    forbidRawRoleAlert: true,
    forbidScrollClasses: false,
    forbidDuplicateHeading: null,
    scopedFunctionCheck: null,
  },
  {
    role: "thread-schedule-row",
    files: [
      {
        path: "apps/web/src/components/workbench/session-schedules-panel.tsx",
        requiredSlot: "NaraThreadScheduleRowSlot",
      },
    ],
    forbiddenImports: new Set(["Card", "Badge"]),
    forbiddenJsx: new Set(["Card", "Badge"]),
    forbidRawRoleAlert: false,
    forbidScrollClasses: false,
    forbidDuplicateHeading: "스레드 자동화",
    scopedFunctionCheck: null,
  },
  {
    role: "attention-toast",
    files: [
      {
        path: "apps/web/src/components/shell/attention-toast.tsx",
        requiredSlot: "NaraAttentionToastSlot",
      },
    ],
    forbiddenImports: new Set(["SecurityWarningBanner", "InvisibleCharsWarning", "Card", "Badge"]),
    forbiddenJsx: new Set(["SecurityWarningBanner", "InvisibleCharsWarning", "Card", "Badge"]),
    forbidRawRoleAlert: true,
    forbidScrollClasses: true,
    forbidDuplicateHeading: null,
    scopedFunctionCheck: null,
  },
];

const NESTED_SCROLL_CLASS_RE = /\b(?:overflow-y-auto|overflow-auto|max-h-24|max-h-32|max-h-40)\b/;
const AST_SKIP_KEYS = new Set(["start", "end", "loc", "type", "raw"]);

let cachedParseSync = null;

function getAstParseSync() {
  if (cachedParseSync) return cachedParseSync;
  const requireFromVitest = createRequire(import.meta.resolve("vitest"));
  const viteEntry = requireFromVitest.resolve("vite");
  const requireFromVite = createRequire(viteEntry);
  const rolldownExp = requireFromVite("rolldown/experimental");
  if (typeof rolldownExp?.parseSync !== "function") {
    throw new Error("lint-ds-closed-slots: rolldown/experimental parseSync unavailable");
  }
  cachedParseSync = rolldownExp.parseSync;
  return cachedParseSync;
}

function buildLineStarts(source) {
  const starts = [0];
  for (let i = 0; i < source.length; i += 1) {
    if (source.charCodeAt(i) === 10) starts.push(i + 1);
  }
  return starts;
}

function offsetToLocation(lineStarts, offset) {
  const safeOffset = typeof offset === "number" && offset >= 0 ? offset : 0;
  let lo = 0;
  let hi = lineStarts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if ((lineStarts[mid] ?? 0) <= safeOffset) lo = mid;
    else hi = mid - 1;
  }
  return { line: lo + 1, column: safeOffset - (lineStarts[lo] ?? 0) + 1 };
}

function parseFile(relPath) {
  const absPath = resolve(APP_ROOT, relPath);
  if (!existsSync(absPath)) {
    return { missing: true, source: "", program: null, lineStarts: [0] };
  }
  const source = readFileSync(absPath, "utf8");
  const ext = extname(relPath).toLowerCase();
  const filename = ext === ".tsx" || ext === ".ts" ? relPath : `${relPath}.tsx`;
  const parsed = getAstParseSync()(filename, source);
  if (Array.isArray(parsed.errors) && parsed.errors.length > 0) {
    const first = parsed.errors[0];
    throw new Error(
      `${relPath}: ${typeof first?.message === "string" ? first.message : "AST parse error"}`,
    );
  }
  return {
    missing: false,
    source,
    program: parsed.program,
    lineStarts: buildLineStarts(source),
  };
}

function walkNode(node, visitor) {
  if (!node || typeof node !== "object") return;
  if (visitor(node) === false) return;
  for (const key of Object.keys(node)) {
    if (AST_SKIP_KEYS.has(key)) continue;
    const child = node[key];
    if (!child) continue;
    if (Array.isArray(child)) {
      for (const item of child) {
        if (item && typeof item === "object" && typeof item.type === "string") {
          walkNode(item, visitor);
        }
      }
    } else if (typeof child === "object" && typeof child.type === "string") {
      walkNode(child, visitor);
    }
  }
}

function getJsxTagName(nameNode) {
  if (!nameNode) return null;
  if (nameNode.type === "JSXIdentifier") return nameNode.name;
  if (nameNode.type === "JSXMemberExpression") {
    const left = getJsxTagName(nameNode.object);
    const right = getJsxTagName(nameNode.property);
    return left && right ? `${left}.${right}` : right;
  }
  return null;
}

function getStaticAttrString(attr) {
  if (attr?.type !== "JSXAttribute") return null;
  const val = attr.value;
  if (!val) return null;
  if (val.type === "Literal" && typeof val.value === "string") return val.value;
  if (val.type === "JSXExpressionContainer") {
    const expr = val.expression;
    if (expr?.type === "Literal" && typeof expr.value === "string") return expr.value;
    if (expr?.type === "TemplateLiteral" && expr.expressions.length === 0) {
      return expr.quasis.map((q) => q.value?.cooked ?? "").join("");
    }
  }
  return null;
}

function collectTypeReferenceNames(typeNode, out) {
  walkNode(typeNode, (n) => {
    if (n.type === "TSTypeReference") {
      if (n.typeName?.type === "Identifier") {
        out.push({ name: n.typeName.name, start: n.start ?? 0 });
      } else if (n.typeName?.type === "TSQualifiedName") {
        const left = n.typeName.left?.name;
        const right = n.typeName.right?.name;
        if (left) out.push({ name: left, start: n.start ?? 0 });
        if (right) out.push({ name: right, start: n.start ?? 0 });
      }
    }
    return true;
  });
}

function checkClosedSlotsContract(violations) {
  const parsed = parseFile(CLOSED_SLOTS_FILE);
  if (parsed.missing || !parsed.program) {
    violations.push({
      ruleId: "closed-slot-file-missing",
      file: CLOSED_SLOTS_FILE,
      line: 1,
      column: 1,
      message: `Required closed-slot registry ${CLOSED_SLOTS_FILE} is missing.`,
    });
    return;
  }
  const foundInterfaces = new Set();
  walkNode(parsed.program, (node) => {
    if (node.type !== "TSInterfaceDeclaration") return true;
    const ifaceName = node.id?.name;
    if (!ifaceName || !REQUIRED_CLOSED_SLOT_INTERFACES.includes(ifaceName)) return true;
    foundInterfaces.add(ifaceName);
    for (const member of node.body?.body ?? []) {
      if (member.type !== "TSPropertySignature") continue;
      const propName =
        member.key?.type === "Identifier"
          ? member.key.name
          : member.key?.type === "Literal"
            ? String(member.key.value)
            : null;
      if (propName && FORBIDDEN_SLOT_PROP_NAMES.has(propName)) {
        const loc = offsetToLocation(parsed.lineStarts, member.start);
        violations.push({
          ruleId: "closed-slot-no-escape-hatch",
          file: CLOSED_SLOTS_FILE,
          line: loc.line,
          column: loc.column,
          message: `${ifaceName} forbids open escape-hatch prop "${propName}".`,
        });
      }
      if (member.typeAnnotation) {
        const refs = [];
        collectTypeReferenceNames(member.typeAnnotation, refs);
        for (const ref of refs) {
          if (FORBIDDEN_SLOT_TYPE_NAMES.has(ref.name)) {
            const loc = offsetToLocation(parsed.lineStarts, ref.start);
            violations.push({
              ruleId: "closed-slot-no-escape-hatch",
              file: CLOSED_SLOTS_FILE,
              line: loc.line,
              column: loc.column,
              message: `${ifaceName}.${propName ?? "?"} forbids open render type "${ref.name}".`,
            });
          }
        }
      }
    }
    return true;
  });

  for (const required of REQUIRED_CLOSED_SLOT_INTERFACES) {
    if (!foundInterfaces.has(required)) {
      violations.push({
        ruleId: "closed-slot-contract-missing",
        file: CLOSED_SLOTS_FILE,
        line: 1,
        column: 1,
        message: `Missing required closed-slot interface "${required}".`,
      });
    }
  }
}

function getJsxTextContent(jsxElement) {
  let text = "";
  for (const child of jsxElement.children ?? []) {
    if (child.type === "JSXText") {
      text += child.value;
    } else if (
      child.type === "JSXExpressionContainer" &&
      child.expression?.type === "Literal" &&
      typeof child.expression.value === "string"
    ) {
      text += child.expression.value;
    }
  }
  return text.trim();
}

function checkProtectedRule(rule, violations) {
  for (const fileSpec of rule.files) {
    const parsed = parseFile(fileSpec.path);
    if (parsed.missing || !parsed.program) {
      violations.push({
        ruleId: `${rule.role}-file-missing`,
        file: fileSpec.path,
        line: 1,
        column: 1,
        message: `Protected screen file ${fileSpec.path} is missing.`,
      });
      continue;
    }

    const importedBindings = new Map();
    let sawRequiredSlotJsx = false;

    for (const stmt of parsed.program.body ?? []) {
      if (stmt.type !== "ImportDeclaration") continue;
      for (const spec of stmt.specifiers ?? []) {
        if (spec.type === "ImportSpecifier") {
          const imported = spec.imported?.name ?? spec.imported?.value;
          const local = spec.local?.name;
          if (imported && local) {
            importedBindings.set(local, imported);
            if (rule.forbiddenImports.has(imported)) {
              const loc = offsetToLocation(parsed.lineStarts, spec.start);
              violations.push({
                ruleId: `${rule.role}-forbidden-import`,
                file: fileSpec.path,
                line: loc.line,
                column: loc.column,
                message: `Forbidden primitive import "${imported}" in protected ${rule.role} screen; use ${fileSpec.requiredSlot}.`,
              });
            }
          }
        }
      }
    }

    const inspectJsxTree = (rootNode, opts) => {
      let localRequiredSeen = false;
      walkNode(rootNode, (node) => {
        if (node.type === "JSXOpeningElement") {
          const rawTag = getJsxTagName(node.name);
          const resolvedTag = rawTag ? (importedBindings.get(rawTag) ?? rawTag) : null;
          if (resolvedTag === opts.requiredSlot) {
            localRequiredSeen = true;
          }
          if (resolvedTag && opts.forbiddenJsx.has(resolvedTag)) {
            const loc = offsetToLocation(parsed.lineStarts, node.start);
            violations.push({
              ruleId: `${rule.role}-forbidden-primitive`,
              file: fileSpec.path,
              line: loc.line,
              column: loc.column,
              message: `Forbidden primitive <${resolvedTag}> in protected ${rule.role} screen; route through ${opts.requiredSlot}.`,
            });
          }
          if (opts.forbidRawRoleAlert) {
            for (const attr of node.attributes ?? []) {
              if (attr.type === "JSXAttribute" && attr.name?.name === "role") {
                const roleVal = getStaticAttrString(attr);
                if (roleVal === "alert") {
                  const loc = offsetToLocation(parsed.lineStarts, attr.start);
                  violations.push({
                    ruleId: `${rule.role}-raw-role-alert`,
                    file: fileSpec.path,
                    line: loc.line,
                    column: loc.column,
                    message: `Direct role="alert" surface is forbidden in protected ${rule.role} screen; use ${opts.requiredSlot}.`,
                  });
                }
              }
            }
          }
        }
        if (opts.forbidDuplicateHeading && node.type === "JSXElement") {
          const tag = getJsxTagName(node.openingElement?.name);
          if (tag === "h2" || tag === "h3") {
            const headingText = getJsxTextContent(node);
            if (headingText === opts.forbidDuplicateHeading) {
              const loc = offsetToLocation(parsed.lineStarts, node.start);
              violations.push({
                ruleId: `${rule.role}-duplicate-heading`,
                file: fileSpec.path,
                line: loc.line,
                column: loc.column,
                message: `Duplicate heading "${opts.forbidDuplicateHeading}" is forbidden inside ${fileSpec.path}.`,
              });
            }
          }
        }
        if (opts.forbidScrollClasses) {
          if (
            node.type === "Literal" &&
            typeof node.value === "string" &&
            NESTED_SCROLL_CLASS_RE.test(node.value)
          ) {
            const loc = offsetToLocation(parsed.lineStarts, node.start);
            violations.push({
              ruleId: `${rule.role}-nested-scroll-forbidden`,
              file: fileSpec.path,
              line: loc.line,
              column: loc.column,
              message: `Nested scroll class "${node.value.match(NESTED_SCROLL_CLASS_RE)?.[0]}" is forbidden inside ${fileSpec.path}.`,
            });
          }
        }
        return true;
      });
      return localRequiredSeen;
    };

    if (rule.scopedFunctionCheck) {
      let targetFn = null;
      walkNode(parsed.program, (node) => {
        if (
          node.type === "FunctionDeclaration" &&
          node.id?.name === rule.scopedFunctionCheck.functionName
        ) {
          targetFn = node;
          return false;
        }
        return true;
      });
      if (!targetFn) {
        violations.push({
          ruleId: `${rule.role}-target-fn-missing`,
          file: fileSpec.path,
          line: 1,
          column: 1,
          message: `Expected protected component ${rule.scopedFunctionCheck.functionName} in ${fileSpec.path}.`,
        });
      } else {
        sawRequiredSlotJsx = inspectJsxTree(targetFn.body, {
          requiredSlot: rule.scopedFunctionCheck.requiredSlot,
          forbiddenJsx: rule.scopedFunctionCheck.forbiddenJsx,
          forbidRawRoleAlert: rule.scopedFunctionCheck.forbidRawRoleAlert,
          forbidScrollClasses: false,
          forbidDuplicateHeading: null,
        });
      }
    } else {
      sawRequiredSlotJsx = inspectJsxTree(parsed.program, {
        requiredSlot: fileSpec.requiredSlot,
        forbiddenJsx: rule.forbiddenJsx,
        forbidRawRoleAlert: rule.forbidRawRoleAlert,
        forbidScrollClasses: rule.forbidScrollClasses,
        forbidDuplicateHeading: rule.forbidDuplicateHeading,
      });
    }

    if (!sawRequiredSlotJsx) {
      violations.push({
        ruleId: `${rule.role}-closed-slot-missing`,
        file: fileSpec.path,
        line: 1,
        column: 1,
        message: `Protected screen ${fileSpec.path} must render closed slot <${fileSpec.requiredSlot}>.`,
      });
    }
  }
}

function runClosedSlotsLint() {
  const violations = [];
  checkClosedSlotsContract(violations);
  for (const rule of PROTECTED_RULES) {
    checkProtectedRule(rule, violations);
  }
  return violations;
}

function main() {
  if (
    process.env.AFDESK_B_OFF === "1" ||
    process.env.AF_DS_GUARD_OFF === "1" ||
    process.env.AF_B_OFF === "1"
  ) {
    console.log("lint-ds-closed-slots: skipped (Class B guard disabled via env)");
    process.exit(0);
  }
  const violations = runClosedSlotsLint();
  if (violations.length > 0) {
    for (const v of violations) {
      console.error(`${v.file}:${v.line}:${v.column} [${v.ruleId}] ${v.message}`);
    }
    console.error(`lint-ds-closed-slots: ${violations.length} violation(s) found.`);
    process.exit(1);
  }
  console.log(
    `lint-ds-closed-slots: OK (5 closed-slot contracts + ${PROTECTED_RULES.reduce((n, r) => n + r.files.length, 0)} protected screens verified)`,
  );
}

const isEntrypoint = process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1]);
if (isEntrypoint) {
  main();
}
