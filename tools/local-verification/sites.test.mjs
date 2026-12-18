import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { gitChanges, planQa } from './qa-scope.mjs'

const change = (path, ...rows) => ({path,status:'M',patch:'@@ -1,9 +1,9 @@\n'+rows.map(row => (/^[+-]/.test(row) ? row : ' '+row)+'\n').join('')})
const replaced = (path, before, after) => {
  const [old,later] = [before,after].map(text => text.split('\n'))
  return {path,status:'M',patch:[`@@ -1,${old.length} +1,${later.length} @@`,...old.map(row => '-'+row),...later.map(row => '+'+row)].join('\n')+'\n'}
}
const guarded = change => planQa({changes:[change]}).reasons.includes('guard:'+change.path)
const rust = 'experiments/desk-gpui/crates/shapes/src/table.rs'
const web = 'app/apps/web/src/lib/table.ts'
const page = 'app/apps/web/src/components/table.tsx'
const android = 'mobile/android/app/src/main/kotlin/com/agentflow/mobile/Table.kt'
const ios = 'mobile/ios/Packages/AgentFlowKit/Sources/Table.swift'

const switched = [
  ['Rust module entry',change(rust,'Row => {','-    entries: fixtures::circle::ENTRIES,','+    entries: fixtures::square::ENTRIES,','}')],
  ['two entries swapped',change(rust,'-a: fixtures::circle::ROWS,','+a: fixtures::square::ROWS,','middle: 1,','-b: fixtures::square::ROWS,','+b: fixtures::circle::ROWS,')],
  ['entry removed',change(rust,'a: 1,','-b: fixtures::circle::ROWS,','c: 2,')],
  ['fixture replaced by a literal',change(rust,'-a: fixtures::circle::ROWS,','+a: &[],')],
  ['literal replaced by a fixture',change(rust,'-a: &[],','+a: fixtures::circle::ROWS,')],
  ['Rust module imported by name',change(rust,'use super::{fixtures::{circle, square}, theme::Mode};','-a: circle::ROWS,','+a: square::ROWS,')],
  ['Rust included file',change(rust,'-include_str!("../../expected/circle.json")','+include_str!("../../expected/square.json")')],
  ['Rust reference after a lifetime',change(rust,"-a: &'a fixtures::Circle<'b>,","+a: &'a fixtures::Square<'b>,")],
  ['TypeScript named import',change(web,"import { circle, square } from './fixtures/shapes'",'-  rows: circle,','+  rows: square,')],
  ['TypeScript import list',change(web,'import {','-  circle','+  square',"} from './fixtures/shapes'")],
  ['TypeScript import path',change(web,"-import rows from './circle.expected.json'","+import rows from './square.expected.json'")],
  ['TypeScript map entry',change(web,"-rows = fixtures['circle']","+rows = fixtures['square']")],
  ['component property',change(page,'-<Table rows={fixtures.circle} />','+<Table rows={fixtures.square} />')],
  ['fixture in a comparison before a tag',change(page,'-{rows > fixtures.circle ? <Table /> : null}','+{rows > fixtures.square ? <Table /> : null}')],
  ['Kotlin function',change(android,'-val rows = circleFixture()','+val rows = squareFixture()')],
  ['Kotlin import',change(android,'import com.agentflow.mobile.fixtures.Circle','import com.agentflow.mobile.fixtures.Square','-val rows = Circle.rows','+val rows = Square.rows')],
  ['Swift member',change(ios,'-let rows = ShapeFixtures.circle','+let rows = ShapeFixtures.square')],
  ['Python import',change('server-rs/scripts/table.py','from shapes.fixtures import circle, square','-rows = circle','+rows = square')],
  ['manifest path',change('server-rs/crates/shapes/table.json','-"rows": "golden/circle.json"','+"rows": "golden/square.json"')],
  ['keys swapped on one line',change(web,'-rows = {a: fixtures.circle, b: fixtures.square}','+rows = {b: fixtures.circle, a: fixtures.square}')],
  ['key changed above an unchanged value',change(web,'const rows = {','-  a:','+  b:','    fixtures.circle,','-  b:','+  a:','    fixtures.square','}')],
  ['parent keys swapped',change(web,'const rows = {','-  a: {','+  b: {','    rows: fixtures.circle','  },','-  b: {','+  a: {','    rows: fixtures.square','  }','}')],
  ['typed names swapped',change(web,'-const a: Map<string, Row> = fixtures.circle','+const b: Map<string, Row> = fixtures.circle','-const b: Map<string, Row> = fixtures.square','+const a: Map<string, Row> = fixtures.square')],
  ['quoted positions swapped',change(web,"-rows.set('a', fixtures.circle)","+rows.set('b', fixtures.circle)","-rows.set('b', fixtures.square)","+rows.set('a', fixtures.square)")],
  ['Rust match arms swapped',change(rust,'match shape {','-    Shape::A => fixtures::circle::ROWS,','+    Shape::B => fixtures::circle::ROWS,','-    Shape::B => fixtures::square::ROWS,','+    Shape::A => fixtures::square::ROWS,','}')],
  ['Kotlin pairs swapped',change(android,'-mapOf("a" to circleFixture(), "b" to squareFixture())','+mapOf("b" to circleFixture(), "a" to squareFixture())')],
  ['Swift cases swapped',change(ios,'-case .a: return ShapeFixtures.circle','+case .b: return ShapeFixtures.circle','-case .b: return ShapeFixtures.square','+case .a: return ShapeFixtures.square')],
  ['component properties swapped',change(page,'-<Table a={fixtures.circle} b={fixtures.square} />','+<Table b={fixtures.circle} a={fixtures.square} />')],
  ['Python keys swapped',change('server-rs/scripts/table.py','-rows = {"a": fixtures.circle, "b": fixtures.square}','+rows = {"b": fixtures.circle, "a": fixtures.square}')],
  ['entry whose name holds a slash',change(web,"-rows = fixtures['shapes/circle']","+rows = fixtures['shapes/square']")],
  ['YAML path without quotes',change('server-rs/crates/shapes/table.yaml','-rows: golden/circle.json','+rows: golden/square.json')],
  ['YAML parents swapped',change('server-rs/crates/shapes/table.yaml','-a:','+b:','  rows: golden/circle.json','-b:','+a:','  rows: golden/square.json')],
  ['YAML path in a list',change('server-rs/crates/shapes/table.yaml','rows:','-  - ./golden/circle.json','+  - ./golden/square.json')],
  ['YAML keys swapped on one line',change('server-rs/crates/shapes/table.yaml','-rows: {a: golden/circle.json, b: golden/square.json}','+rows: {b: golden/circle.json, a: golden/square.json}')],
  ['component properties swapped after a number',change(page,'-<Table x={0} a={fixtures.circle} b={fixtures.square} />','+<Table x={0} b={fixtures.circle} a={fixtures.square} />')],
  ['component properties swapped after a string',change(page,'-<Table x="0" a={fixtures.circle} b={fixtures.square} />','+<Table x="0" b={fixtures.circle} a={fixtures.square} />')],
  ['component properties swapped after a flag',change(page,'-<Table x={0} wide a={fixtures.circle} b={fixtures.square} />','+<Table x={0} wide b={fixtures.circle} a={fixtures.square} />')],
  ['component properties with dashes swapped',change(page,'-<Table a-rows={fixtures.circle} b-rows={fixtures.square} />','+<Table b-rows={fixtures.circle} a-rows={fixtures.square} />')],
  ['component paths swapped',change(page,'-<Table x={0} a="./fixtures/circle.json" b="./fixtures/square.json" />','+<Table x={0} b="./fixtures/circle.json" a="./fixtures/square.json" />')],
  ['component properties swapped over lines',change(page,'<Table x={0}','-  a={fixtures.circle}','+  b={fixtures.circle}','-  b={fixtures.square}','+  a={fixtures.square}','/>')],
  ['components with the same property swapped',change(page,'-<A rows={fixtures.circle} /><B rows={fixtures.square} />','+<B rows={fixtures.circle} /><A rows={fixtures.square} />')],
  ['fixture after a tight comparison',change(page,'-const view = min<rows && rows > fixtures.circle ? <Table /> : null','+const view = min<rows && rows > fixtures.square ? <Table /> : null')],
  ['fixture after a tight condition',change(page,'if (a<b) { ok() }','-const view = rows > fixtures.circle ? <Table /> : null','+const view = rows > fixtures.square ? <Table /> : null')],
  ['fixture below a tight comparison',change(page,'const few = a<b','-const view = rows > fixtures.circle ? <Table /> : null','+const view = rows > fixtures.square ? <Table /> : null')],
  ['names of single components swapped',change(page,'-const a = <Table rows={fixtures.circle} />','+const b = <Table rows={fixtures.circle} />','-const b = <Table rows={fixtures.square} />','+const a = <Table rows={fixtures.square} />')],
  ['calls swapped',change(web,'-first(fixtures.circle)','+second(fixtures.circle)','-second(fixtures.square)','+first(fixtures.square)')],
  ['Rust calls swapped on one line',change(rust,'-(first(fixtures::circle::ROWS), second(fixtures::square::ROWS))','+(second(fixtures::circle::ROWS), first(fixtures::square::ROWS))')],
  ['quoted positions swapped over lines',change(web,'rows.set(',"-  'a',","+  'b',",'  fixtures.circle',')','rows.set(',"-  'b',","+  'a',",'  fixtures.square',')')],
  ['quoted position above an unchanged value in a short excerpt',change(web,"-  'a',","+  'b',",'  fixtures.circle',')')],
  ['value after an escaped quote',change(web,"-log('it\\'s', fixtures.circle)","+log('it\\'s', fixtures.square)")]
]

