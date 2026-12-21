package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.ChecklistPatchRequestDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.ProjectAddRequestDto
import com.agentflow.mobile.core.network.dto.ReviewFloorRequestDto
import com.agentflow.mobile.core.network.dto.ToolDecisionRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class BotParityApiTest {
    private val hash = "a".repeat(64)

    @Test
    fun emitsExactPathsMethodsBodiesAndPathEncoding() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val registry = ActiveHostRegistry()
            registry.update(baseUrl, "tok-1", "h1", 100L)
            val binding = requireNotNull(registry.snapshot()).binding
            val json = NetworkModule.provideJson()
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideRetrofit(client, json).create(BotParityApi::class.java)

            repeat(9) {
                server.enqueue(MockResponse().setResponseCode(200).setBody("{}"))
            }

            api.tone(binding, "bot 1")
            val rTone = server.takeRequest()
            assertEquals("GET", rTone.method)
            assertEquals("/api/bots/bot%201/tone", rTone.path)

            api.pages(binding, "bot-1")
            val rPages = server.takeRequest()
            assertEquals("GET", rPages.method)
            assertEquals("/api/bots/bot-1/pages", rPages.path)

            api.bundle(binding, "bot-1", "page-1")
            val rBundle = server.takeRequest()
            assertEquals("GET", rBundle.method)
            assertEquals("/api/bots/bot-1/pages/page-1/bundle", rBundle.path)

            api.checklist(binding, "bot-1", "blk:1")
            val rCheckGet = server.takeRequest()
            assertEquals("GET", rCheckGet.method)
            assertEquals("/api/bots/bot-1/result-checklists/blk:1", rCheckGet.path)

            api.setChecked(binding, "bot-1", "blk:1", "item-1", ChecklistPatchRequestDto(true, "conv-1"))
            val rCheckPatch = server.takeRequest()
            assertEquals("PATCH", rCheckPatch.method)
            assertEquals("/api/bots/bot-1/result-checklists/blk:1/items/item-1", rCheckPatch.path)
            val patchBody = rCheckPatch.body.readUtf8()
            assertTrue(patchBody.contains("\"checked\":true"))
            assertTrue(patchBody.contains("\"conversationId\":\"conv-1\""))

            api.compactSession(binding, "sess-1", EmptyJsonBodyDto())
            val rCompact = server.takeRequest()
            assertEquals("POST", rCompact.method)
            assertEquals("/api/sessions/sess-1/compact", rCompact.path)

            api.decideToolApproval(binding, "sess-1", "apr-1", ToolDecisionRequestDto("deny", hash, "blocked"))
            val rTool = server.takeRequest()
            assertEquals("POST", rTool.method)
            assertEquals("/api/sessions/sess-1/tool-approvals/apr-1/decision", rTool.path)
            val toolBody = rTool.body.readUtf8()
            assertTrue(toolBody.contains("\"decision\":\"deny\""))
            assertTrue(toolBody.contains("\"actionHash\":\"$hash\""))

            api.setReviewFloor(binding, ReviewFloorRequestDto("p1", "cross_provider", true))
            val rFloor = server.takeRequest()
            assertEquals("POST", rFloor.method)
            assertEquals("/api/af/review/floor", rFloor.path)
            val floorBody = rFloor.body.readUtf8()
            assertTrue(floorBody.contains("\"floor\":\"cross_provider\""))
            assertTrue(floorBody.contains("\"confirm\":true"))

            api.projectAdd(binding, ProjectAddRequestDto("/Users/dev/repo"))
            val rAdd = server.takeRequest()
            assertEquals("POST", rAdd.method)
            assertEquals("/api/af/project-add", rAdd.path)
            assertTrue(rAdd.body.readUtf8().contains("\"path\":\"/Users/dev/repo\""))
        } finally {
            server.shutdown()
        }
    }
}
