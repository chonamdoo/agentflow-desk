package com.agentflow.mobile.push

import com.agentflow.mobile.BuildConfig

fun approvalAlertWording(pushEnabled: Boolean = BuildConfig.FCM_ENABLED): String =
    if (pushEnabled) "승인이 필요할 때만 보냅니다" else "승인이 필요할 때만 알립니다. 앱이 화면에 떠 있지 않으면 알림이 오지 않습니다"
