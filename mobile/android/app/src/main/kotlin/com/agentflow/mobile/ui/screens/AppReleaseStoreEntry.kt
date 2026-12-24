package com.agentflow.mobile.ui.screens

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.BuildConfig
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.update.AppReleaseChannel
import com.agentflow.mobile.update.GooglePlayAppReleaseUpdateSource

internal fun appStoreIntents(packageName: String): List<Intent> = listOf(
    Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=$packageName"))
        .setPackage(GooglePlayAppReleaseUpdateSource.GOOGLE_PLAY_PACKAGE),
    Intent(Intent.ACTION_VIEW, Uri.parse("https://play.google.com/store/apps/details?id=$packageName")),
).map { it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) }

private fun openAppStorePage(context: Context, packageName: String): Boolean =
    appStoreIntents(packageName).any { intent ->
        try {
            context.startActivity(intent)
            true
        } catch (_: ActivityNotFoundException) {
            false
        } catch (_: SecurityException) {
            false
        }
    }

@Composable
internal fun AppReleaseStoreEntry(
    channel: AppReleaseChannel,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    var failed by remember { mutableStateOf(false) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        ReleaseActionButton(
            label = "${channel.labelKo} 열기",
            isPrimary = false,
            onClick = { failed = !openAppStorePage(context, BuildConfig.APPLICATION_ID) },
            modifier = Modifier.testTag("app-update-open-store"),
        )
        if (failed) {
            Text(
                text = "스토어를 열지 못했어요. 기기에서 ${channel.labelKo}를 직접 열어 주세요.",
                style = MaterialTheme.typography.bodyMedium,
                color = AgentFlowTokens.colors.fg,
                modifier = Modifier
                    .testTag("app-update-open-store-failed")
                    .semantics { liveRegion = LiveRegionMode.Polite },
            )
        }
    }
}
