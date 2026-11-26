plugins {
    alias(libs.plugins.kotlin.jvm)
    alias(libs.plugins.kotlin.serialization)
}

kotlin {
    jvmToolchain(17)
}

dependencies {
    api(libs.kotlinx.collections.immutable)
    compileOnly(libs.androidx.compose.runtime.annotation)
    implementation(libs.kotlinx.serialization.json)
    testImplementation(libs.junit)
}
