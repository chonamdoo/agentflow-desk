import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'

const order = ['focused','pair','property','mutation','model']
const heavy = new Set(['mutation','model'])
export const listPath = 'tools/local-verification/fixture-sensitive-paths.txt'
const fixtureSource = String.raw`(?:^|/)(?:__)?(?:fixtures?|mocks?|goldens?)(?:__)?/|(?:^|/)(?:__snapshots__|expected|testdata|test[-_]data)/|\.snap$|\.(?:golden|expected|fixture)\.\w+$`

export const catalogScreens = {
  'thread-approvals': ['approvals'],
  'popup-menus': ['menus'],
  'gallery-screens': ['gallery'],
  'account-badge': ['accountBadge'],
  'desktop-preview': ['desktopPreview'],
  'pm-work-tasks': ['pmWorkTasks'],
  'settings-about': ['aboutVersions','aboutHelp'],
  'settings-assist': ['suggestFollowup','readReply'],
  'settings-fork': ['forkConfirm'],
  'settings-limit-access': ['permissionScope','limitPolicy'],
  'settings-usage-time': ['usageTime']
}

const brandAssets = ['nara-logo.svg', 'provider-agy.png', 'provider-claude.png', 'provider-codex.webp', 'service-gmail.svg', 'service-slack.svg']
export const catalogFiles = [
  'docs/design/nara/design-system.html',
  ...brandAssets.map(name => 'docs/design/nara/gallery/images/'+name),
  ...[
    'menu-examples.js','model-handoff.js','status.js'
  ].map(file => `docs/design/nara/gallery/${file}`),
  'docs/design/nara/message-actions.css',
  'docs/design/nara/message-actions.js',
  ...[
    'catalog.css','catalog.js','feature-checks.js','index.js','layout.js','screens.js','specimens.js'
  ].map(file => `docs/design/nara/system/${file}`),
  ...[
    'account-flow.js','actions.css','actions.js','agent-skills.js','bot-face.js','bot-guidance.js',
    'bot-loop.js','bot-workspace.css','bot-workspace.js','button.js','completion.js','composer.js',
    'computer-access.css','computer-access.js','controls.css','controls.js','conversation-settings.js',
    'device-settings.js','dialog.js','flows.css','flows.js','form.js','group-members.js','improvement.js',
    'model-handoff.css','model-handoff.js','model-modes.css','model-modes.js','navigation-footer.js',
    'navigation.js','notification-save.js','preferences.js','project-review.js','project-study.js',
    'provider-logo.js','provider-setup.js','recovery.js','search.js','selection.css','selection.js',
    'sent-message.css','sent-message.js','settings-cases.js','settings-detail.css','settings-detail.js',
    'settings-row.js','shell.css','shell.js','sidebar.js','skill-access.js','skill-evaluation.js',
    'skill-evidence.js','skill-samples.js','skill-selection.js','study-data.js','study-plans.js',
    'surfaces.js','team-cases.js','team.css','team.js','text.css','text.js','thread-panel.js',
    'thread-tools.js','tool-approval.js','update-status.css','update-status.js','usage-status.css',
    'usage-status.js','voice-input.js'
  ].map(file => `docs/design/nara/system/components/${file}`),
  'docs/design/nara/system/tokens/components.js',
  'docs/design/nara/system/tokens/color.css',
  'docs/design/nara/system/tokens/type.css',
  'docs/design/nara/system/tokens/radius.css',
  'docs/design/nara/system/tokens/size.css',
  'docs/design/nara/system/tokens/motion.css',
  'docs/design/nara/system/tokens/shadow.css',
  'docs/design/nara/system/icons.js',
  'docs/design/nara/system/bots.js',
  'docs/design/nara/system/brand.js',
  'docs/design/nara/gallery/vendor/react.js',
  'docs/design/nara/gallery/vendor/lucide.js',
  'docs/design/nara/gallery/vendor/qrcode.js',
  'docs/design/nara/gallery/constants.js',
  'docs/design/nara/gallery/primitives.js',
  'docs/design/nara/gallery/details-a.js',
  'docs/design/nara/gallery/details-b.js',
  'docs/design/nara/gallery/steps-a.js',
  'docs/design/nara/gallery/steps-b.js',
  'docs/design/nara/gallery/steps-c.js',
  'docs/design/nara/gallery/steps-d.js',
  'docs/design/nara/gallery/mirror.js',
  'docs/design/nara/gallery/features.js',
  'docs/design/nara/gallery/sidebar.js',
  'docs/design/nara/gallery/thread.js',
  'docs/design/nara/gallery/usage.js',
  'docs/design/nara/gallery/settings.js',
  'docs/design/nara/gallery/bots.js',
  'docs/design/nara/gallery/dispatch.js',
  'docs/design/nara/gallery/app-shell.js',
  'docs/design/nara/gallery/phone-shell.js',
  'docs/design/nara/gallery/main.js',
  'docs/design/nara/gallery/styles/base.css',
  'docs/design/nara/gallery/styles/shell.css',
  'docs/design/nara/gallery/styles/settings.css',
  'docs/design/nara/gallery/styles/usage.css',
  'docs/design/nara/gallery/styles/phone.css',
  'docs/design/nara/gallery/styles/features.css',
  'docs/design/nara/gallery/styles/bots.css',
  'docs/design/nara/gallery/styles/details.css',
  'docs/design/nara/composer.css',
  'docs/design/nara/composer.js',
  'docs/design/nara/common-parts.css',
  'docs/design/nara/common-parts.js',
  'docs/design/nara/icons.js',
  'docs/design/nara/account-name.js',
  'docs/design/nara/onboarding.js',
  ...Object.keys(catalogScreens).flatMap(name => ['css','js'].map(ext => `docs/design/nara/${name}.${ext}`)),
  'docs/design/nara/check-feature-links.mjs',
  'docs/design/nara/index.html',
  'docs/design/nara/Nara-피처맵.html',
  'docs/design/nara/Nara-설정-비교.html'
]

