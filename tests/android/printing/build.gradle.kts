// A program that prints, for tests/android/run.py. Not part of Jambatan.
plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "test.printing"
    compileSdk = 36
    defaultConfig {
        applicationId = "test.printing"
        minSdk = 26
        targetSdk = 36
    }
}

kotlin.jvmToolchain(21)
