import fs from "node:fs"
import path from "node:path"

const srcRoot = path.resolve("src")
const errors = []

function walk(dir) {
  const entries = fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))
  for (const entry of entries) {
    const full = path.join(dir, entry.name)
    if (entry.isSymbolicLink()) {
      errors.push(`${full}: symlink forbidden under src/`)
      continue
    }
    if (entry.isDirectory()) {
      walk(full)
      continue
    }
    if (!entry.isFile() || (!entry.name.endsWith(".ts") && !entry.name.endsWith(".tsx"))) {
      continue
    }
    const rel = path.relative(srcRoot, full).split(path.sep).join("/")
    const content = fs.readFileSync(full, "utf8")
    if (/\beval\s*\(|\bnew\s+Function\s*\(|dangerouslySetInnerHTML|\bconsole\.log\s*\(/.test(content)) {
      errors.push(`src/${rel}: forbidden construct`)
    }
    if (rel !== "main.tsx" && /from\s+["'](?:\.\.?\/main(?:\.tsx)?|@playwright\/test)["']/.test(content)) {
      errors.push(`src/${rel}: forbidden dependency import`)
    }
  }
}

walk(srcRoot)
if (errors.length > 0) {
  process.stderr.write(`${errors.join("\n")}\n`)
  process.exit(1)
}
