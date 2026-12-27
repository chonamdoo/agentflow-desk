package com.agentflow.mobile

import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceConstants
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.LiveSurfaceFrame
import com.agentflow.mobile.core.model.LiveSurfaceFrameCodec
import com.agentflow.mobile.core.model.LiveSurfaceFrameHeader
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKey
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.LiveSurfaceState
import com.agentflow.mobile.core.model.LiveSurfaceSummary
import com.agentflow.mobile.core.model.LiveSurfaceTarget
import com.agentflow.mobile.core.model.LiveSurfaceTicket
import com.agentflow.mobile.domain.repository.LiveSurfaceEventListener
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import com.agentflow.mobile.domain.repository.LiveSurfaceRepository
import com.agentflow.mobile.domain.repository.LiveSurfaceStreamSession
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class LiveSurfaceDeviceSwitchTest {
    private fun runVmTest(block: suspend TestScope.() -> Unit) {
        val dispatcher = StandardTestDispatcher()
        Dispatchers.setMain(dispatcher)
        try {
            runTest(dispatcher) { block() }
        } finally {
            Dispatchers.resetMain()
        }
    }

    private class Desk(var surfaces: List<LiveSurfaceSummary> = emptyList()) : LiveSurfaceRepository {
        val created = mutableListOf<Pair<LiveSurfaceKind, String?>>()
        val deleted = mutableListOf<String>()
        val streamed = mutableListOf<String>()
        val closedStreams = mutableListOf<String>()
        val sent = mutableListOf<LiveSurfaceInputAction>()
        var claims = 0
        var releases = 0
        var pauses = 0
        var resumes = 0
        var targets = listOf(LiveSurfaceTarget("emulator-5554", "Pixel 8"))
        var createError: Throwable? = null
        var createGate: CompletableDeferred<Unit>? = null
        lateinit var listener: LiveSurfaceEventListener

        override suspend fun listSurfaces(sessionId: String) = Result.success(surfaces)

        override suspend fun createSurface(
            sessionId: String,
            kind: LiveSurfaceKind,
            targetId: String?,
        ): Result<LiveSurfaceSummary> {
            created += kind to targetId
            createGate?.await()
            createError?.let { return Result.failure(it) }
            return surface(kind).also { surfaces = surfaces + it }.let { Result.success(it) }
        }

        override suspend fun deleteSurface(surfaceId: String): Result<Unit> {
            deleted += surfaceId
            return Result.success(Unit)
        }

        override suspend fun listAndroidTargets() = Result.success(targets)

        override suspend fun issueTicket(surfaceId: String) = Result.success(
            LiveSurfaceTicket(surfaceId, "tk", LiveSurfaceConstants.WS_PATH, "", 30L, LiveSurfaceConstants.TICKET_SCOPE, true),
        )

        override fun openStream(
            ticket: LiveSurfaceTicket,
            listener: LiveSurfaceEventListener,
        ): Result<LiveSurfaceStreamSession> {
            this.listener = listener
            streamed += ticket.surfaceId
            return Result.success(
                object : LiveSurfaceStreamSession {
                    override fun claimControl(expectedEpoch: Long): Boolean = true.also { claims += 1 }
                    override fun releaseControl(controlEpoch: Long): Boolean = true.also { releases += 1 }
                    override fun sendInput(controlEpoch: Long, action: LiveSurfaceInputAction): String {
                        sent += action
                        return "in-${sent.size}"
                    }
                    override fun pause(reason: String): Boolean = true.also { pauses += 1 }
                    override fun resume(): Boolean = true.also { resumes += 1 }
                    override fun close(reason: String) {
                        closedStreams += ticket.surfaceId
                    }
                },
            )
        }
    }

    private fun TestScope.attached(desk: Desk, isReadOnly: Boolean = false): LiveSurfaceViewModel {
        val vm = LiveSurfaceViewModel(desk)
        vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly, hostKey = "desk-a")
        runCurrent()
        return vm
    }

    private fun TestScope.goLive(desk: Desk, surfaceId: String) {
        desk.listener.onConnected()
        desk.listener.onReady(surfaceId, LiveSurfaceState.LIVE, 1L, 1L, LiveSurfaceControlOwner.NONE, true, null)
        runCurrent()
    }

    private fun frame(seq: Long, generation: Long = 1L) = LiveSurfaceFrame(
        LiveSurfaceFrameHeader(1, LiveSurfaceFrameCodec.PNG, 0, generation, seq, 1_000L, 360, 640),
        byteArrayOf(seq.toByte()),
    )

    @Test
    fun opensEachDeviceOnceAndSwitchesBetweenThem() = runVmTest {
        val desk = Desk()
        val vm = attached(desk)
        vm.openPicker()
        runCurrent()

        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertEquals(listOf<Pair<LiveSurfaceKind, String?>>(LiveSurfaceKind.ANDROID to "emulator-5554"), desk.created)
        assertEquals(LiveSurfaceKind.ANDROID, vm.state.value.activeSurface?.kind)
        goLive(desk, "s-android")
        desk.listener.onFrame(frame(1L))
        runCurrent()
        assertNotNull(vm.frameBytes.value)

        vm.openKind(LiveSurfaceKind.IOS)
        runCurrent()
        assertEquals(LiveSurfaceKind.IOS to null, desk.created.last())
        assertEquals("s-ios", vm.state.value.activeSurfaceId)
        assertNull(vm.frameBytes.value)
        assertTrue("s-android" in desk.closedStreams)

        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertEquals("s-android", vm.state.value.activeSurfaceId)
        assertEquals(2, desk.created.size)

        vm.closeOverlay()
        runCurrent()
        assertTrue(vm.state.value.pickerOpen)
        vm.detachSession()
    }

    @Test
    fun blockedKindsNeverReachTheServerAndSayWhy() = runVmTest {
        val desk = Desk()
        val vm = LiveSurfaceViewModel(desk)
        vm.attachSession(
            "sess-1",
            ALL_LIVE_CAPABILITIES.copy(
                android = LiveCapabilityState.Unavailable("missing_dependency"),
                ios = LiveCapabilityState.Unavailable("unsupported_platform"),
                chrome = LiveCapabilityState.Missing,
            ),
            isReadOnly = false,
        )
        runCurrent()
        val expected = mapOf(
            LiveSurfaceKind.ANDROID to "컴퓨터에 Android 개발 도구(adb)가 없어요.",
            LiveSurfaceKind.IOS to "이 컴퓨터에서는 쓸 수 없어요.",
            LiveSurfaceKind.CHROME to "컴퓨터가 이 기능을 알려 주지 않았어요.",
        )
        expected.forEach { (kind, message) ->
            vm.openKind(kind)
            runCurrent()
            assertEquals(message, vm.state.value.openFailure)
        }
        assertTrue(desk.created.isEmpty())
        vm.detachSession()
    }

    @Test
    fun conflictAndMissingToolAnswersKeepTheCurrentScreenAndExplain() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.CHROME)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-chrome")

        desk.createError = LiveSurfaceHttpException(409, "conflict", code = "in_use")
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertEquals(
            "Android 에뮬레이터 화면을 다른 작업에서 쓰고 있어요. 그 화면을 닫은 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )
        assertTrue(vm.state.value.isOpen)
        assertEquals("s-chrome", desk.streamed.last())
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)

        desk.createError = LiveSurfaceHttpException(
            503,
            "unavailable",
            code = "capability_unavailable",
            reason = "missing_dependency",
        )
        vm.openKind(LiveSurfaceKind.IOS)
        runCurrent()
        assertEquals("컴퓨터에 iOS 시뮬레이터 도구가 없어요.", vm.state.value.openFailure)
        vm.detachSession()
    }

    @Test
    fun severalEmulatorsAskWhichOneAndNoneExplains() = runVmTest {
        val desk = Desk()
        desk.targets = emptyList()
        val vm = attached(desk)
        vm.openPicker()
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertTrue(vm.state.value.openFailure.orEmpty().startsWith("켜진 Android 에뮬레이터가 없어요."))

        desk.targets = listOf(LiveSurfaceTarget("emulator-5554", "Pixel 8"), LiveSurfaceTarget("emulator-5556", "Tablet"))
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertEquals(2, vm.state.value.targetChoices.size)
        assertTrue(desk.created.isEmpty())

        vm.openKind(LiveSurfaceKind.ANDROID, "emulator-5556")
        runCurrent()
        assertEquals("emulator-5556", desk.created.single().second)
        assertTrue(vm.state.value.isOpen)
        vm.detachSession()
    }

    @Test
    fun screenCreatedAfterLeavingTheSessionIsClosedOnTheServer() = runVmTest {
        val desk = Desk()
        desk.createGate = CompletableDeferred()
        val vm = attached(desk)
        vm.openKind(LiveSurfaceKind.CHROME)
        runCurrent()
        vm.attachSession("sess-2", ALL_LIVE_CAPABILITIES, isReadOnly = false, hostKey = "desk-a")
        desk.createGate?.complete(Unit)
        runCurrent()
        assertEquals(listOf("s-chrome"), desk.deleted)
        assertFalse(vm.state.value.isOpen)
        assertTrue(desk.streamed.isEmpty())
        vm.detachSession()
    }

    @Test
    fun hostSwitchAndLostCapabilityCloseTheStream() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.CHROME)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-chrome")
        vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = false, hostKey = "desk-b")
        assertEquals(1, desk.closedStreams.size)
        assertFalse(vm.state.value.isOpen)
        runCurrent()

        vm.openOverlay()
        runCurrent()
        vm.attachSession(
            "sess-1",
            ALL_LIVE_CAPABILITIES.copy(surface = LiveCapabilityState.Missing),
            isReadOnly = false,
            hostKey = "desk-b",
        )
        assertEquals(2, desk.closedStreams.size)
        assertFalse(vm.state.value.isOpen)
        assertTrue(vm.state.value.surfaces.isEmpty())
    }

    @Test
    fun rejectedResumeIsSentAgainWhenTheForcedPauseEnds() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.ANDROID)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-android")
        desk.listener.onFrame(frame(1L))
        runCurrent()
        assertNotNull(vm.frameBytes.value)

        val codes = listOf(LiveSurfaceConstants.ERROR_DEVICE_LOCKED, LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN)
        codes.forEachIndexed { index, code ->
            desk.listener.onStateChanged("s-android", LiveSurfaceState.PAUSED, null, code, null)
            desk.listener.onFrame(frame(50L + index))
            runCurrent()
            assertNull(vm.frameBytes.value)
            assertNull(vm.state.value.latestFrameHeader)
            assertEquals(code == LiveSurfaceConstants.ERROR_DEVICE_LOCKED, vm.state.value.deviceLocked)
            assertEquals(code == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN, vm.state.value.sensitiveRedacted)

            vm.onAppBackgrounded()
            vm.onAppForegrounded()
            desk.listener.onError(code, "paused by policy", retryable = false)
            runCurrent()
            val rejected = desk.resumes
            assertNull(vm.state.value.errorMessage)

            desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null)
            runCurrent()
            assertEquals(rejected + 1, desk.resumes)
            assertFalse(vm.state.value.deviceLocked || vm.state.value.sensitiveRedacted)

            desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null)
            runCurrent()
            assertEquals(rejected + 1, desk.resumes)
            desk.listener.onFrame(frame(1L, generation = 2L + index))
            runCurrent()
            assertNotNull(vm.frameBytes.value)
        }
        vm.detachSession()
    }

    @Test
    fun forcedPauseEndingInTheBackgroundWaitsForTheForeground() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.ANDROID)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-android")
        desk.listener.onStateChanged(
            "s-android",
            LiveSurfaceState.PAUSED,
            null,
            LiveSurfaceConstants.ERROR_DEVICE_LOCKED,
            null,
        )
        desk.listener.onError(LiveSurfaceConstants.ERROR_DEVICE_LOCKED, "locked", retryable = false)
        vm.onAppBackgrounded()
        desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null)
        runCurrent()
        assertEquals(0, desk.resumes)

        vm.onAppForegrounded()
        runCurrent()
        assertEquals(1, desk.resumes)
        vm.detachSession()
    }

    @Test
    fun readOnlyOrMissingRemoteControlLocksEveryInput() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.ANDROID)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-android")
        vm.claimControl()
        desk.listener.onControlChanged("s-android", 2L, LiveSurfaceControlOwner.USER, null, true)
        runCurrent()
        assertTrue(vm.state.value.canSendControlInput)

        val withoutControl = ALL_LIVE_CAPABILITIES.copy(remoteControl = LiveCapabilityState.Unavailable("missing_dependency"))
        listOf(ALL_LIVE_CAPABILITIES to true, withoutControl to false).forEach { (capabilities, readOnly) ->
            vm.attachSession("sess-1", capabilities, isReadOnly = readOnly, hostKey = "desk-a")
            assertTrue(vm.state.value.isOpen)
            assertFalse(vm.state.value.canSendControlInput)
            vm.claimControl()
            vm.sendTap(0.5, 0.5)
            vm.sendSwipe(0.1, 0.1, 0.9, 0.9)
            vm.sendKey(LiveSurfaceKey.HOME)
            vm.setTextInputOpen(true)
            runCurrent()
        }
        assertEquals(1, desk.releases)
        assertEquals(1, desk.claims)
        assertTrue(desk.sent.isEmpty())
        assertFalse(vm.state.value.textInputOpen)

        vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = true, hostKey = "desk-a")
        vm.openKind(LiveSurfaceKind.CHROME)
        runCurrent()
        assertTrue(desk.created.isEmpty())
        assertTrue(vm.state.value.openFailure.orEmpty().startsWith("이 휴대폰은 보기만 할 수 있어요."))
        vm.detachSession()
    }

    private companion object {
        fun surface(kind: LiveSurfaceKind) = LiveSurfaceSummary(
            surfaceId = "s-${kind.wire}",
            sessionId = "sess-1",
            kind = kind,
            state = LiveSurfaceState.LIVE,
            displayName = kind.wire,
            actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = true, home = true, back = true),
            controlEpoch = 1L,
            canControl = true,
            generation = 1L,
        )
    }
}
