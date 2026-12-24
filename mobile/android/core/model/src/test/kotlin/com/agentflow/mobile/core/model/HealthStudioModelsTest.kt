package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class HealthStudioModelsTest {

    @Test
    fun validatesSafeGitRefsMatchingServerRules() {
        assertNull(HealthStudioValidator.validateSafeGitRef("HEAD~1"))
        assertNull(HealthStudioValidator.validateSafeGitRef("main"))
        assertNull(HealthStudioValidator.validateSafeGitRef("feat/195-oncall_repro.v1"))
        assertNull(HealthStudioValidator.validateSafeGitRef("origin/release-1.0^2"))

        assertNotNull(HealthStudioValidator.validateSafeGitRef(""))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("-flag"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("/leading-slash"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("trailing-slash/"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("a..b"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("a//b"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("branch.lock"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("HEAD@{0}"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("ref with spaces"))
        assertNotNull(HealthStudioValidator.validateSafeGitRef("a".repeat(65)))
    }

    @Test
    fun validatesReproPlanDraftPayloadBoundsAndRequiredFields() {
        assertNotNull(
            HealthStudioValidator.validateReproPlanDraft(
                CreateOncallReproPlanDraft(title = "", incidentSummary = "   ", errorLog = ""),
            ),
        )
        assertNull(
            HealthStudioValidator.validateReproPlanDraft(
                CreateOncallReproPlanDraft(title = "503 장애", incidentSummary = ""),
            ),
        )
        assertNotNull(
            HealthStudioValidator.validateReproPlanDraft(
                CreateOncallReproPlanDraft(
                    title = "oversized",
                    incidentSummary = "",
                    errorLog = "x".repeat(HealthStudioValidator.MAX_INCIDENT_TEXT_BYTES + 1),
                ),
            ),
        )
    }

    @Test
    fun mapsUnknownWireValuesToSafeFallbacks() {
        assertEquals(BotHealthStatus.IDLE, BotHealthStatus.fromWire("unknown"))
        assertEquals(ReproSurface.WEB, ReproSurface.fromWire(null))
        assertEquals(IncidentSeverity.LOW, IncidentSeverity.fromWire("other"))
        assertEquals(ReproApprovalStatus.AWAITING_OWNER_APPROVAL, ReproApprovalStatus.fromWire("unexpected"))
        assertEquals(HillClimbVerdict.UNKNOWN, HillClimbVerdict.fromWire("FUTURE_VERDICT"))
    }
}
