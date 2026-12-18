import { execFileSync } from 'node:child_process'

const order = ['focused','pair','property','mutation','model']
const heavy = new Set(['mutation','model'])
const checks = {
  change:['focused'], condition:['focused','pair'], guard:['focused','pair','mutation'],
  access:['focused','pair','property','mutation'], data:['focused','pair','property','mutation'], ordering:order
}

const governing = /^(?:skills|\.[\w-]+|docs\/(?:adr|qa)|design\/spec)\/|(?:^|\/)(?:agents|claude|gemini|review|security|skill)\.md$|(?:^|\/)fixtures\//i
const ordinary = /^(?!app\/docs\/factory-loop\.md$)(?:docs|app\/docs|app\/changes|evidence)\/.*\.(?:md|txt|png|jpe?g|svg|webp|gif)$|(?:^|\/)(?:readme|changelog|third_party_notices)\.md$|^design\/(?:design|research)\.md$/i
const testing = /(?:^|\/)(?:tests?|\w*Tests?|e2e|golden|expected|__\w+__)\/|[._/-](?:test|spec)s?\.\w+$/
const verifying = /^(?:tools|deploy|design\/(?:model|anneal))\/|^server-rs\/crates\/af-(?:adr-lint|arch-lint|desk-tools|factory-eval|journey-runner|qa-node|review-gate|shadow-verifier|skill[\w-]*|tamper-verdict)\/|^server-rs\/.*(?:skill|instruction|prompt)/i
const configuring = /(?:^|\/)(?:\.[\w.-]+|package\.json|gradlew|[\w.-]*config[\w.-]*\.\w+|(?:biome|project)\.\w+|pnpm-[\w.-]+)$|\.(?:lock|toml|resolved|properties|gradle\.kts|pbxproj|xcconfig|xcscheme|entitlements|plist)$/i
const product = /^(?:app|design|docs|evidence|experiments|mobile|native|server-rs)\/.*\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|sql|py|sh|jsonl?|ya?ml|css|html|xml|md|txt|csv|tsv|lean|patch)$/i
const inlineTest = /\bmod tests\b|#\[(?:\w+::)?test\b/
const image = /^(?:app|design|experiments|mobile)\/.*\.(?:png|jpe?g|svg|webp|gif|ico)$/i
const screen = /\.(?:tsx|html)$|(?:^|\/)strings\.xml$|(?:^|\/)(?:ui|ui_components|components|views?|screens?|designsystem|gallery|i18n|agentflowfeatures|agentflowdesignsystem)\/|\/desk-gpui\/src\//i

const risks = {
  access:[/\b(?:auth(?!or(?!i))\w*|permi(?:t|ssion)\w*|polic(?:y|ies)|roles?|owners?|admin|acl|locked|grant\w*|revo(?:k|c)\w*|allow\w*|den(?:y|ied|ies)|forbid\w*|unauthori\w*|capabilit\w*|privileg\w*|credential\w*|secret\w*|password\w*|entitlement\w*|approv\w*|trust\w*|sandbox\w*|read only|view only|android manifest|can (?:write|edit|send|delete|manage|access|view|read|run|execute|invite|submit|control))\b/,
    /권한|승인|인증|거부|금지/],
  data:[/\b(?:pars(?:e|es|ed|er|ers|ing)|(?:de)?serializ\w*|(?:de|en)cod(?:e|es|ed|er|ers|ing)|codec|schemas?|migrat\w*|persist\w*|replay\w*|journal\w*|ledger\w*|checkpoint\w*|storage|sqlite|database|insert into|update \w+ set|delete from|upsert\w*|writ(?:e|es|er|ers|ing|ten)|mutat(?:e|es|ion|ions)|transaction\w*|savepoint|rollback|sanitiz\w*|redact\w*|validat\w*|protocol|contracts?|method (?:post|put|patch|delete))\b/,
    /저장|재생|기록|계약|파서/],
  ordering:[/\b(?:concurren\w*|mutex|(?:un)?lock(?:s|ing)?|locked (?:by|at|until)|lease\w*|(?:en|de)?queue\w*|outbox|retr(?:y|ies|ied|ying)|backoff|sync(?:s|ed|ing)?|synchroniz\w*|reconcil\w*|dedup\w*|idempoten\w*|atomic\w*|semaphore|race|claim\w*|ownership|owner (?:id|epoch|token)|(?:job|task|work|run|lease) owner|failover|reconnect\w*|stale|epoch|generations?|(?:realtime|web) socket|in flight|compare and (?:swap|set)|task group)\b/,
    /동시|소유권|재시도|동기화|잠금/]
}

