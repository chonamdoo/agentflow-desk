import { execFile } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { existsSync, readFileSync, realpathSync } from 'node:fs'
import { createRequire } from 'node:module'
import { dirname, isAbsolute, join, resolve, sep } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'

const here = realpathSync(fileURLToPath(import.meta.url))
const execFileAsync = promisify(execFile)
const check = (ok, message) => { if (!ok) throw new Error(message) }
const escapeRegExp = text => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const buildTestNamePattern = fragments => fragments.map(escapeRegExp).join('|')

const pmRequestUnitTest = 'test/home-project-request.test.tsx'
const roleChatUnitTest = 'test/role-chat.test.tsx'
const pmUnitTests = [pmRequestUnitTest, roleChatUnitTest]
const pmE2eSpec = 'e2e/home-c20-pm-request.spec.ts'
const conflictUnitTest = 'test/new-session-conflict.test.tsx'

const pmAllowedFragments = [
  'posts direct project request and parses delivered response',
  'isolates identical questions across two projects'
]
const pmDeniedFragments = [
  'refuses targeted Home send with attachments and preserves draft text and files',
  'blocks offline/readonly/403/401',
  'latches readOnlyDenied after 403 forbidden'
]
const roleChatRequiredFragments = [
  "sends a suggestion's text and a pasted image together as the PM's first message"
]
const pmE2eRequiredFragments = [
  'isolates identical questions across two projects with provenance, evidence link, reload, cross-device sync, readonly 403, revoked 401, and offline retry',
  'resolves same-title ambiguity via server A2UI choice_list option ID, wakes PM once only after confirm, returns generic question to global, and cancels with zero writes'
]
const conflictValidFragments = [
  'starts what the draft says now when Wait is clicked after an edit',
  "keeps the conflict's derived work key"
]
const conflictInvalidFragments = [
  'starts nothing from a draft whose text and image were removed',
  'checks a changed typed work key again instead of deciding'
]

function resolveWebRoot(root) {
  const webRoot = join(root, 'app/apps/web')
  check(existsSync(webRoot), 'web_root_missing')
  return realpathSync(webRoot)
}

function resolveExpectedWebFile(webRoot, rel, errorCode) {
  check(
    typeof rel === 'string' &&
      rel.length > 0 &&
      !isAbsolute(rel) &&
      !rel.split('/').includes('..'),
    errorCode
  )
  const full = join(webRoot, rel)
  check(existsSync(full), errorCode)
  const real = realpathSync(full)
  check(real.startsWith(webRoot + sep), errorCode)
  return real
}

function resolveReportedPath(webRoot, rawPath, errorCode) {
  check(typeof rawPath === 'string' && rawPath.length > 0, errorCode)
  const candidate = isAbsolute(rawPath) ? rawPath : resolve(webRoot, rawPath)
  check(existsSync(candidate), errorCode)
  const real = realpathSync(candidate)
  check(real.startsWith(webRoot + sep), errorCode)
  return real
}

function resolvePlaywrightFile(webRoot, baseDir, rawFile, expectedSpec, errorCode) {
  check(typeof rawFile === 'string' && rawFile.length > 0, errorCode)
  const candidates = isAbsolute(rawFile)
    ? [rawFile]
    : baseDir
      ? [resolve(baseDir, rawFile)]
      : [resolve(webRoot, rawFile), resolve(webRoot, dirname(expectedSpec), rawFile)]
  for (const candidate of candidates) {
    if (!existsSync(candidate)) continue
    const real = realpathSync(candidate)
    if (real.startsWith(webRoot + sep)) return real
  }
  throw new Error(errorCode)
}

function resolveWebBin(root, name) {
  for (const rel of ['app/apps/web/node_modules/.bin', 'app/node_modules/.bin']) {
    const candidate = join(root, rel, name)
    if (existsSync(candidate)) return candidate
  }
  throw new Error(`${name}_unavailable`)
}

function playwrightEnv(scratch) {
  const env = {
    HOME: scratch,
    TMPDIR: scratch,
    PATH: process.env.PATH,
    LC_ALL: 'C',
    PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD: '1'
  }
  if (process.env.PLAYWRIGHT_BROWSERS_PATH) {
    env.PLAYWRIGHT_BROWSERS_PATH = process.env.PLAYWRIGHT_BROWSERS_PATH
  } else if (process.env.HOME) {
    const cache = join(
      process.env.HOME,
      process.platform === 'darwin' ? 'Library/Caches/ms-playwright' : '.cache/ms-playwright'
    )
    if (existsSync(cache)) env.PLAYWRIGHT_BROWSERS_PATH = cache
  }
  return env
}

