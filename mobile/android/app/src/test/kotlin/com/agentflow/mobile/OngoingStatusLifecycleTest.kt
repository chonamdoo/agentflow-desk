package com.agentflow.mobile

import android.Manifest
import android.app.NotificationManager
import android.content.Context
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.notification.OngoingStatusNotifier
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class OngoingStatusLifecycleTest {

    private val app = RuntimeEnvironment.getApplication()
    private val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

    private fun posted(): Int = Shadows.shadowOf(manager).allNotifications.size

    private fun working() = listOf(
        BoardCard(id = "c1", title = "작업", meta = "", cardState = CardState.WORKING, waitingKind = WaitingKind.CONTROLLER),
    )

    @Test
    fun backgroundRemovesTheCountAndKeepsLateSnapshotsOut() {
        Shadows.shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val notifier = OngoingStatusNotifier(app)

        notifier.update(working())
        assertEquals(1, posted())

        notifier.onAppBackgrounded()
        assertEquals(0, posted())

        notifier.update(working())
        assertEquals(0, posted())

        notifier.onAppForegrounded()
        notifier.update(working())
        assertEquals(1, posted())

        notifier.update(emptyList())
        assertEquals(0, posted())
    }

    @Test
    fun theActivityStopAndStartDriveTheNotifier() {
        Shadows.shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val controller = Robolectric.buildActivity(MainActivity::class.java)
        controller.create().start()
        val activity = controller.get()
        val notifier = activity.ongoingStatusNotifier

        notifier.update(working())
        assertEquals(1, posted())

        controller.stop()
        assertEquals(0, posted())
        notifier.update(working())
        assertEquals(0, posted())

        controller.restart().start()
        notifier.update(working())
        assertEquals(1, posted())
    }
}
