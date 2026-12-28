import groovy.json.JsonSlurper

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

fun shellTokens(name: String): Map<*, *> {
    val file = rootProject.layout.projectDirectory.file("../../design/tokens/$name.json")
    return JsonSlurper().parseText(providers.fileContents(file).asText.get()) as Map<*, *>
}

val shell = shellTokens("web-shell")
val drawer = shell["mobileDrawer"] as Map<*, *>
val dimensions = shellTokens("mobile-shell")
val palette = shellTokens("preview")
val shellColors = (shellTokens("colors")["tokens"] as List<*>).filterIsInstance<Map<*, *>>().associateBy { it["id"] }
val drawerWidth = drawer["maxWidth"] as Int
val drawerBackdrop = drawer["backdropWidth"] as Int
require(drawerWidth > 0 && drawerBackdrop in 1 until drawerWidth)

android {
    namespace = "com.agentflow.mobile.core.designsystem"
    compileSdk = 36

    defaultConfig {
        minSdk = 26
        buildConfigField("int", "START_LOGO", (shell["compactHomeLogo"] as Int).toString())
        for ((key, value) in dimensions) {
            require(key is String && key.matches(Regex("[a-z][A-Za-z]+")) && value is Int)
            when (key) {
                "drawerShadowRed", "drawerShadowGreen", "drawerShadowBlue", "drawerShadowAlphaByte" -> require(value in 0..255)
                "drawerShadowOffsetX" -> Unit
                else -> require(value > 0)
            }
            val field = key.replace(Regex("[A-Z]")) { "_" + it.value }.uppercase()
            buildConfigField("int", "MOBILE_$field", value.toString())
        }
        buildConfigField("int", "DRAWER_MAX_WIDTH", drawerWidth.toString())
        buildConfigField("int", "DRAWER_BACKDROP_WIDTH", drawerBackdrop.toString())
        for (theme in listOf("light", "dark")) {
            for (name in listOf("s1", "s2", "merged", "fg", "fg2", "fg3", "fg4", "line", "line2", "action", "tile_bg", "tile_fg", "done")) {
                val color = (shellColors.getValue(name)[theme] as Map<*, *>)["web"] as String
                require(color.matches(Regex("#[0-9a-fA-F]{6}")))
                buildConfigField("int", "SHELL_${name.uppercase()}_${theme.uppercase()}", "0xff${color.drop(1)}")
            }
            val canvas = (palette[theme] as Map<*, *>)["canvas"] as String
            require(canvas.matches(Regex("#[0-9a-fA-F]{6}")))
            buildConfigField("int", "SHELL_CANVAS_${theme.uppercase()}", "0xff${canvas.drop(1)}")
            val mint = (palette[theme] as Map<*, *>)["mint"] as String
            require(mint.matches(Regex("#[0-9a-fA-F]{6}")))
            buildConfigField("int", "SHELL_MINT_${theme.uppercase()}", "0xff${mint.drop(1)}")
            val mintSoft = (palette[theme] as Map<*, *>)["mintSoft"] as String
            require(mintSoft.matches(Regex("#[0-9a-fA-F]{6}")))
            buildConfigField("int", "SHELL_MINT_SOFT_${theme.uppercase()}", "0xff${mintSoft.drop(1)}")
            val sidebar = (palette[theme] as Map<*, *>)["sidebar"] as String
            require(sidebar.matches(Regex("#[0-9a-fA-F]{6}")))
            buildConfigField("int", "DRAWER_${theme.uppercase()}", "0xff${sidebar.drop(1)}")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
}

if (providers.gradleProperty("composeReports").orNull == "true") {
    composeCompiler {
        reportsDestination = layout.buildDirectory.dir("compose_compiler")
        metricsDestination = layout.buildDirectory.dir("compose_compiler")
    }
}

dependencies {
    implementation(project(":core:model"))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.foundation)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)
    implementation(libs.coil.svg)

    debugImplementation(libs.androidx.compose.ui.tooling)
    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.serialization.json)
}
