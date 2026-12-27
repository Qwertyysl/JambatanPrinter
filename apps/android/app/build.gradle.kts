plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

val root = rootDir.resolve("../..").canonicalFile
// `-Pabi=x86_64` builds for one kind of processor only.
val abis = (findProperty("abi") as String? ?: "arm64-v8a,armeabi-v7a,x86_64").split(",")
val appVersion = Regex("""\[workspace\.package][^\[]*?\nversion = "([^"]+)"""").find(root.resolve("Cargo.toml").readText())!!.groupValues[1]

android {
    namespace = "app.jambatan"
    compileSdk = 36
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "app.jambatan"
        minSdk = 26
        targetSdk = 36
        versionName = appVersion
        versionCode = appVersion.split(".").fold(0) { n, part -> n * 1000 + part.toInt() }
        ndk.abiFilters += abis
    }
    // Updates install only over an app signed with the same key, so releases
    // need a key that is kept somewhere safe, outside this repository.
    val keystore = System.getenv("JAMBATAN_KEYSTORE")
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("JAMBATAN_KEYSTORE_PASSWORD")
                keyAlias = "jambatan"
                keyPassword = System.getenv("JAMBATAN_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            if (keystore == null) versionNameSuffix = "-test"
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
        }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    androidResources {
        generateLocaleConfig = true
        localeFilters += listOf("en", "ms")
    }
    packaging.jniLibs {
        // Smaller to download; Android unpacks it once.
        useLegacyPackaging = true
        // Built along the way, but already inside libjambatan.so.
        excludes += "**/libiroh*.so"
    }
    lint {
        abortOnError = true
        disable += setOf("GradleDependency", "AndroidGradlePluginVersion", "NewerVersionAvailable")
    }
}

kotlin {
    jvmToolchain(21)
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
        allWarningsAsErrors.set(true)
    }
}

// The Rust part.
val libs = layout.buildDirectory.dir("rust")
val rust = tasks.register<Exec>("rust") {
    workingDir = root
    environment("ANDROID_NDK_HOME", android.ndkDirectory.path)
    commandLine(listOf("cargo", "ndk", "-P", "26", "-o", libs.get().asFile.path) + abis.flatMap { listOf("-t", it) } + listOf("build", "--release", "-p", "jambatan-android"))
}
android.sourceSets["main"].jniLibs.srcDir(libs)
tasks.named("preBuild") { dependsOn(rust) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.12.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.12.2")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
}
