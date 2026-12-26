package com.agentflow.mobile.notification

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.R
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.isStoppedRunWithoutRecord
import com.agentflow.mobile.core.model.NotificationDeepLinkParser
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.push.approvalAlertWording
import dagger.hilt.android.qualifiers.ApplicationContext
import java.util.Collections
import javax.inject.Inject
import javax.inject.Singleton

@Singleton
class ApprovalNotifier @Inject constructor(
    @ApplicationContext private val context: Context,
) {
    private val deferredApprovalIds = Collections.synchronizedSet(LinkedHashSet<String>())

    fun deferredIds(): Set<String> = synchronized(deferredApprovalIds) { deferredApprovalIds.toSet() }

    fun post(
        item: BotApprovalItem,
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
    ): Boolean {
        if (item.isStoppedRunWithoutRecord) return false
        val posted = context.postNotificationIfPermitted(item.approvalId.hashCode()) {
            ensureChannel()
            val intent = buildApprovalIntent(
                context = context,
                item = item,
                hostId = hostId,
                environmentId = environmentId,
                deviceId = deviceId,
            )
            val open = PendingIntent.getActivity(
                context,
                item.approvalId.hashCode(),
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val publicVersion = NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_agentflow)
                .setContentTitle("Nara · 확인 필요")
                .setCategory(NotificationCompat.CATEGORY_MESSAGE)
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .build()
            NotificationCompat.Builder(context, CHANNEL_ID)
                .setSmallIcon(R.drawable.ic_stat_agentflow)
                .setContentTitle(NotificationProjection.pushBody(item.botDisplayName, item.descriptor.actionClass.kindLabelKo))
                .setCategory(NotificationCompat.CATEGORY_MESSAGE)
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
                .setPublicVersion(publicVersion)
                .setAutoCancel(true)
                .setContentIntent(open)
                .build()
        }
        if (posted) {
            deferredApprovalIds.remove(item.approvalId)
        } else {
            deferredApprovalIds.add(item.approvalId)
        }
        return posted
    }

    fun reconcileAfterPermissionGrant(
        pendingApprovals: List<BotApprovalItem>,
        hostId: String? = null,
        environmentId: String? = null,
        deviceId: String? = null,
    ): List<String> {
        if (!context.hasNotificationPermission()) return emptyList()
        val deferred = deferredIds()
        if (deferred.isEmpty()) return emptyList()
        val pendingById = pendingApprovals.associateBy { it.approvalId }
        val stale = deferred - pendingById.keys
        stale.forEach { deferredApprovalIds.remove(it) }
        val delivered = mutableListOf<String>()
        deferred.forEach { approvalId ->
            val item = pendingById[approvalId] ?: return@forEach
            if (post(item = item, hostId = hostId, environmentId = environmentId, deviceId = deviceId)) {
                delivered += approvalId
            }
        }
        return delivered
    }

    fun cancel(approvalId: String) {
        deferredApprovalIds.remove(approvalId)
        NotificationManagerCompat.from(context).cancel(approvalId.hashCode())
    }

    fun clearDeferred() {
        deferredApprovalIds.clear()
    }

    fun clearAll(knownApprovalIds: Set<String> = emptySet()) {
        val managerCompat = NotificationManagerCompat.from(context)
        val idsToCancel = synchronized(deferredApprovalIds) {
            (deferredApprovalIds + knownApprovalIds).toSet().also { deferredApprovalIds.clear() }
        }
        idsToCancel.forEach { approvalId -> managerCompat.cancel(approvalId.hashCode()) }
        if (Build.VERSION.SDK_INT >= 26) {
            runCatching {
                val manager = context.getSystemService(NotificationManager::class.java)
                manager.activeNotifications
                    .filter {
                        it.notification.channelId == CHANNEL_ID ||
                            it.notification.channelId == SILENT_CHANNEL_ID
                    }
                    .forEach { managerCompat.cancel(it.tag, it.id) }
            }
        }
    }

    fun refreshChannelWording() {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(CHANNEL_ID) != null) ensureChannel()
    }

    fun ensureChannels() {
        ensureChannel()
        ensureSilentChannel()
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "승인 알림", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "${approvalAlertWording()}."
                    lockscreenVisibility = NotificationCompat.VISIBILITY_PRIVATE
                },
            )
        }
    }

    private fun ensureSilentChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(
                NotificationChannel(
                    SILENT_CHANNEL_ID,
                    "승인 알림 (무음)",
                    NotificationManager.IMPORTANCE_DEFAULT,
                ).apply {
                    description = "조용한 시간에 소리나 진동 없이 승인 알림을 보여 줘요."
                    setSound(null, null)
                    enableVibration(false)
                    lockscreenVisibility = NotificationCompat.VISIBILITY_PRIVATE
                },
            )
        }
    }

    companion object {
        const val CHANNEL_ID = "agentflow_approvals"
        const val SILENT_CHANNEL_ID = "agentflow_approvals_silent"

        fun buildApprovalIntent(
            context: Context,
            item: BotApprovalItem,
            hostId: String? = null,
            environmentId: String? = null,
            deviceId: String? = null,
        ): Intent {
            val cardId = item.cardId.ifBlank { "apr:${item.approvalId}" }
            val deliveryId = "apr:${item.approvalId}:${item.descriptor.policyEpoch}"
            val deepLinkUri = NotificationDeepLinkParser.toApprovalUri(
                approvalId = item.approvalId,
                cardId = cardId,
                botId = item.botId.takeIf { it.isNotBlank() },
                sessionId = item.runId.takeIf { it.isNotBlank() },
                hostId = hostId,
                environmentId = environmentId,
                deviceId = deviceId,
                deliveryId = deliveryId,
                requiresBiometric = true,
                fromLockScreen = true,
            )
            return Intent(Intent.ACTION_VIEW, Uri.parse(deepLinkUri), context, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                .putExtra(NotificationDeepLinkParser.EXTRA_APPROVAL_ID, item.approvalId)
                .putExtra(NotificationDeepLinkParser.EXTRA_CARD_ID, cardId)
                .putExtra(NotificationDeepLinkParser.EXTRA_DELIVERY_ID, deliveryId)
                .putExtra(NotificationDeepLinkParser.EXTRA_REQUIRES_BIOMETRIC, "true")
                .putExtra(NotificationDeepLinkParser.EXTRA_FROM_LOCK_SCREEN, "true")
                .apply {
                    item.botId.takeIf { it.isNotBlank() }?.let { putExtra(NotificationDeepLinkParser.EXTRA_BOT_ID, it) }
                    item.runId.takeIf { it.isNotBlank() }?.let { putExtra(NotificationDeepLinkParser.EXTRA_SESSION_ID, it) }
                    hostId?.takeIf { it.isNotBlank() }?.let { putExtra(NotificationDeepLinkParser.EXTRA_HOST_ID, it) }
                    environmentId?.takeIf { it.isNotBlank() }?.let { putExtra(NotificationDeepLinkParser.EXTRA_ENVIRONMENT_ID, it) }
                    deviceId?.takeIf { it.isNotBlank() }?.let { putExtra(NotificationDeepLinkParser.EXTRA_DEVICE_ID, it) }
                }
        }
    }
}
