package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.FavoriteModel
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test

class FavoriteModelsTest {
    @Test
    fun togglingOneModelKeepsEverythingElseAnotherClientSaved() {
        val stored: List<JsonObject> = Json.parseToJsonElement(
            """[{"provider":"alpha","model":"a-1","effort":"high","accountId":"acc-1"},{"provider":"beta","model":"b-1"}]""",
        ).jsonArray.map { it.jsonObject }

        val added = favoriteModelsAfter(stored, FavoriteModel("beta", "b-2"), starred = true)
        assertEquals(stored, added.take(2))
        assertEquals(FavoriteModel("beta", "b-2"), favoriteModelOf(added.last()))
        assertEquals(added, favoriteModelsAfter(added, FavoriteModel("beta", "b-2"), starred = true))
        assertEquals(stored, favoriteModelsAfter(added, FavoriteModel("beta", "b-2"), starred = false))
    }
}
