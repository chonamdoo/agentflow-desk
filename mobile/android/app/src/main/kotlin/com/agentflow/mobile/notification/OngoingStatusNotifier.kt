package com.agentflow.mobile.notification

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.R
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BoardCard
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

/** Persistent notification: `AgentFlow · 3개 실행 중 · 사람 승인 2`. Counts come from the latest snapshot only. */
@Singleton
class OngoingStatusNotifier @Inject constructor(
    @ApplicationContext private val context: Context,
) {
    fun canPost(): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    fun update(cards: List<BoardCard>) {
        val counts = BoardProjection.ongoingCounts(cards)
        if (!canPost()) return
        ensureChannel()
        val open = PendingIntentFactory.openApp(context)
        val notification = NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_agentflow)
            .setContentTitle(BoardProjection.ongoingText(counts.working, counts.needsYou))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setContentIntent(open)
            .build()
        NotificationManagerCompat.from(context).notify(NOTIFICATION_ID, notification)
    }

    fun clear() {
        NotificationManagerCompat.from(context).cancel(NOTIFICATION_ID)
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            val manager = context.getSystemService(NotificationManager::class.java)
            if (manager.getNotificationChannel(CHANNEL_ID) == null) {
                manager.createNotificationChannel(
                    NotificationChannel(CHANNEL_ID, "고정 알림", NotificationManager.IMPORTANCE_LOW).apply {
                        description = "실행 중인 작업과 사람 승인 대기 수를 보여 줍니다."
                        setShowBadge(false)
                    },
                )
            }
        }
    }

    private object PendingIntentFactory {
        fun openApp(context: Context) = android.app.PendingIntent.getActivity(
            context,
            0,
            Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            android.app.PendingIntent.FLAG_IMMUTABLE or android.app.PendingIntent.FLAG_UPDATE_CURRENT,
        )
    }

    private companion object {
        const val CHANNEL_ID = "agentflow_status"
        const val NOTIFICATION_ID = 1001
    }
}
