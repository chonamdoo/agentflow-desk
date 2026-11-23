package com.example.android

import android.app.Activity
import android.os.Bundle
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView

class MainActivity : Activity() {
    private var counter = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val button = Button(this).apply {
            id = R.id.click_button
            text = "Click Me"
        }
        val text = TextView(this).apply {
            id = R.id.counter_text
            this.text = "Count: 0"
        }
        button.setOnClickListener {
            counter = calculateCount(counter, 1)
            text.text = "Count: $counter"
        }
        val content = LinearLayout(this)
        content.orientation = LinearLayout.VERTICAL
        content.addView(button)
        content.addView(text)
        setContentView(content)
    }
}
