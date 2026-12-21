package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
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
    fun overallVerdictAppliesStrictPrecedenceFailOverBlockedOverUnknownOverQueued() {
        val failVsBlocked = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, verdict = QaVerdict.FAIL),
                attempt(QaPlatform.IOS, verdict = QaVerdict.BLOCKED),
            ),
        )
        assertEquals(QaOverallStatus.FAIL, failVsBlocked.overallVerdict)

        val blockedVsUnknown = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, verdict = QaVerdict.BLOCKED),
                attempt(QaPlatform.IOS, state = QaJobState.UNKNOWN, verdict = null),
            ),
        )
        assertEquals(QaOverallStatus.BLOCKED, blockedVsUnknown.overallVerdict)

        val unknownVsQueued = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, state = QaJobState.UNKNOWN, verdict = null),
                attempt(QaPlatform.IOS, state = QaJobState.QUEUED, verdict = null),
            ),
        )
        assertEquals(QaOverallStatus.UNKNOWN, unknownVsQueued.overallVerdict)

        val emptyRequired = request(requiredPlatforms = emptyList(), attempts = emptyList())
        assertEquals(QaOverallStatus.BLOCKED, emptyRequired.overallVerdict)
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
    fun attemptIsolationKeepsArtifactsAndResultsSeparatePerAttemptAndPlatform() {
        val a1Art = QaArtifact("art-1", "screenshot", "requests/req-1/android/1/a1.png", "sha1", 100L)
        val a2Art = QaArtifact("art-2", "screenshot", "requests/req-1/android/2/a2.png", "sha2", 120L)
        val iosArt = QaArtifact("art-3", "screenshot", "requests/req-1/ios/1/i1.png", "sha3", 130L)
        val req = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, number = 1, verdict = QaVerdict.FAIL, artifacts = listOf(a1Art)),
                attempt(QaPlatform.ANDROID, number = 2, verdict = QaVerdict.PASS, artifacts = listOf(a2Art)),
                attempt(QaPlatform.IOS, number = 1, verdict = QaVerdict.PASS, artifacts = listOf(iosArt)),
            ),
        )

        assertEquals(listOf(a1Art), req.artifactsFor(QaPlatform.ANDROID, 1))
        assertEquals(listOf(a2Art), req.artifactsFor(QaPlatform.ANDROID, 2))
        assertEquals(listOf(iosArt), req.artifactsFor(QaPlatform.IOS, 1))
        assertTrue(req.artifactsFor(QaPlatform.IOS, 2).isEmpty())
        assertEquals(QaVerdict.FAIL, req.attemptFor(QaPlatform.ANDROID, 1)?.result?.status)
        assertEquals(QaVerdict.PASS, req.attemptFor(QaPlatform.ANDROID, 2)?.result?.status)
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
    fun parsesQaResultPushPayloadAndRoundTripsDeepLinkAnchor() {
        val raw = """
            {
              "kind": "qa.result",
              "afRun": "run_91c4",
              "requestId": "req-1",
              "platform": "android",
              "attempt": 2,
              "status": "FAIL",
              "failedStep": "pairing.reconnect",
              "evidencePath": "/api/qa/requests/req-1/jobs/android/2/artifacts/shot-1"
            }
        """.trimIndent()
        val parsed = QaPushPayloadParser.parse(raw)
        assertNotNull(parsed)
        assertEquals("run_91c4", parsed!!.afRun)
        assertEquals("req-1", parsed.requestId)
        assertEquals(QaPlatform.ANDROID, parsed.platform)
        assertEquals(2, parsed.attempt)
        assertEquals(QaVerdict.FAIL, parsed.status)
        assertEquals("pairing.reconnect", parsed.failedStep)
        assertTrue(parsed.shouldNotify)

        val anchor = parsed.toResumeAnchor()
        assertEquals(QaResumeAnchor("run_91c4", "req-1", 2, QaPlatform.ANDROID), anchor)

        val deepLink = QaDeepLinkParser.toUriString(anchor)
        assertEquals(anchor, QaDeepLinkParser.parse(deepLink))

        val passPush = QaPushPayloadParser.parse(
            """{"kind":"qa.result","afRun":"run_91c4","requestId":"req-1","platform":"ios","status":"PASS"}""",
        )
        assertNotNull(passPush)
        assertFalse(passPush!!.shouldNotify)

        val fcmMap = mapOf(
            "cardId" to "qa:req-1:android:3",
            "kind" to "qa.result",
            "afRun" to "run_91c4",
            "requestId" to "req-1",
            "platform" to "android",
            "status" to "BLOCKED",
            "failedStep" to "smoke.launch",
            "evidencePath" to "/api/qa/requests/req-1?platform=android&attempt=3",
        )
        val parsedFcm = QaPushPayloadParser.parseFromMap(fcmMap)
        assertNotNull(parsedFcm)
        assertEquals(3, parsedFcm!!.attempt)
        assertEquals(QaVerdict.BLOCKED, parsedFcm.status)
        assertTrue(parsedFcm.shouldNotify)
        assertEquals(QaResumeAnchor("run_91c4", "req-1", 3, QaPlatform.ANDROID), parsedFcm.toResumeAnchor())

        val nestedJson = """
            {"cardId":"qa:req-1:ios:4","data":{"kind":"qa.result","afRun":"run_91c4","requestId":"req-1","platform":"ios","status":"unknown","evidencePath":"/api/qa/requests/req-1?platform=ios&attempt=4"}}
        """.trimIndent()
        val parsedNested = QaPushPayloadParser.parse(nestedJson)
        assertNotNull(parsedNested)
        assertEquals(4, parsedNested!!.attempt)
        assertEquals(QaVerdict.UNKNOWN, parsedNested.status)
        assertTrue(parsedNested.shouldNotify)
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
    fun realDeviceManualRowIsNeverAutoMarkedPassEvenWhenAllVirtualPlatformsPass() {
        val allVirtualPass = request(
            attempts = listOf(
                attempt(QaPlatform.ANDROID, verdict = QaVerdict.PASS),
                attempt(QaPlatform.IOS, verdict = QaVerdict.PASS),
            ),
        )
        assertEquals(QaOverallStatus.PASS, allVirtualPass.overallVerdict)

        val manualRow = QaManualCheckPolicy.evaluate(allVirtualPass)
        assertEquals("실기기 확인 필요 (자동 판정 없음)", manualRow.labelKo)
        assertFalse(manualRow.automatedPass)
        assertNull(manualRow.automatedVerdict)
        assertTrue(manualRow.requiredChecksKo.containsAll(listOf("생체 인증", "PIN", "실제 푸시 수신")))
    }

    @Test
    fun exitCode75MapsToRemoteUnreachableAndNeverClaimsNotAccepted() {
        val exit = AfExitCode.fromCode(75)
        assertEquals(AfExitCode.REMOTE_UNREACHABLE, exit)
        assertTrue(exit.labelKo.contains("접수 여부 미확인"))
        val copy = RemoteAbortCopy.forExitCode(75)
        assertTrue(copy.title.contains("접수 여부 미확인"))
        assertFalse(copy.body.contains("미접수 확정"))
    }

    @Test
    fun allEightBlockedReasonCodesMapToCanonicalKoreanLabelsAndDescriptions() {
        val expectedCodes = listOf(
            "device_unavailable",
            "build_failed",
            "install_failed",
            "binding_mismatch",
            "required_missing",
            "no_report",
            "interrupted",
            "infra_error",
        )
        assertEquals(8, QaBlockedReason.entries.size)
        val labels = expectedCodes.map { code ->
            val reason = QaBlockedReason.fromWire(code)
            assertNotNull("Missing reason for $code", reason)
            assertTrue(reason!!.labelKo.isNotBlank())
            assertTrue(reason.descriptionKo.isNotBlank())
            reason.labelKo
        }
        assertEquals(8, labels.toSet().size)
        assertNull(QaBlockedReason.fromWire("unknown_reason"))
    }

    @Test
    fun sixLinkBindingChainHighlightsMatchAndMismatch() {
        val matched = QaBindingChain(
            approvedSha = "7c1e4d911111",
            checkoutSha = "7c1e4d911111",
            builtSha = "7c1e4d911111",
            installedSha = "90fe12a8c01390fe12a8c01390fe12a8c01390fe12a8c01390fe12a8c01390fe",
            runId = "dq-1-android-1",
            matched = true,
        )
        val matchedLinks = matched.toSixLinks()
        assertEquals(6, matchedLinks.size)
        assertEquals(listOf("승인", "체크아웃", "빌드", "설치", "실행", "대조"), matchedLinks.map { it.titleKo })
        assertTrue(matchedLinks.all { it.ok })
        assertEquals("일치", matchedLinks.last().value)

        val installOnlyMismatch = QaBindingChain(
            approvedSha = "7c1e4d911111",
            checkoutSha = "7c1e4d911111",
            builtSha = "7c1e4d911111",
            installedSha = "4b17ce0920aa",
            runId = "dq-1-android-1",
            matched = false,
        )
        val installMismatchLinks = installOnlyMismatch.toSixLinks()
        assertTrue(installMismatchLinks[0].ok)
        assertTrue(installMismatchLinks[1].ok)
        assertTrue(installMismatchLinks[2].ok)
        assertFalse(installMismatchLinks[3].ok)
        assertFalse(installMismatchLinks[5].ok)

        val multiMismatch = QaBindingChain(
            approvedSha = "7c1e4d911111",
            checkoutSha = "aaaaaaa22222",
            builtSha = "7c1e4d911111",
            installedSha = "4b17ce0920aa",
            runId = "dq-1-android-1",
            matched = false,
        )
        val multiMismatchLinks = multiMismatch.toSixLinks()
        assertTrue(multiMismatchLinks[0].ok)
        assertFalse(multiMismatchLinks[1].ok)
        assertTrue(multiMismatchLinks[2].ok)
        assertFalse(multiMismatchLinks[3].ok)
        assertFalse(multiMismatchLinks[5].ok)
        assertEquals("불일치", multiMismatchLinks[5].value)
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

    @Test
    fun remoteAlivePolicyBuildsFourChannelStatusesAndTunnelGuard() {
        val defaultStatus = HostStatus()
        assertFalse(defaultStatus.desktopConnected)
        assertEquals(DesktopConnectionState.UNKNOWN, defaultStatus.desktopConnectionState)
        assertFalse(RemoteAlivePolicy.shouldShow(defaultStatus))
        assertFalse(
            RemoteAlivePolicy.shouldShow(
                HostStatus(
                    mode = HostMode.NORMAL,
                    desktopConnected = true,
                    desktopConnectionState = DesktopConnectionState.CONNECTED,
                ),
            ),
        )
        assertTrue(
            RemoteAlivePolicy.shouldShow(
                HostStatus(
                    mode = HostMode.NORMAL,
                    desktopConnected = false,
                    desktopConnectionState = DesktopConnectionState.DISCONNECTED,
                ),
            ),
        )
        assertFalse(
            RemoteAlivePolicy.shouldShow(
                HostStatus(
                    mode = HostMode.NORMAL,
                    desktopConnected = false,
                    desktopConnectionState = DesktopConnectionState.UNKNOWN,
                ),
            ),
        )
        assertFalse(
            RemoteAlivePolicy.shouldShow(
                HostStatus(
                    mode = HostMode.BOOT_HOLD,
                    desktopConnected = false,
                    desktopConnectionState = DesktopConnectionState.DISCONNECTED,
                ),
            ),
        )
        assertFalse(RemoteAlivePolicy.shouldShow(null))

        val online = RemoteAlivePolicy.build(qaNodeOnline = true)
        assertEquals("데스크톱만 끊겼습니다", online.titleKo)
        assertEquals(4, online.rows.size)
        assertTrue(online.rows[0].alive)
        assertTrue(online.rows[1].alive)
        assertTrue(online.rows[2].alive)
        assertEquals("연결됨", online.rows[2].statusKo)
        assertFalse(online.rows[3].alive)
        assertEquals("끊김", online.rows[3].statusKo)
        assertEquals("폰으로 터널을 고칠 수는 없습니다", online.guardTitleKo)

        val offlineNode = RemoteAlivePolicy.build(qaNodeOnline = false)
        assertFalse(offlineNode.rows[2].alive)
        assertEquals("오프라인", offlineNode.rows[2].statusKo)
    }
}