function parseJsonReport(reportPath, errorPrefix) {
  check(existsSync(reportPath), `${errorPrefix}_report_missing`)
  const raw = readFileSync(reportPath, 'utf8').trim()
  check(raw.length > 0, `${errorPrefix}_report_empty`)
  let data
  try {
    data = JSON.parse(raw)
  } catch {
    throw new Error(`${errorPrefix}_report_invalid`)
  }
  check(data !== null && typeof data === 'object' && !Array.isArray(data), `${errorPrefix}_report_invalid`)
  return data
}

function parseVitestReport(reportPath, { webRoot, expectedFiles, exitCode, requiredFragments = null, errorPrefix }) {
  const data = parseJsonReport(reportPath, errorPrefix)
  check(Array.isArray(data.testResults) && data.testResults.length > 0, `${errorPrefix}_not_executed`)
  const expectedSet = new Set(expectedFiles)
  const seenFiles = new Set()
  const rows = []
  for (const file of data.testResults) {
    check(file !== null && typeof file === 'object' && !Array.isArray(file), `${errorPrefix}_report_invalid`)
    const resolved = resolveReportedPath(webRoot, file.name, `${errorPrefix}_file_mismatch`)
    check(expectedSet.has(resolved) && !seenFiles.has(resolved), `${errorPrefix}_file_mismatch`)
    seenFiles.add(resolved)
    check(Array.isArray(file.assertionResults) && file.assertionResults.length > 0, `${errorPrefix}_not_executed`)
    check(file.status === 'passed' || file.status === 'failed', `${errorPrefix}_suite_error`)
    const fileHasFailure = file.assertionResults.some(row => row?.status === 'failed')
    check((file.status === 'failed') === fileHasFailure, `${errorPrefix}_suite_error`)
    for (const row of file.assertionResults) {
      check(
        row !== null && typeof row === 'object' && typeof row.title === 'string' && row.title.length > 0,
        `${errorPrefix}_report_invalid`
      )
      check(!(Array.isArray(row.retryReasons) && row.retryReasons.length > 0), `${errorPrefix}_retried`)
      check(row.invocations === undefined || row.invocations === 1, `${errorPrefix}_retried`)
      rows.push({ ...row, file: resolved })
    }
  }
  check(seenFiles.size === expectedSet.size, `${errorPrefix}_file_coverage_missing`)
  check(Number.isInteger(data.numTotalTests) && data.numTotalTests === rows.length && rows.length > 0, `${errorPrefix}_inconsistent`)
  check(typeof data.success === 'boolean', `${errorPrefix}_inconsistent`)
  check((data.numRuntimeErrorTestSuites ?? 0) === 0, `${errorPrefix}_suite_error`)

  const passed = rows.filter(row => row.status === 'passed')
  const failed = rows.filter(row => row.status === 'failed')
  const skipped = rows.filter(row => row.status === 'skipped' || row.status === 'pending')

  check(Number.isInteger(data.numPassedTests) && data.numPassedTests === passed.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numFailedTests) && data.numFailedTests === failed.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numPendingTests) && data.numPendingTests === skipped.length, `${errorPrefix}_inconsistent`)
  check(Number.isInteger(data.numTodoTests) && data.numTodoTests === 0, `${errorPrefix}_incomplete`)
  check(
    Number.isInteger(data.numFailedTestSuites) && (data.numFailedTestSuites > 0) === (failed.length > 0),
    `${errorPrefix}_suite_error`
  )

  if (requiredFragments === null) {
    check(skipped.length === 0 && passed.length + failed.length === rows.length, `${errorPrefix}_not_executed`)
    check((data.numPendingTestSuites ?? 0) === 0, `${errorPrefix}_incomplete`)
  } else {
    check(passed.length + failed.length + skipped.length === rows.length, `${errorPrefix}_incomplete`)
    const matched = requiredFragments.map(fragment => findAssertion(rows, fragment, `${errorPrefix}_missing_assertion`))
    check(matched.every(row => row.status === 'passed' || row.status === 'failed'), `${errorPrefix}_not_executed`)
    check(
      new Set(matched).size === requiredFragments.length && passed.length + failed.length === requiredFragments.length,
      `${errorPrefix}_filter_mismatch`
    )
  }

  check(data.success === (failed.length === 0), `${errorPrefix}_inconsistent`)
  check((exitCode === 1) === (failed.length > 0), `${errorPrefix}_exit_mismatch`)
  return { rows, passed, failed }
}

