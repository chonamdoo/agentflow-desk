package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.IncidentVisibility
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.IncidentsScreen
import com.agentflow.mobile.viewmodel.IncidentsViewModel
import java.io.IOException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class IncidentsViewModelAndScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun viewModelSanitizesFailuresAndCancelsStaleLoadOnRetry() = runTest(mainDispatcher) {
        val cases = listOf(
            UnauthorizedSessionException() to "연결이 만료됐습니다. 기기를 다시 연결하세요.",
            SecurityException("raw-secret-path") to "이 기기에는 장애 초안 조회 권한이 없습니다.",
            HostNotConnectedException() to "호스트 연결을 확인한 뒤 다시 시도하세요.",
            IOException("secret-token=abc") to "호스트 연결을 확인한 뒤 다시 시도하세요.",
            IllegalArgumentException("raw-json-secret") to "서버에서 받은 초안 형식을 확인할 수 없습니다.",
            SerializationException("raw-payload-leak") to "서버에서 받은 초안 형식을 확인할 수 없습니다.",
            IllegalStateException("internal-trace") to "호스트가 조회를 완료하지 못했습니다. 잠시 후 다시 시도하세요.",
        )
        for ((error, expected) in cases) {
            val vm = IncidentsViewModel(object : IncidentRepository {
                override suspend fun load(): Result<IncidentOverview> = Result.failure(error)
            })
            vm.load()
            runCurrent()
            val failed = vm.state.value as Loadable.Failed
            assertEquals(expected, failed.message)
            assertFalse(failed.message.contains("secret"))
            assertFalse(failed.message.contains("raw-"))
        }

        val firstGate = CompletableDeferred<Result<IncidentOverview>>()
        val secondOverview = IncidentOverview(
            shareable = emptyList(),
            privateDrafts = emptyList(),
            unobservedCount = 0,
            envOnlyCount = 0,
            publishSupported = false,
        )
        var calls = 0
        val vm = IncidentsViewModel(object : IncidentRepository {
            override suspend fun load(): Result<IncidentOverview> {
                calls += 1
                return if (calls == 1) firstGate.await() else Result.success(secondOverview)
            }
        })

        vm.load()
        runCurrent()
        assertEquals(Loadable.Loading, vm.state.value)

        vm.load()
        runCurrent()
        assertEquals(Loadable.Loaded(secondOverview), vm.state.value)

        firstGate.complete(Result.failure(IOException("stale failure")))
        runCurrent()
        assertEquals(Loadable.Loaded(secondOverview), vm.state.value)
    }

    @Test
    fun incidentsScreenRendersPrivateExplicitReasonWithoutPublicLeakAndRecords360x740Bounds() {
        val rawJson = """
            {
              "drafts": {
                "inc-812": { "id": "inc-812", "title": "제목만 있는 초안", "owner_repo": "desk" }
              },
              "incidents": [
                { "id": "inc-812", "private": true, "contract_id": "C26A", "reason_code": "PRIVATE_EXPLICIT_REASON", "status": "confirmed" }
              ]
            }
        """.trimIndent()
        val overview = DeskMappers.mapIncidents(Json.decodeFromString(IncidentsOverviewDto.serializer(), rawJson))
        assertTrue(overview.shareable.isEmpty())
        assertEquals(IncidentVisibility.PRIVATE, overview.privateDrafts.single().visibility)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    IncidentsScreen(
                        state = Loadable.Loaded(overview),
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        val titleBounds = composeRule.onNodeWithText("장애 접수").assertIsDisplayed().getUnclippedBoundsInRoot()
        val countBounds = composeRule.onNodeWithText("공유 초안 0 · 민감 1").assertIsDisplayed().getUnclippedBoundsInRoot()
        val emptyShareableBounds = composeRule.onNodeWithText("공유할 초안이 없습니다").assertIsDisplayed().getUnclippedBoundsInRoot()
        val cardIdBounds = composeRule.onNodeWithText("inc-812").assertIsDisplayed().getUnclippedBoundsInRoot()
        val reasonBounds = composeRule.onNodeWithText("C26A · PRIVATE_EXPLICIT_REASON").assertIsDisplayed().getUnclippedBoundsInRoot()
        val metaBounds = composeRule.onNodeWithText("agentflow-desk · 발생 0건").assertIsDisplayed().getUnclippedBoundsInRoot()

        assertTrue(titleBounds.left >= 0.dp && titleBounds.right <= 360.dp)
        assertTrue(countBounds.top > titleBounds.bottom)
        assertTrue(emptyShareableBounds.top > countBounds.bottom)
        assertTrue(cardIdBounds.top > emptyShareableBounds.bottom)
        assertTrue(reasonBounds.top > cardIdBounds.bottom)
        assertTrue(metaBounds.top > reasonBounds.bottom)

        val dumpPath = System.getenv("AF_DUMP_INCIDENTS_BOUNDS_PATH")
        if (!dumpPath.isNullOrBlank()) {
            fun rectJson(name: String, b: androidx.compose.ui.unit.DpRect): String =
                """"$name":{"leftDp":${b.left.value},"topDp":${b.top.value},"rightDp":${b.right.value},"bottomDp":${b.bottom.value},"widthDp":${b.right.value - b.left.value},"heightDp":${b.bottom.value - b.top.value}}"""
            val json = buildString {
                append("{")
                append(""""viewport":{"widthDp":360,"heightDp":740,"theme":"dark","qualifiers":"w360dp-h740dp-xhdpi"},""")
                append(""""elements":{""")
                append(
                    listOf(
                        rectJson("screenTitle", titleBounds),
                        rectJson("countSummary", countBounds),
                        rectJson("emptyShareableNotice", emptyShareableBounds),
                        rectJson("privateCardId", cardIdBounds),
                        rectJson("privateReasonHeadline", reasonBounds),
                        rectJson("privateMetaLine", metaBounds),
                    ).joinToString(","),
                )
                append("}}")
            }
            java.io.File(dumpPath).apply {
                parentFile?.mkdirs()
                writeText(json)
            }
        }
    }

    @Test
    fun incidentsScreenFailedStateTriggersRetryCallback() {
        var retries = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    IncidentsScreen(
                        state = Loadable.Failed("서버에서 받은 초안 형식을 확인할 수 없습니다."),
                        onRetry = { retries += 1 },
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("장애 초안을 불러오지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("서버에서 받은 초안 형식을 확인할 수 없습니다.").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retries)
    }
}
