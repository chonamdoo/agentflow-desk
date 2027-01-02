#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const path = "design/tokens/shared-parts.json";
const ruleId = process.env.AF_ARCH_RULE_ID || "shared-parts-guard";
const target = process.env.AF_ARCH_TARGET_DIR || process.cwd();
const repo = process.env.AF_ARCH_REPO_ROOT || process.cwd();
const violations = new Map();
function reject(key, message) {
  violations.set(key, {ruleId, path, line:1, fingerprint:ruleId+":"+key, message:key+" "+message});
}
function parse(source) {
  const parts = new Map();
  for (const part of JSON.parse(source).parts) {
    if (parts.has(part.id)) reject(part.id, "duplicate id");
    parts.set(part.id, part);
  }
  return parts;
}
function compare(before, after) {
  for (const [id, part] of before) {
    const next = after.get(id);
    if (!next) {
      reject(id, "removed shared part");
      continue;
    }
    for (const suffix of part.forbidden_suffixes) {
      if (!next.forbidden_suffixes.includes(suffix)) reject(id+"."+suffix, "removed forbidden suffix");
    }
    for (const [platform, spec] of Object.entries(part.platforms)) {
      const key = id+"."+platform;
      const now = next.platforms[platform];
      if (!now) {
        reject(key, "removed platform mapping");
        continue;
      }
      for (const prefix of now.exclude_prefixes || []) {
        if (!(spec.exclude_prefixes || []).some(old => prefix === old || prefix.startsWith(old+"/"))) reject(key+"."+prefix, "expanded exclude_prefixes");
      }
    }
  }
}
try {
  const current = parse(readFileSync(resolve(target,path),"utf8"));
  if (target === repo) {
    for (const ref of ["origin/main","HEAD"]) {
      compare(parse(execFileSync("git",["show",ref+":"+path],{cwd:repo, encoding:"utf8"})),current);
    }
  } else {
    compare(parse(readFileSync(resolve(target,"baseline.json"),"utf8")),current);
  }
} catch (error) {
  reject("registry", error.message);
}
console.log(JSON.stringify({schemaVersion:"af-arch-check/1",violations:[...violations.values()]}));
