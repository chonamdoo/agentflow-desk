// C-skill environment (user-approved 2026-10-29): Maven Central rate-limits
// the shared egress (429), so its artifacts resolve through Google's public
// Maven Central mirror. Project files are untouched.
val mirror = "https://maven-central.storage-download.googleapis.com/maven2/"

fun RepositoryHandler.mirrorCentral() {
    all {
        if (this is MavenArtifactRepository && url.toString().startsWith("https://repo.maven.apache.org")) {
            setUrl(mirror)
        }
    }
}

beforeSettings {
    pluginManagement.repositories.mirrorCentral()
    dependencyResolutionManagement.repositories.mirrorCentral()
}

allprojects {
    buildscript.repositories.mirrorCentral()
    repositories.mirrorCentral()
    // Robolectric fetches its android-all jars itself at test time, outside
    // Gradle's repositories: point it at the same mirror.
    tasks.withType<Test>().configureEach {
        systemProperty("robolectric.dependency.repo.url", mirror)
    }
}