const untouched = [
  ['same names outside a fixture module',change(rust,'use super::{fixtures::circle, theme::Mode};','-mode: Mode::Light,','+mode: Mode::Dark,')],
  ['value beside an unchanged fixture',change(rust,'-row(fixtures::circle::ROWS, 10)','+row(fixtures::circle::ROWS, 20)')],
  ['entry moved',change(rust,'-a: fixtures::circle::ROWS,','b: 1,','+a: fixtures::circle::ROWS,')],
  ['entry wrapped',change(web,'-rows(fixtures.circle, fixtures.square)','+rows(','+  fixtures.circle,','+  fixtures.square','+)')],
  ['keyed entries wrapped',change(web,'-rows = {a: fixtures.circle, b: fixtures.square}','+rows = {','+  a: fixtures.circle,','+  b: fixtures.square','+}')],
  ['neighbour renamed',change(web,'const rows = {','-  first: 1,','+  second: 1,','  a: fixtures.circle','}')],
  ['statement added before a plain use',change(web,'-const first = 1','+const second = 1','show(fixtures.circle)')],
  ['title before a plain use',change(web,'-const title = "alpha"','+const title = "beta"','show(fixtures.circle)')],
  ['title before a plain use on one line',change(web,'-const title = "alpha"; show(fixtures.circle)','+const title = "beta"; show(fixtures.circle)')],
  ['title before a plain use in a block',change(web,'function draw() {','-  title = "alpha"','+  title = "beta"','  show(fixtures.circle)','}')],
  ['Rust title before a plain use',change(rust,'-let title = "alpha";','+let title = "beta";','show(fixtures::circle::ROWS)')],
  ['Kotlin title before a plain use',change(android,'-val title = "alpha"','+val title = "beta"','show(circleFixture())')],
  ['Swift title before a plain use',change(ios,'-let title = "alpha"','+let title = "beta"','show(ShapeFixtures.circle)')],
  ['Python title before a plain use',change('server-rs/scripts/table.py','-title = "alpha"','+title = "beta"','show(fixtures.circle)')],
  ['import before a plain use',change(web,"-import a from './alpha'","+import a from './beta'",'show(fixtures.circle)')],
  ['returned word before a plain use',change(web,"-if (a) return 'alpha'","+if (a) return 'beta'",'show(fixtures.circle)')],
  ['returned word before a plain use on one line',change(web,"-if (a) return 'alpha'; show(fixtures.circle)","+if (a) return 'beta'; show(fixtures.circle)")],
  ['named argument beside a fixture',change(ios,'-show(title: "alpha", ShapeFixtures.circle)','+show(title: "beta", ShapeFixtures.circle)')],
  ['component title beside a fixture',change(page,'-<Table title="alpha" rows={fixtures.circle} />','+<Table title="beta" rows={fixtures.circle} />')],
  ['component title above a fixture',change(page,'<Table','-  title="alpha"','+  title="beta"','  rows={fixtures.circle}','/>')],
  ['component property beside a child',change(page,'-<Table first={1}>{fixtures.circle}</Table>','+<Table second={1}>{fixtures.circle}</Table>')],
  ['component properties wrapped',change(page,'return (','-  <Table a={fixtures.circle} b={fixtures.square} />','+  <Table','+    a={fixtures.circle}','+    b={fixtures.square}','+  />',')')],
  ['component properties wrapped before the equals sign',replaced(page,'<Table x={0} a={fixtures.circle} b={fixtures.square} />','<Table\n  x={0}\n  a\n  ={fixtures.circle}\n  b\n  ={fixtures.square}\n/>')],
  ['component title split from its value beside a fixture',change(page,'<Table title','-  = "alpha" rows','+  = "beta" rows','  = {fixtures.circle} />')],
  ['equals sign moved below the name that holds a fixture',replaced(page,'const rows = {a: fixtures.circle}','const rows\n  = {a: fixtures.circle}')],
  ['type of a name that holds a fixture',change(page,'-const rows: One | Two = {a: fixtures.circle}','+const rows: One | Three = {a: fixtures.circle}')],
  ['call renamed around a fixture',change(web,'-first(fixtures.circle)','+second(fixtures.circle)')],
  ['end of file completed',{path:web,status:'M',patch:'@@ -1,2 +1,2 @@\n const a = 1\n-show(fixtures.circle)\n\\ No newline at end of file\n+show(fixtures.circle)\n'}],
  ['end of a YAML file completed',{path:'server-rs/crates/shapes/table.yaml',status:'M',patch:'@@ -1,2 +1,2 @@\n a:\n-  rows: golden/circle.json\n+  rows: golden/circle.json\n\\ No newline at end of file\n'}],
  ['YAML value that is not a path',change('server-rs/crates/shapes/table.yaml','rows: golden/circle.json','-banner: ...','+banner: ....')],
  ['entry indented with its parent',change(rust,'-a: fixtures::circle::ROWS,','+    a: fixtures::circle::ROWS,')],
  ['entry only added',change(rust,'a: fixtures::circle::ROWS,','+b: fixtures::square::ROWS,')],
  ['line comment',change(rust,'-let a = 1; // see fixtures::circle','+let a = 1; // see fixtures::square')],
  ['block comment',change(web,'/**','- * see ./fixtures/circle.json','+ * see ./fixtures/square.json',' */')],
  ['sentence in a string',change(web,"-log('Open ./fixtures/circle.json first')","+log('Open ./fixtures/square.json first')")],
  ['screen text',change(page,'-<p>Open fixtures.circle first</p>','+<p>Open fixtures.square first</p>')],
  ['screen text on its own line',change(page,'<p>','-  Open fixtures.circle first','+  Open fixtures.square first','</p>')],
  ['screen text behind rich properties',change(page,'-<p title="a (b) & c; d?" hidden={a<b && f(1, 2)}>Open fixtures.circle first</p>','+<p title="a (b) & c; d?" hidden={a<b && f(1, 2)}>Open fixtures.square first</p>')],
  ['screen attribute',change(page,'-<img alt="fixtures/circle" />','+<img alt="fixtures/square" />')],
  ['expected as a plain word',change(web,'-if (expected.version === a) run()','+if (expected.revision === a) run()')],
  ['golden as a plain word',change(web,'-const goldenRatio = 1.61','+const goldenRatioValue = 1.618')],
  ['state snapshot',change(web,'-return snapshot.circle','+return snapshot.square')],
  ['document',change('docs/guide.md','-see fixtures/circle.json','+see fixtures/square.json')]
]

