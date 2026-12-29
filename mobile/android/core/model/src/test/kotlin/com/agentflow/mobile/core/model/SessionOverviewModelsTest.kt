package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionOverviewModelsTest {
    @Test
    fun formatsWorkItemsExcludingDroppedByUser() {
        assertNull(SessionOverviewFormatter.formatWorkItemsCount(emptyList()))
        assertNull(SessionOverviewFormatter.formatWorkItemsRowLabel(emptyList()))

        val onlyDropped = listOf(
            SessionWorkItem(id = "d1", sessionId = "s1", title = "drop", status = SessionWorkItemStatus.DROPPED_BY_USER),
        )
        assertNull(SessionOverviewFormatter.formatWorkItemsCount(onlyDropped))

        val items = listOf(
            SessionWorkItem(id = "1", sessionId = "s1", title = "a", status = SessionWorkItemStatus.VERIFIED_DONE),
            SessionWorkItem(id = "2", sessionId = "s1", title = "b", status = SessionWorkItemStatus.VERIFIED_DONE),
            SessionWorkItem(id = "3", sessionId = "s1", title = "c", status = SessionWorkItemStatus.DROPPED_BY_USER),
            SessionWorkItem(id = "4", sessionId = "s1", title = "d", status = SessionWorkItemStatus.OPEN),
        )
        assertEquals("2/3", SessionOverviewFormatter.formatWorkItemsCount(items))
        assertEquals("할 일 2/3", SessionOverviewFormatter.formatWorkItemsRowLabel(items))
    }

    @Test
    fun distinguishesNullDiffFromMeasuredEmptyDiff() {
        val unloaded = SessionOverviewData(sessionId = "s1")
        assertNull(unloaded.diff)
        assertNull(SessionOverviewFormatter.formatDiffSummary(null))
        assertNull(SessionOverviewFormatter.formatDiffSummary(SessionDiffSummary()))
        assertNull(SessionOverviewFormatter.formatDiffRowLabel(SessionDiffSummary(0, 0, 0)))

        val diff = SessionDiffSummary(additions = 42, deletions = 17, fileCount = 3)
        assertEquals("+42 −17", SessionOverviewFormatter.formatDiffSummary(diff))
        assertEquals("Diff +42 −17", SessionOverviewFormatter.formatDiffRowLabel(diff))
    }

    @Test
    fun mapsWaitingHumanFlowState() {
        assertEquals(SessionFlowStepState.WAITING, SessionFlowStepState.fromWire("waiting_human"))
        assertEquals(SessionFlowStepState.RUNNING, SessionFlowStepState.fromWire("active"))
        assertEquals(SessionFlowStepState.DONE, SessionFlowStepState.fromWire("done"))
        assertEquals(SessionFlowStepState.FAILED, SessionFlowStepState.fromWire("failed"))
        assertEquals(SessionFlowStepState.PENDING, SessionFlowStepState.fromWire("pending"))
    }

    @Test
    fun detectsExecutableArtifactsFailClosed() {
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "deploy.sh"))
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "installer.apk"))
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "Helper.app/Contents/MacOS/Helper"))
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "blob", mediaType = "application/x-executable"))
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "tool", kind = "executable"))
        assertTrue(SessionOverviewFormatter.isExecutableArtifact(name = "notes.txt", serverFlag = true))
        assertFalse(SessionOverviewFormatter.isExecutableArtifact(name = "report.md", mediaType = "text/markdown", kind = "file"))
        assertFalse(SessionOverviewFormatter.isExecutableArtifact(name = "shot.png", mediaType = "image/png", kind = "image"))
    }

    @Test
    fun formatsArtifactsGithubAndLiveSurfaceLabels() {
        assertNull(SessionOverviewFormatter.formatArtifactsCount(emptyList()))
        assertNull(SessionOverviewFormatter.formatGithubCount(SessionGithubLinks()))
        assertNull(SessionOverviewFormatter.formatLiveSurfaceLabel("   "))

        val artifacts = listOf(
            SessionArtifactSummary(id = "a1", name = "report.md", sizeBytes = 2048L),
            SessionArtifactSummary(id = "a2", name = "screen.png", sizeBytes = 4096L),
        )
        assertEquals("2", SessionOverviewFormatter.formatArtifactsCount(artifacts))
        assertEquals("결과 2", SessionOverviewFormatter.formatArtifactsRowLabel(artifacts))

        val issueOnly = SessionGithubLinks(issue = SessionGithubIssueSummary(number = 12, url = "https://github.com/o/r/issues/12"))
        assertEquals("1", SessionOverviewFormatter.formatGithubCount(issueOnly))
        assertEquals("이슈 · PR 1", SessionOverviewFormatter.formatGithubRowLabel(issueOnly))

        val both = issueOnly.copy(pr = SessionGithubPrSummary(number = 34, url = "https://github.com/o/r/pull/34"))
        assertEquals("2", SessionOverviewFormatter.formatGithubCount(both))
        assertEquals("이슈 · PR 2", SessionOverviewFormatter.formatGithubRowLabel(both))

        assertEquals("Pixel 10", SessionOverviewFormatter.formatLiveSurfaceLabel("  Pixel 10  "))
        assertEquals("실행 화면 Pixel 10", SessionOverviewFormatter.formatLiveSurfaceRowLabel("Pixel 10"))
    }

    @Test
    fun hidesFlowWhenFewerThanTwoSteps() {
        assertFalse(SessionFlowSnapshot(emptyList()).shouldRender)
        assertFalse(SessionFlowSnapshot(listOf(SessionFlowStep("계획", "봇", SessionFlowStepState.DONE))).shouldRender)
        assertTrue(
            SessionFlowSnapshot(
                listOf(
                    SessionFlowStep("계획", "봇", SessionFlowStepState.DONE),
                    SessionFlowStep("구현", "봇", SessionFlowStepState.RUNNING),
                ),
            ).shouldRender,
        )
    }

    @Test
    fun validatesExternalUriDetectsLoopbackAndFormatsSizes() {
        assertEquals("http://localhost:5173", SessionOverviewFormatter.safeExternalUri("http://localhost:5173"))
        assertEquals("https://github.com/org/repo/pull/1", SessionOverviewFormatter.safeExternalUri("https://github.com/org/repo/pull/1"))
        assertNull(SessionOverviewFormatter.safeExternalUri(" http://example.com "))
        assertNull(SessionOverviewFormatter.safeExternalUri("http://example.com\n"))
        assertNull(SessionOverviewFormatter.safeExternalUri("\thttp://example.com"))
        assertNull(SessionOverviewFormatter.safeExternalUri(" http://localhost:5173 "))
        assertNull(SessionOverviewFormatter.safeExternalUri("javascript:alert(1)"))
        assertNull(SessionOverviewFormatter.safeExternalUri("file:///etc/passwd"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https://"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https:///"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https://user:pass@evil.com"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https://evil.com\u0000/a"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https://evil.com\npath"))
        assertNull(SessionOverviewFormatter.safeExternalUri("https://bad url"))

        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://localhost:5173"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://localhost.:5173"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://app.localhost.:5173"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://app.localhost:5173"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://127.0.0.1:8080"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://127.0.0.2:8080"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://0.0.0.0:8080"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[::1]:3000"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[0:0:0:0:0:0:0:0001]:3000"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[::]:3000"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[::ffff:127.0.0.1]:3000"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[::ffff:7f00:1]:3000"))
        assertTrue(SessionOverviewFormatter.isLoopbackHost("http://[::ffff:0.0.0.0]:3000"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("http://[::ffff:100.64.0.10]:3000"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("http://100.64.0.10:8080"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("https://app.example.com"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("https://notlocalhost"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("https://github.com/org/repo/pull/1"))
        assertFalse(SessionOverviewFormatter.isLoopbackHost("javascript:alert(1)"))

        assertEquals("0 B", SessionOverviewFormatter.formatArtifactSize(-5L))
        assertEquals("512 B", SessionOverviewFormatter.formatArtifactSize(512L))
        assertEquals("2 KB", SessionOverviewFormatter.formatArtifactSize(2048L))
        assertEquals("3 MB", SessionOverviewFormatter.formatArtifactSize(3L * 1024L * 1024L))
    }
}