const harmless = /(?:By|\b)[Rr]ole["']?\s*(?:[=:(]|[=!]==?)\s*["'](?:alert|alertdialog|assistant|button|checkbox|combobox|dialog|group|heading|img|link|list|listbox|listitem|log|menu|menuitem|navigation|none|option|presentation|progressbar|radio|radiogroup|region|row|separator|slider|status|switch|tab|table|tablist|tabpanel|textbox|toolbar|tooltip|tree|treeitem)["']|\bRole(?:\.|::)(?:Button|Check[Bb]ox|Dialog|DropdownList|Heading|Image|Link|RadioButton|Switch|Tab)\b|\b(?:std|tokio)::sync\b|\bSend \+ Sync\b|(?:File|Dir|dir|exec|exists|path|rename|rm|spawn|stat)Sync\b|\buseSyncExternalStore\b/g
const words = text => text.normalize('NFKC').replace(harmless,' ')
  .replace(/([a-z0-9])([A-Z])/g,'$1 $2').replace(/([A-Z])([A-Z][a-z])/g,'$1 $2')
  .replace(/[^a-z0-9가-힣]+/gi,' ').toLowerCase()

const display = /\bclassName="[^"{}$\\]{0,2000}"|"[^"{}$\\]{0,400}"|'[^'{}$\\]{0,400}'|>[^<>{}=;]{0,400}</g
const mask = line => line.replace(display,text => /^className|[가-힣]/.test(text) ? '§' : text).trim()
const behavioral = /==|!=|->|=>|§\s*:|\b(?:case|includes|contains|startsWith|endsWith|match|switch|when|has|get|test)\b/
const squash = text => text.replace(/\s+/g,'')
const unguarded = text => squash(text.replace(/\b(?:true|false|not|and|or)\b|[<>=!&|]/g,''))

function inspect(patch) {
  const cut = patch.startsWith('@@ ') ? 0 : patch.indexOf('\n@@ ') + 1
  const bare = !patch.startsWith('diff --git ')
  const head = cut || bare ? patch.slice(0,cut) : patch
  const body = cut || bare ? patch.slice(cut) : ''
  const pick = sign => body.split('\n').filter(line => line.startsWith(sign)).map(line => line.slice(1))
  return {head,body,removed:pick('-'),added:pick('+')}
}

function same(removed, added, view) {
  return removed.length>0 && removed.map(view).join('\n')===added.map(view).join('\n')
}

function displayOnly(path, {removed,added}) {
  return screen.test(path) && same(removed,added,mask) && !removed.concat(added).some(line => behavioral.test(mask(line)))
}

function unresolved({path,oldPath,status,patch,context}) {
  const named = name => typeof name==='string' && /^(?!\/)[^\0-\x1f\x7f\ufffd\\]+$/.test(name) &&
    name.split('/').every(part => part && part!=='.' && part!=='..')
  if (!named(path) || (oldPath!=null && !named(oldPath))) return 'invalid-path'
  if (!/^(?:[AMD]|[RC]\d{0,3}|added|modified|deleted|renamed|copied)$/.test(status)) return 'unresolved-status'
  if (/^[RC]|^renamed|^copied/.test(status) && !oldPath) return 'missing-old-path'
  if (typeof patch!=='string' || !patch) return 'missing-patch'
  if (context!=null && typeof context!=='string') return 'invalid-context'
}

function kind(path) {
  if (governing.test(path)) return 'guard'
  if (ordinary.test(path)) return 'doc'
  if (testing.test(path) || verifying.test(path) || configuring.test(path)) return 'guard'
  if (image.test(path)) return 'image'
  return product.test(path) ? 'product' : 'unknown'
}

