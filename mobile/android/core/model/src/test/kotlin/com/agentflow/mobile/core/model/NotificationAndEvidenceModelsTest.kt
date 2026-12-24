package com.agentflow.mobile.core.model

import org.junit.Assert.assertEquals
import org.junit.Test

class NotificationAndEvidenceModelsTest {
    @Test
    fun pushBodyCarriesNoAmountsOrHashes() {
        assertEquals("Finance Recon: 결제 승인 필요", NotificationProjection.pushBody("Finance Recon", "결제"))
    }
}
