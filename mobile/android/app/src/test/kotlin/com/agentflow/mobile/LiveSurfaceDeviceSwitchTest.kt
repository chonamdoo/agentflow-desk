package com.agentflow.mobile

import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceActionCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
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
        var iosTargets = listOf(LiveSurfaceTarget("8010C576-41B5-4C64-BA6C-8D3CE304109B", "iPhone 17"))
        var createError: Throwable? = null
        var shutdownError: Throwable? = null
        val shutdownCalls = mutableListOf<Pair<LiveSurfaceKind, String>>()
        var createGate: CompletableDeferred<Unit>? = null
        var listGate: CompletableDeferred<Unit>? = null
        var targetGate: CompletableDeferred<Unit>? = null
        var ticketError: Throwable? = null
        lateinit var listener: LiveSurfaceEventListener

        override suspend fun listSurfaces(sessionId: String): Result<List<LiveSurfaceSummary>> {
            val answer = surfaces
            listGate?.await()
            return Result.success(answer)
        }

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

        override suspend fun listAndroidTargets(): Result<List<LiveSurfaceTarget>> {
            targetGate?.await()
            return Result.success(targets)
        }

        override suspend fun listIosTargets(): Result<List<LiveSurfaceTarget>> {
            targetGate?.await()
            return Result.success(iosTargets)
        }

        override suspend fun shutdownDevice(kind: LiveSurfaceKind, targetId: String): Result<Unit> {
            shutdownCalls += kind to targetId
            shutdownError?.let { return Result.failure(it) }
            return Result.success(Unit)
        }

        override suspend fun issueTicket(surfaceId: String): Result<LiveSurfaceTicket> =
            ticketError?.let { Result.failure(it) } ?: Result.success(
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
        assertEquals(LiveSurfaceKind.IOS to "8010C576-41B5-4C64-BA6C-8D3CE304109B", desk.created.last())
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
    fun lateListNeverOverridesTheLiveStream() = runVmTest {
        val paused = surface(LiveSurfaceKind.ANDROID).copy(
            state = LiveSurfaceState.PAUSED,
            reasonCode = LiveSurfaceConstants.ERROR_DEVICE_LOCKED,
        )
        val desk = Desk(listOf(paused))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-android")

        desk.listGate = CompletableDeferred()
        vm.refreshSurfaces()
        runCurrent()
        desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null, generation = 3L)
        desk.listGate?.complete(Unit)
        runCurrent()
        assertEquals(LiveSurfaceState.LIVE, vm.state.value.activeSurface?.state)
        assertNull(vm.state.value.activeSurface?.reasonCode)
        desk.listener.onFrame(frame(9L, generation = 2L))
        runCurrent()
        assertNull(vm.frameBytes.value)
        desk.listener.onFrame(frame(1L, generation = 3L))
        runCurrent()
        assertNotNull(vm.frameBytes.value)

        desk.surfaces = listOf(surface(LiveSurfaceKind.ANDROID))
        desk.listener.onStateChanged(
            "s-android",
            LiveSurfaceState.PAUSED,
            null,
            LiveSurfaceConstants.ERROR_DEVICE_LOCKED,
            null,
            generation = 4L,
        )
        vm.refreshSurfaces()
        runCurrent()
        assertEquals(LiveSurfaceState.PAUSED, vm.state.value.activeSurface?.state)
        assertNull(vm.frameBytes.value)
        vm.detachSession()
    }

    @Test
    fun frameRightAfterAForcedPauseErrorStaysHidden() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.ANDROID)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-android")
        listOf(LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN, LiveSurfaceConstants.ERROR_DEVICE_LOCKED).forEachIndexed { index, code ->
            desk.listener.onFrame(frame(1L + index * 2))
            runCurrent()
            assertNotNull(vm.frameBytes.value)
            desk.listener.onError(code, "paused by policy", retryable = false)
            desk.listener.onFrame(frame(2L + index * 2))
            runCurrent()
            assertNull(vm.frameBytes.value)
            assertEquals(code == LiveSurfaceConstants.ERROR_SENSITIVE_SCREEN, vm.state.value.sensitiveRedacted)
            assertEquals(code == LiveSurfaceConstants.ERROR_DEVICE_LOCKED, vm.state.value.deviceLocked)
            desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null)
            runCurrent()
        }
        vm.detachSession()
    }

    @Test
    fun losingPermissionOrToolStopsAnOpeningInProgress() = runVmTest {
        val withoutAndroid = ALL_LIVE_CAPABILITIES.copy(android = LiveCapabilityState.Unavailable("disabled"))
        listOf(ALL_LIVE_CAPABILITIES to true, withoutAndroid to false).forEach { (capabilities, readOnly) ->
            val desk = Desk(listOf(surface(LiveSurfaceKind.CHROME)))
            val vm = attached(desk)
            vm.openOverlay()
            runCurrent()
            goLive(desk, "s-chrome")

            desk.targetGate = CompletableDeferred()
            vm.openKind(LiveSurfaceKind.ANDROID)
            runCurrent()
            vm.attachSession("sess-1", capabilities, isReadOnly = readOnly, hostKey = "desk-a")
            assertNull(vm.state.value.openingKind)
            desk.targetGate?.complete(Unit)
            runCurrent()
            assertTrue(desk.created.isEmpty())

            vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = false, hostKey = "desk-a")
            desk.createGate = CompletableDeferred()
            vm.openKind(LiveSurfaceKind.ANDROID)
            runCurrent()
            assertEquals(1, desk.created.size)
            vm.attachSession("sess-1", capabilities, isReadOnly = readOnly, hostKey = "desk-a")
            assertNull(vm.state.value.openingKind)
            assertNotNull(vm.state.value.openFailure)
            desk.createGate?.complete(Unit)
            runCurrent()
            assertEquals(listOf("s-android"), desk.deleted)
            assertEquals("s-chrome", vm.state.value.activeSurfaceId)
            assertEquals("s-chrome", desk.streamed.last())
            assertTrue(vm.state.value.isOpen)
            vm.detachSession()
        }
    }

    @Test
    fun choicesAndPickerCloseWhenTheServerStopsReportingTheFeature() = runVmTest {
        val desk = Desk()
        desk.targets = listOf(LiveSurfaceTarget("emulator-5554", "Pixel 8"), LiveSurfaceTarget("emulator-5556", "Tablet"))
        val vm = attached(desk)
        vm.openPicker()
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertEquals(2, vm.state.value.targetChoices.size)
        vm.attachSession("sess-1", ALL_LIVE_CAPABILITIES, isReadOnly = true, hostKey = "desk-a")
        assertTrue(vm.state.value.targetChoices.isEmpty())

        val unavailable = ALL_LIVE_CAPABILITIES.copy(surface = LiveCapabilityState.Unavailable("disabled"))
        vm.attachSession("sess-1", unavailable, isReadOnly = false, hostKey = "desk-a")
        vm.openPicker()
        assertTrue(vm.state.value.pickerOpen)
        vm.attachSession("sess-1", LiveSurfaceCapabilities(), isReadOnly = false, hostKey = "desk-a")
        assertFalse(vm.state.value.pickerOpen)
        vm.detachSession()
    }

    @Test
    fun switchFailureKeepsExistingMirrorControlAndDraftIntact() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.CHROME)))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-chrome")
        vm.claimControl()
        desk.listener.onControlChanged("s-chrome", 2L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("전환 실패 후 유지")

        desk.createError = LiveSurfaceHttpException(409, "conflict", code = "in_use")
        desk.ticketError = LiveSurfaceHttpException(404, "연결 표를 받지 못했습니다 (HTTP 404)")
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertTrue(vm.state.value.isOpen)
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals("전환 실패 후 유지", vm.state.value.textInputDraft)
        assertTrue(desk.closedStreams.isEmpty())
        assertTrue(vm.state.value.openFailure.orEmpty().startsWith("Android 에뮬레이터 화면을 다른 작업에서"))
        vm.detachSession()
    }

    @Test
    fun listRequestedBeforeCreationDoesNotDropTheNewScreen() = runVmTest {
        val desk = Desk()
        val vm = attached(desk)
        desk.createGate = CompletableDeferred()
        vm.openKind(LiveSurfaceKind.CHROME)
        runCurrent()
        val lateList = CompletableDeferred<Unit>()
        desk.listGate = lateList
        vm.refreshSurfaces()
        runCurrent()
        desk.listGate = null
        desk.createGate?.complete(Unit)
        runCurrent()
        lateList.complete(Unit)
        runCurrent()
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        vm.detachSession()
    }

    @Test
    fun iosNeverReceivesABackKey() = runVmTest {
        val ios = surface(LiveSurfaceKind.IOS)
        val desk = Desk(listOf(ios.copy(actions = ios.actions.copy(back = true))))
        val vm = attached(desk)
        vm.openOverlay()
        runCurrent()
        goLive(desk, "s-ios")
        vm.sendKey(LiveSurfaceKey.BACK)
        assertEquals(0, desk.claims)
        assertTrue(desk.sent.isEmpty())
        vm.sendKey(LiveSurfaceKey.HOME)
        assertEquals(1, desk.claims)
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

    @Test
    fun singleStoppedAvdRequiresExplicitSelectionAndBootErrorsAreExplained() = runVmTest {
        val desk = Desk()
        desk.targets = listOf(LiveSurfaceTarget("avd:Pixel_Mirror", "Pixel Mirror", isStopped = true))
        val vm = attached(desk)
        vm.openPicker()
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()

        assertTrue(desk.created.isEmpty())
        assertTrue(vm.state.value.pickerOpen)
        assertEquals(listOf("avd:Pixel_Mirror"), vm.state.value.targetChoices.map { it.id })

        desk.createError = LiveSurfaceHttpException(404, "missing", code = "device_not_found")
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(
            "선택한 Android 가상 기기를 찾지 못했어요. 목록을 새로고침한 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )

        desk.createError = LiveSurfaceHttpException(400, "bad", code = "invalid_target_id")
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(
            "Android 가상 기기 이름이 올바르지 않아요. 목록을 새로고침한 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )

        desk.createError = LiveSurfaceHttpException(400, "bad", code = "invalid_input")
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(
            "Android 가상 기기 요청 형식이 올바르지 않아요. 목록을 새로고침한 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )

        desk.createError = LiveSurfaceHttpException(500, "failed", code = "boot_failed")
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(
            "Android 가상 기기를 켜지 못했어요. 컴퓨터에서 에뮬레이터 상태를 확인한 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )

        desk.createError = null
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(LiveSurfaceKind.ANDROID to "avd:Pixel_Mirror", desk.created.last())
        assertTrue(vm.state.value.isOpen)

        desk.listener.onConnected()
        desk.listener.onReady("s-android", LiveSurfaceState.STARTING, 1L, 1L, LiveSurfaceControlOwner.NONE, true, null)
        runCurrent()
        assertFalse(vm.state.value.canSendControlInput)
        vm.claimControl()
        vm.sendTap(0.5, 0.5)
        vm.sendSwipe(0.2, 0.8, 0.2, 0.2)
        vm.openRecents()
        vm.sendKey(LiveSurfaceKey.HOME)
        vm.setTextInputOpen(true)
        assertEquals(0, desk.claims)
        assertTrue(desk.sent.isEmpty())
        assertFalse(vm.state.value.textInputOpen)

        desk.listener.onStateChanged("s-android", LiveSurfaceState.LIVE, null, null, null)
        runCurrent()
        desk.listener.onError("device_booting", "still booting", retryable = false)
        runCurrent()
        assertEquals("기기를 켜는 중이에요. 다 켜진 뒤 조작해 주세요.", vm.state.value.errorMessage)

        desk.listener.onStateChanged(
            "s-android",
            LiveSurfaceState.ERROR,
            null,
            "boot_timeout",
            "Android emulator did not finish booting in time.",
        )
        runCurrent()
        assertEquals(
            "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요.",
            vm.state.value.errorMessage,
        )
        desk.listener.onEnded("boot_timeout", "Android emulator did not finish booting in time.")
        runCurrent()
        assertFalse(vm.state.value.isOpen)
        assertTrue(vm.state.value.pickerOpen)
        assertEquals(
            "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요.",
            vm.state.value.openFailure,
        )

        desk.surfaces = listOf(surface(LiveSurfaceKind.ANDROID))
        vm.openOverlay("s-android")
        runCurrent()
        desk.listener.onConnected()
        desk.listener.onReady("s-android", LiveSurfaceState.STARTING, 1L, 1L, LiveSurfaceControlOwner.NONE, true, null)
        runCurrent()
        desk.listener.onStateChanged("s-android", LiveSurfaceState.ERROR, null, "boot_failed", "Emulator exited.")
        desk.listener.onEnded("boot_failed", "Emulator exited.")
        runCurrent()
        assertEquals(
            "Android 가상 기기를 켜지 못했어요. 컴퓨터에서 에뮬레이터 상태를 확인한 뒤 다시 눌러 주세요.",
            vm.state.value.openFailure,
        )

        desk.surfaces = listOf(surface(LiveSurfaceKind.ANDROID))
        vm.openOverlay("s-android")
        runCurrent()
        desk.listener.onConnected()
        desk.listener.onReady("s-android", LiveSurfaceState.STARTING, 1L, 1L, LiveSurfaceControlOwner.NONE, true, null)
        runCurrent()
        desk.listener.onStateChanged(
            "s-android",
            LiveSurfaceState.ERROR,
            null,
            "boot_timeout",
            "Android emulator did not finish booting in time.",
        )
        desk.listener.onEnded(null, "Android emulator did not finish booting in time.")
        runCurrent()
        assertEquals(
            "Android 가상 기기가 제시간에 켜지지 않았어요. 다시 시도하거나 컴퓨터에서 확인해 주세요.",
            vm.state.value.openFailure,
        )
        vm.detachSession()
    }

    @Test
    fun scopedBootAndShutdownRefusalsKeepExistingViewControlAndDraft() = runVmTest {
        val running = surface(LiveSurfaceKind.ANDROID).copy(displayName = "emulator-5554")
        val desk = Desk(listOf(running))
        val vm = attached(desk, isReadOnly = false)
        vm.openOverlay("s-android")
        runCurrent()
        goLive(desk, "s-android")
        vm.claimControl()
        desk.listener.onControlChanged("s-android", 2L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("유지할 초안")

        desk.shutdownError = LiveSurfaceHttpException(403, "forbidden", code = "forbidden")
        vm.shutdownDevice("s-android")
        runCurrent()
        assertEquals(listOf(LiveSurfaceKind.ANDROID to "emulator-5554"), desk.shutdownCalls)
        assertEquals(
            "이 휴대폰은 공유 기기 전원을 끌 수 없어요. 허용된 컴퓨터에서 종료해 주세요.",
            vm.state.value.errorMessage,
        )
        assertTrue(vm.state.value.isOpen)
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals("유지할 초안", vm.state.value.textInputDraft)
        assertTrue(desk.closedStreams.isEmpty())

        desk.createError = LiveSurfaceHttpException(403, "forbidden", code = "forbidden")
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Pixel_Mirror")
        runCurrent()
        assertEquals(
            "프로젝트로 범위가 제한된 휴대폰은 새 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요.",
            vm.state.value.openFailure,
        )
        assertTrue(vm.state.value.isOpen)
        assertEquals("s-android", vm.state.value.activeSurfaceId)
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals("유지할 초안", vm.state.value.textInputDraft)

        desk.createError = LiveSurfaceHttpException(403, "readonly", code = "mobile_readonly")
        vm.openKind(LiveSurfaceKind.IOS, "8010C576-41B5-4C64-BA6C-8D3CE304109B")
        runCurrent()
        assertEquals(
            "이 휴대폰은 보기만 할 수 있어요. 화면은 허용한 컴퓨터에서 열어 주세요.",
            vm.state.value.openFailure,
        )
        assertTrue(vm.state.value.holdsLocalControlLease)
        assertEquals("유지할 초안", vm.state.value.textInputDraft)

        desk.createError = null
        desk.surfaces = listOf(surface(LiveSurfaceKind.CHROME))
        vm.openOverlay("s-chrome")
        runCurrent()
        goLive(desk, "s-chrome")
        vm.claimControl()
        desk.listener.onControlChanged("s-chrome", 2L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("크롬 초안")
        desk.targets = listOf(
            LiveSurfaceTarget("emulator-5554", "Pixel 8", isStopped = false),
            LiveSurfaceTarget(
                id = "avd:Blocked_Avd",
                name = "Blocked Avd",
                isStopped = true,
                canBoot = false,
                bootBlockedReason = "Project-scoped mobile sessions cannot boot or shut down shared host devices.",
            ),
        )
        val createdBefore = desk.created.size
        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertTrue(vm.state.value.pickerOpen)
        vm.openKind(LiveSurfaceKind.ANDROID, "avd:Blocked_Avd")
        runCurrent()
        assertEquals(createdBefore, desk.created.size)
        assertEquals(
            "프로젝트로 범위가 제한된 휴대폰은 새 기기를 켤 수 없어요. 이미 켜진 허용 기기만 선택하거나 허용된 컴퓨터에서 켜 주세요.",
            vm.state.value.openFailure,
        )
        assertTrue(vm.state.value.isOpen)
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        assertEquals("크롬 초안", vm.state.value.textInputDraft)
        vm.detachSession()
    }

    @Test
    fun multipleBootedIosSimulatorsAskExplicitUdidAndShutdownCleansOnlyTargetMirror() = runVmTest {
        val chrome = surface(LiveSurfaceKind.CHROME)
        val android = surface(LiveSurfaceKind.ANDROID).copy(displayName = "emulator-5554")
        val desk = Desk(listOf(android, chrome))
        desk.iosTargets = listOf(
            LiveSurfaceTarget("8010C576-41B5-4C64-BA6C-8D3CE304109B", "iPhone 17"),
            LiveSurfaceTarget("9010C576-41B5-4C64-BA6C-8D3CE304109B", "iPhone Air"),
        )
        val vm = attached(desk)
        vm.openOverlay("s-android")
        runCurrent()
        goLive(desk, "s-android")

        vm.openKind(LiveSurfaceKind.IOS)
        runCurrent()
        assertTrue(vm.state.value.pickerOpen)
        assertEquals(LiveSurfaceKind.IOS, vm.state.value.targetChoicesKind)
        assertEquals(2, vm.state.value.targetChoices.size)
        assertTrue(desk.created.isEmpty())

        vm.openKind(LiveSurfaceKind.IOS, "9010C576-41B5-4C64-BA6C-8D3CE304109B")
        runCurrent()
        assertEquals(LiveSurfaceKind.IOS to "9010C576-41B5-4C64-BA6C-8D3CE304109B", desk.created.single())

        vm.openOverlay("s-android")
        runCurrent()
        goLive(desk, "s-android")
        desk.surfaces = listOf(chrome)
        vm.shutdownDevice("s-android")
        runCurrent()
        assertEquals(listOf(LiveSurfaceKind.ANDROID to "emulator-5554"), desk.shutdownCalls)
        assertEquals(listOf("s-android"), desk.deleted)
        assertEquals("기기 전원을 껐어요.", vm.state.value.noticeMessage)
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        assertTrue(vm.state.value.isOpen)
        vm.detachSession()
    }

    @Test
    fun cancelingSingleStoppedAvdSelectionKeepsExistingChromeMirrorOpen() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.CHROME)))
        desk.targets = listOf(LiveSurfaceTarget("avd:Pixel_Mirror", "Pixel Mirror", isStopped = true))
        val vm = attached(desk)
        vm.openOverlay("s-chrome")
        runCurrent()
        goLive(desk, "s-chrome")

        vm.openKind(LiveSurfaceKind.ANDROID)
        runCurrent()
        assertTrue(vm.state.value.isOpen)
        assertTrue(vm.state.value.pickerOpen)
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        assertTrue(desk.closedStreams.isEmpty())
        assertTrue(desk.created.isEmpty())

        vm.closePicker()
        runCurrent()
        assertTrue(vm.state.value.isOpen)
        assertFalse(vm.state.value.pickerOpen)
        assertEquals("s-chrome", vm.state.value.activeSurfaceId)
        assertTrue(desk.closedStreams.isEmpty())
        assertTrue(desk.created.isEmpty())
        vm.detachSession()
    }

    @Test
    fun closeOverlayReleasesLocalControlKeepsDraftAndLeavesDeviceAlive() = runVmTest {
        val desk = Desk(listOf(surface(LiveSurfaceKind.ANDROID)))
        val vm = attached(desk)
        vm.openOverlay("s-android")
        runCurrent()
        goLive(desk, "s-android")

        vm.claimControl()
        desk.listener.onControlChanged("s-android", 2L, LiveSurfaceControlOwner.USER, "나", true)
        runCurrent()
        vm.setTextInputOpen(true)
        vm.editTextDraft("유지할 초안")
        assertTrue(vm.state.value.holdsLocalControlLease)

        vm.closeOverlay()
        runCurrent()

        assertEquals(1, desk.releases)
        assertEquals(listOf("s-android"), desk.closedStreams)
        assertTrue(desk.deleted.isEmpty())
        assertFalse(vm.state.value.isOpen)
        assertFalse(vm.state.value.holdsLocalControlLease)
        assertEquals("유지할 초안", vm.state.value.textInputDraft)

        vm.openOverlay("s-android")
        runCurrent()
        assertTrue(vm.state.value.isOpen)
        assertEquals("유지할 초안", vm.state.value.textInputDraft)
        vm.detachSession()
    }

    private companion object {
        fun surface(kind: LiveSurfaceKind) = LiveSurfaceSummary(
            surfaceId = "s-${kind.wire}",
            sessionId = "sess-1",
            kind = kind,
            state = LiveSurfaceState.LIVE,
            displayName = kind.wire,
            actions = LiveSurfaceActionCapabilities(tap = true, swipe = true, unicodeText = true, home = true, back = kind != LiveSurfaceKind.IOS),
            controlEpoch = 1L,
            canControl = true,
            generation = 1L,
        )
    }
}
