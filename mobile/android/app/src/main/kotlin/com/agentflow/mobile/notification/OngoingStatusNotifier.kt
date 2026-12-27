package com.agentflow.mobile.notification

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.agentflow.mobile.MainActivity
import com.agentflow.mobile.R
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardProjection
import com.agentflow.mobile.core.model.BoardProjection.OngoingCounts
import dagger.hilt.android.qualifiers.ApplicationContext
import javax.inject.Inject
import javax.inject.Singleton

@Singleton
class OngoingStatusNotifier @Inject constructor(
    @ApplicationContext private val context: Context,
) {
    private var appOnScreen = true

    @Synchronized
    fun onAppForegrounded() {
        appOnScreen = true
    }

    @Synchronized
    fun onAppBackgrounded() {
        appOnScreen = false
        clear()
    }

    @Synchronized
    fun update(cards: List<BoardCard>): Boolean {
        val counts = BoardProjection.ongoingCounts(cards)
        if (!appOnScreen || (counts.working == 0 && counts.needsYou == 0)) {
            clear()
            return false
        }
        return post(counts)
    }

    private fun post(counts: OngoingCounts): Boolean = context.postNotificationIfPermitted(NOTIFICATION_ID) {
        ensureChannel()
        val open = PendingIntentFactory.openApp(context)
        NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_agentflow)
            .setContentTitle(BoardProjection.ongoingText(counts.working, counts.needsYou))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .setContentIntent(open)
            .build()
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
                        lockscreenVisibility = NotificationCompat.VISIBILITY_PRIVATE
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
