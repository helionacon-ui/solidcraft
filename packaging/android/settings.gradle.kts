// SolidCraft for Android: a NativeActivity APK around the Rust app
// (apps/solidcraft-android). `package.sh` builds the Rust library with cargo-ndk into
// app/src/main/jniLibs first; Gradle only packages and signs.
pluginManagement {
    repositories {
        google()
        // Google's mirror of Maven Central first: Maven Central itself answers CI runners with
        // "429 Too Many Requests" at busy hours.
        maven { url = uri("https://maven-central.storage-download.googleapis.com/maven2/") }
        mavenCentral()
        gradlePluginPortal()
    }
}
dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        // Google's mirror of Maven Central first: Maven Central itself answers CI runners with
        // "429 Too Many Requests" at busy hours.
        maven { url = uri("https://maven-central.storage-download.googleapis.com/maven2/") }
        mavenCentral()
    }
}
rootProject.name = "solidcraft-android"
include(":app")
