package com.example.android

import org.junit.Assert.assertEquals
import org.junit.Test

class ItemUnitTest {
    @Test
    fun testCalculateCount() {
        val activity = MainActivity()
        val result = activity.calculateCount(5)
        assertEquals(5, result)
    }
}