test('changing which expected data is used selects the mutation check',() => {
  assert.deepEqual(switched.filter(([,change]) => !guarded(change)).map(([name]) => name),[])
  for (const [name,change] of switched) assert.ok(planQa({changes:[change]}).extra.includes('mutation'),name)
})

test('component properties are told apart however the equals sign is spaced',() => {
  const missed = []
  for (const equals of ['=',' = ','= ',' =','\n= ','\n=','=\n','\n=\n','\n\n  = ',' // note\n= ','\n/* one\ntwo */\n= '])
    for (const start of ['<Table x={0} ','<Table x="http://h" ','<Table x={0}\n  wide ','x={0} '])
      for (const [a,b] of [['a','b'],['a-rows','b-rows']])
        for (const [circle,square] of [['{fixtures.circle}','{fixtures.square}'],['"./fixtures/circle.json"','"./fixtures/square.json"']]) {
          const line = (first, second) => start+first+equals+circle+' '+second+equals+square+' />'
          if (!guarded(replaced(page,line(a,b),line(b,a)))) missed.push([start,a,equals,circle])
        }
  assert.deepEqual(missed,[])
  assert.ok(guarded(change(page,'-<Table x={0} a','+<Table x={0} b','-= {fixtures.circle} b','+= {fixtures.circle} a','= {fixtures.square} />')))
})

