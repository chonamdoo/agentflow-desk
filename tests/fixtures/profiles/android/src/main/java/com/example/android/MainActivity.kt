package com.example.android

import android.app.Activity
import android.os.Bundle
import android.widget.Button
import android.widget.TextView

class MainActivity : Activity() {
    private var counter = 0

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val button = Button(this).apply {
            id = 1001
            text = "Click Me"
        }
        val text = TextView(this).apply {
            id = 1002
            this.text = "Count: 0"
        }
        button.setOnClickListener {
            counter += 1
            text.text = "Count: $counter"
        }
    }

    fun calculateCount(delta: Int): Int {
        return counter + delta
    }
}
