plugins {
    id("com.android.application")
}

// SolidCraft's version, from the workspace Cargo.toml (package.sh passes it).
val launcherVersion: String = (findProperty("launcherVersion") as String?) ?: "0.0.0"
val buildNumber: Int = ((findProperty("buildNumber") as String?) ?: "0").toIntOrNull() ?: 0
val versionParts = launcherVersion.split("-")[0].split(".").map { it.toIntOrNull() ?: 0 } + listOf(0, 0, 0)

android {
    namespace = "io.tangencylabs.solidcraft"
    compileSdk = 35

    defaultConfig {
        applicationId = "io.tangencylabs.solidcraft"
        // Android 8: every Galaxy A and Tab still updated, the A54 (Android 13+) and the
        // Tab S9 FE (Android 13+) included.
        minSdk = 26
        // 34, not 35: from 35 on, Android 15+ draws the app under the status and navigation bars
        // (edge to edge), and the app's own top and bottom panels end up behind them.
        targetSdk = 34
        // Grows with every CI build, so a newer build installs over an older one.
        versionCode = versionParts[0] * 100_000_000 + versionParts[1] * 1_000_000 + versionParts[2] * 10_000 + buildNumber
        versionName = "$launcherVersion (build $buildNumber)"
        // The processors (ARM64 for both target devices, x86_64 for the emulator) are set by the
        // ABI splits below; AGP refuses ndk.abiFilters alongside them.
    }

    signingConfigs {
        // A release keystore when the repository has one (secrets ANDROID_KEYSTORE_*), else the
        // debug key, which every device installs from but no store accepts.
        create("release") {
            val store = System.getenv("ANDROID_KEYSTORE_FILE")
            if (store != null && file(store).exists()) {
                storeFile = file(store)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
            } else {
                initWith(getByName("debug"))
            }
        }
    }

    buildTypes {
        getByName("release") {
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("release")
        }
    }

    // One APK per processor, named as every Craft App release names its files
    // (`solidcraft-<version>-android-aarch64.apk`, see package.sh).
    splits {
        abi {
            isEnable = true
            reset()
            include((project.findProperty("abi") as String?) ?: "arm64-v8a")
            isUniversalApk = false
        }
    }

    packaging {
        jniLibs {
            // Extracted to disk as NativeActivity expects on every Android version it supports.
            useLegacyPackaging = true
            // Function names stay in the library, so a crash report names where it failed.
            keepDebugSymbols += "**/*.so"
        }
    }
}
