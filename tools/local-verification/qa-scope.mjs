import { execFileSync } from 'node:child_process'

const order = ['focused','pair','property','mutation','model']
const heavy = new Set(['mutation','model'])
const checks = {
  change:['focused'], condition:['focused','pair'], guard:['focused','pair','mutation'],
  access:['focused','pair','property','mutation'], data:['focused','pair','property','mutation'], ordering:order
}

const governing = /^(?:\.[\w-]+|docs\/qa|design\/spec)\/|(?:^|\/)(?:skills|adrs?|polic(?:y|ies)|governance|fixtures)\/|(?:^|\/)(?:agents|claude|gemini|review|security|skill)\.md$/i
const ruling = /\b(?:adrs?|polic(?:y|ies)|governance|compliance|security|rules?|guardrails?|runbooks?|playbooks?|instructions?|prompts?|contributing|codeowners|checklists?|verification)\b/
const archived = /^(?:docs\/)?evidence\//i
const ordinary = /^(?!app\/docs\/factory-loop\.md$)(?:docs|app\/docs|app\/changes|evidence)\/.*\.(?:md|txt|png|jpe?g|svg|webp|gif)$|(?:^|\/)(?:readme|changelog|third_party_notices)\.md$|^design\/(?:design|research)\.md$/i
const testing = /(?:^|\/)(?:tests?|\w*Tests?|e2e|golden|expected|__\w+__)\/|[._/-](?:test|spec)s?\.\w+$/
const verifying = /^(?:tools|deploy|design\/(?:model|anneal))\/|^server-rs\/crates\/af-(?:adr-lint|arch-lint|desk-tools|factory-eval|journey-runner|qa-node|review-gate|shadow-verifier|skill[\w-]*|tamper-verdict)\/|^server-rs\/.*(?:skill|instruction|prompt)/i
const configuring = /(?:^|\/)(?:\.[\w.-]+|package\.json|gradlew|[\w.-]*config[\w.-]*\.\w+|(?:biome|project)\.\w+|pnpm-[\w.-]+)$|\.(?:lock|toml|resolved|properties|gradle\.kts|pbxproj|xcconfig|xcscheme|entitlements|plist)$/i
const product = /^(?:app|design|docs|evidence|experiments|mobile|native|server-rs)\/.*\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|sql|py|sh|jsonl?|ya?ml|css|html|xml|md|txt|csv|tsv|lean|patch)$/i
const inlineTest = /\bmod tests\b|#\[(?:\w+::)?test\b/
const image = /^(?:app|design|experiments|mobile)\/.*\.(?:png|jpe?g|svg|webp|gif|ico)$/i
const source = /\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|py)$/
const rigid = /\.(?:py|ya?ml|lean)$/i
const reflowed = /\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|html|xml|css|jsonl?)$/i
const families = [['rs'],['ts','tsx','js','jsx','mjs','cjs','mts','cts'],['kt','kts','java'],['swift'],['py']]
const screen = /\.(?:tsx|html)$|(?:^|\/)strings\.xml$|(?:^|\/)(?:ui|ui_components|components|views?|screens?|designsystem|gallery|i18n|agentflowfeatures|agentflowdesignsystem)\/|\/desk-gpui\/src\//i

const risks = {
  access:[/\b(?:auth(?!or(?!i))\w*|permi(?:t|ssion)\w*|polic(?:y|ies)|roles?|owners?|admin|acl|locked|grant\w*|revo(?:k|c)\w*|allow\w*|den(?:y|ied|ies)|forbid\w*|unauthori\w*|capabilit\w*|privileg\w*|credential\w*|secret\w*|password\w*|entitlement\w*|approv\w*|trust\w*|sandbox\w*|read only|view only|android manifest|can (?:write|edit|send|delete|manage|access|view|read|run|execute|invite|submit|control))\b/,
    /권한|승인|인증|거부|금지/],
  data:[/\b(?:pars(?:e|es|ed|er|ers|ing)|(?:de)?serializ\w*|(?:de|en)cod(?:e|es|ed|er|ers|ing)|codec|schemas?|migrat\w*|persist\w*|replay\w*|journal\w*|ledger\w*|checkpoint\w*|storage|sqlite|database|insert into|update \w+ set|delete from|upsert\w*|writ(?:e|es|er|ers|ing|ten)|mutat(?:e|es|ion|ions)|transaction\w*|savepoint|rollback|sanitiz\w*|redact\w*|validat\w*|protocol|contracts?|method (?:post|put|patch|delete))\b/,
    /저장|재생|기록|계약|파서/]
}

