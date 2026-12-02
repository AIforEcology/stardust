// Stargrain for Android (native-clients.md §6, Phase 3). Store build: share target, Quick
// Settings tile and main screen; the accessibility-capture "full" build comes later.
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "stargrain-android"
include(":app")
