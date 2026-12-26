package com.agentflow.mobile.core.network.dto

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonTransformingSerializer

internal const val OUTBOUND_SEND_PREVIEW_WIRE_KEY = "#wire"

object OutboundSendPreviewWireSerializer :
    JsonTransformingSerializer<OutboundSendPreviewDto>(OutboundSendPreviewDto.serializer()) {
    override fun transformDeserialize(element: JsonElement): JsonElement =
        if (element is JsonObject) JsonObject(element + (OUTBOUND_SEND_PREVIEW_WIRE_KEY to element)) else element
}
