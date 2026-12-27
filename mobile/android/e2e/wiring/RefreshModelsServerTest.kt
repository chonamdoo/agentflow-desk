package com.agentflow.mobile.e2e

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.semantics.SemanticsActions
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
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderDirectory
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
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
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
        File(desk.root, "bin/agy").apply {
            writeText(
                listOf(
                    "#!/bin/sh",
                    "while IFS= read -r line; do",
                    "  case \"\$line\" in",
                    "    *'\"method\":\"initialize\"'*)",
                    "      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}'",
                    "      ;;",
                    "    *'\"method\":\"session/new\"'*)",
                    "      printf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"refresh-1\",\"configOptions\":[{\"id\":\"model\",\"currentValue\":\"gemini-4-neon\",\"options\":[{\"value\":\"gemini-4-neon\",\"name\":\"Gemini 4 Neon\"}]},{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{\"value\":\"low\"},{\"value\":\"high\"}]}]}}'",
                    "      ;;",
                    "  esac",
                    "done",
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
            AgentFlowTheme {
                CompositionLocalProvider(LocalProviderDirectory provides agyDirectory) {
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
        compose.onNodeWithText("기본 모델").performClick()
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
        val defaultCard = compose.onNode(isSelectable() and hasText("기본 모델")).getUnclippedBoundsInRoot()
        val liveCard = compose.onNode(isSelectable() and hasText("Gemini 4 Neon")).getUnclippedBoundsInRoot()
        val check = compose.onNodeWithContentDescription("선택됨", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(defaultCard.left, liveCard.left)
        assertEquals(defaultCard.right, liveCard.right)
        assertTrue("live card overflows: $liveCard", liveCard.left >= 0.dp && liveCard.right <= 360.dp)
        assertTrue("live card is too short: $liveCard", liveCard.bottom - liveCard.top >= AgentFlowModelPickerMetrics.optionMinHeight)
        assertEquals((check.top - defaultCard.top).value, (defaultCard.bottom - check.bottom).value, 1f)
        val (status, models) = snapshotModels("agy")
        assertEquals("live", status)
        assertTrue(models.any { it.model == "gemini-4-neon" && it.label == "Gemini 4 Neon" })
    }
}