const sequenced = /\b(?:concurren\w*|mutex|(?:un)?lock(?:s|ing)?|locked (?:by|at|until)|lease\w*|(?:en|de)?queue\w*|outbox|retr(?:y|ies|ied|ying)|backoff|sync(?:s|ed|ing)?|synchroniz\w*|reconcil\w*|dedup\w*|idempoten\w*|atomic\w*|volatile|semaphore|race|failover|reconnect\w*|stale|(?:realtime|web) socket|in flight|compare (?:exchange|and (?:swap|set|exchange))|fetch (?:add|sub|xor|nand|max|min|update)|(?:increment|decrement|add|update) and get|get and (?:increment|decrement|add|update|set)|(?:memory order|ordering) (?:relaxed|acquir\w*|releas\w*|acq rel|seq cst|sequentially consistent)|seq cst|acq rel|task group)\b|동시|재시도|동기화|잠금/
const identity = /\b(?:claim\w*|ownership|owner (?:id|epoch|token)|(?:job|task|work|run) owner|epochs?|generations?)\b|소유권/
const parsing = /\b(?:pars(?:e|es|ed|er|ers|ing)|decod(?:e|es|ed|er|ers|ing)|deserializ\w*|codec)\b/
const handover = /\b(?:acquir\w*|releas\w*|transfer\w*|take ?over|steal\w*|expir\w*|heartbeat\w*|renew\w*|until|swap\w*|submit\w*|dispatch\w*|advanc\w*|increment\w*|persist\w*|insert\w*|updat\w*|writ(?:e|es|ing|ten)|sav(?:e|es|ing)|claim (?:next|job|task|run|work))\b/
const turn = '(?:epochs?|gen|generations?|seq|seqno|sequence|revision|rev)'
const compared = new RegExp(`\\b${turn}\\b(?: \\w+){0,2} ?(?:[!=]==?|[<>]=?) ?[a-z]|(?:[!=]==?|[<>]=?) ?(?:\\w+ ){0,4}${turn}\\b`)

const harmless = /(?:By|\b)[Rr]ole["']?\s*(?:[=:(]|[=!]==?)\s*["'](?:alert|alertdialog|assistant|button|checkbox|combobox|dialog|group|heading|img|link|list|listbox|listitem|log|menu|menuitem|navigation|none|option|presentation|progressbar|radio|radiogroup|region|row|separator|slider|status|switch|tab|table|tablist|tabpanel|textbox|toolbar|tooltip|tree|treeitem)["']|\bRole(?:\.|::)(?:Button|Check[Bb]ox|Dialog|DropdownList|Heading|Image|Link|RadioButton|Switch|Tab)\b|\b(?:std|tokio)::sync\b|\bSend \+ Sync\b|(?:File|Dir|dir|exec|exists|path|rename|rm|spawn|stat)Sync\b|\buseSyncExternalStore\b/g
const words = text => text.normalize('NFKC').replace(harmless,' ')
  .replace(/([a-z0-9])([A-Z])/g,'$1 $2').replace(/([A-Z])([A-Z][a-z])/g,'$1 $2')
  .replace(/[^a-z0-9가-힣]+/gi,' ').toLowerCase()

