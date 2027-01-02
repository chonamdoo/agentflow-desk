import { execFile } from 'node:child_process'
import { existsSync, realpathSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, sep } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { promisify } from 'node:util'
import { catalogFiles, catalogScreens } from './qa-scope.mjs'

const here = realpathSync(fileURLToPath(import.meta.url))
const execFileAsync = promisify(execFile)
const check = (ok, message) => { if (!ok) throw new Error(message) }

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

async function runDesignChild(root, scratch, mode, query, signal) {
  const realRoot = realpathSync(root)
  const designFile = join(realRoot, 'docs/design/nara/components.html')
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

export function designCatalogProbes({ root, scratch, scratchFor, changes = [], screens = [] }) {
  const base = realpathSync(root)
  const folder = join(base, 'docs/design/nara')
  const execution = { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false }
  const targets = new Set(screens)
  let needsScreens = false
  for (const { path, oldPath } of changes) {
    for (const file of [path, oldPath]) {
      const name = /^docs\/design\/nara\/([^/]+)\.(css|js)$/.exec(file)?.[1]
      if (Object.hasOwn(catalogScreens, name)) {
        for (const query of catalogScreens[name]) targets.add(query)
      } else if (file === 'docs/design/nara/onboarding.js') targets.add('onboarding')
      else if (catalogFiles.includes(file)) needsScreens = true
    }
  }
  const aliases = new Map([['menus','menuBot'],['gallery','gallerySwarm'],['approvals','threadApprovals'],['onboarding','onboardTools']])
  const first = targets.values().next().value
  async function run(mode, signal, query = '') {
    check((!needsScreens || screens.length) && targets.size && [...targets].every(target => typeof target === 'string' && target.trim() && target === target.trim()), 'design_scope_missing')
    for (const path of ['check-feature-links.mjs', 'index.html', 'Nara-설정-비교.html', 'Nara-피처맵.html', '../../qa/desk-feature-map.md', '../../../app/apps/web/package.json']) {
      check(realpathSync(join(folder, path)).startsWith(base + sep), 'design_path_escape')
    }
    const temp = scratchFor ? scratchFor('design-catalog-' + mode) : scratch
    const argv = [join(folder, 'check-feature-links.mjs'), mode]
    if (query !== '') argv.push(query)
    const { stdout } = await execFileAsync(process.execPath, argv, {
      cwd: base, env: playwrightEnv(temp), signal, timeout: 360_000
    })
    return JSON.parse(stdout)
  }
  return {
    focused: {
      execution,
      rules: ['screens'],
      timeoutMs: 390_000,
      run: async signal => {
        let executed = 0
        const count = value => Number.isSafeInteger(value) && value > 0
        for (const query of targets) {
          const dedicated = query === 'approvals' || query === 'onboarding'
          const result = dedicated ? await run(query, signal) : await run('focused', signal, query)
          if (query === 'pair') {
            check(result.mode === 'focused-pair' && result.errors === 0 && count(result.routesChecked), 'design_pair_missing')
            executed += result.routesChecked
            continue
          }
          const runs = dedicated ? result[query + 'Cases'] : result.executedRuns
          if (dedicated) {
            check(count(query === 'onboarding' ? result.journeys : result.smallSendCases), 'design_' + query + '_missing')
          } else {
            check(result.scope === 'focused-screen' && result.target === query && result.fullCheckPassed === false, 'design_wrong_target:' + query)
          }
          if (result.selectedRuns !== undefined) {
            check(count(result.selectedRuns) && runs >= result.selectedRuns, 'design_target_incomplete:' + query)
          }
          check(count(runs) && Array.isArray(result.failures) && result.failures.length === 0, 'design_target_missing:' + query)
          executed += runs
        }
        check(executed > 0, 'design_scope_missing')
        return { checks: { screens: executed }, failures: [] }
      }
    },
    pair: {
      execution,
      rule: 'catalog_search',
      timeoutMs: 90_000,
      subjects: { browser: ({ query }, signal) => run('pair', signal, query) },
      positive: { input: { query: aliases.get(first) ?? first }, expected: { matched: 1, targetVisible: true, errors: 0 } },
      negative: { input: { query: '__qa_missing_map_row__' }, expected: { matched: 0, targetVisible: false, errors: 0 } }
    }
  }
}

export function designProbes({ root, scratch, scratchFor, changes = [] }, shellFiles = []) {
  const focusedScratch = scratchFor ? scratchFor('design-focused') : scratch
  const pairScratch = scratchFor ? scratchFor('design-pair') : scratch
  const checker = 'docs/design/nara/check.mjs'
  const partsFiles = ['design/tokens/shared-parts.json', 'docs/design/nara/PARTS.md']
  const shellChanged = changes.some(({ path, oldPath }) => shellFiles.includes(path) || shellFiles.includes(oldPath))
  const partsChanged = changes.some(({ path, oldPath }) => partsFiles.includes(path) || partsFiles.includes(oldPath))
  const checkChanged = changes.some(({ path, oldPath }) => path === checker || oldPath === checker)
  const composerChanged = changes.some(({ path, oldPath }) => [path, oldPath].includes('docs/design/nara/composer.css'))
  const commonChanged = changes.some(({ path, oldPath }) => [path, oldPath].some(file => /^docs\/design\/nara\/(?:common-parts\.(?:css|js)|icons\.js|parts\.js)$/.test(file)))
  return {
    focused: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false },
      rules: ['render', 'search_input', 'search_negative', 'offline_negative', 'reconnect_send'],
      timeoutMs: 120_000,
      run: async signal => {
        const modes = []
        if (shellChanged) modes.push('shell', 'shellGeometry', 'shellStates', 'density', 'partsTable')
        else if (partsChanged) modes.push('partsTable')
        if (checkChanged) modes.push('pins', 'mirror')
        if (composerChanged) modes.push('composer')
        if (commonChanged) modes.push('common')
        if (modes.length) {
          const base = realpathSync(root)
          const script = realpathSync(join(base, checker))
          check(script.startsWith(base + sep), 'design_path_escape')
          await execFileAsync(process.execPath, [script, ...modes], {
            cwd: base, env: playwrightEnv(focusedScratch), signal, timeout: 90_000
          })
        }
        return runDesignChild(root, focusedScratch, 'focused', '', signal)
      }
    },
    pair: {
      execution: { mode: 'read-only', isolation: 'per-scratch', locks: [], cancellable: true, dedup: false },
      rule: 'design_search',
      timeoutMs: 90_000,
      subjects: {
        browser: ({ query }, signal) => runDesignChild(root, pairScratch, 'pair', query, signal)
      },
      positive: {
        input: { query: '예약' },
        expected: { matched: true, targetVisible: true, emptyCount: false, pageErrors: 0 }
      },
      negative: {
        input: { query: '__qa_nonexistent_screen_2257__' },
        expected: { matched: false, targetVisible: false, emptyCount: true, pageErrors: 0 }
      }
    }
  }
}