const catalogStyles = catalogFiles.filter(path=>path.endsWith('.css')).map(path=>path.slice('docs/design/nara/'.length,-4))

export const table = {
  checks:{doc:[],copy:['focused'],code:['focused','pair'],guard:['focused','pair','mutation'],
    access:['focused','pair','property','mutation'],data:['focused','pair','property','mutation'],ordering:order,policy:order},
  structural:[
    ['policy',String.raw`^\.(?:claude/settings|codex/hooks|agents/hooks)\.json$`,null,''],
    ['policy',String.raw`^(?:tools|skills|\.github|\.agent-flow|app/scripts|design/SPEC|docs/adr|docs/qa)/|^server-rs/crates/af-(?:adr-lint|arch-lint|desk-tools|factory-eval|journey-runner|qa-node|review-gate|shadow-verifier|skill[\w-]*|tamper-verdict)/|(?:^|/)(?:AGENTS|REVIEW|CLAUDE|GEMINI|SECURITY|CODEOWNERS)(?:\.md)?$|-policy\.md$|(?:^|/)(?:package\.json|pnpm-[\w.-]+|biome\.jsonc?|Cargo\.(?:toml|lock)|rust-toolchain(?:\.toml)?|gradlew(?:\.bat)?|[\w.-]+\.gradle\.kts|gradle\.properties|Package\.(?:swift|resolved)|[\w.-]+\.config\.\w+|tsconfig[\w.-]*\.json|\.[\w.-]+)$|\.(?:lock|pbxproj|xcconfig|xcscheme|entitlements|plist)$`],
    ['policy',String.raw`^(?!(?:docs/)?evidence/).*\.(?:md|mdx|txt)$`,String.raw`\b(?:adrs?|polic(?:y|ies)|governance|compliance|security|rules?|guardrails?|runbooks?|playbooks?|instructions?|prompts?|contributing|codeowners|checklists?|verification|skills?|contracts?|specs?)\b`],
    ['guard',String.raw`^(?!(?:docs/)?evidence/)(?:.*/)?(?:tests?|\w*Tests?|e2e|__\w+__)/.*\.(?:md|mdx|txt)$`,null,''],
    ['code','^docs/design/nara/gallery/images/(?:'+brandAssets.map(name=>name.replace('.', '\\.')).join('|')+')$',null,''],
    ['doc',String.raw`^(?!app/docs/factory-loop\.md$)(?:docs|app/docs|app/changes|evidence)/.*\.(?:md|txt|png|jpe?g|svg|webp|gif)$|(?:^|/)(?:readme|changelog|third_party_notices)\.md$|^design/(?:design|research)\.md$`],
    ['guard',fixtureSource],
    ['code',String.raw`^docs/design/nara/(?:ui|${catalogStyles.join('|')})\.css$`,null,''],
    ['guard',String.raw`(?:^|/)(?:tests?|\w*Tests?|e2e|__\w+__)/|[._/-](?:test|spec)s?\.\w+$`,null,''],
    ['ordering',String.raw`^design/(?:model|anneal)/|\.tla$`],
    ['copy',String.raw`^(?:app|design|experiments|mobile)/.*\.(?:css|scss|png|jpe?g|svg|webp|gif|ico)$|(?:^|/)values(?:-[\w-]+)?/strings\.xml$|(?:^|/)(?:i18n|locales?|l10n)/[^/]+\.(?:json|ya?ml|strings|po)$|\.(?:xcstrings|strings)$`]
  ],
  product:String.raw`^(?:app|design|docs|evidence|experiments|mobile|native|server-rs)/.*\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|sql|py|sh|jsonl?|ya?ml|html|xml|md|txt|csv|tsv|lean|patch|toml)$`,
  risks:[
    ['access',String.raw`^server-rs/crates/af-(?:policy|vault|redact)/`,String.raw`\b(?:auth\w*|authori\w*|permi(?:t|ssion)\w*|polic(?:y|ies)|roles?|owners?|admin|acl|grant\w*|revo[kc]\w*|allow\w*|den(?:y|ied|ies)|forbid\w*|credential\w*|secret\w*|password\w*|tokens?|entitlement\w*|approv\w*|trust\w*|sandbox\w*|capabilit\w*|privileg\w*|log(?:in|out)|keychain|vault|redact\w*|manifest)\b`],
    ['data',String.raw`^server-rs/crates/af-(?:desk-db|protocol)/|(?:^|/)migrations?/|\.sql$|^app/apps/web/src/generated/`,String.raw`\b(?:pars(?:e|es|ed|er|ers|ing)|(?:de)?serializ\w*|(?:de|en)cod\w*|codecs?|schemas?|migrat\w*|persist\w*|storage|stores?|db|sql|sqlite|database|journal\w*|ledger\w*|replay\w*|checkpoint\w*|protocols?|contracts?|wire|json|archive\w*|records?|cache\w*|upsert\w*|transaction\w*|sanitiz\w*|validat\w*)\b`],
    ['ordering','^$',String.raw`\b(?:concurren\w*|mutex\w*|locks?|lock(?:ed|ing)|lease\w*|(?:en|de)?queue\w*|outbox|retr(?:y|ies)|backoff|sync\w*|synchroni\w*|reconcil\w*|dedup\w*|idempoten\w*|atomic\w*|semaphores?|race|claim\w*|ownership|epochs?|generations?|failover|reconnect\w*|sockets?|realtime|schedul\w*|runners?|workers?|streams?|stream\w*|heartbeat\w*|in flight)\b`]
  ]
}