function collectPlaywrightSpecs(suites, inheritedFile, out, errorPrefix, onSuiteFile) {
  check(Array.isArray(suites), `${errorPrefix}_report_invalid`)
  for (const suite of suites) {
    check(suite !== null && typeof suite === 'object' && !Array.isArray(suite), `${errorPrefix}_report_invalid`)
    const suiteFile = typeof suite.file === 'string' && suite.file.length > 0 ? suite.file : inheritedFile
    if (typeof suite.file === 'string' && suite.file.length > 0) onSuiteFile(suite.file)
    for (const spec of suite.specs ?? []) {
      check(spec !== null && typeof spec === 'object' && !Array.isArray(spec), `${errorPrefix}_report_invalid`)
      const specFile = typeof spec.file === 'string' && spec.file.length > 0 ? spec.file : suiteFile
      check(Array.isArray(spec.tests) && spec.tests.length > 0, `${errorPrefix}_not_executed`)
      for (const test of spec.tests) {
        check(test !== null && typeof test === 'object' && !Array.isArray(test), `${errorPrefix}_report_invalid`)
        out.push({
          title: spec.title,
          file: specFile,
          testStatus: test.status,
          results: test.results ?? []
        })
      }
    }
    if (suite.suites !== undefined) {
      collectPlaywrightSpecs(suite.suites, suiteFile, out, errorPrefix, onSuiteFile)
    }
  }
  return out
}

function parsePlaywrightReport(reportPath, { webRoot, expectedSpec, expectedAbs, requiredFragments, exitCode, errorPrefix }) {
  const data = parseJsonReport(reportPath, errorPrefix)
  check(!Array.isArray(data.errors) || data.errors.length === 0, `${errorPrefix}_suite_error`)

  let baseDir = null
  if (data.config?.rootDir !== undefined) {
    check(typeof data.config.rootDir === 'string' && data.config.rootDir.length > 0, `${errorPrefix}_spec_mismatch`)
    check(existsSync(data.config.rootDir), `${errorPrefix}_spec_mismatch`)
    const realRootDir = realpathSync(data.config.rootDir)
    check(realRootDir === webRoot || realRootDir.startsWith(webRoot + sep), `${errorPrefix}_spec_mismatch`)
    baseDir = realRootDir
  }

  const verifyFile = rawFile => {
    const resolved = resolvePlaywrightFile(webRoot, baseDir, rawFile, expectedSpec, `${errorPrefix}_spec_mismatch`)
    check(resolved === expectedAbs, `${errorPrefix}_spec_mismatch`)
  }

  const rawCases = []
  collectPlaywrightSpecs(data.suites, null, rawCases, errorPrefix, verifyFile)
  const stats = data.stats
  check(stats !== null && typeof stats === 'object' && !Array.isArray(stats), `${errorPrefix}_inconsistent`)
  check(rawCases.length > 0, `${errorPrefix}_not_executed`)
  check(
    Number.isInteger(stats.expected) &&
      Number.isInteger(stats.unexpected) &&
      Number.isInteger(stats.skipped) &&
      Number.isInteger(stats.flaky),
    `${errorPrefix}_inconsistent`
  )
  check(stats.skipped === 0 && stats.flaky === 0, `${errorPrefix}_incomplete`)

  let passed = 0
  let failed = 0
  const cases = []
  for (const item of rawCases) {
    check(typeof item.title === 'string' && item.title.length > 0, `${errorPrefix}_report_invalid`)
    verifyFile(item.file)
    check(Array.isArray(item.results) && item.results.length === 1, `${errorPrefix}_retried`)
    const first = item.results[0]
    check(first !== null && typeof first === 'object' && !Array.isArray(first), `${errorPrefix}_report_invalid`)
    check(first.retry === undefined || first.retry === 0, `${errorPrefix}_retried`)
    const status = first.status
    check(status === 'passed' || status === 'failed', `${errorPrefix}_incomplete`)
    if (item.testStatus !== undefined) {
      check(item.testStatus === (status === 'passed' ? 'expected' : 'unexpected'), `${errorPrefix}_inconsistent`)
    }
    if (status === 'passed') passed++
    else failed++
    cases.push({ title: item.title, status })
  }
  check(stats.expected === passed && stats.unexpected === failed, `${errorPrefix}_inconsistent`)
  check(passed + failed === cases.length, `${errorPrefix}_inconsistent`)
  check((exitCode === 1) === (failed > 0), `${errorPrefix}_exit_mismatch`)
  for (const fragment of requiredFragments) {
    findAssertion(cases, fragment, `${errorPrefix}_missing_assertion`)
  }
  return { total: cases.length, passed, failed, cases }
}