const operators = text => text.replace(/[-=]>/g,'\n').replace(/<\/?[\w&'(:[](?:(?!&&|\|\|)[^<>\n]){0,200}>(?!=)/g,'\n')
  .replace(/\(\)/g,'').replace(/[(){};,]/g,'\n')
  .replace(/([a-z0-9])([A-Z])/g,'$1 $2').replace(/[^a-z0-9<>=!\n]+/gi,' ').toLowerCase()

const ordered = (text, raw) => sequenced.test(text) || compared.test(operators(raw)) ||
  (identity.test(text) && (!parsing.test(text) || handover.test(text)))

const literal = /\bclassName="[^"{}$\\]{0,2000}"|"[^"{}$\\\n]{0,400}"|'[^'{}$\\\n]{0,400}'|>[^<>{}=;"'`&|]{0,400}<(?=[/A-Za-z])/g
const attribute = /\s(?:aria-(?:label|description)|alt|title|placeholder|label|description|subtitle|caption|tooltip|hint)=$/
const caption = /(?:\bcontentDescription\s*=|\b(?:label|title|subtitle|description|placeholder|caption|tooltip|hint|text)["']?\s*:)\s*$/
const rendering = /^(?:Text|Label|Button|Toggle|Section|TextField|SecureField|Picker|Label::new|child|label|tooltip|placeholder|navigationTitle|accessibility(?:Label|Hint|Value)|help|toast|showToast|showSnackbar)$/
const reporting = /^(?:|return|\w*(?:Error|Exception)|error|warn|info|debug|log|print(?:ln)?|eprintln|format|panic|bail|anyhow|expect|(?:with_)?context|describe|it|test|json|Some|Ok|Err|(?:Shared)?String::from|push(?:_str)?|remember|mutableStateOf|useState)$/
const markup = /\.(?:tsx|html|xml)$/i
const dictionary = /(?:^|\/)i18n\//i

function callee(text, end) {
  let depth = 0
  for (let i=end-1;i>=Math.max(0,end-300);i--) {
    if (text[i]===')') depth++
    else if (text[i]==='(' && depth--===0) return /((?:\w+::)*[\w$]+)?!?\s*$/.exec(text.slice(Math.max(0,i-80),i))[1] ?? ''
  }
  return ''
}

const tagged = /^<(?:\/|\/?[A-Za-z](?:[^&|;()?,=]|=\s*["'{])*)?$/

function closesTag(text, at) {
  const outer = []
  let depth = 0
  for (let i=at-1;i>=Math.max(0,at-2000);i--) {
    if (text[i]==='}') depth++
    else if (text[i]==='{' && depth--===0) return false
    else if (!depth && text[i]==='>') return false
    if (!depth) outer.push(text[i])
    if (!depth && text[i]==='<') return tagged.test(outer.reverse().join('').replace(/"[^"]*"|'[^']*'/g,'""'))
  }
  return false
}

function rendered(path, found, at, text) {
  if (found.startsWith('className')) return true
  if (found.startsWith('>')) return markup.test(path) && !/\w\(|\/[/*]/.test(found) && closesTag(text,at)
  const before = text.slice(Math.max(0,at-80),at)
  if (markup.test(path) && attribute.test(before)) return true
  const name = callee(text,at)
  if (name && !rendering.test(name)) return false
  return name ? /\(\s*(?:text\s*=\s*|verbatim:\s*)?$/.test(before) : caption.test(before) || (dictionary.test(path) && /:\s*$/.test(before))
}

const mask = (path, text) => text.replace(literal,(found,at,whole) =>
  (found.startsWith('className') || /[가-힣]/.test(found)) && rendered(path,found,at,whole) ? '§'+found.replace(/[^\n]+/g,'') : found)
const behavioral = /==|!=|->|=>|§\s*:|\b(?:case|includes|contains|startsWith|endsWith|match|switch|when|has|get|test)\b/
const modifiers = '(?:(?:export|default|declare|pub(?:\\([^)]{0,40}\\))?|public|private|protected|internal|fileprivate|open|override|static|final|abstract|async|suspend|inline|operator|unsafe|const|mutating|nonisolated|readonly|@\\w+)\\s+)*'
const squash = text => text.replace(/\s+/g,'')
const unguarded = text => squash(text.replace(/\b(?:true|false|not|and|or)\b|[<>=!&|]/g,''))

const definitions = [
  new RegExp(`^\\s*${modifiers}(?:fn|function\\*?|func|fun|def)\\s+(?:<[^>]{0,80}>\\s*)?(?:\\w+\\.)?([A-Za-z_$][\\w$]*)`),
  new RegExp(`^\\s*${modifiers}(?:var|val)\\s+([A-Za-z_$][\\w$]*)[^=]{0,120}(?:\\{$|\\bget\\(\\))`),
  new RegExp(`^${modifiers}(?:const|let|var|val|static)\\s+(?:mut\\s+)?([A-Za-z_$][\\w$]*)`),
  new RegExp(`^\\s+${modifiers}(?!(?:if|for|while|switch|catch|return|function|when|else|match|with|super|synchronized)\\b)(?:[\\w<>\\[\\], ]{1,80}\\s)?([A-Za-z_$][\\w$]*)\\([^;]{0,300}\\)\\s*(?::[^={]{1,120})?\\{$`)
]

function defined(path, line) {
  const text = line.slice(0,500).trimEnd()
  for (const [index,pattern] of definitions.entries()) {
    const name = (index<3 || /\.(?:[cm]?[jt]sx?|java)$/.test(path)) && pattern.exec(text)?.[1]
    if (name) return name
  }
}

const suite = /^(?:pub )?mod tests\b/
const item = /^(?:pub(?:\([^)]*\))? )?(?:async |unsafe )?(?:mod|fn|impl|struct|enum|trait|use|const|static|type)\b/

function scopes(path, lines, title='') {
  const stack = title ? [{indent:0,name:defined(path,title),top:title}] : []
  let tests = suite.test(title)
  return lines.map(line => {
    const indent = line.search(/\S/)
    if (indent===0 && item.test(line)) tests = suite.test(line)
    if (indent<0) return {...stack.at(-1),tests}
    const closing = /^\s*[)\]}]/.test(line)
    while (stack.length && (closing ? stack.at(-1).indent>indent : stack.at(-1).indent>=indent)) stack.pop()
    const outer = stack.at(-1)
    if (closing) return {...outer,tests}
    const scope = {indent,name:defined(path,line) ?? outer?.name,top:outer?.top ?? line,tests}
    stack.push(scope)
    return scope
  })
}

function sections(body) {
  const found = [{start:NaN,title:'',rows:[]}]
  for (const line of body.split('\n')) {
    const header = line.startsWith('@@') && /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)/.exec(line)
    if (line.startsWith('@@')) found.push({start:header ? Math.min(header[1],header[2]) : NaN,title:header ? header[3] : '',rows:[]})
    else if (/^[ +-]/.test(line)) found.at(-1).rows.push({sign:line[0],text:line.slice(1)})
  }
  return found.filter(({rows}) => rows.length)
}

function inspect(path, patch) {
  const cut = patch.startsWith('@@ ') ? 0 : patch.indexOf('\n@@ ') + 1
  const bare = !patch.startsWith('diff --git ')
  const head = cut || bare ? patch.slice(0,cut) : patch
  const hunks = sections(cut || bare ? patch.slice(cut) : '')
  const pick = sign => hunks.flatMap(({rows}) => rows.filter(row => row.sign===sign).map(row => row.text))
  return {head,hunks,removed:pick('-'),added:pick('+')}
}

const side = ({rows}, sign) => rows.filter(row => row.sign===' ' || row.sign===sign)

function surroundings(path, {hunks}) {
  const text = [], symbols = new Set()
  let tests = false, unresolved = false
  for (const hunk of hunks) {
    const near = new Set()
    hunk.rows.forEach(({sign},index) => {
      if (sign!==' ') for (let i=Math.max(0,index-3);i<=index+3 && i<hunk.rows.length;i++) near.add(i)
    })
    if (near.has(0)) text.push(hunk.title)
    for (const index of [...near].sort((a,b) => a-b)) text.push(hunk.rows[index].text)
    if (source.test(path)) for (const sign of '-+') {
      const rows = side(hunk,sign)
      scopes(path,rows.map(row => row.text),hunk.title).forEach((scope,index) => {
        if (rows[index].sign===' ' || !rows[index].text.trim()) return
        if (scope.name) symbols.add(scope.name)
        else unresolved = true
        if (scope.top) text.push(scope.top)
        tests ||= scope.tests
      })
    }
  }
  return {text:[...new Set(text),...(testing.test(path) ? [] : symbols)].join('\n'),symbols:[...symbols],tests,unresolved}
}

function same(removed, added, view) {
  return removed.length>0 && removed.map(view).join('\n')===added.map(view).join('\n')
}

function shown(path, hunk, sign) {
  const rows = side(hunk,sign)
  const lines = mask(path,rows.map(row => row.text).join('\n')).split('\n').map(line => reflowed.test(path) ? line.trim() : line)
  return {lines,changed:lines.filter((_,index) => rows[index]?.sign===sign)}
}

const reindented = (path, {removed,added}) => rigid.test(path) &&
  same(removed,added,line => line.trim()) && !same(removed,added,line => line.trimEnd())

function displayOnly(path, {hunks,removed}) {
  return screen.test(path) && removed.length>0 && hunks.every(hunk => {
    const [before,after] = ['-','+'].map(sign => shown(path,hunk,sign))
    return before.lines.join('\n')===after.lines.join('\n') && !before.changed.concat(after.changed).some(line => behavioral.test(line))
  })
}

function argued(path, hunk, sign) {
  const text = side(hunk,sign).map(row => row.text).join('\n')
  const found = [...text.matchAll(literal)].filter(([value]) => /^["'].*[가-힣]/.test(value))
    .filter(({0:value,index}) => !rendered(path,value,index,text))
    .map(({0:value,index}) => ({value,name:/[!=]==?\s*$/.test(text.slice(Math.max(0,index-8),index)) ? '==' : callee(text,index)}))
    .filter(({name}) => !reporting.test(name))
  return [found.map(({name}) => name).join('\n'),found.map(({value}) => value).join('\n')]
}

function reargued(path, {hunks}) {
  return screen.test(path) && hunks.some(hunk => {
    const [[names,values],[laterNames,laterValues]] = ['-','+'].map(sign => argued(path,hunk,sign))
    return names===laterNames && values!==laterValues
  })
}

const hinted = /fixture|golden|expected|test[-_]?data|__snapshots__/i
const dataFolder = '(?:(?:__)?(?:fixtures?|goldens?)(?:__)?|__snapshots__|expected|test[-_]?data)'
const dataPath = new RegExp('(?:^|/)'+dataFolder+'/|/'+dataFolder+'$|/(?:[\\w-]+[.-])?fixtures?(?:[.-][\\w.-]+)?$|\\.(?:golden|expected|fixture)\\.(?:jsonl?|txt|ya?ml|csv|html|png)$|\\.snap$','i')
const dataName = /\bfixtures?\b|\b(?:goldens?|test ?data)(?:::|\.)|\bexpected::/i
const wired = /\.(?:rs|[cm]?[jt]sx?|kts?|java|swift|py|sh|jsonl?|ya?ml)$/i
const imports = [
  /\bimport\s(?<names>[^'";]{1,2000}?)\sfrom\s*["'](?<path>[^"'\n]{1,400})["']/g,
  /\b(?:const|let|var)\s(?<names>[^=;]{1,400}?)=\s*(?:await\s+import|require)\(\s*["'](?<path>[^"'\n]{1,400})["']/g,
  /^[ \t]*from\s+(?<module>[\w.]{1,400})\s+import\s+(?<names>\([^)]{1,2000}\)|[^\n]{1,400})/gm,
  /^[ \t]*import\s+(?:static\s+)?(?<module>[\w.]{1,400})\.(?<names>\w+(?:\s+as\s+\w+)?)/gm,
  /\b(?<module>(?:fixtures?|goldens?|test_?data|expected)::)(?<names>[\w:]{0,200}(?:\{(?:[^{};]|\{[^{};]{0,400}\}){0,2000}\})?(?:\s+as\s+\w+)?)(?=[\s,}]*;|,)/g
]
const unnamed = new Set(['as','type','default','self','super','crate'])
const sentence = /^\s*(?!(?:await|case|default|export|import|new|return|throw|typeof|yield)\b)[\w.'’]+(?: [\w'’][\w.,'’!?/-]*)+\s*$/
const textual = />[^<>{}=;"'\x60()&|]{0,400}<(?=[/A-Za-z])/g
const spelled = name => name.replace(/([a-z0-9])([A-Z])/g,'$1 $2').replace(/[_$]+/g,' ')

const tokens = path => new RegExp([
  /\/\*.*?(?:\*\/|$)/, /(?<!\S)\/\/.*/, /^\s*\*(?:\s.*|\/|$)/, ...(/\.(?:py|sh|ya?ml)$/i.test(path) ? [/(?<!\S)#.*/] : []),
  /(?<!\\)"(?:[^"\\]|\\.)*"/, /\x60[^\x60]*\x60/, /\.rs$/i.test(path) ? /'(?:[^'\\]|\\.)'/ : /(?<!\\)'(?:[^'\\]|\\.)*'/,
  ...(/\.ya?ml$/i.test(path) ? [/(?<![\w.-])[\w.-]+(?:\/[\w.-]+)+/] : []), /[\w$]+(?:(?:::|\??\.)[\w$]+|\[[^\]]{0,80}\])*/
].map(({source}) => source).join('|'),'g')

function borrowed(text) {
  return imports.flatMap(pattern => [...text.matchAll(pattern)])
    .filter(({groups}) => groups.path ? dataPath.test(groups.path) : dataName.test(spelled(groups.module)))
    .flatMap(({groups}) => groups.names.match(/[\w$]+/g) ?? []).filter(name => !unnamed.has(name))
}

const spoken = (path, line) => !markup.test(path) ? line : sentence.test(line) ? '' : line.replace(textual,(found,at,whole) => closesTag(whole,at) ? '><' : found)
const quoted = /^["'\x60]/
const referred = (path, names, text, {0:found,index}) => quoted.test(found)
  ? found.length<400 && !/\s/.test(found) && dataPath.test(found.slice(1,-1)) && !rendered(path,found,index,text)
  : /^[\w.-]+\//.test(found) ? found.length<400 && dataPath.test(found) : /^[\w$]/.test(found) && (names.has(/^[\w$]+/.exec(found)[0]) || dataName.test(spelled(found)))

function expectations(path, line, names) {
  const text = spoken(path,line)
  return [...text.matchAll(tokens(path))].filter(match => referred(path,names,text,match)).map(([found]) => found)
}

const generic = /<[\w$.:&' ,<>[\]|]{1,200}>(?=\s*=[^=>])/g
const clipped = (...parts) => parts.filter(Boolean).map(part => part.slice(-400)).join('/').slice(-400)
const joined = ({path,key,lead,attribute}) => clipped(path,key || lead,attribute)
const placed = ({place,key,lead,tag,attribute}, called='') => clipped(place,key || lead,tag,attribute,called)
const frame = (path, place) => ({path,place,key:'',lead:'',tag:'',attribute:'',last:'',line:-1,pending:false,typed:false})
const component = /\.[jt]sx$/i
const remark = /\/\*[^]*?\*\/|(?<!\S)\/\/.*/g
const assigned = (path, earlier, text, at) => component.test(path) && text[at]==='='
  ? /[^\s"'()[\]{},;=<>]+$/.exec((earlier+'\n'+text.slice(Math.max(0,at-400),at)).replace(remark,' ').trimEnd())?.[0] : undefined

function receivers(path, lines, names) {
  const found = [], parents = [], frames = [frame('','')]
  const pattern = new RegExp(tokens(path).source+'|::|[-=]>|[=!<>]=+|[:=,;()[\\]{}]','g')
  const arrows = /\.(?:kts?|java)$/.test(path) ? /^(?:=|=>|->|:)$/ : /^(?:=|=>|:)$/
  let ended = '', trail = ''
  for (const [line,raw] of lines.entries()) {
    const earlier = trail
    trail = (trail+'\n'+raw).slice(-400)
    const text = spoken(path,raw).replace(generic,'')
    if (!text.trim()) continue
    let here = frames.at(-1), previous = ''
    if (!here.pending) Object.assign(here,{key:'',lead:ended===',' ? here.lead : ''})
    here.last = ''
    const indent = text.search(/\S/)
    if (rigid.test(path) && frames.length===1) {
      while (parents.length && parents.at(-1).indent>=indent) parents.pop()
      here.path = parents.at(-1)?.path ?? ''
    }
    for (const match of text.matchAll(pattern)) {
      const [token] = match
      const name = token==='=' ? assigned(path,earlier,text,match.index) : undefined
      if (/^(?:\/[*/]|#|\s*\*)/.test(token)) continue
      if (/^[([{]$/.test(token)) {
        here.pending = false
        frames.push(frame(joined(here),placed(here,token==='(' && /^[\w$]/.test(previous) ? previous : '')))
      } else if (/^[)\]}]$/.test(token)) {
        const {last} = frames.pop()
        if (!frames.length) frames.push(frame('',''))
        frames.at(-1).attribute = ''
        if (token===']') frames.at(-1).last ||= last
      } else if (/^[,;]$/.test(token)) Object.assign(here,{key:'',lead:token===';' ? '' : here.lead,last:'',pending:false})
      else if (name && /["'{]/.test(text[match.index+1])) here.attribute = name
      else if (arrows.test(token)) {
        if (here.last && (previous!==')' || token==='=>') && (!here.key || here.line!==line)) Object.assign(here,{key:here.last,line,typed:token===':' && text[match.index+1]===' '})
        here.pending = here.key!==''
        if (name && name!==here.key && !(here.key && here.typed)) here.attribute = name
      } else if (quoted.test(token) || /^[\w$.-]/.test(token)) {
        if (component.test(path) && text[match.index-1]==='<') here.tag = token
        if (referred(path,names,text,match)) found.push({path:joined(here),place:placed(here),token})
        if (quoted.test(token) && !here.key && !here.attribute && !/[\s가-힣]/.test(token)) here.lead = token
        Object.assign(here,{last:token,pending:false,attribute:''})
      }
      here = frames.at(-1)
      previous = ended = token
    }
    if (rigid.test(path) && frames.length===1 && here.pending) parents.push({indent,path:joined(here)})
  }
  return found
}

function rebound(path, hunks, names) {
  const counts = new Map(), moves = new Map()
  for (const hunk of hunks) for (const [sign,step] of [['+',1],['-',-1]])
    for (const {path:at,place,token} of receivers(path,side(hunk,sign).map(({text}) => text),names))
      for (const [total,name] of [[counts,at],[moves,place]]) if (name) {
        const pair = name+'\0'+token
        total.set(pair,(total.get(pair) ?? 0)+step)
      }
  const changed = step => [...moves].filter(([,count]) => count*step>0).map(([pair]) => pair.split('\0')[0])
  const gained = new Set(changed(1))
  return [...counts.values()].some(count => count<0) || changed(-1).some(place => gained.has(place))
}

function rewired(path, {hunks}) {
  if (!wired.test(path) || !hunks.some(({rows}) => rows.some(({text}) => hinted.test(text)))) return false
  const names = new Set(hunks.flatMap(hunk => ['-','+'].flatMap(sign => borrowed(side(hunk,sign).map(({text}) => text).join('\n')))))
  const total = {'-':[],'+':[]}
  let replaced = false
  for (const {rows} of hunks) for (let at=0;at<rows.length;at++) {
    const block = {'-':[],'+':[]}
    const start = at
    for (;at<rows.length && rows[at].sign!==' ';at++) for (const found of expectations(path,rows[at].text,names)) block[rows[at].sign].push(found)
    if (rows.slice(start,at).some(({sign}) => sign==='-') && block['-'].join('\n')!==block['+'].join('\n')) replaced = true
    for (const sign of '-+') for (const found of block[sign]) total[sign].push(found)
  }
  return (replaced && total['-'].join('\n')!==total['+'].join('\n')) || rebound(path,hunks,names)
}

const shells = /^(?:sh|bash|zsh|fish|shell|console|terminal|(?:shell|sh)-?session|powershell|pwsh|ps1|bat|batch|cmd|dockerfile|make|makefile)$/
const tool = '(?:sudo|af|git|gh|npm|npx|pnpm|yarn|bun|deno|cargo|rustup|cmake|docker|podman|kubectl|helm|terraform|python3?|pip3?|bash|zsh|curl|wget|rm|mv|cp|chmod|chown|mkdir|brew|adb|xcodebuild|xcrun|gradle|sqlite3|psql|ssh|scp|rsync|launchctl|systemctl|pkill|(?:\\.{1,2}/|/)?[\\w./-]+\\.(?:sh|py|mjs)|\\.{1,2}/[\\w./-]+)'
const loose = '(?:node|make|just|go|java|swift|sh|cd|export|source|open|kill|env|uv|ruby|security|codesign|tailscale)'
const launch = new RegExp(`^\\s*(?:[$#%>]\\s+|(?:-\\s+)?run:\\s*)?(?:[A-Z_]\\w*=\\S*\\s+)*(?:(?:${tool}|${loose})\\s+\\S|\\.{1,2}/[\\w./-]+\\s*$)|\\S\\s--?[a-z][\\w-]*(?:[\\s=]|$)`)
const typed = new RegExp(`^\\s*(?:(?:[-*+]|\\d+[.)])\\s+)?(?:[$%]\\s+\\S|(?:[A-Z_]\\w*=\\S*\\s+)*${tool}\\s+[\\w./-][ -~]*(?<![.,:;!?])$)`)
const told = new RegExp(`\\b(?:run|execute|invoke)\\s+${tool}\\s+[\\w./-]|(?:^|\\s)${tool}\\s+[\\w./-][^\\n]{0,80}(?:실행|돌리|돌려|입력)`,'i')
const duty = /\b(?:must|shall|never|mandatory|required?|do not|don't|cannot|only (?:if|when|after))\b|반드시|필수|금지|하지 (?:마|말)|(?:해서는|하면) 안|말 것|해야 (?:한다|합니다|해요)/i
const stage = /\b(?:merg\w*|commits?|push\w*|deploy\w*|releas\w*|reviews?|approv\w*|tests?|verif\w*|lint\w*|skip\w*|bypass\w*|secrets?|credentials?)\b|병합|머지|커밋|배포|푸시|리뷰|검증|테스트|생략|건너뛰|우회|비밀/i

const instructs = line => (line.match(/`[^`]{1,400}`/g) ?? []).some(span => launch.test(span.slice(1,-1))) ||
  typed.test(line) || told.test(line.replaceAll('`',''))

function fenced(lines, start) {
  const marks = lines.map(line => /^\s*(?:>\s*|[-*+]\s+)?(`{3,}|~{3,})\s*\{?\.?([\w-]*)/.exec(line))
  const first = marks.find(Boolean)
  let open = !(start<=1) && first && !first[2] ? {mark:first[1],language:'?'} : null
  return marks.map(mark => {
    const inside = open
    if (!open && mark) open = {mark:mark[1],language:mark[2].toLowerCase()}
    else if (open && mark && !mark[2] && mark[1].startsWith(open.mark)) open = null
    return (inside ?? open)?.language
  })
}

function directive({hunks}) {
  let found = false, unsure = false
  for (const hunk of hunks) for (const sign of '-+') {
    const rows = side(hunk,sign)
    fenced(rows.map(row => row.text),hunk.start).forEach((language,index) => {
      const {sign:kept,text} = rows[index]
      if (kept===' ' || !text.trim()) return
      if (language==='?') unsure = true
      found ||= language===undefined ? instructs(text) || text.split(/[.!?]\s/).some(part => duty.test(part) && stage.test(part))
        : shells.test(language) || launch.test(text)
    })
  }
  return {found,unsure:unsure && !found}
}

const bounds = {lines:25000,characters:2*1024*1024,allLines:200000,allCharacters:8*1024*1024}

function lineCount(text, most) {
  let count = 1
  for (let at=text.indexOf('\n'); at>=0 && count<=most; at=text.indexOf('\n',at+1)) count++
  return count
}

function excessive(changes) {
  let lines = 0, characters = 0
  return changes.some(change => {
    const patch = typeof change?.patch==='string' ? change.patch : ''
    characters += patch.length
    if (characters<=bounds.allCharacters) lines += lineCount(patch,bounds.allLines)
    return characters>bounds.allCharacters || lines>bounds.allLines
  })
}

function unresolved({path,oldPath,status,patch,context,limits}) {
  const named = name => typeof name==='string' && /^(?!\/)[^\0-\x1f\x7f\ufffd\\]+$/.test(name) &&
    name.split('/').every(part => part && part!=='.' && part!=='..')
  if (!named(path) || (oldPath!=null && !named(oldPath))) return 'invalid-path'
  if (!/^(?:[AMD]|[RC]\d{0,3}|added|modified|deleted|renamed|copied)$/.test(status)) return 'unresolved-status'
  if (/^[RC]|^renamed|^copied/.test(status) && !oldPath) return 'missing-old-path'
  if (Array.isArray(limits) && limits.includes('oversized-patch')) return 'oversized-patch'
  if (typeof patch!=='string' || !patch) return 'missing-patch'
  if (patch.length>bounds.characters || lineCount(patch,bounds.lines)>bounds.lines) return 'oversized-patch'
  if (context!=null && typeof context!=='string') return 'invalid-context'
  if (limits!=null && !(Array.isArray(limits) && limits.every(name => /^[a-z-]{1,40}$/.test(name)))) return 'invalid-limits'
}

function kind(path) {
  if (governing.test(path)) return 'guard'
  const written = /\.(?:md|txt)$/i.test(path) && !archived.test(path)
  if (written && (testing.test(path) || verifying.test(path) || ruling.test(words(path)))) return 'guard'
  if (ordinary.test(path)) return 'doc'
  if (testing.test(path) || verifying.test(path) || configuring.test(path)) return 'guard'
  if (image.test(path)) return 'image'
  return product.test(path) ? 'product' : 'unknown'
}

function assess(change) {
  const invalid = unresolved(change ?? {})
  if (invalid) return {signals:['change'],hold:invalid}
  const {path,oldPath,patch,context,limits=[]} = change
  const paths = oldPath && oldPath!==path ? [oldPath,path] : [path]
  const kinds = new Set(paths.map(kind))
  const edit = inspect(path,patch)
  const opaque = /^(?:Binary files |GIT binary patch)/m.test(edit.head) && !paths.every(name => /\.(?:png|jpe?g|webp|gif|ico)$/i.test(name))
  const hold = /^(?:(?:old|new|new file|deleted file) mode|index \S+) (?:120000|160000)$/m.test(edit.head) ? 'linked-content'
    : opaque ? 'binary-content' : kinds.has('unknown') ? 'unclassified-path' : undefined
  if (!hold && [...kinds].every(name => name==='doc')) {
    const {found,unsure} = directive(edit)
    return {signals:found || unsure ? ['change','guard'] : [],limits:unsure ? ['fence-unresolved'] : []}
  }
  const signals = ['change']
  const around = surroundings(path,edit)
  if (kinds.has('guard') || around.tests || inlineTest.test(around.text) || rewired(path,edit)) signals.push('guard')
  if (/^design\/model\//.test(path) || /^design\/model\//.test(oldPath ?? '')) signals.push('ordering')
  if (paths.every(name => /\.css$/i.test(name)) || (!oldPath && displayOnly(path,edit))) return {signals,hold}
  if ((same(edit.removed,edit.added,unguarded) && !same(edit.removed,edit.added,squash)) || reindented(path,edit) || reargued(path,edit)) signals.push('condition')
  const prose = paths.every(name => /\.md$/i.test(name))
  const code = prose ? edit.removed.concat(edit.added).join('\n') : around.text.replace(/[가-힣]+/g,' ')
  const raw = [code,context ?? ''].join('\n')
  const text = words([...paths,raw].join('\n'))
  for (const [signal,patterns] of Object.entries(risks))
    if (patterns.some(pattern => pattern.test(text))) signals.push(signal)
  if (!paths.every(name => testing.test(name)) && ordered(text,raw)) signals.push('ordering')
  const traced = !hold && kinds.size===1 && kinds.has('product') && source.test(path) && edit.removed.length+edit.added.length>0
  return {signals,hold,limits,around:traced ? around : undefined}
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
  const listed = Array.isArray(changes) ? changes : []
  const flooded = excessive(listed)
  if (!Array.isArray(changes)) hold('missing-changes')
  else if (!changes.length && !explicitQa) hold('no-changes')
  if (flooded) {
    chosen.add('focused')
    hold('oversized-changes')
  }
  for (const [index,change] of (flooded ? [] : listed).entries()) {
    const {signals,hold:reason,limits=[]} = assess(change)
    const label = reason==='invalid-path' ? index : change?.path
    if (reason) hold(reason+':'+label)
    for (const limit of limits) reasons.push(limit+':'+label)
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

const canonical = /^[0-9a-f]{40}$/
const most = {each:8,symbols:32,references:24,files:40,found:20000,read:400000}
const buffers = {changes:32*1024*1024,references:8*1024*1024,contents:32*1024*1024}

function within(read) {
  try { return read() }
  catch(error) {
    if (error.code==='ENOBUFS') return undefined
    throw error
  }
}

function contents(git, names) {
  const found = new Map()
  if (!names.length) return found
  const output = within(() => git(['cat-file','--batch'],{input:Buffer.from(names.join('\n')+'\n'),encoding:'buffer',maxBuffer:buffers.contents}))
  if (!output) return found
  let left = most.read
  let at = 0
  for (const name of names) {
    const end = output.indexOf(10,at)
    const size = / blob (\d+)$/.exec(output.toString('utf8',at,end))?.[1]
    at = end+1
    if (size===undefined) continue
    const text = output.toString('utf8',at,at+Number(size))
    at += Number(size)+1
    left -= lineCount(text,most.read)
    if (left<0) break
    found.set(name,text)
  }
  return found
}

function references(git, head, targets) {
  const symbols = [...new Set(targets.flatMap(target => target.symbols))]
  if (!symbols.length) return []
  const places = [...new Set(targets.flatMap(({top,family}) => family.map(type => `:(top,glob)${top}/**/*.${type}`)))]
  const output = within(() => git(['grep','-z','-n','-a','-E','-w','--full-name','--no-column','--no-color','--no-recurse-submodules',
    '-e','('+symbols.map(name => name.replaceAll('$','\\$')).join('|')+')',head,'--',...places,...['test','tests','androidTest','e2e','__tests__'].map(name => `:(exclude,top,glob)**/${name}/**`)],{quiet:true,maxBuffer:buffers.references}))
  if (output===undefined || lineCount(output,most.found)>most.found) return undefined
  return output.split('\n').flatMap(record => {
    const [place,line,quoted] = record.split('\0')
    const path = place.slice(head.length+1)
    const text = quoted?.replace(/"[^"]*"|'[\w ./-]*'/g,'""')
    return text===undefined || testing.test(path) ? [] : [{path,line:Number(line),text,terms:new Set(text.match(/[\w$]+/g)),name:defined(path,text)}]
  })
}

function trace(git, head, changes) {
  if (excessive(changes)) return
  const targets = []
  let left = most.symbols
  for (const change of changes) {
    if (!/^[MR]/.test(change.status)) continue
    const {signals,around} = assess(change)
    if (!around || signals.includes('ordering')) continue
    const family = families.find(types => types.includes(change.path.split('.').at(-1)))
    const named = around.symbols.filter(name => name.length>2)
    const symbols = named.slice(0,Math.min(most.each,left))
    left -= symbols.length
    targets.push({change,family,symbols,top:change.path.split('/')[0],limits:new Set([
      ...(around.unresolved || named.length<around.symbols.length ? ['symbols-unresolved'] : []),
      ...(symbols.length<named.length ? ['callers-limited'] : [])])})
  }
  const listed = references(git,head,targets)
  const found = listed ?? []
  if (!listed) for (const {symbols,limits} of targets) if (symbols.length) limits.add('callers-limited')
  for (const target of targets) target.callers = target.symbols.flatMap(symbol => {
    const related = found.filter(({path,terms}) => terms.has(symbol) && path.startsWith(target.top+'/') && target.family.includes(path.split('.').at(-1)))
    const uses = related.filter(({name,text}) => name!==symbol && !/^\s*(?:(?:pub )?use|import|from|export \{|\/\/|\/?\*|#)/.test(text))
    const local = uses.filter(({path}) => path===target.change.path)
    if (related.filter(({name}) => name===symbol).length>1) target.limits.add('callers-ambiguous')
    else if (uses.length<=most.references) return uses
    else target.limits.add('callers-limited')
    return local.slice(0,most.references)
  })
  const names = [...new Set(targets.flatMap(({callers}) => callers.map(({path}) => head+':'+path)))]
  const files = contents(git,names.slice(0,most.files))
  const read = new Map([...files].map(([name,text]) => [name,scopes(name,text.split('\n'))]))
  for (const {change,callers,limits} of targets) {
    const context = callers.flatMap(({path,line,text}) => {
      const scope = read.get(head+':'+path)?.[line-1]
      if (!scope) limits.add('callers-limited')
      return scope?.tests ? [] : [[path.split('/').at(-1),scope?.name ?? '',text.trim().slice(0,300).replace(/[가-힣]+/g,' ')].join(' ')]
    })
    if (context.length) change.context = [...new Set(context)].join('\n')
    if (limits.size) change.limits = [...limits].sort()
  }
}

export function gitChanges(base, head, cwd) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')))
  Object.assign(env,{GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1',GIT_NO_LAZY_FETCH:'1',LC_ALL:'C'})
  const git = (args, {quiet=false,encoding='utf8',input,maxBuffer=buffers.changes}={}) => {
    try {
      return execFileSync('git',['--no-replace-objects','--no-optional-locks',...args],
        {cwd,env,encoding,input,timeout:90000,maxBuffer,stdio:['pipe','pipe','pipe']})
    } catch(error) {
      if (quiet && error.status===1 && !error.stderr.length) return ''
      throw error
    }
  }
  const commit = ref => canonical.test(ref) ? ref : git(['rev-parse','--verify','--end-of-options',ref+'^{commit}']).trim()
  const range = [commit(base),commit(head)]
  const compare = (...shape) => git(['diff-tree','-r','--raw','-z',...shape,'--find-renames=50%','--ignore-submodules=none',
    ...range.map(id => id+'^{commit}'),'--'])
  const complete = within(() => compare('-p','--unified=1000'))
  const output = complete ?? compare()
  const changes = []
  let at = 0
  const field = () => {
    const end = output.indexOf('\0',at)
    if (end<0) throw new Error('incomplete_patch')
    const value = output.slice(at,end)
    at = end+1
    return value
  }
  while (output[at]===':') {
    const status = field().split(' ').at(-1)
    const oldPath = /^[RC]/.test(status) ? field() : undefined
    changes.push({path:field(),oldPath,status})
  }
  if (complete===undefined) return changes.map(change => ({...change,limits:['oversized-patch']}))
  const patches = ('\n'+output.slice(at+1)).split('\ndiff --git ').slice(1).map(text => 'diff --git '+text)
  for (const change of changes) change.patch = patches.splice(0,change.status==='T' ? 2 : 1).join('\n')
  if (patches.length || changes.some(change => !change.patch)) throw new Error('incomplete_patch')
  trace(git,range[1],changes)
  return changes
}
