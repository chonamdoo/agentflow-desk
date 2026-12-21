package com.agentflow.mobile.ui.screens

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver

internal enum class PairingCameraAccess {
    FIRST_REQUEST, RETRY, SETTINGS, SCAN,
}

internal fun pairingCameraAccess(
    granted: Boolean,
    denied: Boolean,
    showRationale: Boolean,
): PairingCameraAccess = when {
    granted -> PairingCameraAccess.SCAN
    showRationale -> PairingCameraAccess.RETRY
    denied -> PairingCameraAccess.SETTINGS
    else -> PairingCameraAccess.FIRST_REQUEST
}

internal fun Context.canScanPairingQr(): Boolean =
    ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

internal class PairingCameraHistory(context: Context) {
    private val preferences = context.getSharedPreferences("pairing_camera", Context.MODE_PRIVATE)

    val denied: Boolean
        get() = preferences.getBoolean("not_granted", false)

    fun observe(granted: Boolean, result: Boolean? = null) {
        when {
            granted || result == true -> if (denied) preferences.edit().remove("not_granted").apply()
            result == false && !denied -> preferences.edit().putBoolean("not_granted", true).apply()
        }
    }
}

internal class PairingCamera(
    val access: PairingCameraAccess,
    val settingsUnavailable: Boolean,
    val openSettings: () -> Unit,
    val check: () -> Unit,
)

@Composable
internal fun rememberPairingCamera(): PairingCamera {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val history = remember(context) { PairingCameraHistory(context.applicationContext) }
    var settingsUnavailable by remember { mutableStateOf(false) }
    fun access(granted: Boolean) = pairingCameraAccess(
        granted,
        history.denied,
        activity?.shouldShowRequestPermissionRationale(Manifest.permission.CAMERA) == true,
    )
    var current by remember(context) { mutableStateOf(access(context.canScanPairingQr())) }
    fun refresh(result: Boolean? = null) {
        val granted = context.canScanPairingQr()
        history.observe(granted, result)
        current = access(granted)
        if (current != PairingCameraAccess.SETTINGS) settingsUnavailable = false
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
        refresh(result[Manifest.permission.CAMERA])
    }
    DisposableEffect(lifecycle, context) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) refresh()
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    fun openSettings() {
        refresh()
        if (current != PairingCameraAccess.SETTINGS) return
        val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))
        settingsUnavailable = try {
            context.startActivity(details)
            false
        } catch (_: ActivityNotFoundException) {
            true
        } catch (_: SecurityException) {
            true
        }
    }
    return PairingCamera(current, settingsUnavailable, ::openSettings) {
        refresh()
        if (current != PairingCameraAccess.SCAN) permission.launch(arrayOf(Manifest.permission.CAMERA))
    }
}
