// SolidCraft for Android: a NativeActivity APK around the Rust app
// (apps/solidcraft-android). `package.sh` builds the Rust library with cargo-ndk into
// app/src/main/jniLibs first; Gradle only packages and signs.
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
rootProject.name = "solidcraft-android"
include(":app")
