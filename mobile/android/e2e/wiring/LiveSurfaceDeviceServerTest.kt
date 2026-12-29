package com.agentflow.mobile.e2e

import android.graphics.Bitmap
import com.agentflow.mobile.ALL_LIVE_CAPABILITIES
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.formatLiveSurfaceDisplayName
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.data.repository.LiveSurfaceRepositoryImpl
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class LiveSurfaceDeviceServerTest : WiringServerCase() {
    private val viewModels = mutableListOf<LiveSurfaceViewModel>()
    private val lockFlag get() = File(root, "device.locked")

    override fun startServer() {
        startDesk { root ->
            installFakeTools(root)
            mapOf(
                "PATH" to "${File(root, "bin").absolutePath}:/usr/bin:/bin:/usr/sbin:/sbin",
                "ANDROID_HOME" to File(root, "no-sdk").absolutePath,
                "ANDROID_SDK_ROOT" to File(root, "no-sdk").absolutePath,
            )
        }
    }

    private fun installFakeTools(root: File) {
        val frame = Bitmap.createBitmap(36, 80, Bitmap.Config.ARGB_8888)
        File(root, "frame.png").outputStream().use { frame.compress(Bitmap.CompressFormat.PNG, 100, it) }
        script(
            File(root, "bin/adb"),
            "root=\${0%/bin/*}",
            "case \"\$*\" in",
            "  'devices -l')",
            "    printf 'List of devices attached\\n'",
            "    if [ ! -e \"\$root/emulator5554.killed\" ]; then",
            "      printf 'emulator-5554 device product:sdk model:Pixel_8\\n'",
            "    fi",
            "    if [ -e \"\$root/avd.pixel_mirror.running\" ]; then",
            "      printf 'emulator-5556 device product:sdk model:Pixel_Mirror\\n'",
            "    fi",
            "    ;;",
            "  '-s emulator-5554 emu avd name') printf 'Pixel_8\\nOK\\n' ;;",
            "  '-s emulator-5556 emu avd name') printf 'Pixel_Mirror\\nOK\\n' ;;",
            "  *'shell getprop sys.boot_completed') printf '1\\n' ;;",
            "  *'dumpsys window') if [ -e \"\$root/device.locked\" ]; then echo 'isKeyguardShowing=true'; else echo 'isKeyguardShowing=false'; fi ;;",
            "  *'screencap -p') exec /bin/cat \"\$root/frame.png\" ;;",
            "  *'emu kill')",
            "    printf '%s\\n' \"\$*\" >> \"\$root/emu_kill.log\"",
            "    case \"\$*\" in",
            "      *emulator-5554*) touch \"\$root/emulator5554.killed\" ;;",
            "      *emulator-5556*) rm -f \"\$root/avd.pixel_mirror.running\" ;;",
            "    esac",
            "    ;;",
            "  *) exit 1 ;;",
            "esac",
        )
        script(
            File(root, "bin/xcrun"),
            "root=\${0%/bin/*}",
            "if [ \"\$1\" = \"simctl\" ] && [ \"\$2\" = \"list\" ] && [ \"\$3\" = \"devices\" ] && [ -e \"\$root/ios.simctl.json\" ]; then",
            "  exec /bin/cat \"\$root/ios.simctl.json\"",
            "fi",
            "exit 1",
        )
        script(
            File(root, "bin/emulator"),
            "root=\${0%/bin/*}",
            "if [ \"\$1\" = \"-list-avds\" ]; then",
            "  if [ -e \"\$root/avd.list\" ]; then exec /bin/cat \"\$root/avd.list\"; fi",
            "  exit 0",
            "fi",
            "printf '%s\\n' \"\$*\" >> \"\$root/emulator.log\"",
            "if [ -e \"\$root/avd.fail\" ]; then",
            "  echo 'emulator failed' >&2",
            "  exit 1",
            "fi",
            "touch \"\$root/avd.pixel_mirror.running\"",
            "sleep 2",
        )
    }

    private fun script(file: File, vararg lines: String) {
        file.writeText((listOf("#!/bin/sh") + lines).joinToString("\n", postfix = "\n"))
        file.setExecutable(true)
    }

    private fun repository(token: String, scope: MobileScope): LiveSurfaceRepositoryImpl {
        val baseUrl = desks.first().baseUrl
        val host = HostProfile(
            id = "live-device-${viewModels.size}",
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = scope.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        return LiveSurfaceRepositoryImpl(
            hostRepository = InMemoryHostRepository(listOf(host), token),
            api = NetworkModule.provideLiveSurfaceApi(NetworkModule.provideRetrofit(http, json)),
            wsClient = LiveSurfaceWsClient(http),
        )
    }

    private fun phone(
        token: String,
        scope: MobileScope,
        sessionId: String,
        capabilities: LiveSurfaceCapabilities,
    ): LiveSurfaceViewModel {
        val vm = LiveSurfaceViewModel(repository(token, scope))
        viewModels += vm
        compose.runOnIdle {
            vm.attachSession(sessionId, capabilities, isReadOnly = !MobileScope.isMobileOwner(scope.wire))
        }
        await { !vm.state.value.loading }
        return vm
    }

    private fun capabilities(token: String, scope: MobileScope): LiveSurfaceCapabilities =
        runBlocking { Device(token, scope.wire).snapshots.fetchSnapshot().getOrThrow() }.liveSurfaceCapabilities

    private fun withPhones(block: () -> Unit) {
        compose.setContent {}
        try {
            block()
        } finally {
            compose.runOnIdle { viewModels.forEach { it.detachSession() } }
        }
    }

    private fun LiveSurfaceViewModel.showsFrames() =
        frameBytes.value != null && state.value.activeSurface?.state == LiveSurfaceState.LIVE

    @Test
    fun opensAndroidThenSwitchesAndExplainsConflictAndMissingTool() = withPhones {
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val live = capabilities(token, MobileScope.MOBILE_STANDARD)
        assertTrue(live.surfaceAvailable)
        assertTrue(live.remoteControlAvailable)
        assertEquals(LiveCapabilityState.Available, live.android)
        val onMac = System.getProperty("os.name").orEmpty().startsWith("Mac")
        val iosReason = if (onMac) "missing_dependency" else "unsupported_platform"
        assertEquals(LiveCapabilityState.Unavailable(iosReason), live.ios)

        val first = phone(token, MobileScope.MOBILE_STANDARD, createSession("첫 대화"), live)
        compose.runOnIdle { first.openKind(LiveSurfaceKind.ANDROID) }
        await { first.showsFrames() }
        assertEquals("emulator-5554", first.state.value.activeSurface?.displayName)

        val otherToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val second = phone(otherToken, MobileScope.MOBILE_STANDARD, createSession("둘째 대화"), ALL_LIVE_CAPABILITIES)
        compose.runOnIdle { second.openKind(LiveSurfaceKind.ANDROID) }
        await { second.state.value.openFailure != null }
        assertEquals(
            "Android 에뮬레이터 화면을 다른 작업에서 쓰고 있어요. 그 화면을 닫은 뒤 다시 눌러 주세요.",
            second.state.value.openFailure,
        )
        compose.runOnIdle { second.openKind(LiveSurfaceKind.IOS) }
        await { second.state.value.openingKind == null }
        assertEquals(
            if (onMac) "컴퓨터에 iOS 시뮬레이터 도구가 없어요." else "이 컴퓨터에서는 쓸 수 없어요.",
            second.state.value.openFailure,
        )
        assertFalse(second.state.value.isOpen)

        compose.runOnIdle { first.openKind(LiveSurfaceKind.CHROME) }
        await { first.state.value.openingKind == null }
        if (live.chrome == LiveCapabilityState.Available) {
            await { first.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED }
            assertEquals(LiveSurfaceKind.CHROME, first.state.value.activeSurface?.kind)
        } else {
            assertEquals("컴퓨터에 Chrome이 없어요.", first.state.value.openFailure)
            compose.runOnIdle { first.closeOverlay() }
        }
        Thread.sleep(3_000L)
        compose.runOnIdle { first.refreshSurfaces() }
        await { first.state.value.surfaceOfKind(LiveSurfaceKind.ANDROID) == null }

        compose.runOnIdle { second.openKind(LiveSurfaceKind.ANDROID) }
        await { second.showsFrames() }
        assertNull(second.state.value.openFailure)
    }

    @Test
    fun lockedDeviceHidesFramesAndComesBackWithoutATap() = withPhones {
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val vm = phone(
            token,
            MobileScope.MOBILE_STANDARD,
            createSession("잠긴 기기"),
            capabilities(token, MobileScope.MOBILE_STANDARD),
        )
        compose.runOnIdle { vm.openKind(LiveSurfaceKind.ANDROID) }
        await { vm.showsFrames() }

        assertTrue(lockFlag.createNewFile())
        await { vm.state.value.deviceLocked }
        assertNull(vm.frameBytes.value)
        compose.runOnIdle {
            vm.onAppBackgrounded()
            vm.onAppForegrounded()
        }
        await { !vm.state.value.loading }
        assertNull(vm.frameBytes.value)
        assertTrue(vm.state.value.deviceLocked)

        assertTrue(lockFlag.delete())
        await { vm.showsFrames() }
        assertFalse(vm.state.value.deviceLocked)
        assertNull(vm.state.value.errorMessage)
    }

    @Test
    fun readonlyPhoneWatchesButCannotOpenOrControl() = withPhones {
        val sessionId = createSession("보기 전용")
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val owner = phone(
            ownerToken,
            MobileScope.MOBILE_STANDARD,
            sessionId,
            capabilities(ownerToken, MobileScope.MOBILE_STANDARD),
        )
        compose.runOnIdle { owner.openKind(LiveSurfaceKind.ANDROID) }
        await { owner.showsFrames() }
        compose.runOnIdle { owner.claimControl() }
        await { owner.state.value.canSendControlInput }

        val token = pairedToken(MobileScope.MOBILE_READONLY)
        val live = capabilities(token, MobileScope.MOBILE_READONLY)
        assertEquals(LiveCapabilityState.Available, live.android)
        val viewer = phone(token, MobileScope.MOBILE_READONLY, sessionId, live)
        compose.runOnIdle { viewer.openKind(LiveSurfaceKind.ANDROID) }
        await { viewer.showsFrames() }
        assertNotNull(viewer.state.value.activeSurface)
        compose.runOnIdle {
            viewer.claimControl()
            viewer.sendKey(LiveSurfaceKey.HOME)
        }
        assertFalse(viewer.state.value.canSendControlInput)
        assertTrue(owner.state.value.canSendControlInput)

        compose.runOnIdle { viewer.openKind(LiveSurfaceKind.CHROME) }
        await { viewer.state.value.openFailure != null }
        val refused = runBlocking {
            repository(token, MobileScope.MOBILE_READONLY).createSurface(sessionId, LiveSurfaceKind.CHROME, null)
        }.exceptionOrNull() as LiveSurfaceHttpException
        assertEquals(403, refused.statusCode)
    }

    @Test
    fun stoppedAvdBootsWindowlesslyHandlesFailureCloseReopenAndScopedShutdown() = withPhones {
        val avdList = File(root, "avd.list").apply { writeText("Pixel_Mirror\n") }
        val emulatorLog = File(root, "emulator.log")
        val killLog = File(root, "emu_kill.log")
        val failFlag = File(root, "avd.fail")
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val repo = repository(token, MobileScope.MOBILE_STANDARD)
        val sessionId = createSession("꺼진 가상 기기 여정")
        val vm = phone(token, MobileScope.MOBILE_STANDARD, sessionId, capabilities(token, MobileScope.MOBILE_STANDARD))

        val listed = runBlocking { repo.listAndroidTargets() }.getOrThrow()
        assertEquals(listOf("emulator-5554", "avd:Pixel_Mirror"), listed.map { it.id })
        assertEquals(listOf(false, true), listed.map { it.isStopped })
        assertEquals(listOf(null, true), listed.map { it.canBoot })
        assertFalse(emulatorLog.exists())

        compose.runOnIdle { vm.openKind(LiveSurfaceKind.ANDROID) }
        await { vm.state.value.pickerOpen && vm.state.value.targetChoices.size == 2 }
        assertFalse(emulatorLog.exists())

        assertTrue(failFlag.createNewFile())
        compose.runOnIdle { vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror") }
        await { vm.state.value.openFailure != null }
        assertFalse(vm.state.value.isOpen)
        assertTrue(vm.state.value.pickerOpen)
        assertFalse(vm.state.value.openFailure.orEmpty().contains("Android emulator did not"))
        assertTrue(vm.state.value.openFailure.orEmpty().contains("가상 기기"))
        assertTrue(failFlag.delete())

        compose.runOnIdle { vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror") }
        await { vm.showsFrames() }
        assertTrue(emulatorLog.exists())
        val launchArgs = emulatorLog.readText()
        assertTrue(launchArgs.contains("-avd Pixel_Mirror"))
        assertTrue(launchArgs.contains("-no-window"))
        assertEquals("Pixel_Mirror", formatLiveSurfaceDisplayName(vm.state.value.activeSurface?.displayName))

        val activeSurfaceId = requireNotNull(vm.state.value.activeSurfaceId)
        compose.runOnIdle { vm.claimControl() }
        await { vm.state.value.canSendControlInput }
        compose.runOnIdle {
            vm.setTextInputOpen(true)
            vm.editTextDraft("닫았다 열어도 유지")
            vm.closeOverlay()
        }
        await { !vm.state.value.isOpen }
        assertEquals("닫았다 열어도 유지", vm.state.value.textInputDraft)
        assertFalse(killLog.exists())

        compose.runOnIdle { vm.openOverlay(activeSurfaceId) }
        await { vm.showsFrames() }
        assertEquals("닫았다 열어도 유지", vm.state.value.textInputDraft)

        compose.runOnIdle { vm.stopSurface(activeSurfaceId) }
        await { vm.state.value.surfaceOfKind(LiveSurfaceKind.ANDROID) == null }
        assertFalse(killLog.exists())
        assertTrue(File(root, "avd.pixel_mirror.running").delete())
        assertTrue(emulatorLog.delete())

        val projectDir = File(root, "proj").apply { mkdirs() }
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"scoped-p","source":{"type":"local","path":"${projectDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val scopedIssued = call(
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"${MobileScope.MOBILE_STANDARD.wire}","allowLoopback":true,"projectIds":["$projectId"]}""",
        )
        val scopedToken = call(
            "POST",
            "/api/auth/pair/exchange",
            """{"code":"${scopedIssued.text("code")}","deviceName":"scoped","platform":"android","scope":"${MobileScope.MOBILE_STANDARD.wire}","env":"${scopedIssued.text("environmentId")}"}""",
            token = null,
        ).text("sessionToken")
        val scopedSession = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${projectDir.absolutePath}","projectId":"$projectId","title":"제한 대화"}""",
        ).text("sessionId")
        val scopedRepo = repository(scopedToken, MobileScope.MOBILE_STANDARD)
        val scopedTargets = runBlocking { scopedRepo.listAndroidTargets() }.getOrThrow()
        assertEquals(listOf("emulator-5554", "avd:Pixel_Mirror"), scopedTargets.map { it.id })
        assertEquals(listOf(null, false), scopedTargets.map { it.canBoot })
        assertTrue(scopedTargets[1].isBootBlocked)
        assertFalse(scopedTargets[1].bootBlockedReason.isNullOrBlank())
        assertFalse(emulatorLog.exists())

        val scopedVm = phone(scopedToken, MobileScope.MOBILE_STANDARD, scopedSession, capabilities(scopedToken, MobileScope.MOBILE_STANDARD))
        compose.runOnIdle { scopedVm.openKind(LiveSurfaceKind.ANDROID) }
        await { scopedVm.state.value.pickerOpen && scopedVm.state.value.targetChoices.size == 2 }
        compose.runOnIdle { scopedVm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror") }
        await { scopedVm.state.value.openFailure != null }
        assertTrue(scopedVm.state.value.openFailure.orEmpty().contains("프로젝트로 범위가 제한된 휴대폰"))
        assertFalse(emulatorLog.exists())

        val scopedBootRefused = runBlocking {
            scopedRepo.createSurface(scopedSession, LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        }.exceptionOrNull() as LiveSurfaceHttpException
        assertEquals(403, scopedBootRefused.statusCode)
        assertFalse(emulatorLog.exists())

        compose.runOnIdle { scopedVm.openKind(LiveSurfaceKind.ANDROID, "emulator-5554") }
        await { scopedVm.showsFrames() }
        val scopedSurfaceId = requireNotNull(scopedVm.state.value.activeSurfaceId)
        compose.runOnIdle { scopedVm.shutdownDevice(scopedSurfaceId) }
        await { scopedVm.state.value.errorMessage != null }
        assertEquals(
            "이 휴대폰은 공유 기기 전원을 끌 수 없어요. 허용된 컴퓨터에서 종료해 주세요.",
            scopedVm.state.value.errorMessage,
        )
        assertTrue(scopedVm.state.value.isOpen)
        assertNotNull(scopedVm.frameBytes.value)
        assertFalse(killLog.exists())
        compose.runOnIdle { scopedVm.stopSurface(scopedSurfaceId) }
        await { scopedVm.state.value.surfaceOfKind(LiveSurfaceKind.ANDROID) == null }
        assertFalse(killLog.exists())

        val bootedUdid = "8010C576-41B5-4C64-BA6C-8D3CE304109B"
        val iosJson = File(root, "ios.simctl.json").apply {
            writeText(
                """{"devices":{"com.apple.CoreSimulator.SimRuntime.iOS-18-0":[{"udid":"$bootedUdid","name":"iPhone 17","state":"Booted","isAvailable":true},{"udid":"9010C576-41B5-4C64-BA6C-8D3CE304109B","name":"iPhone Off","state":"Shutdown","isAvailable":true}]}}""",
            )
        }
        script(
            File(root, "bin/xcrun"),
            "root=\${0%/bin/*}",
            "if [ \"\$1\" = \"simctl\" ] && [ \"\$2\" = \"list\" ] && [ \"\$3\" = \"devices\" ]; then",
            "  exec /bin/cat \"\$root/ios.simctl.json\"",
            "fi",
            "if [ \"\$1\" = \"simctl\" ] && [ \"\$2\" = \"io\" ]; then",
            "  exec /bin/cat \"\$root/frame.png\"",
            "fi",
            "exit 0",
        )
        if (System.getProperty("os.name").orEmpty().startsWith("Mac")) {
            await { capabilities(scopedToken, MobileScope.MOBILE_STANDARD).ios == LiveCapabilityState.Available }
            val scopedIosTargets = runBlocking { scopedRepo.listIosTargets() }.getOrThrow()
            assertEquals(listOf(bootedUdid), scopedIosTargets.map { it.id })
            val directNullIos = runBlocking {
                scopedRepo.createSurface(scopedSession, LiveSurfaceKind.IOS, null)
            }.exceptionOrNull() as LiveSurfaceHttpException
            assertEquals(403, directNullIos.statusCode)
            val explicitIosCreated = runBlocking {
                scopedRepo.createSurface(scopedSession, LiveSurfaceKind.IOS, bootedUdid)
            }.getOrThrow()
            assertEquals(LiveSurfaceKind.IOS, explicitIosCreated.kind)
            runBlocking { scopedRepo.deleteSurface(explicitIosCreated.surfaceId) }.getOrThrow()
        }
        assertTrue(iosJson.delete())

        val ownerShutdownSession = createSession("무제한 전원 종료")
        val ownerShutdownVm = phone(token, MobileScope.MOBILE_STANDARD, ownerShutdownSession, capabilities(token, MobileScope.MOBILE_STANDARD))
        compose.runOnIdle { ownerShutdownVm.openKind(LiveSurfaceKind.ANDROID, "emulator-5554") }
        await { ownerShutdownVm.showsFrames() }
        val shutdownSurfaceId = requireNotNull(ownerShutdownVm.state.value.activeSurfaceId)
        compose.runOnIdle { ownerShutdownVm.shutdownDevice(shutdownSurfaceId) }
        await { !ownerShutdownVm.state.value.isOpen && ownerShutdownVm.state.value.surfaceOfKind(LiveSurfaceKind.ANDROID) == null }
        assertTrue(killLog.exists())
        assertTrue(killLog.readText().contains("emulator-5554 emu kill"))
        assertEquals("기기 전원을 껐어요.", ownerShutdownVm.state.value.noticeMessage)
        assertNull(ownerShutdownVm.state.value.errorMessage)
        assertTrue(avdList.delete())
    }
}
