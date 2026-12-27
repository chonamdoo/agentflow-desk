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
            "  'devices -l') printf 'List of devices attached\\nemulator-5554 device product:sdk model:Pixel_8\\n' ;;",
            "  *'emu avd name') printf 'Pixel_8\\nOK\\n' ;;",
            "  *'dumpsys window') if [ -e \"\$root/device.locked\" ]; then echo 'isKeyguardShowing=true'; else echo 'isKeyguardShowing=false'; fi ;;",
            "  *'screencap -p') exec /bin/cat \"\$root/frame.png\" ;;",
            "  *) exit 1 ;;",
            "esac",
        )
        script(File(root, "bin/xcrun"), "exit 1")
        script(File(root, "bin/emulator"), "exit 0")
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
}
