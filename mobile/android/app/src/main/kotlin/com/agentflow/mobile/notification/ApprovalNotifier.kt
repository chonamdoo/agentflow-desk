package com.agentflow.mobile.notification

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.R
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.NotificationProjection
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

/**
 * One alert per approval that starts waiting for a person. The body is fixed ("봇 이름: 종류 승인 필요"):
 * no amounts, recipients or hashes. Separate from the ongoing status notification.
 */
@Singleton
class ApprovalNotifier @Inject constructor(
    @ApplicationContext private val context: Context,
    private val status: OngoingStatusNotifier,
) {
    fun post(item: BotApprovalItem) {
        if (!status.canPost()) return
        ensureChannel()
        val open = PendingIntent.getActivity(
            context,
            item.approvalId.hashCode(),
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val notification = NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_agentflow)
            .setContentTitle(NotificationProjection.pushBody(item.botDisplayName, item.descriptor.actionClass.kindLabelKo))
            .setCategory(NotificationCompat.CATEGORY_MESSAGE)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setContentIntent(open)
            .build()
        NotificationManagerCompat.from(context).notify(item.approvalId.hashCode(), notification)
    }

    fun cancel(approvalId: String) {
        NotificationManagerCompat.from(context).cancel(approvalId.hashCode())
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val manager = context.getSystemService(NotificationManager::class.java)
            if (manager.getNotificationChannel(CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(CHANNEL_ID, "승인 알림", NotificationManager.IMPORTANCE_HIGH).apply {
                        description = "승인이 필요할 때만 보냅니다."
                    },
                )
            }
        }
    }

    private companion object {
        const val CHANNEL_ID = "agentflow_approvals"
    }
}
