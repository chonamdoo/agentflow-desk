package com.agentflow.mobile.e2e

import androidx.activity.compose.BackHandler
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.ALL_LIVE_CAPABILITIES
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.ProvideNaraSheetHost
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceControlOwner
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.data.repository.LiveSurfaceRepositoryImpl
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.ui.components.LiveSurfaceChip
import com.agentflow.mobile.ui.components.LiveSurfaceMirrorOverlay
import com.agentflow.mobile.ui.components.LiveSurfacePickerSheet
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.LiveSurfaceConnectionStatus
import com.agentflow.mobile.viewmodel.LiveSurfaceViewModel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class LiveSurfaceServerTest : WiringServerCase() {
    private fun createLiveSurfaceRepo(
        token: String,
        hostId: String,
        scope: String = MobileScope.MOBILE_STANDARD.wire,
    ): LiveSurfaceRepositoryImpl {
        val baseUrl = desks.first().baseUrl
        val host = HostProfile(
            id = hostId,
            displayName = "Live Desk",
            baseUrl = baseUrl,
            scope = scope,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = System.currentTimeMillis(),
        )
        val hosts = InMemoryHostRepository(listOf(host), token)
        val registry = ActiveHostRegistry().apply { update(baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        return LiveSurfaceRepositoryImpl(
            hostRepository = hosts,
            api = NetworkModule.provideLiveSurfaceApi(retrofit),
            wsClient = LiveSurfaceWsClient(http),
        )
    }

    private fun createLiveSurfaceViewModel(token: String, hostId: String): LiveSurfaceViewModel =
        LiveSurfaceViewModel(createLiveSurfaceRepo(token, hostId))

    private fun rawHttpStatus(method: String, path: String, token: String?, body: String? = null): Int {
        val request = Request.Builder()
            .url(desks.first().baseUrl.trimEnd('/') + path)
            .method(method, body?.toRequestBody("application/json".toMediaType()))
        token?.let { request.header("Authorization", "Bearer $it") }
        return OkHttpClient().newCall(request.build()).execute().use { it.code }
    }

    private fun createLiveSurface(sessionId: String): String = call(
        "POST",
        "/api/sessions/$sessionId/live-surfaces",
        """{"kind":"chrome","viewerMode":"mobile_single","maxFps":10}""",
    ).text("surfaceId")

    @Test
    fun listsEmptyLiveSurfacesFromRealServerAndHidesChipWhenNoneOpen() {
        val sessionId = createSession("실시간 화면")
        val vm = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-surface-host")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        compose.runOnIdle {
            vm.attachSession(sessionId, capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
        }
        await { !vm.state.value.loading }

        assertEquals(null, vm.state.value.errorMessage)
        assertTrue(vm.state.value.surfaces.isEmpty())
        assertFalse(vm.state.value.isOpen)
        compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
        compose.runOnIdle { vm.detachSession() }
    }

    @Test
    fun createOpenCloseAndIdleWaitRemovesSurfaceOnRefresh() {
        val sessionId = createSession("실시간 화면 수명주기")
        val surfaceId = createLiveSurface(sessionId)
        val vm = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-surface-lifecycle")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        try {
            compose.runOnIdle {
                vm.attachSession(sessionId, capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
            }
            await { !vm.state.value.loading && vm.state.value.surfaces.any { it.surfaceId == surfaceId } }
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(1)

            compose.runOnIdle {
                vm.openOverlay(surfaceId)
            }
            await { vm.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED }

            compose.runOnIdle {
                vm.closeOverlay()
            }
            assertFalse(vm.state.value.isOpen)

            Thread.sleep(3_000L)

            compose.runOnIdle {
                vm.refreshSurfaces()
            }
            await { !vm.state.value.loading && vm.state.value.surfaces.none { it.surfaceId == surfaceId } }
            assertEquals(null, vm.state.value.errorMessage)
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
        } finally {
            compose.runOnIdle { vm.detachSession() }
        }
    }

    @Test
    fun twoViewersKeepLocalControlLeaseScopedToClaimingViewer() {
        val sessionId = createSession("실시간 화면 제어권")
        val surfaceId = createLiveSurface(sessionId)
        val viewerA = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-viewer-a")
        val viewerB = createLiveSurfaceViewModel(pairedToken(MobileScope.MOBILE_STANDARD), "live-viewer-b")

        compose.setContent {
            AgentFlowTheme {}
        }
        try {
            compose.runOnIdle {
                viewerA.attachSession(sessionId, capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
                viewerB.attachSession(sessionId, capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
            }
            await {
                viewerA.state.value.surfaces.any { it.surfaceId == surfaceId } &&
                    viewerB.state.value.surfaces.any { it.surfaceId == surfaceId }
            }

            compose.runOnIdle {
                viewerA.openOverlay(surfaceId)
                viewerB.openOverlay(surfaceId)
            }
            await {
                viewerA.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED &&
                    viewerB.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED
            }

            compose.runOnIdle {
                viewerA.claimControl()
            }
            await {
                viewerA.state.value.holdsLocalControlLease &&
                    viewerB.state.value.activeSurface?.controlOwner == LiveSurfaceControlOwner.USER
            }
            assertTrue(viewerA.state.value.canSendControlInput)
            assertFalse(viewerB.state.value.holdsLocalControlLease)
            assertFalse(viewerB.state.value.canSendControlInput)

            compose.runOnIdle {
                viewerB.claimControl()
            }
            await {
                viewerB.state.value.holdsLocalControlLease &&
                    !viewerA.state.value.holdsLocalControlLease
            }
            assertTrue(viewerB.state.value.canSendControlInput)
            assertFalse(viewerA.state.value.canSendControlInput)

            compose.runOnIdle {
                viewerB.setTextInputOpen(true)
                viewerB.editTextDraft("반납 전 초안")
                viewerB.releaseControl()
            }
            await {
                !viewerB.state.value.holdsLocalControlLease &&
                    viewerB.state.value.activeSurface?.controlOwner == LiveSurfaceControlOwner.NONE
            }
            assertFalse(viewerB.state.value.canSendControlInput)
            assertFalse(viewerB.state.value.textInputOpen)
            assertEquals("", viewerB.state.value.textInputDraft)
        } finally {
            compose.runOnIdle {
                viewerA.detachSession()
                viewerB.detachSession()
            }
        }
    }

    @Test
    fun hidesLiveSurfaceChipWhenCapabilityAbsentFromRealServerSnapshot() {
        val sessionId = createSession("실시간 화면 기능 없음")
        val surfaceId = createLiveSurface(sessionId)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val snapshot = kotlinx.coroutines.runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val vm = createLiveSurfaceViewModel(token, "live-cap-absent")

        compose.setContent {
            val state by vm.state.collectAsState()
            AgentFlowTheme {
                LiveSurfaceChip(state = state, onOpen = {})
            }
        }
        try {
            assertTrue(surfaceId.isNotBlank())
            compose.runOnIdle {
                vm.attachSession(sessionId, capabilities = LiveSurfaceCapabilities(), isReadOnly = false)
            }
            compose.waitForIdle()
            assertFalse(vm.state.value.available)
            assertTrue(vm.state.value.surfaces.isEmpty())
            compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
            if (!snapshot.liveSurfaceCapabilities.surfaceAvailable) {
                compose.runOnIdle {
                    vm.attachSession(sessionId, capabilities = snapshot.liveSurfaceCapabilities, isReadOnly = false)
                }
                compose.waitForIdle()
                compose.onAllNodesWithTag("live-surface-chip").assertCountEquals(0)
            }
        } finally {
            compose.runOnIdle { vm.detachSession() }
        }
    }

    @Test
    fun readonlyAndUnauthenticatedDevicesAreRefusedAndCannotControl() {
        val sessionId = createSession("실시간 화면 권한 거부")
        val surfaceId = createLiveSurface(sessionId)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val invalidRepo = createLiveSurfaceRepo("invalid-token-401", "live-invalid-401")
        val readonlyRepo = createLiveSurfaceRepo(
            readonlyToken,
            "live-readonly-403",
            scope = MobileScope.MOBILE_READONLY.wire,
        )

        val unauthList = kotlinx.coroutines.runBlocking { invalidRepo.listSurfaces(sessionId) }
        assertTrue(unauthList.exceptionOrNull() is UnauthorizedSessionException)
        val unauthTicket = kotlinx.coroutines.runBlocking { invalidRepo.issueTicket(surfaceId) }
        assertTrue(unauthTicket.exceptionOrNull() is UnauthorizedSessionException)

        assertEquals(
            403,
            rawHttpStatus(
                method = "POST",
                path = "/api/sessions/$sessionId/live-surfaces",
                token = readonlyToken,
                body = """{"kind":"chrome","viewerMode":"mobile_single","maxFps":10}""",
            ),
        )
        assertEquals(
            403,
            rawHttpStatus(
                method = "DELETE",
                path = "/api/live-surfaces/$surfaceId",
                token = readonlyToken,
            ),
        )
        assertEquals(
            401,
            rawHttpStatus(
                method = "POST",
                path = "/api/sessions/$sessionId/live-surfaces",
                token = "invalid-token-401",
                body = """{"kind":"chrome","viewerMode":"mobile_single","maxFps":10}""",
            ),
        )

        val readonlyList = kotlinx.coroutines.runBlocking { readonlyRepo.listSurfaces(sessionId).getOrThrow() }
        assertTrue(readonlyList.single { it.surfaceId == surfaceId }.canControl.not())
        val readonlyTicket = kotlinx.coroutines.runBlocking { readonlyRepo.issueTicket(surfaceId).getOrThrow() }
        assertFalse(readonlyTicket.canControl)
    }

    @Test
    fun liveActivityPillAgentsSheetAndMirrorOverlayStopSurfaceAgainstRealServer() {
        val sessionId = createSession("통합 활동 및 미러링 종료")
        val surfaceId = createLiveSurface(sessionId)
        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val vm = createLiveSurfaceViewModel(token, "live-surface-stop-e2e")
        val sessionState = ProjectSessionUiState(
            sessionId = sessionId,
            session = ProjectSessionSummary(
                sessionId = sessionId,
                projectId = "",
                title = "통합 활동 및 미러링 종료",
                status = "running",
            ),
            subagents = SubagentUiState(
                items = persistentListOf(
                    SubagentItem(
                        itemId = "agent-e2e-1",
                        sessionId = sessionId,
                        childThreadId = "child-e2e-1",
                        title = "실서버 에이전트 확인",
                        agentType = "worker",
                        status = SubagentStatus.IN_PROGRESS,
                    ),
                ),
            ),
        )

        compose.setContent {
            val state by vm.state.collectAsState()
            val frame by vm.frameBytes.collectAsState()
            AgentFlowTheme {
                ProvideNaraSheetHost(
                    backHandler = { enabled, onBack -> BackHandler(enabled = enabled, onBack = onBack) },
                ) {
                    ProjectSessionScreen(
                        state = sessionState,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                        hostMode = HostMode.NORMAL,
                        onEditInput = {},
                        onSendMessage = {},
                        onLoadModels = { Result.success(emptyList()) },
                        onSelectModel = {},
                        onRetry = {},
                        onBack = {},
                        liveSurfaceState = state,
                        onOpenLiveSurface = { vm.openOverlay() },
                        liveSurfaceOverlaySlot = if (state.sessionId == sessionId && state.isOpen) {
                            {
                                LiveSurfaceMirrorOverlay(
                                    state = state,
                                    frameBytes = frame,
                                    onClose = vm::closeOverlay,
                                    onSwitchSurface = vm::switchSurface,
                                    onReconnect = vm::reconnect,
                                    onClaimControl = vm::claimControl,
                                    onReleaseControl = vm::releaseControl,
                                    onTap = vm::sendTap,
                                    onSwipe = vm::sendSwipe,
                                    onRecents = vm::openRecents,
                                    onKey = vm::sendKey,
                                    onToggleTextInput = vm::setTextInputOpen,
                                    onEditTextDraft = vm::editTextDraft,
                                    onSubmitText = { composing -> vm.submitTextInput(composing) },
                                    onCaptureScreenshot = {},
                                    onFrameRendered = vm::acknowledgeFrame,
                                    onOpenKind = { vm.openKind(it) },
                                    onOpenPicker = vm::switchToPicker,
                                    onStopSurface = vm::stopSurface,
                                )
                                if (state.pickerOpen) {
                                    LiveSurfacePickerSheet(
                                        state = state,
                                        onDismiss = vm::closePicker,
                                        onOpenKind = vm::openKind,
                                    )
                                }
                            }
                        } else if (state.sessionId == sessionId && state.pickerOpen) {
                            {
                                LiveSurfacePickerSheet(
                                    state = state,
                                    onDismiss = vm::closePicker,
                                    onOpenKind = vm::openKind,
                                )
                            }
                        } else {
                            null
                        },
                    )
                }
            }
        }
        try {
            compose.runOnIdle {
                vm.attachSession(sessionId, capabilities = ALL_LIVE_CAPABILITIES, isReadOnly = false)
            }
            await { !vm.state.value.loading && vm.state.value.surfaces.any { it.surfaceId == surfaceId } }

            compose.onNodeWithTag("nara-activity-scroll-dock").assertIsDisplayed()
            compose.onNodeWithTag("nara-live-activity-pill").assertIsDisplayed()
            compose.onNodeWithTag("nara-live-activity-agents").assertIsDisplayed().performClick()
            compose.onNodeWithTag("nara-agent-row-agent-e2e-1").assertIsDisplayed()
            compose.onNodeWithTag("nara-part-sheet").assertIsDisplayed()
            compose.onNodeWithTag("nara-agent-detail-agent-e2e-1").performClick()
            compose.onNodeWithTag("nara-agent-detail-view").assertIsDisplayed()
            compose.onNodeWithTag("nara-agent-detail-back").performClick()
            compose.onNodeWithTag("nara-agent-row-agent-e2e-1").assertIsDisplayed()
            compose.onNode(hasContentDescription("닫기")).performClick()
            compose.waitForIdle()
            compose.onNodeWithTag("nara-live-activity-device").assertIsDisplayed().performClick()
            await { vm.state.value.isOpen && vm.state.value.connectionStatus == LiveSurfaceConnectionStatus.CONNECTED }

            compose.onNodeWithTag("live-surface-more").assertIsDisplayed().performClick()
            compose.onNodeWithTag("live-surface-action-stop").assertIsDisplayed().performClick()

            await { !vm.state.value.isOpen && vm.state.value.surfaces.none { it.surfaceId == surfaceId } }
            assertEquals(null, vm.state.value.errorMessage)
            assertEquals(null, vm.state.value.openFailure)
            assertFalse(vm.state.value.pickerOpen)
            assertEquals("미러링을 종료했어요.", vm.state.value.noticeMessage)
            compose.onAllNodesWithTag("nara-live-activity-device").assertCountEquals(0)

            val serverSurfaces = call(
                "GET",
                "/api/sessions/$sessionId/live-surfaces",
                token = token,
            ).getValue("surfaces").jsonArray
            assertTrue(
                serverSurfaces.none { it.jsonObject["surfaceId"]?.jsonPrimitive?.content == surfaceId },
            )
        } finally {
            compose.runOnIdle { vm.detachSession() }
        }
    }
}
