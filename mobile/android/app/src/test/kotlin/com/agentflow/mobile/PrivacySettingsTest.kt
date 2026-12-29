package com.agentflow.mobile

import com.agentflow.mobile.ui.screens.AndroidPrivacyPermissionState
import com.agentflow.mobile.ui.screens.PrivacySettingsModel
import com.agentflow.mobile.ui.screens.SettingsPage
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PrivacySettingsTest {
    @Test
    fun permissionRowsSeparateUnverifiableHostPermissionsFromDeviceState() {
        val rows = PrivacySettingsModel.buildPermissionRows(
            notificationsGranted = true,
            microphoneGranted = false,
            cameraGranted = true,
            calendarGranted = false,
        )
        val byId = rows.associateBy { it.id }
        assertEquals(AndroidPrivacyPermissionState.GRANTED, byId["notifications"]?.state)
        assertEquals(true, byId["notifications"]?.canOpenAppSettings)
        assertEquals(AndroidPrivacyPermissionState.DENIED, byId["microphone"]?.state)
        assertEquals(AndroidPrivacyPermissionState.UNVERIFIABLE, byId["host_accessibility"]?.state)
        assertEquals(false, byId["host_accessibility"]?.canOpenAppSettings)
    }

    @Test
    fun redactedDiagnosticsPreviewMarksNoAutoSendAndNoTelemetry() {
        val rows = PrivacySettingsModel.buildPermissionRows(
            notificationsGranted = false,
            microphoneGranted = false,
            cameraGranted = false,
            calendarGranted = false,
        )
        val json = Json.parseToJsonElement(
            PrivacySettingsModel.buildRedactedDiagnosticsPreview(
                connected = true,
                scopeRawValue = "mobile:readonly",
                serverVersion = "0.7.14",
                rows = rows,
            ),
        ).jsonObject
        assertEquals("android", json["platform"]?.jsonPrimitive?.content)
        assertTrue(json["redacted"]?.jsonPrimitive?.boolean == true)
        assertFalse(json["autoSent"]?.jsonPrimitive?.boolean != false)
        assertEquals("not_collected", json["usageTelemetry"]?.jsonPrimitive?.content)
        val searchScope = json["searchScope"]!!.jsonObject
        assertFalse(searchScope["perDeviceIndexingToggleSupported"]?.jsonPrimitive?.boolean != false)
        assertEquals("mobile:readonly", searchScope["scope"]?.jsonPrimitive?.content)
        assertTrue(SettingsPage.PRIVACY.keywords.contains("개인정보"))
    }

    @Test
    fun refreshOnResumeTriggersWhenPermissionsOrPreviewIsOpen() {
        assertFalse(PrivacySettingsModel.shouldRefreshOnResume(permissionsExpanded = false, previewOpen = false))
        assertTrue(PrivacySettingsModel.shouldRefreshOnResume(permissionsExpanded = true, previewOpen = false))
        assertTrue(PrivacySettingsModel.shouldRefreshOnResume(permissionsExpanded = false, previewOpen = true))
        assertTrue(PrivacySettingsModel.shouldRefreshOnResume(permissionsExpanded = true, previewOpen = true))
    }
}