const loadTimeoutMs = 10_000
const controlTimeoutMs = 5_000
const offlineSettleMs = 300
const offlinePollIntervalMs = 50
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))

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
    const drainPageErrors = () => pageErrors.splice(0).length
    page.on('pageerror', error => pageErrors.push(String(error?.message ?? error)))
    if (mode === 'pair') {
      let matched = false
      let targetVisible = false
      let emptyCount = false
      try {
        await page.goto(url, { waitUntil: 'domcontentloaded' })
        await page.locator('[data-t="tab:fn"]').waitFor({ state: 'visible', timeout: loadTimeoutMs })
        await page.locator('[data-t="tab:fn"]').click({ timeout: controlTimeoutMs })
        await page.locator('#fq').waitFor({ state: 'visible', timeout: loadTimeoutMs })
        await page.locator('#fq').fill(query, { timeout: controlTimeoutMs })
        matched = (await page.locator('#fnd button.lk').count()) > 0
        targetVisible = await page.locator('#fnd tr').filter({ hasText: query }).locator('button.lk').first().isVisible()
        emptyCount = (await readText(page.locator('#fnd b.num'))) === '0개'
      } finally {
        await page.close?.()
      }
      return { matched, targetVisible, emptyCount, pageErrors: drainPageErrors() }
    }
    const checks = {
      render: 0,
      search_input: 0,
      search_negative: 0,
      offline_negative: 0,
      reconnect_send: 0
    }
    const failures = []
    const offlineUrl = `${url}?cd=off&light=1`
    let offlineFailed = false
    try {
      await page.goto(url, { waitUntil: 'domcontentloaded' })
      await waitVisible(page.locator('#tools [data-t="tab:fn"]'), loadTimeoutMs)
      const toolsVisible = await page.locator('#tools').isVisible()
      const frameVisible = await page.locator('#stage .f').isVisible()
      const heading = await readText(page.locator('#stage h1').first())
      const navCount = await page.locator('#tools [data-t^="tab:"]').count()
      const renderErrors = drainPageErrors()
      checks.render++
      if (!toolsVisible || !frameVisible || !heading || navCount < 1 || renderErrors > 0) {
        failures.push({ rule: 'render', kind: 'render_failed' })
      }

      const fnTab = page.locator('#tools [data-t="tab:fn"]')
      const openedFn = await waitAndClick(fnTab)
      const searchInput = page.locator('#fq')
      const searchFilled = openedFn && await waitAndFill(searchInput, '예약')
      const hitBtn = page.locator('#fnd tr').filter({ hasText: '예약' }).locator('button.lk').first()
      const hitClicked = searchFilled && await waitAndClick(hitBtn)
      const afterTitle = hitClicked ? await readText(page.locator('#stage h1').first()) : ''
      const afterFrame = hitClicked ? await page.locator('#stage .f').isVisible() : false
      const searchErrors = drainPageErrors()
      checks.search_input++
      if (!openedFn || !searchFilled || !hitClicked || !afterTitle || !afterFrame || searchErrors > 0) {
        failures.push({ rule: 'search_input', kind: 'search_input_failed' })
      }

      const reopenedFn = await waitAndClick(fnTab)
      const negFilled = reopenedFn && await waitAndFill(searchInput, '__qa_nonexistent_screen_2257__')
      const negMatches = negFilled ? await page.locator('#fnd button.lk').count() : -1
      const negEmptyCount = negFilled ? (await readText(page.locator('#fnd b.num'))) === '0개' : false
      const cleared = negFilled && await waitAndFill(searchInput, '')
      const clearedValue = cleared ? await readInputValue(searchInput) : null
      const restoredCount = cleared ? await page.locator('#fnd button.lk').count() : 0
      const negErrors = drainPageErrors()
      checks.search_negative++
      if (!reopenedFn || !negFilled || negMatches !== 0 || !negEmptyCount || !cleared || clearedValue !== '' || restoredCount < 1 || negErrors > 0) {
        failures.push({ rule: 'search_negative', kind: 'search_negative_failed' })
      }

      await page.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
      const sendBtn = page.locator('#stage [data-a="send"]')
      const reply = page.locator('#msg')
      const offlineNote = page.locator('#stage [data-shape="끊김 한 줄"][role="status"]')
      const messages = page.locator('#log p.me')
      const sendVisible = await waitVisible(sendBtn, loadTimeoutMs)
      const replyVisible = await waitVisible(reply)
      const noteVisible = await waitVisible(offlineNote)
      offlineFailed = !sendVisible || !replyVisible || !noteVisible
      if (!offlineFailed) {
        const initialMessages = await messages.count()
        const disabledOffline = await readDisabled(sendBtn)
        const filledDraft = await waitAndFill(reply, '재연결 테스트')
        const pressed = filledDraft && await pressKey(reply, 'Enter')
        if (disabledOffline !== true || !filledDraft || !pressed) {
          offlineFailed = true
        } else {
          const deadline = Date.now() + offlineSettleMs
          while (!offlineFailed) {
            const messagesWhileOffline = await messages.count()
            const draftWhileOffline = await readInputValue(reply)
            if (
              messagesWhileOffline !== initialMessages ||
              typeof draftWhileOffline !== 'string' ||
              !draftWhileOffline.includes('재연결 테스트') ||
              pageErrors.length > 0
            ) {
              offlineFailed = true
              break
            }
            const remaining = deadline - Date.now()
            if (remaining <= 0) break
            await sleep(Math.min(offlinePollIntervalMs, remaining))
          }
        }
      }
    } finally {
      await page.close?.()
    }
    if (drainPageErrors() > 0) {
      offlineFailed = true
    }
    checks.offline_negative++
    if (offlineFailed) {
      failures.push({ rule: 'offline_negative', kind: 'offline_guard_failed' })
    }

    const reconnectPage = await context.newPage()
    const reconnectPageErrors = []
    reconnectPage.on('pageerror', error => reconnectPageErrors.push(String(error?.message ?? error)))
    let reconnectSendVisible = false
    let reconnected = false
    let enabledAfterReconnect = null
    let draftFilled = false
    let messageSent = false
    let messagesAfterSend = 0
    let beforeSendCount = 0
    try {
      await reconnectPage.goto(offlineUrl, { waitUntil: 'domcontentloaded' })
      const reconnectSendBtn = reconnectPage.locator('#stage [data-a="send"]')
      const reconnectBtn = reconnectPage.locator('#tools [data-t="cd:"]')
      const reconnectReply = reconnectPage.locator('#msg')
      const reconnectMessages = reconnectPage.locator('#log p.me')
      reconnectSendVisible = await waitVisible(reconnectSendBtn, loadTimeoutMs)
      beforeSendCount = reconnectSendVisible ? await reconnectMessages.count() : 0
      reconnected = reconnectSendVisible && await waitAndClick(reconnectBtn)
      enabledAfterReconnect = reconnected ? await readEnabled(reconnectSendBtn) : null
      draftFilled = reconnected && await waitAndFill(reconnectReply, '재연결 테스트')
      messageSent = draftFilled && await waitAndClick(reconnectSendBtn)
      if (messageSent) {
        const deadline = Date.now() + controlTimeoutMs
        while (Date.now() < deadline) {
          messagesAfterSend = await reconnectMessages.count()
          if (messagesAfterSend === beforeSendCount + 1) break
          await sleep(offlinePollIntervalMs)
        }
      }
    } finally {
      await reconnectPage.close?.()
    }
    checks.reconnect_send++
    if (
      !reconnectSendVisible ||
      !reconnected ||
      enabledAfterReconnect !== true ||
      !draftFilled ||
      !messageSent ||
      messagesAfterSend !== beforeSendCount + 1 ||
      reconnectPageErrors.length > 0
    ) {
      failures.push({ rule: 'reconnect_send', kind: 'reconnect_send_failed' })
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