const compile = (source, flags='i') => new RegExp(source,flags)
const structural = table.structural.map(([name,path,words,flags]) => [name,compile(path,flags),words && compile(words)])
const risks = table.risks.map(([name,path,words]) => [name,compile(path),compile(words)])
const product = compile(table.product)
export const fixturePath = path => compile(fixtureSource).test(path)
const appCode = /^(?:app|design|experiments|mobile|native|server-rs)\/.*\.(?:[cm]?[jt]sx?|rs|kts?|swift|java)$/
const digest = value => createHash('sha256').update(value).digest('hex')
export const ruleTableHash = digest(JSON.stringify(table))
export const words = path => path.normalize('NFKC').replace(/([a-z0-9])([A-Z])/g,'$1 $2').replace(/([A-Z])([A-Z][a-z])/g,'$1 $2')
  .replace(/[^a-z0-9]+/gi,' ').toLowerCase()
const named = name => typeof name==='string' && name.length<=4096 && /^(?!\/)[^\0-\x1f\x7f\ufffd\\]+$/.test(name) &&
  name.split('/').every(part => part && part!=='.' && part!=='..')

export function classify(path) {
  if (!named(path)) return ['hold']
  const spoken = words(path)
  const hit = structural.find(([,pattern,said]) => pattern.test(path) && (!said || said.test(spoken)))
  if (hit) return [hit[0]]
  if (!product.test(path)) return ['hold']
  const found = risks.filter(([,pattern,said]) => pattern.test(path) || said.test(spoken)).map(([name]) => name)
  return found.length ? found : ['code']
}

export const needsList = change => [change?.oldPath,change?.path].some(path => typeof path==='string' && appCode.test(path))

