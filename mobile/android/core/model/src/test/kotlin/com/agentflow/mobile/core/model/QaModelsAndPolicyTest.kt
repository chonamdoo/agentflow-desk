package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QaModelsAndPolicyTest {
    private fun result(
        verdict: QaVerdict,
        builtSha: String = "abc1234",
        artifactSha: String = "deadbeef",
        installedSha: String = "deadbeef",
        failedStep: String? = null,
    ): QaJobResult = QaJobResult(
        status = verdict,
        code = if (verdict == QaVerdict.BLOCKED) "device_unavailable" else null,
        builtCommitSha = builtSha,
        artifactSha256 = artifactSha,
        installedSha256 = installedSha,
        appQaRunId = "dq-req-1-android-1",
        deviceId = "pixel7_api34_afqa",
        deviceName = "Pixel 7 AVD",
        osVersion = "Android 14",
        requiredTestIds = listOf("smoke.launch"),
        tests = listOf(QaTestResult("smoke.launch", "첫 화면 문구", verdict)),
        failedStep = failedStep,
        resultSha256 = "res123",
    )

    private fun attempt(
        platform: QaPlatform,
        number: Int = 1,
        state: QaJobState = QaJobState.REPORTED,
        verdict: QaVerdict? = QaVerdict.PASS,
        cancelRequestedAt: String? = null,
        artifacts: List<QaArtifact> = emptyList(),
        requestId: String = "req-1",
    ): QaAttempt = QaAttempt(
        requestId = requestId,
        platform = platform,
        attempt = number,
        state = state,
        cause = if (number == 1) QaAttemptCause.INITIAL else QaAttemptCause.HUMAN_RERUN,
        cancelRequestedAt = cancelRequestedAt,
        result = verdict?.let { result(it) },
        artifacts = artifacts,
    )

    private fun request(
        state: QaRequestState = QaRequestState.APPROVED,
        requiredPlatforms: List<QaPlatform> = listOf(QaPlatform.ANDROID, QaPlatform.IOS),
        attempts: List<QaAttempt> = emptyList(),
    ): QaRequest = QaRequest(
        requestId = "req-1",
        projectId = "proj-mobile",
        afRun = "run_91c4",
        cardKey = "card:#142",
        afRequestId = "afreq-1",
        commitSha = "7c1e4d9",
        suiteId = "af-mobile-smoke",
        suiteVersion = "v4",
        requiredPlatforms = requiredPlatforms,
        payloadSha256 = "c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b7f20ae44c81b",
        state = state,
        approvedBy = if (state == QaRequestState.DRAFT) null else "owner",
        approvedAt = if (state == QaRequestState.DRAFT) null else "2026-11-27T00:00:00Z",
        attempts = attempts,
    )

    @Test
    fun overallVerdictIsPassOnlyWhenAllRequiredPlatformsLatestAttemptsPass() {
        val allPass = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, number = 1, verdict = QaVerdict.PASS),
            ),
        )
        assertEquals(QaOverallStatus.PASS, allPass.overallVerdict)
        assertFalse(allPass.overallVerdict.isAfRunDone)
        assertFalse(allPass.isAfRunDone)

        val oneBlocked = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, number = 1, verdict = QaVerdict.BLOCKED),
            ),
        )
        assertEquals(QaOverallStatus.BLOCKED, oneBlocked.overallVerdict)

        val oneUnknown = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, number = 1, state = QaJobState.UNKNOWN, verdict = null),
            ),
        )
        assertEquals(QaOverallStatus.UNKNOWN, oneUnknown.overallVerdict)

        val oneQueued = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, number = 1, state = QaJobState.QUEUED, verdict = null),
            ),
        )
        assertEquals(QaOverallStatus.QUEUED, oneQueued.overallVerdict)

        val oneMissing = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
            ),
        )
        assertEquals(QaOverallStatus.QUEUED, oneMissing.overallVerdict)
    }

    @Test
    fun overallVerdictUsesOnlyLatestAttemptPerPlatform() {
        val rerunPassed = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.FAIL),
                attempt(QaPlatform.ANDROID, number = 2, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, number = 1, verdict = QaVerdict.PASS),
            ),
        )
        assertEquals(QaOverallStatus.PASS, rerunPassed.overallVerdict)

        val rerunFailed = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.PASS),
                attempt(QaPlatform.ANDROID, number = 2, verdict = QaVerdict.FAIL),
                attempt(QaPlatform.IOS, number = 1, verdict = QaVerdict.PASS),
            ),
        )
        assertEquals(QaOverallStatus.FAIL, rerunFailed.overallVerdict)
    }

    @Test
    fun mobileScopeAllowlistUsesStandardAndReadonlyNeverMobileRw() {
        assertEquals(MobileScope.MOBILE_STANDARD, MobileScope.fromWire("mobile:standard"))
        assertEquals(MobileScope.MOBILE_READONLY, MobileScope.fromWire("mobile:readonly"))
        assertEquals(MobileScope.QA_NODE, MobileScope.fromWire("qa:node"))
        assertEquals(MobileScope.DESKTOP_ATTACH, MobileScope.fromWire("desktop:attach"))
        assertNull(MobileScope.fromWire("mobile:rw"))
        assertNull(MobileScope.fromWire("unknown"))

        assertTrue(MobileScope.isMobileOwner("mobile:standard"))
        assertFalse(MobileScope.isMobileOwner("mobile:readonly"))
        assertFalse(MobileScope.isMobileOwner("mobile:rw"))
        assertFalse(MobileScope.isMobileOwner("qa:node"))
        assertFalse(MobileScope.isMobileOwner(null))

        assertEquals("승인·검토", PrimaryUiLabels.mobileScopeLabelKo("mobile:standard"))
        assertEquals("보기만", PrimaryUiLabels.mobileScopeLabelKo("mobile:readonly"))
        assertFalse(PrimaryUiLabels.mobileScopeLabelKo("mobile:rw").contains("쓰기"))
    }

    @Test
    fun readonlyScopeHidesAllQaMutationsAndHostBootHoldResume() {
        val draft = request(state = QaRequestState.DRAFT)
        val runningAttempt = attempt(QaPlatform.ANDROID, state = QaJobState.RUNNING, verdict = null)
        val approved = request(state = QaRequestState.APPROVED, attempts = listOf(runningAttempt))
        val bootHold = HostStatus(
            mode = HostMode.BOOT_HOLD,
            headlessHost = true,
            canResume = true,
            instanceId = "inst-1",
        )
        val quarantine = HostStatus(
            mode = HostMode.QUARANTINE,
            headlessHost = true,
            canResume = false,
            instanceId = "inst-1",
        )

        assertTrue(QaActionPolicy.canApprove("mobile:standard", draft))
        assertTrue(QaActionPolicy.canCancel("mobile:standard", runningAttempt))
        assertTrue(QaActionPolicy.canRerun("mobile:standard", approved))
        assertTrue(QaActionPolicy.canResumeHost("mobile:standard", bootHold))
        assertFalse(QaActionPolicy.canResumeHost("mobile:standard", quarantine))

        assertFalse(QaActionPolicy.canApprove("mobile:readonly", draft))
        assertFalse(QaActionPolicy.canCancel("mobile:readonly", runningAttempt))
        assertFalse(QaActionPolicy.canRerun("mobile:readonly", approved))
        assertFalse(QaActionPolicy.canResumeHost("mobile:readonly", bootHold))

        assertFalse(QaActionPolicy.canApprove("qa:node", draft))
        assertFalse(QaActionPolicy.canResumeHost("mobile:rw", bootHold))
    }

    @Test
    fun cancelInFlightDistinguishesRequestedAndOfflineFromCancelled() {
        val inFlight = attempt(
            QaPlatform.ANDROID,
            state = QaJobState.RUNNING,
            verdict = null,
            cancelRequestedAt = "2026-11-27T01:00:00Z",
        )
        assertTrue(inFlight.isCancelInFlight)
        assertEquals("취소 요청됨 · 노드 오프라인", inFlight.cancelStatusLabel(nodeOnline = false))
        assertEquals("취소 요청됨", inFlight.cancelStatusLabel(nodeOnline = true))
        assertFalse(QaActionPolicy.canCancel("mobile:standard", inFlight))

        val cancelled = attempt(
            QaPlatform.ANDROID,
            state = QaJobState.CANCELLED,
            verdict = null,
            cancelRequestedAt = "2026-11-27T01:00:00Z",
        )
        assertFalse(cancelled.isCancelInFlight)
        assertEquals("취소 완료", cancelled.cancelStatusLabel(nodeOnline = false))
    }

    @Test
    fun mapsAppQaNonPassNonFailVerdictsClosedToBlocked() {
        assertEquals(QaVerdict.PASS, QaVerdict.fromWire("PASS"))
        assertEquals(QaVerdict.FAIL, QaVerdict.fromWire("FAIL"))
        assertEquals(QaVerdict.BLOCKED, QaVerdict.fromWire("BLOCKED"))
        assertEquals(QaVerdict.BLOCKED, QaVerdict.fromWire("INCONCLUSIVE"))
        assertEquals(QaVerdict.BLOCKED, QaVerdict.fromWire("NOT_RUN"))
        assertEquals(QaVerdict.BLOCKED, QaVerdict.fromWire("SKIPPED"))
        assertEquals(QaVerdict.UNKNOWN, QaVerdict.fromWire("unknown"))
    }

    @Test
    fun discardPolicyGatesReadonlyAndAlreadyDiscardedOrClosedDrafts() {
        val draft = request(state = QaRequestState.DRAFT)
        val discardedDraft = draft.copy(discardedAt = "2026-11-29T00:00:00Z")
        val closed = request(state = QaRequestState.CLOSED)

        assertTrue(QaActionPolicy.canDiscard("mobile:standard", draft))
        assertFalse(QaActionPolicy.canDiscard("mobile:readonly", draft))
        assertFalse(QaActionPolicy.canDiscard("mobile:standard", discardedDraft))
        assertFalse(QaActionPolicy.canApprove("mobile:standard", discardedDraft))
        assertFalse(QaActionPolicy.canDiscard("mobile:standard", closed))
    }
}
