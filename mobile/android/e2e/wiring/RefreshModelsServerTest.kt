package com.agentflow.mobile.e2e

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowModelPickerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DroppedModelsSummary
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OmittedModelReasonSummary
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.ProviderDiscoveryNoticeKind
import com.agentflow.mobile.core.model.ProviderEntry
import com.agentflow.mobile.core.model.ProviderId
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.LocalProviderDirectory
import com.agentflow.mobile.ui.components.LocalProviderDiscovery
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class RefreshModelsServerTest : WiringServerCase() {
    @Before
    override fun startServer() {
        val desk = startDesk()
        val modeFile = File(desk.root, "agy.mode").absolutePath
        File(desk.root, "bin/agy").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "mode=partial",
                    "if [ -f '$modeFile' ]; then read -r mode < '$modeFile'; fi",
                    "if [ \"\$mode\" = \"auth_required\" ]; then",
                    "  echo 'Authentication required: please log in first' >&2",
                    "  exit 1",
                    "fi",
                    "if [ \"\$mode\" = \"unavailable\" ]; then",
                    "  echo 'daemon socket connection refused' >&2",
                    "  exit 1",
                    "fi",
                    "if [ \"\$1\" = \"acp\" ]; then exit 1; fi",
                    "if [ \"\$mode\" = \"all_omitted\" ]; then",
                    "  printf '\\tEmpty\\n'",
                    "  printf 'bad id!\\tInvalid\\n'",
                    "  printf 'MODEL_PLACEHOLDER_M18\\tPlaceholder\\n'",
                    "  exit 0",
                    "fi",
                    "printf 'gemini-4-neon\\tGemini 4 Neon\\n'",
                    "printf 'gemini-4-neon\\tGemini 4 Neon Dup\\n'",
                    "printf '\\tEmpty\\n'",
                    "printf 'bad id!\\tInvalid\\n'",
                    "printf 'MODEL_PLACEHOLDER_M18\\tPlaceholder\\n'",
                    "printf 'broken-entry-no-tab\\n'",
                    "exit 0",
                ).joinToString("\n", postfix = "\n"),
            )
            setExecutable(true)
        }
    }

    private fun repository(device: Device, token: String): WorkspaceRepository {
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        return WorkspaceRepository(hosts, registry, NetworkModule.provideWorkspaceApi(retrofit), SessionExpiry()) {
            error("unused")
        }
    }

    private fun snapshotModels(providerId: String): Pair<String?, List<ChatModelOption>> {
        val provider = call("GET", "/api/snapshot")
            .getValue("runner")
            .jsonObject
            .getValue("providers")
            .jsonArray
            .map { it.jsonObject }
            .first { it.text("id") == providerId }
        val status = provider["capabilities"]
            ?.jsonObject
            ?.get("discoveryStatus")
            ?.jsonPrimitive
            ?.content
        val displayName = provider.text("displayName")
        val models = provider["models"]
            ?.jsonArray
            .orEmpty()
            .map { it.jsonObject }
            .map { entry ->
                ChatModelOption(
                    accountId = "host:$providerId",
                    provider = providerId,
                    model = entry.text("id"),
                    label = entry["label"]?.jsonPrimitive?.content ?: entry.text("id"),
                    providerLabel = displayName,
                )
            }
        return status to models
    }

    @Test
    fun refreshModelsRespectsMobileScopeAndReloadsLiveCatalogViaPicker() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val readonly = Device(readonlyToken, MobileScope.MOBILE_READONLY.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)

        val ownerRepo = repository(owner, ownerToken)
        val readonlyRepo = repository(readonly, readonlyToken)
        val staleReadonlyRepo = repository(staleReadonly, readonlyToken)
        val ownerViewModel = WorkspaceViewModel(ownerRepo, DevicePrefs(RuntimeEnvironment.getApplication()))

        val localBlocked = runBlocking { readonlyRepo.refreshProviderModels(readonly.host, "agy") }
        assertTrue(localBlocked.isFailure)
        assertEquals("읽기 전용 연결입니다.", localBlocked.exceptionOrNull()?.message)

        val serverRefused = runBlocking { staleReadonlyRepo.refreshProviderModels(staleReadonly.host, "agy") }
        assertTrue(serverRefused.isFailure)
        assertEquals("이 기기의 권한으로는 할 수 없습니다. 컴퓨터에서 권한을 확인해 주세요.", serverRefused.exceptionOrNull()?.message)

        val invalidId = runBlocking { ownerRepo.refreshProviderModels(owner.host, "../x") }
        assertTrue(invalidId.isFailure)
        assertEquals("프로바이더를 확인할 수 없습니다.", invalidId.exceptionOrNull()?.message)

        val unknown = runBlocking { ownerRepo.refreshProviderModels(owner.host, "nova-local") }
        assertTrue(unknown.isFailure)
        assertEquals("요청을 처리하지 못했습니다 (HTTP 400).", unknown.exceptionOrNull()?.message)

        val (beforeStatus, beforeModels) = snapshotModels("agy")
        assertTrue(beforeStatus != "live" || beforeModels.none { it.model == "gemini-4-neon" })

        val agyDirectory = ProviderDirectory(
            persistentListOf(ProviderEntry(ProviderId("agy"), "AGY", usesLogin = false)),
        )
        val loadCount = AtomicInteger(0)
        compose.setContent {
            val discoveryMap by ownerViewModel.providerDiscovery.collectAsState()
            AgentFlowTheme {
                CompositionLocalProvider(
                    LocalProviderDirectory provides agyDirectory,
                    LocalProviderDiscovery provides discoveryMap,
                ) {
                    ChatModelPicker(
                        threadId = "s-live",
                        selected = null,
                        enabled = true,
                        onLoad = {
                            if (loadCount.incrementAndGet() == 1) {
                                Result.success(emptyList())
                            } else {
                                Result.success(snapshotModels("agy").second)
                            }
                        },
                        onSelect = {},
                        onRefreshModels = { ids, names ->
                            ownerViewModel.refreshProviderModels(owner.host, ids, names)
                        },
                    )
                }
            }
        }
        compose.onNodeWithText("자동").performClick()
        compose.waitUntil(10_000) {
            compose.onAllNodesWithText("AGY 모델 다시 불러오기").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithTag("model-picker-refresh-all")
            .performSemanticsAction(SemanticsActions.OnClick)
        compose.waitUntil(15_000) {
            compose.onAllNodesWithText("Gemini 4 Neon").fetchSemanticsNodes().isNotEmpty() &&
                compose.onAllNodesWithText("AGY 모델 목록을 다시 불러왔어요.")
                    .fetchSemanticsNodes()
                    .isNotEmpty()
        }
        assertEquals(2, loadCount.get())
        val defaultCard = compose.onNode(isSelectable() and hasText("자동")).getUnclippedBoundsInRoot()
        val liveCard = compose.onNode(isSelectable() and hasText("Gemini 4 Neon")).getUnclippedBoundsInRoot()
        val check = compose.onNodeWithContentDescription("선택됨", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(defaultCard.left, liveCard.left)
        assertEquals(defaultCard.right, liveCard.right)
        assertTrue("live card overflows: $liveCard", liveCard.left >= 0.dp && liveCard.right <= 360.dp)
        assertTrue("live card is too short: $liveCard", liveCard.bottom - liveCard.top >= 48.dp)
        assertEquals((check.top - defaultCard.top).value, (defaultCard.bottom - check.bottom).value, 1f)
        val (status, models) = snapshotModels("agy")
        assertEquals("live", status)
        assertTrue(models.any { it.model == "gemini-4-neon" && it.label == "Gemini 4 Neon" })

        val refreshDiscovery = requireNotNull(ownerViewModel.providerDiscovery.value["agy"])
        assertEquals("live", refreshDiscovery.status)
        assertNull(refreshDiscovery.failureKind)
        assertTrue("expected omitted models >= 4, got $refreshDiscovery", (refreshDiscovery.omittedModelCount ?: 0) >= 4)
        assertTrue(refreshDiscovery.omittedModelReasons.any { it.reason == "duplicate_id" && "gemini-4-neon" in it.samples })
        assertTrue(refreshDiscovery.omittedModelReasons.any { it.reason == "unsupported_model" })
        assertTrue(refreshDiscovery.omittedModelReasons.any { it.reason == "empty_id" })
        assertTrue(refreshDiscovery.omittedModelReasons.any { it.reason == "invalid_id" })
        assertTrue(refreshDiscovery.omittedModelReasons.any { it.reason == "invalid_entry" })

        val liveSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }
        val snapshotDiscovery = requireNotNull(liveSnapshot.providers.entry("agy")?.discovery)
        assertEquals(refreshDiscovery.omittedModelCount, snapshotDiscovery.omittedModelCount)
        assertEquals(refreshDiscovery.omittedModelReasons, snapshotDiscovery.omittedModelReasons)

        val modelsEndpointDiscovery = runBlocking { ownerRepo.providerModelsDiscovery(owner.host).getOrThrow() }["agy"]
        requireNotNull(modelsEndpointDiscovery)
        assertEquals(refreshDiscovery.omittedModelCount, modelsEndpointDiscovery.omittedModelCount)
        assertEquals(refreshDiscovery.omittedModelReasons, modelsEndpointDiscovery.omittedModelReasons)

        compose.onNodeWithTag("model-picker-discovery-notice").assertIsDisplayed()
        compose.onNodeWithText("목록에서 빠진 모델 ${refreshDiscovery.omittedModelCount}개", substring = true).assertIsDisplayed()

        File(root, "agy.mode").writeText("all_omitted")
        val allOmitted = runBlocking { ownerRepo.refreshProviderModelsDetail(owner.host, "agy").getOrThrow() }
        assertEquals("failed", allOmitted.status)
        assertEquals("all_omitted", allOmitted.failureKind)
        assertTrue((allOmitted.omittedModelCount ?: 0) > 0)
        val allOmittedNotice = ProviderDiscoveryFormatter.resolveNotice(allOmitted)
        assertEquals(ProviderDiscoveryNoticeKind.ALL_OMITTED, allOmittedNotice.kind)
        assertTrue(allOmittedNotice.lineKo.contains("모두 제외"))
        assertFalse(allOmittedNotice.lineKo.contains("로그인"))

        File(root, "agy.mode").writeText("auth_required")
        val authRequired = runBlocking { ownerRepo.refreshProviderModelsDetail(owner.host, "agy").getOrThrow() }
        assertEquals("failed", authRequired.status)
        assertEquals("auth_required", authRequired.failureKind)
        assertNull(authRequired.omittedModelCount)
        val authWithStaleOmitted = authRequired.copy(
            omittedModelCount = 7,
            omittedModelReasons = persistentListOf(OmittedModelReasonSummary("invalid_id", 7)),
        )
        val authNotice = ProviderDiscoveryFormatter.resolveNotice(authWithStaleOmitted)
        assertEquals(ProviderDiscoveryNoticeKind.AUTH_REQUIRED, authNotice.kind)
        assertTrue(authNotice.lineKo.contains("로그인"))
        assertFalse(authNotice.lineKo.contains("제외"))

        File(root, "agy.mode").writeText("unavailable")
        val unavailable = runBlocking { ownerRepo.refreshProviderModelsDetail(owner.host, "agy").getOrThrow() }
        assertEquals("failed", unavailable.status)
        assertEquals("unavailable", unavailable.failureKind)
        assertNull(unavailable.omittedModelCount)
        val unavailableNotice = ProviderDiscoveryFormatter.resolveNotice(
            unavailable.copy(omittedModelCount = 5),
        )
        assertEquals(ProviderDiscoveryNoticeKind.UNAVAILABLE, unavailableNotice.kind)
        assertFalse(unavailableNotice.lineKo.contains("제외"))

        val allSixReasonCodes = listOf(
            "invalid_entry",
            "empty_id",
            "invalid_id",
            "duplicate_id",
            "unsupported_model",
            "policy_blocked",
        )
        val allSixReasons = kotlinx.collections.immutable.persistentListOf<OmittedModelReasonSummary>().builder().apply {
            allSixReasonCodes.forEach { code -> add(OmittedModelReasonSummary(reason = code, count = 1)) }
        }.build()
        val sixNotice = ProviderDiscoveryFormatter.resolveNotice(
            ProviderDiscoveryInfo(
                status = "live",
                omittedModelCount = 6,
                omittedModelReasons = allSixReasons,
            ),
        )
        assertEquals(ProviderDiscoveryNoticeKind.PARTIAL_OMITTED, sixNotice.kind)
        assertTrue(sixNotice.lineKo.contains("목록에서 빠진 모델 6개"))
        assertTrue(
            listOf("형식 오류", "ID 비어 있음", "허용되지 않은 ID", "중복 ID", "미지원 모델", "정책·상한 제외")
                .all { it in sixNotice.lineKo },
        )
        val clientDropped = DroppedModelsSummary(count = 2, fallbackReason = "알 수 없는 프로바이더")
        assertFalse(sixNotice.lineKo.contains("8개"))
        assertEquals(2, clientDropped.count)
    }
}