function assess(change, fixtures) {
  const {path,oldPath,status,oldMode,newMode} = change ?? {}
  if (!named(path) || (oldPath!=null && !named(oldPath))) return {hold:'invalid-path'}
  if (!/^(?:[AMD]|[RC]\d{0,3})$/.test(status ?? '')) return {hold:'unresolved-status'}
  if (/^[RC]/.test(status) && !oldPath) return {hold:'missing-old-path'}
  const modes = [oldMode,newMode]
  if (!modes.every(mode => /^(?:000000|100644|100755|120000|160000)$/.test(mode ?? ''))) return {hold:'unresolved-mode'}
  if (modes.some(mode => mode==='120000' || mode==='160000')) return {hold:'linked-content'}
  if (/^[MRC]/.test(status) && oldMode!==newMode) return {hold:'mode-change'}
  if (status==='A' && newMode==='100755') return {hold:'executable-added'}
  const paths = oldPath && oldPath!==path ? [oldPath,path] : [path]
  const signals = new Set()
  for (const each of paths) {
    const found = classify(each)
    if (found.includes('hold')) return {hold:'unclassified-path'}
    const open = found.every(name => ['doc','copy','code'].includes(name))
    if (open && appCode.test(each)) {
      if (!fixtures) return {hold:'fixture-list-unavailable'}
      if (fixtures.paths.has(each)) found.push('guard')
      else if (each===path && /^[ARC]/.test(status)) found.push('guard')
    }
    for (const name of found) signals.add(name)
  }
  return {signals:[...signals]}
}

export function planQa({changes,required=[],explicitQa=false,phase='final',fixtures=null}) {
  if (!Array.isArray(required) || !required.every(id => typeof id==='string')) throw new TypeError('invalid_required_checks')
  const chosen = new Set(), reasons = []
  let blocked = false
  const hold = reason => { blocked = true; reasons.push(reason) }
  if (explicitQa) { chosen.add('focused'); reasons.push('explicit-qa') }
  if (!Array.isArray(changes)) hold('missing-changes')
  else if (!changes.length && !explicitQa) hold('no-changes')
  else if (changes.length>most.changes) { chosen.add('focused'); hold('oversized-changes') }
  for (const [index,change] of (Array.isArray(changes) && changes.length<=most.changes ? changes : []).entries()) {
    const {signals=[],hold:reason} = assess(change,fixtures)
    const label = reason==='invalid-path' ? index : change.path
    if (reason) { hold(reason+':'+label); continue }
    for (const signal of signals) {
      reasons.push(signal+':'+label)
      for (const id of table.checks[signal]) chosen.add(id)
    }
  }
  if (phase==='fast' && !explicitQa) for (const id of heavy) if (chosen.delete(id)) reasons.push('deferred-to-final:'+id)
  const kept = [...new Set(required)]
  return {required:kept,extra:order.filter(id => chosen.has(id) && !kept.includes(id)),reasons:[...new Set(reasons)].sort(),blocked}
}

const canonical = /^[0-9a-f]{40}$/
const most = {changes:2000,bytes:8*1024*1024,list:4*1024*1024}

function makeGit(cwd, timeout) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
  Object.assign(env,{GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',LC_ALL:'C'})
  return (args, maxBuffer=most.bytes) => execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],
    {cwd,env,encoding:'utf8',timeout,maxBuffer,stdio:['ignore','pipe','pipe']})
}

const commitOf = (git, ref) => canonical.test(ref) ? ref : git(['rev-parse','--verify','--end-of-options',ref+'^{commit}']).trim()

export function gitChanges(base, head, cwd, {timeoutMs=90000,signal}={}) {
  if (signal?.aborted) throw new Error('shadow_interrupted')
  const git = makeGit(cwd,timeoutMs)
  const range = [commitOf(git,base),commitOf(git,head)]
  const output = git(['diff-tree','-r','--raw','-z','--find-renames=50%','--ignore-submodules=none',...range.map(id => id+'^{commit}'),'--'])
  const changes = []
  let at = 0
  const field = () => {
    const end = output.indexOf('\0',at)
    if (end<0) throw new Error('incomplete_changes')
    const value = output.slice(at,end)
    at = end+1
    return value
  }
  while (at<output.length) {
    const meta = field()
    if (!meta.startsWith(':')) throw new Error('incomplete_changes')
    const [oldMode,newMode,,,status] = meta.slice(1).split(' ')
    const oldPath = /^[RC]/.test(status) ? field() : undefined
    changes.push({path:field(),oldPath,status,oldMode,newMode})
  }
  if (signal?.aborted) throw new Error('shadow_interrupted')
  return changes
}

export function fixtureList(base, cwd, {timeoutMs=90000}={}) {
  const git = makeGit(cwd,timeoutMs)
  let text
  try { text = git(['cat-file','blob',commitOf(git,base)+':'+listPath],most.list) } catch { return null }
  const paths = text.split('\n').filter(Boolean)
  const sorted = paths.every((path,index) => named(path) && (index===0 || paths[index-1]<path))
  return sorted && (text==='' || text.endsWith('\n')) && !text.includes('\n\n') ? {paths:new Set(paths),sha256:digest(text)} : null
}
