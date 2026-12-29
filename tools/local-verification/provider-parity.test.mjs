import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'

const root = fileURLToPath(new URL('../../', import.meta.url))
const read = rel => readFileSync(join(root, rel), 'utf8')
const sort = list => [...new Set(list)].sort()
const parseQuoted = raw => sort([...raw.matchAll(/['"]([a-z0-9_-]+)['"]/g)].map(m => m[1]))
const parseBar = raw => sort(raw.split('|').map(item => item.trim()).filter(Boolean))

function extractSupportedProviders(src) {
  const match = src.match(/supported_providers!\s*\{([\s\S]*?)\}/)
  assert.ok(match, 'missing supported_providers! invocation')
  const lines = match[1].split('\n')
  const list = []
  for (let i = 0; i < lines.length; i++) {
    const prev = (lines[i - 1] ?? '').trim()
    if (prev.includes('synthetic-provider')) continue
    const arm = lines[i].match(/^\s*([A-Z][A-Za-z0-9_]*)\s*=>/)
    if (arm) list.push(arm[1].toLowerCase())
  }
  const sorted = sort(list)
  assert.ok(sorted.length > 0, 'empty supported_providers! list')
  return sorted
}

const specs = [
  {
    file: 'tools/local-verification/complete.sh',
    extract: src => {
      const m = src.match(/case "\$PROVIDER" in\s*\n\s*([a-z0-9_|-]+)\)/)
      assert.ok(m, 'missing provider case in complete.sh')
      return parseBar(m[1])
    }
  },
  {
    file: 'tools/local-verification/managed-task.mjs',
    extract: src => {
      const m = src.match(/const assignment = \/\^\(([a-z0-9_|-]+)\):/)
      assert.ok(m, 'missing assignment provider regex in managed-task.mjs')
      return parseBar(m[1])
    }
  },
  {
    file: 'tools/local-verification/qa-run.mjs',
    extract: src => {
      const m = src.match(/\[([^\]]+)\]\.includes\(session\.provider\)/)
      assert.ok(m, 'missing session.provider list in qa-run.mjs')
      return parseQuoted(m[1])
    }
  },
  {
    file: 'tools/local-verification/qa-execute.mjs',
    extract: src => {
      const m = src.match(/check\(\[([^\]]+)\]\.includes\(values\.provider\)/)
      assert.ok(m, 'missing values.provider list in qa-execute.mjs')
      return parseQuoted(m[1])
    }
  },
  {
    file: 'tools/local-verification/verify.mjs',
    extract: src => {
      const m = src.match(/gated \? \[([^\]]+)\]\.includes\(provider\)/)
      assert.ok(m, 'missing provider list in verify.mjs')
      return parseQuoted(m[1])
    }
  },
  {
    file: 'tools/skill-eval-loop/qa-behavior-replay.mjs',
    extract: src => {
      const m = src.match(/const providers = \[([^\]]+)\];/)
      assert.ok(m, 'missing providers list in qa-behavior-replay.mjs')
      return parseQuoted(m[1])
    }
  },
  {
    file: 'tools/dev-stop-hook.sh',
    extract: src => {
      const m = src.match(/adapter_for\(\) \{\s*\n\s*case "\$1" in([\s\S]*?)\n\s*esac/)
      assert.ok(m, 'missing adapter_for table in dev-stop-hook.sh')
      const arms = [...m[1].matchAll(/^\s*([a-z0-9_-]+)\)\s*printf '%s' ([a-z0-9_-]+)\s*;;/gm)]
      const list = sort(arms.map(([, name]) => name))
      assert.ok(list.length > 0, 'empty adapter_for table')
      return list
    }
  }
]

function checkParity(override) {
  const rustSrc = override?.file === 'server-rs/crates/af-desk-server/src/providers/mod.rs'
    ? override.src
    : read('server-rs/crates/af-desk-server/src/providers/mod.rs')
  const expected = extractSupportedProviders(rustSrc)
  for (const spec of specs) {
    const src = override?.file === spec.file ? override.src : read(spec.file)
    const actual = spec.extract(src)
    assert.deepEqual(actual, expected, `${spec.file} provider list drifted from supported_providers!`)
  }
}

test('all tool provider lists match supported_providers! in providers/mod.rs', () => {
  checkParity()
})

test('removing one provider from any list fails parity check', () => {
  const mutations = [
    ['tools/local-verification/complete.sh', s => s.replace('claude|codex|agy|grok)', 'claude|codex|agy)')],
    ['tools/local-verification/managed-task.mjs', s => s.replace('(claude|codex|agy|grok):', '(claude|codex|agy):')],
    ['tools/local-verification/qa-run.mjs', s => s.replace("['claude','codex','agy','grok']", "['claude','codex','agy']")],
    ['tools/local-verification/qa-execute.mjs', s => s.replace("['claude','codex','agy','grok']", "['claude','codex','agy']")],
    ['tools/local-verification/verify.mjs', s => s.replace("['claude', 'codex', 'agy', 'grok']", "['claude', 'codex', 'agy']")],
    ['tools/skill-eval-loop/qa-behavior-replay.mjs', s => s.replace('["claude", "codex", "agy", "grok"]', '["claude", "codex", "agy"]')],
    ['tools/dev-stop-hook.sh', s => s.replace(/\n\s*grok\)[^\n]+/, '')]
  ]
  for (const [file, mutate] of mutations) {
    const original = read(file)
    const changed = mutate(original)
    assert.notEqual(changed, original, `mutation did not change ${file}`)
    assert.throws(() => checkParity({ file, src: changed }), new RegExp(file.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')))
  }
})

test('a future provider explicitly mapped to none in adapter_for satisfies parity', () => {
  const withNone = read('tools/dev-stop-hook.sh').replace(
    '    agy) printf \'%s\' agy ;;',
    '    agy) printf \'%s\' none ;;'
  )
  assert.notEqual(withNone, read('tools/dev-stop-hook.sh'))
  checkParity({ file: 'tools/dev-stop-hook.sh', src: withNone })
})