function assess(change) {
  const invalid = unresolved(change ?? {})
  if (invalid) return {signals:['change'],hold:invalid}
  const {path,oldPath,patch,context} = change
  const paths = oldPath && oldPath!==path ? [oldPath,path] : [path]
  const kinds = new Set(paths.map(kind))
  const edit = inspect(patch)
  const opaque = /^(?:Binary files |GIT binary patch)/m.test(edit.head) && !paths.every(name => /\.(?:png|jpe?g|webp|gif|ico)$/i.test(name))
  const hold = /^(?:(?:old|new|new file|deleted file) mode|index \S+) (?:120000|160000)$/m.test(edit.head) ? 'linked-content'
    : opaque ? 'binary-content' : kinds.has('unknown') ? 'unclassified-path' : undefined
  if (!hold && [...kinds].every(name => name==='doc')) return {signals:[]}
  const signals = ['change']
  if (kinds.has('guard') || inlineTest.test(edit.body)) signals.push('guard')
  if (/^design\/model\//.test(path) || /^design\/model\//.test(oldPath ?? '')) signals.push('ordering')
  if (paths.every(name => /\.css$/i.test(name)) || (!oldPath && displayOnly(path,edit))) return {signals,hold}
  if (same(edit.removed,edit.added,unguarded) && !same(edit.removed,edit.added,squash)) signals.push('condition')
  const prose = paths.every(name => /\.md$/i.test(name))
  const code = prose ? edit.removed.concat(edit.added).join('\n') : edit.body.replace(/[가-힣]+/g,' ')
  const text = words([...paths,code,context ?? ''].join('\n'))
  const modeled = !paths.every(name => testing.test(name))
  for (const [signal,patterns] of Object.entries(risks))
    if ((signal!=='ordering' || modeled) && patterns.some(pattern => pattern.test(text))) signals.push(signal)
  return {signals,hold}
}

const strings = value => Array.isArray(value) && value.every(item => typeof item==='string' && item)

export function planQa({changes,required=[],explicitQa=false,phase='final'}) {
  if (!strings(required)) throw new TypeError('invalid_required_checks')
  const chosen = new Set()
  const reasons = []
  let blocked = false
  const hold = reason => { blocked = true; reasons.push(reason) }
  if (explicitQa) {
    chosen.add('focused')
    reasons.push('explicit-qa')
  }
  if (!Array.isArray(changes)) hold('missing-changes')
  else if (!changes.length && !explicitQa) hold('no-changes')
  for (const [index,change] of (Array.isArray(changes) ? changes : []).entries()) {
    const {signals,hold:reason} = assess(change)
    const label = reason==='invalid-path' ? index : change?.path
    if (reason) hold(reason+':'+label)
    if (!signals.length) reasons.push('ordinary-doc:'+label)
    for (const signal of signals) {
      reasons.push(signal+':'+label)
      for (const id of checks[signal]) chosen.add(id)
    }
  }
  if (phase==='fast' && !explicitQa) for (const id of heavy)
    if (chosen.delete(id)) reasons.push('deferred-to-final:'+id)
  const kept = [...new Set(required)]
  return {required:kept,extra:order.filter(id => chosen.has(id) && !kept.includes(id)),reasons:[...new Set(reasons)].sort(),blocked}
}

export function gitChanges(base, head, cwd) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
  Object.assign(env,{GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',LC_ALL:'C'})
  const git = (...args) => execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],
    {cwd,env,encoding:'utf8',timeout:90000,maxBuffer:64*1024*1024,stdio:['ignore','pipe','pipe']})
  const commit = ref => git('rev-parse','--verify','--end-of-options',ref+'^{commit}').trim()
  const range = [commit(base),commit(head),'--']
  const diff = (...args) => git('diff-tree','-r','--find-renames=50%','--ignore-submodules=none',...args,...range)
  const fields = diff('--raw','-z').split('\0')
  const sections = ('\n'+diff('-p')).split('\ndiff --git ').slice(1).map(text => 'diff --git '+text)
  const changes = []
  for (let i=0;i<fields.length-1;) {
    const status = fields[i++].split(' ').at(-1)
    const oldPath = /^[RC]/.test(status) ? fields[i++] : undefined
    const path = fields[i++]
    const patch = sections.splice(0,status==='T' ? 2 : 1).join('\n')
    changes.push({path,oldPath,status,patch})
  }
  if (sections.length || changes.some(change => !change.patch)) throw new Error('incomplete_patch')
  return changes
}
