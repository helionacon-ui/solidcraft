#!/usr/bin/env bash
# Builds SolidCraft for Android into dist/:
#   solidcraft-<version>-android-aarch64.apk   (Galaxy A54, Galaxy Tab S9 FE, other ARM64)
#   solidcraft-<version>-android-x86_64.apk    (the emulator)
#
# Needs: the Android SDK (ANDROID_HOME) with an NDK (ANDROID_NDK_HOME), Rust's
# aarch64-linux-android and x86_64-linux-android targets, cargo-ndk, Gradle 8.9+ and ImageMagick.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
here="$root/packaging/android"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)"
# The build's number (CI's run number), so each build updates the one before and Settings › Apps
# shows which build is installed.
build="${GITHUB_RUN_NUMBER:-0}"
dist="$root/dist"
profile="${PROFILE:-release}"

echo "SolidCraft $version for Android ($profile)"

# 1. The Rust library, for each processor, straight into the APK's jniLibs.
rm -rf "$here/app/src/main/jniLibs"
cargo_args=(--locked -p solidcraft-android --lib)
[[ "$profile" == "release" ]] && cargo_args+=(--release)
# One processor per run (ANDROID_ABI, arm64-v8a by default): SolidCraft's UI crate takes about an
# hour per processor on a CI runner, so the workflow builds each on its own runner.
abi_wanted="${ANDROID_ABI:-arm64-v8a}"
(cd "$root" && cargo ndk --platform 26 -t "$abi_wanted" -o "$here/app/src/main/jniLibs" build "${cargo_args[@]}")

# 2. SolidCraft's icon at every Android density.
for pair in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
    density="${pair%%:*}"; size="${pair##*:}"
    mkdir -p "$here/app/src/main/res/mipmap-$density"
    convert "$root/assets/branding/logo/solidcraft-mark-1024.png" -resize "${size}x${size}" "$here/app/src/main/res/mipmap-$density/ic_launcher.png"
done

# 3. Package and sign. Without a release keystore (ANDROID_KEYSTORE_FILE), every build is signed
# with the debug key kept beside this script (debug.keystore, the standard "android" passwords: a
# debug key, not a secret), so one build installs over another instead of needing an uninstall.
if [[ -z "${ANDROID_KEYSTORE_FILE:-}" ]]; then
    for home in "${ANDROID_USER_HOME:-$HOME/.config/.android}" "$HOME/.android"; do
        mkdir -p "$home"
        cp "$here/debug.keystore" "$home/debug.keystore"
    done
fi
gradle_task="assembleRelease"
[[ "$profile" != "release" ]] && gradle_task="assembleDebug"
# The download of Gradle's own plugins is retried: the repositories sometimes refuse a runner.
for attempt in 1 2 3; do
    if (cd "$here" && gradle --no-daemon -PlauncherVersion="$version" -PbuildNumber="$build" -Pabi="$abi_wanted" ":app:$gradle_task"); then break; fi
    [[ "$attempt" == 3 ]] && { echo "Gradle failed three times" >&2; exit 1; }
    echo "Gradle failed (attempt $attempt); trying again in a minute" >&2
    sleep 60
done

# 4. Named as SolidCraft's other release files.
mkdir -p "$dist"
kind="$([[ "$profile" == "release" ]] && echo release || echo debug)"
for pair in arm64-v8a:aarch64 x86_64:x86_64; do
    [[ "${pair%%:*}" == "$abi_wanted" ]] || continue
    abi="${pair%%:*}"; arch="${pair##*:}"
    apk="$(ls "$here/app/build/outputs/apk/$kind/"*"$abi"*.apk | head -1)"
    cp "$apk" "$dist/solidcraft-$version-android-$arch.apk"
done
(cd "$dist" && sha256sum solidcraft-*-android-*.apk | tee SHA256SUMS-android.txt)