test('text about expected data or an unchanged reference does not',() => {
  assert.deepEqual(untouched.filter(([,change]) => guarded(change)).map(([name]) => name),[])
})

test('the registry mutation of this repository selects the mutation check',() => {
  const script = readFileSync(new URL('../verify-property-mutations.sh',import.meta.url),'utf8')
  const [,file,before,after] = /^mutation M10 "\$gallery\/([^"]+)" \\\n\s+'([^'\n]+)' \\\n\s+'([^'\n]+)' \\$/m.exec(script)
  const folder = /^gallery=(.+)$/m.exec(script)[1]
  assert.ok(guarded(change(folder+'/'+file,'-'+before,'+'+after)))
})

test('long lines that mention expected data do not stall',() => {
  const started = performance.now()
  for (const unit of ['fixtures::','fixtures::{','import fixture ','from fixtures import a ','a.','/fixtures-',"'a",'const fixture ','> <','{a:','fixtures.a:','a:{b:fixtures.a,'])
    for (const path of [rust,page]) planQa({changes:[change(path,'-fixture','+'+unit.repeat(1e5/unit.length))]})
  assert.ok(performance.now()-started<10000)
})

test('a long line without a match is read once on every platform',() => {
  const paths = [page,web,rust,android,ios,'server-rs/scripts/table.py','server-rs/crates/shapes/table.json','server-rs/crates/shapes/table.yaml']
  const started = performance.now()
  for (const unit of ['.','a-','fixtures-','/a-fixtures-','\\"','"\\',"\\'"])
    for (const path of paths) planQa({changes:[change(path,'fixture','-banner: 1','+banner: '+unit.repeat(5e5/unit.length)+'/ ')]})
  assert.ok(performance.now()-started<20000)
})

