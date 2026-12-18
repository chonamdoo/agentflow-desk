package com.agentflow.mobile.core.network.di

import com.agentflow.mobile.core.model.A2UiRawJson
import com.agentflow.mobile.core.network.dto.BotGenUiBlocksResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import java.lang.reflect.Type
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import okhttp3.ResponseBody
import retrofit2.Converter
import retrofit2.Retrofit

internal class A2UiBlockConverterFactory(private val json: Json) : Converter.Factory() {
    override fun responseBodyConverter(
        type: Type,
        annotations: Array<out Annotation>,
        retrofit: Retrofit,
    ): Converter<ResponseBody, *>? = when (type) {
        BotGenUiBlocksResponseDto::class.java -> guarded(BotGenUiBlocksResponseDto.serializer(), A2UiRawJson::guardStoredBlocks)
        SessionDetailResponseDto::class.java -> guarded(SessionDetailResponseDto.serializer(), A2UiRawJson::guardSessionBlocks)
        else -> null
    }

    private fun <T : Any> guarded(serializer: KSerializer<T>, guard: (String) -> String): Converter<ResponseBody, T> =
        Converter { body -> json.decodeFromString(serializer, guard(body.string())) }
}