async function runVitest(root, scratch, tests, signal, errorPrefix, { testNamePattern = null, requiredFragments = null } = {}) {
  const webRoot = resolveWebRoot(root)
  const expectedFiles = tests.map(rel => resolveExpectedWebFile(webRoot, rel, `${errorPrefix}_file_missing`))
  const bin = resolveWebBin(root, 'vitest')
  const report = join(scratch, `${randomUUID()}.json`)
  const args = ['run', ...tests, '--retry=0', '--reporter=json', '--outputFile', report]
  if (testNamePattern !== null) args.push('-t', testNamePattern)
  const options = {
    cwd: webRoot,
    env: { HOME: scratch, TMPDIR: scratch, PATH: process.env.PATH, LC_ALL: 'C' },
    signal,
    timeout: 120_000,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024
  }
  let exitCode = 0
  try {
    await execFileAsync(bin, args, options)
  } catch (error) {
    if (error.code !== 1) throw error
    exitCode = 1
  }
  return parseVitestReport(report, { webRoot, expectedFiles, exitCode, requiredFragments, errorPrefix })
}

async function runPlaywrightSpec(root, scratch, spec, signal, errorPrefix, { requiredFragments = [] } = {}) {
  const webRoot = resolveWebRoot(root)
  const expectedAbs = resolveExpectedWebFile(webRoot, spec, `${errorPrefix}_spec_missing`)
  const bin = resolveWebBin(root, 'playwright')
  const report = join(scratch, `${randomUUID()}.json`)
  const options = {
    cwd: webRoot,
    env: { ...playwrightEnv(scratch), PLAYWRIGHT_JSON_OUTPUT_NAME: report },
    signal,
    timeout: 240_000,
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024
  }
  let exitCode = 0
  try {
    await execFileAsync(
      bin,
      ['test', spec, '--reporter=json', '--retries=0', '--workers=1'],
      options
    )
  } catch (error) {
    if (error.code !== 1) throw error
    exitCode = 1
  }
  return parsePlaywrightReport(report, { webRoot, expectedSpec: spec, expectedAbs, requiredFragments, exitCode, errorPrefix })
}

function findAssertion(rows, fragment, errorCode) {
  const matched = rows.filter(row => row.title.includes(fragment))
  check(matched.length === 1, errorCode)
  return matched[0]
}

async function runDesignChild(root, scratch, mode, query, signal) {
  const realRoot = realpathSync(root)
  const designFile = join(realRoot, 'design/ui/agentflow/index.html')
  const webPkg = join(realRoot, 'app/apps/web/package.json')
  check(existsSync(designFile), 'design_file_missing')
  check(existsSync(webPkg), 'web_package_missing')
  const realDesign = realpathSync(designFile)
  const realWebPkg = realpathSync(webPkg)
  check(realDesign.startsWith(realRoot + sep) && realWebPkg.startsWith(realRoot + sep), 'design_path_escape')
  const { stdout } = await execFileAsync(
    process.execPath,
    [here, 'design', mode, realDesign, realWebPkg, query ?? ''],
    {
      cwd: realRoot,
      env: playwrightEnv(scratch),
      signal,
      timeout: 90_000,
      encoding: 'utf8',
      maxBuffer: 8 * 1024 * 1024
    }
  )
  return JSON.parse(stdout)
}

