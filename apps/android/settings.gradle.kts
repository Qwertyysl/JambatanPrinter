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
rootProject.name = "Jambatan"
include(":app")

// Only for the tests on an emulator.
if (providers.gradleProperty("tests").isPresent) {
    include(":printing")
    project(":printing").projectDir = file("../../tests/android/printing")
}
