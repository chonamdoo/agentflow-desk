package com.example.android

import org.junit.Assert.assertEquals
import org.junit.Test

class ItemUnitTest {
    @Test
    fun testCalculateCount() {
        assertEquals(5, calculateCount(2, 3))
    }
}