export function designProbes({ root, scratch }) {
  return {
    focused: {
      rules: ['render', 'search_input', 'search_negative', 'offline_negative', 'reconnect_send'],
      timeoutMs: 120_000,
      run: signal => runDesignChild(root, scratch, 'focused', '', signal)
    },
    pair: {
      rule: 'design_search',
      timeoutMs: 90_000,
      subjects: {
        browser: ({ query }, signal) => runDesignChild(root, scratch, 'pair', query, signal)
      },
      positive: {
        input: { query: 'd-start' },
        expected: { matched: true, clearVisible: false, pageErrors: 0 }
      },
      negative: {
        input: { query: '__qa_nonexistent_screen_2257__' },
        expected: { matched: false, clearVisible: true, pageErrors: 0 }
      }
    }
  }
}

export function pmComposerProbes({ root, scratch }) {
  return {
    focused: {
      rules: ['pm_unit', 'pm_denial_draft', 'pm_e2e'],
      timeoutMs: 300_000,
      run: async signal => {
        const webRoot = resolveWebRoot(root)
        const pmRequestFile = resolveExpectedWebFile(webRoot, pmRequestUnitTest, 'pm_unit_file_missing')
        const roleChatFile = resolveExpectedWebFile(webRoot, roleChatUnitTest, 'pm_unit_file_missing')
        const unit = await runVitest(root, scratch, pmUnitTests, signal, 'pm_unit')
        const pmRequestRows = unit.rows.filter(row => row.file === pmRequestFile)
        const roleChatRows = unit.rows.filter(row => row.file === roleChatFile)
        const deniedRows = pmDeniedFragments.map(fragment => findAssertion(pmRequestRows, fragment, 'missing_pm_assertion'))
        for (const fragment of roleChatRequiredFragments) {
          findAssertion(roleChatRows, fragment, 'missing_role_chat_assertion')
        }
        const e2e = await runPlaywrightSpec(root, scratch, pmE2eSpec, signal, 'pm_e2e', {
          requiredFragments: pmE2eRequiredFragments
        })
        const failures = []
        for (const row of unit.failed) failures.push({ rule: 'pm_unit', kind: 'unit_failed', subject: row.title })
        for (const row of deniedRows) {
          if (row.status !== 'passed') failures.push({ rule: 'pm_denial_draft', kind: 'denial_draft_failed', subject: row.title })
        }
        for (const item of e2e.cases) {
          if (item.status === 'failed') failures.push({ rule: 'pm_e2e', kind: 'e2e_failed', subject: item.title })
        }
        return {
          checks: { pm_unit: unit.rows.length, pm_denial_draft: deniedRows.length, pm_e2e: e2e.total },
          failures
        }
      }
    },
    pair: {
      rule: 'pm_denial_and_draft',
      timeoutMs: 120_000,
      subjects: {
        pmComposer: async (kind, signal) => {
          check(kind === 'allowed' || kind === 'denied', 'invalid_pm_pair_kind')
          const fragments = kind === 'allowed' ? pmAllowedFragments : pmDeniedFragments
          const unit = await runVitest(root, scratch, [pmRequestUnitTest], signal, 'pm_pair', {
            testNamePattern: buildTestNamePattern(fragments),
            requiredFragments: fragments
          })
          const allPassed = fragments.every(
            fragment => findAssertion(unit.rows, fragment, 'missing_pm_assertion').status === 'passed'
          )
          return kind === 'allowed'
            ? { delivered: allPassed, blockedWithDraftKept: false }
            : { delivered: false, blockedWithDraftKept: allPassed }
        }
      },
      positive: { input: 'allowed', expected: { delivered: true, blockedWithDraftKept: false } },
      negative: { input: 'denied', expected: { delivered: false, blockedWithDraftKept: true } }
    }
  }
}

export function conflictProbes({ root, scratch }) {
  return {
    focused: {
      rules: ['conflict_unit'],
      timeoutMs: 120_000,
      run: async signal => {
        const unit = await runVitest(root, scratch, [conflictUnitTest], signal, 'conflict_unit')
        for (const fragment of [...conflictValidFragments, ...conflictInvalidFragments]) {
          findAssertion(unit.rows, fragment, 'missing_conflict_assertion')
        }
        return {
          checks: { conflict_unit: unit.rows.length },
          failures: unit.failed.map(row => ({ rule: 'conflict_unit', kind: 'unit_failed', subject: row.title }))
        }
      }
    },
    pair: {
      rule: 'work_key_conflict',
      timeoutMs: 120_000,
      subjects: {
        conflictCard: async (kind, signal) => {
          check(kind === 'valid_draft' || kind === 'invalid_draft', 'invalid_conflict_pair_kind')
          const fragments = kind === 'valid_draft' ? conflictValidFragments : conflictInvalidFragments
          const unit = await runVitest(root, scratch, [conflictUnitTest], signal, 'conflict_pair', {
            testNamePattern: buildTestNamePattern(fragments),
            requiredFragments: fragments
          })
          const allPassed = fragments.every(
            fragment => findAssertion(unit.rows, fragment, 'missing_conflict_assertion').status === 'passed'
          )
          return kind === 'valid_draft'
            ? { resolved: allPassed, blockedInvalid: false }
            : { resolved: false, blockedInvalid: allPassed }
        }
      },
      positive: { input: 'valid_draft', expected: { resolved: true, blockedInvalid: false } },
      negative: { input: 'invalid_draft', expected: { resolved: false, blockedInvalid: true } }
    }
  }
}

