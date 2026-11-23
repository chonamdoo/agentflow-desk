package com.example.android

import android.widget.Button
import android.widget.TextView
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class MainActivityTest {
    @Test
    fun testButtonClickUpdatesText() {
        Robolectric.buildActivity(MainActivity::class.java).setup().use { controller ->
            val activity = controller.get()
            val button = activity.findViewById<Button>(R.id.click_button)
            val text = activity.findViewById<TextView>(R.id.counter_text)
            button.performClick()
            assertEquals("Count: 1", text.text.toString())
        }
    }
}