function repository(t) {
  const root = mkdtempSync(join(tmpdir(),'af-qa-sites-'))
  t.after(() => rmSync(root,{recursive:true,force:true}))
  const env = {...Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_'))),GIT_CONFIG_GLOBAL:'/dev/null',GIT_CONFIG_NOSYSTEM:'1'}
  const git = (...args) => execFileSync('git',['-c','user.name=t','-c','user.email=t@localhost',...args],{cwd:root,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim()
  git('init','-q')
  return {root,git,write:(path,text) => writeFileSync(join(root,path),text)}
}

test('a branch whose name looks like an option is still a commit',t => {
  const {root,git,write} = repository(t)
  write('README.md','a\n')
  git('add','-A')
  git('commit','-qm','x')
  const base = git('rev-parse','HEAD')
  write('README.md','b\n')
  git('commit','-qam','x')
  git('update-ref','refs/heads/-odd','HEAD')
  assert.deepEqual(gitChanges(base,'-odd',root).map(({path}) => path),['README.md'])
})

test('a missing git record stops the plan instead of shortening it',t => {
  const {root,git,write} = repository(t)
  write('rows.rs','fixtures::circle\n')
  git('add','-A')
  git('commit','-qm','x')
  const base = git('rev-parse','HEAD')
  const record = git('rev-parse','HEAD:rows.rs')
  write('rows.rs','fixtures::square\n')
  git('commit','-qam','x')
  const head = git('rev-parse','HEAD')
  assert.equal(gitChanges(base,head,root).length,1)
  rmSync(join(root,'.git/objects',record.slice(0,2),record.slice(2)))
  assert.throws(() => gitChanges(base,head,root),/unable to read/)
})