const loadTimeoutMs = 10_000
const controlTimeoutMs = 5_000

function isTimeoutError(error) {
  return error?.name === 'TimeoutError'
}

async function waitVisible(locator, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function waitAndClick(locator, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    await locator.click({ timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function waitAndFill(locator, value, timeout = controlTimeoutMs) {
  try {
    await locator.waitFor({ state: 'visible', timeout })
    await locator.fill(value, { timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function pressKey(locator, key, timeout = controlTimeoutMs) {
  try {
    await locator.press(key, { timeout })
    return true
  } catch (error) {
    if (isTimeoutError(error)) return false
    throw error
  }
}

async function readText(locator, timeout = controlTimeoutMs) {
  try {
    return (await locator.textContent({ timeout }))?.trim() ?? ''
  } catch (error) {
    if (isTimeoutError(error)) return ''
    throw error
  }
}

async function readInputValue(locator, timeout = controlTimeoutMs) {
  try {
    return await locator.inputValue({ timeout })
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function readDisabled(locator, timeout = controlTimeoutMs) {
  try {
    return await locator.isDisabled({ timeout })
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function readEnabled(locator, timeout = controlTimeoutMs) {
  try {
    return await locator.isEnabled({ timeout })
  } catch (error) {
    if (isTimeoutError(error)) return null
    throw error
  }
}

async function runDesignBrowser(mode, designFile, webPkg, query) {
  const { chromium } = createRequire(webPkg)('@playwright/test')
  check(chromium && typeof chromium.launch === 'function', 'playwright_chromium_unavailable')
  const browser = await chromium.launch({ headless: true })
  const url = pathToFileURL(designFile).href
  try {
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } })
    const page = await context.newPage()
    const pageErrors = []
    page.on('pageerror', error => pageErrors.push(String(error?.message ?? error)))
    if (mode === 'pair') {
      await page.goto(url, { waitUntil: 'domcontentloaded' })
      await page.locator('#search').waitFor({ state: 'visible', timeout: loadTimeoutMs })
      await page.locator('#search').fill(query, { timeout: controlTimeoutMs })
      const matched = (await page.locator('#links [data-go]').count()) > 0
      const clearVisible = await page.locator('#links [data-act="clear"]').isVisible()
      return { matched, clearVisible, pageErrors: pageErrors.length }
    }
    const checks = {
      render: 0,
      search_input: 0,
      search_negative: 0,
      offline_negative: 0,
      reconnect_send: 0
    }
    const failures = []
    await page.goto(url, { waitUntil: 'domcontentloaded' })
    await waitVisible(page.locator('#links [data-go]').first(), loadTimeoutMs)
    const appVisible = await page.locator('#app').isVisible()
    const heading = await readText(page.locator('h1').first())
    const initialCount = await page.locator('#links [data-go]').count()
    const frameCount = await page.locator('#viewport iframe').count()
    checks.render++
    if (!appVisible || !heading || initialCount < 1 || frameCount < 1 || pageErrors.length > 0) {
      failures.push({ rule: 'render', kind: 'render_failed' })
    }

    const searchInput = page.locator('#search')
    const searchFilled = await waitAndFill(searchInput, 'd-start')
    const hitClicked = searchFilled && await waitAndClick(page.locator('#links [data-go="d-start"]'))
    const afterTitle = hitClicked ? await readText(page.locator('h1').first()) : ''
    const afterFrames = hitClicked ? await page.locator('#viewport iframe').count() : 0
    checks.search_input++
    if (!searchFilled || !hitClicked || !afterTitle || afterFrames < 1) {
      failures.push({ rule: 'search_input', kind: 'search_input_failed' })
    }

    const negFilled = await waitAndFill(searchInput, '__qa_nonexistent_screen_2257__')
    const negMatches = negFilled ? await page.locator('#links [data-go]').count() : -1
    const clearClicked = negFilled && await waitAndClick(page.locator('#links [data-act="clear"]'))
    const clearedValue = clearClicked ? await readInputValue(searchInput) : null
    const restoredCount = clearClicked ? await page.locator('#links [data-go]').count() : 0
    checks.search_negative++
    if (!negFilled || negMatches !== 0 || !clearClicked || clearedValue !== '' || restoredCount < 1) {
      failures.push({ rule: 'search_negative', kind: 'search_negative_failed' })
    }

    const offlineUrl = `${url}?embed&device=Web&theme=light&screen=flow-offline`
    const offlineErrorsStart = pageErrors.length
    await page.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
    const frame = page.frameLocator('#viewport iframe')
    const sendBtn = frame.locator('.path-send')
    const reply = frame.getByRole('textbox', { name: '답장' })
    const receipts = frame.getByRole('log').getByText('PR 리뷰에게 답장 요청', { exact: true })
    const sendVisible = await waitVisible(sendBtn, loadTimeoutMs)
    const replyVisible = await waitVisible(reply)
    let offlineFailed = !sendVisible || !replyVisible
    if (!offlineFailed) {
      const disabledOffline = await readDisabled(sendBtn)
      const pressed = await pressKey(reply, 'Enter')
      const receiptsWhileOffline = await receipts.count()
      const draftWhileOffline = await readInputValue(reply)
      if (
        disabledOffline !== true ||
        !pressed ||
        receiptsWhileOffline !== 0 ||
        typeof draftWhileOffline !== 'string' ||
        !draftWhileOffline.includes('재연결 테스트')
      ) {
        offlineFailed = true
      }
    }
    if (pageErrors.length > offlineErrorsStart) {
      offlineFailed = true
    }
    checks.offline_negative++
    if (offlineFailed) {
      failures.push({ rule: 'offline_negative', kind: 'offline_guard_failed' })
    }

    const reconnectPage = await context.newPage()
    const reconnectPageErrors = []
    reconnectPage.on('pageerror', error => reconnectPageErrors.push(String(error?.message ?? error)))
    try {
      await reconnectPage.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
      const reconnectFrame = reconnectPage.frameLocator('#viewport iframe')
      const reconnectSendBtn = reconnectFrame.locator('.path-send')
      const reconnectNoticeBtn = reconnectFrame.locator('.path-notice').getByRole('button', { name: '다시 연결' })
      const reconnectNoticeSendBtn = reconnectFrame.locator('.path-notice [data-path="send"]')
      const reconnectReceipts = reconnectFrame.getByRole('log').getByText('PR 리뷰에게 답장 요청', { exact: true })
      const reconnectSendVisible = await waitVisible(reconnectSendBtn, loadTimeoutMs)
      const reconnected = reconnectSendVisible && await waitAndClick(reconnectNoticeBtn)
      const enabledAfterReconnect = reconnected ? await readEnabled(reconnectSendBtn) : null
      const noticeSent = reconnected && await waitAndClick(reconnectNoticeSendBtn)
      let receiptsAfterSend = 0
      if (noticeSent) {
        await waitVisible(reconnectReceipts.first())
        receiptsAfterSend = await reconnectReceipts.count()
      }
      checks.reconnect_send++
      if (
        !reconnectSendVisible ||
        !reconnected ||
        enabledAfterReconnect !== true ||
        !noticeSent ||
        receiptsAfterSend !== 1 ||
        reconnectPageErrors.length > 0
      ) {
        failures.push({ rule: 'reconnect_send', kind: 'reconnect_send_failed' })
      }
    } finally {
      await reconnectPage.close?.()
    }

    return { checks, failures }
  } finally {
    await browser.close()
  }
}

if (process.argv[1] && realpathSync(process.argv[1]) === here) {
  const [command, mode, designFile, webPkg, query] = process.argv.slice(2)
  check(command === 'design' && (mode === 'focused' || mode === 'pair'), 'invalid_probe_command')
  const output = await runDesignBrowser(mode, designFile, webPkg, query ?? '')
  console.log(JSON.stringify(output))
}
