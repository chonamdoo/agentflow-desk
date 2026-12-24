package com.agentflow.mobile

import com.agentflow.mobile.ui.UiFormat
import org.junit.Assert.assertEquals
import org.junit.Test

class UiFormatTest {
    @Test
    fun usdUsesGroupingAndTwoDecimals() {
        assertEquals("\$1,041.00", UiFormat.usd(1041.0))
    }
}
