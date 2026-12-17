package com.agentflow.mobile

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.view.ContextThemeWrapper
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [26, 27, 28, 29, 34, 35])
class ActivitySystemBarsTest {
    @Test
    fun startupBarsAreTransparentAndUseThemeIconsBeforeComposition() {
        val application = ApplicationProvider.getApplicationContext<Context>()
        for (dark in listOf(true, false)) {
            val mode = Configuration(application.resources.configuration).apply {
                uiMode = (uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or
                    if (dark) Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
            }
            val theme = ContextThemeWrapper(application.createConfigurationContext(mode), R.style.Theme_AgentFlow)
            val attrs = theme.obtainStyledAttributes(
                intArrayOf(
                    android.R.attr.statusBarColor,
                    android.R.attr.navigationBarColor,
                    android.R.attr.windowLightStatusBar,
                    android.R.attr.windowLightNavigationBar,
                    android.R.attr.enforceNavigationBarContrast,
                    android.R.attr.enforceStatusBarContrast,
                    android.R.attr.navigationBarDividerColor,
                ),
            )
            try {
                assertEquals(Color.TRANSPARENT, attrs.getColor(0, Color.RED))
                assertEquals(Color.TRANSPARENT, attrs.getColor(1, Color.RED))
                assertEquals(!dark, attrs.getBoolean(2, dark))
                if (Build.VERSION.SDK_INT >= 27) assertEquals(!dark, attrs.getBoolean(3, dark))
                if (Build.VERSION.SDK_INT >= 28) assertEquals(Color.TRANSPARENT, attrs.getColor(6, Color.RED))
                if (Build.VERSION.SDK_INT >= 29) {
                    assertFalse(attrs.getBoolean(4, true))
                    assertFalse(attrs.getBoolean(5, true))
                }
            } finally {
                attrs.recycle()
            }
        }
    }
}
