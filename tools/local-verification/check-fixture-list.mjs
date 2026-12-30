import { execFileSync } from 'node:child_process'
import { readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { dirname, join, posix } from 'node:path'
import { fileURLToPath } from 'node:url'
import { classify, fixturePath, listPath } from './qa-scope.mjs'

const here = fileURLToPath(import.meta.url)
const code = /^app\/.*\.[cm]?[jt]sx?$/
const native = /^(?:design|experiments|mobile|native|server-rs)\/.*\.(?:rs|kts?|swift|java)$/
const mentions = /\bfixtures?\b|\bgoldens?\b|\bexpected\/|\btest[-_]?data\b|__snapshots__/i
const mutations = 'tools/verify-property-mutations.sh'
const externalFixtureTargets = {
  'design/fixtures/decision-cards/conversation-ref/01-quote-verification.json': [
    'server-rs/crates/af-desk-server/src/conversation_grounding.rs',
    'server-rs/crates/af-desk-server/src/decision_grounding.rs'
  ]
}
const extensions = ['','.ts','.tsx','.js','.jsx','.mjs','.cjs','.mts','.cts','.json','/index.ts','/index.tsx','/index.js','/index.jsx','/index.mjs']
const specifiers = /\b(?:import|export)\s+(?:type\s+)?(?:[^'"`;]*?\bfrom\s*)?['"]([^'"\n]+)['"]|\b(?:import|require|(?:vi|jest)\.(?:mock|doMock|unmock|importActual|importMock|requireActual))\s*\(\s*['"]([^'"\n]+)['"]/g
const opaque = /\bimport\s*\(\s*[^'"\s)]|\brequire\s*\(\s*[^'"\s)]|import\.meta\.glob|['"`][^'"`\n]*(?:^|[/\\])(?:__)?(?:fixtures?|goldens?)(?:__)?[/\\]/
const open = path => classify(path).every(name => ['doc','copy','code'].includes(name))
const covered = path => classify(path).some(name => name==='guard' || name==='policy')

export function generate(root) {
  const files = execFileSync('git',['-C',root,'ls-files','-z'],{encoding:'utf8',maxBuffer:64*1024*1024}).split('\0').filter(Boolean)
  const tracked = new Set(files)
  const packages = files.filter(path => /^app\/(?:packages|apps)\/[^/]+\/package\.json$/.test(path))
    .map(path => [JSON.parse(readFileSync(join(root,path),'utf8')).name,dirname(path)+'/']).filter(([name]) => typeof name==='string' && name)
  const packageTargets = new Map()
  const resolve = (from, spec) => {
    const bare = spec.split('?')[0]
    const base = bare.startsWith('.') ? posix.normalize(posix.join(posix.dirname(from),bare))
      : bare.startsWith('@/') ? 'app/apps/web/src/'+bare.slice(2) : null
    if (base===null) {
      const owner = packages.find(([name]) => bare===name || bare.startsWith(name+'/'))
      if (!owner) return []
      const inner = bare.slice(owner[0].length+1)
      const exact = inner && ['','src/'].flatMap(lead => extensions.map(ending => owner[1]+lead+inner+ending)).find(path => tracked.has(path))
      if (exact) return [exact]
      const prefix = owner[1]
      if (!packageTargets.has(prefix)) packageTargets.set(prefix,files.filter(path => path.startsWith(prefix) && !covered(path)))
      return packageTargets.get(prefix)
    }
    const found = extensions.map(ending => base+ending).find(path => tracked.has(path))
    return found ? [found] : null
  }
  const importers = new Map(), touched = new Set()
  for (const path of files.filter(path => code.test(path))) {
    const text = readFileSync(join(root,path),'utf8')
    if (opaque.test(text)) touched.add(path)
    for (const match of text.matchAll(specifiers)) {
      const targets = resolve(path,match[1] ?? match[2])
      if (targets===null) { touched.add(path); continue }
      for (const target of targets) importers.set(target,(importers.get(target) ?? new Set()).add(path))
    }
  }
  const listed = new Set(), seen = new Set()
  const queue = files.filter(path => path.startsWith('app/') && fixturePath(path))
  const enter = path => {
    if (!seen.has(path)) seen.add(path) && (open(path) ? listed.add(path) : covered(path) && queue.push(path))
  }
  for (const path of touched) enter(path)
  while (queue.length) for (const importer of importers.get(queue.pop()) ?? []) enter(importer)
  for (const path of files.filter(path => native.test(path) && open(path)))
    if (mentions.test(readFileSync(join(root,path),'utf8'))) listed.add(path)
  const registry = tracked.has(mutations) ? readFileSync(join(root,mutations),'utf8') : ''
  const values = Object.fromEntries([...registry.matchAll(/^(\w+)=([\w./-]+)$/gm)].map(([,name,value]) => [name,value]))
  for (const path of [...registry.matchAll(/^mutation M\d+ "([^"]+)"/gm)].map(([,target]) => target.replace(/\$(\w+)/g,(_,name) => values[name] ?? '\0')))
    if (open(path)) listed.add(path)
  for (const targets of Object.values(externalFixtureTargets))
    for (const path of targets)
      if (open(path)) listed.add(path)
  return [...listed].filter(path => tracked.has(path) && (code.test(path) || native.test(path))).sort()
}

export function compare(root) {
  const expected = generate(root)
  let text = ''
  try { text = readFileSync(join(root,listPath),'utf8') } catch { return {expected,problems:['missing-list']} }
  const actual = text ? text.split('\n') : []
  const problems = text && !text.endsWith('\n') ? ['missing-final-newline'] : []
  if (text.endsWith('\n')) actual.pop()
  actual.forEach((path,index) => {
    if (!path) problems.push('blank-line:'+(index+1))
    else if (index>0 && actual[index-1]>=path) problems.push('unsorted-or-duplicate:'+path)
  })
  const have = new Set(actual)
  for (const path of expected) if (!have.has(path)) problems.push('missing:'+path)
  for (const path of have) if (path && !expected.includes(path)) problems.push('stale:'+path)
  return {expected,problems}
}

function main(args, root) {
  if (args[0]==='--write') {
    const expected = generate(root)
    writeFileSync(join(root,listPath),expected.map(path => path+'\n').join(''))
    return {written:expected.length}
  }
  if (args.length && args[0]!=='--check') throw new Error('expected_check_or_write')
  const {expected,problems} = compare(root)
  if (problems.length) {
    console.error(problems.slice(0,50).join('\n')+'\nrun node tools/local-verification/check-fixture-list.mjs --write and review the list')
    process.exitCode = 1
  }
  return {listed:expected.length,problems:problems.length}
}

if (process.argv[1] && realpathSync(process.argv[1])===here) {
  const root = execFileSync('git',['-C',dirname(here),'rev-parse','--show-toplevel'],{encoding:'utf8'}).trim()
  try { console.log(JSON.stringify(main(process.argv.slice(2),root))) }
  catch(error) { console.error(/^[a-z_]+$/.test(error.message) ? error.message : 'fixture_list_failed'); process.exitCode = 1 }
}
