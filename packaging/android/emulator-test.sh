#!/usr/bin/env bash
# Runs the Android build in an emulator and shows what happens: the app starts, its file picker
# is asked to open (the same call the app's Open makes), a file is chosen, and the log says
# whether the app could read it. Screenshots are printed as base64 PNGs between SHOT lines.
# usage: emulator-test.sh <apk> <application id> <log tag>
set -uo pipefail
apk="$1"; pkg="$2"; tag="$3"
activity="$pkg/com.craft.android.CraftActivity"

shot() {
    # A screenshot that fails (the app just closed) must not stop the test before its log.
    adb exec-out screencap -p > /tmp/shot.png || return 0
    convert /tmp/shot.png -resize "${SHOT_WIDTH:-400}x" -colors 64 /tmp/shot-small.png || return 0
    echo "SHOT-BEGIN $1"; base64 -w0 /tmp/shot-small.png; echo; echo "SHOT-END $1"
}
front() { adb shell dumpsys activity activities | grep -E "topResumedActivity|mResumedActivity|ResumedActivity" | head -3; }
nodes() { adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1; adb shell cat /sdcard/ui.xml | tr '>' '>\n' | grep -o 'text="[^"]\+"[^>]*bounds="[^"]*"' | sed -E 's/text="([^"]*)".*bounds="([^"]*)"/\2 \1/' | head -60; }
tap_text() {
    local bounds
    bounds="$(adb shell cat /sdcard/ui.xml | tr '>' '>\n' | grep "text=\"$1\"" | grep -o 'bounds="[^"]*"' | grep -v '\[0,0\]\[0,0\]' | tail -1 | grep -o '[0-9]\+' | tr '\n' ' ')"
    echo "tap $1 at $bounds"
    [[ -z "$bounds" ]] && { echo "no node with text $1"; return 1; }
    read -r x1 y1 x2 y2 <<< "$bounds"
    adb shell input tap $(( (x1 + x2) / 2 )) $(( (y1 + y2) / 2 ))
}

# Shared storage isn't writable for a while after the emulator boots: push until the file is there.
push_file() {
    for _ in $(seq 1 20); do
        adb push "$1" "/sdcard/Download/$(basename "$1")" >/dev/null 2>&1
        adb shell ls "/sdcard/Download/$(basename "$1")" >/dev/null 2>&1 && { echo "pushed $1"; return 0; }
        sleep 5
    done
    echo "could not push $1"; return 1
}
convert -size 320x240 gradient:blue-orange /tmp/prueba.jpg
push_file /tmp/prueba.jpg
# A small valid PDF: one page that says "Prueba".
python3 - <<'PY'
objs = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
        b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
        None, b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]
stream = b"BT /F1 36 Tf 60 90 Td (Prueba) Tj ET"
objs[3] = b"<</Length %d>>stream\n" % len(stream) + stream + b"\nendstream"
out = b"%PDF-1.4\n"; offsets = []
for n, body in enumerate(objs, 1):
    offsets.append(len(out)); out += b"%d 0 obj" % n + body + b"endobj\n"
xref = len(out)
out += b"xref\n0 %d\n" % (len(objs) + 1) + b"0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % o for o in offsets)
out += b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
open("/tmp/prueba.pdf", "wb").write(out)
PY
push_file /tmp/prueba.pdf
adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Download/prueba.jpg >/dev/null
adb shell am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file:///sdcard/Download/prueba.pdf >/dev/null

adb install -r "$apk"
adb logcat -c
# The emulator on a CI runner is slow: system apps that "aren't responding" are told to wait.
wait_dialogs() { for _ in 1 2 3; do adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1; tap_text "Wait" >/dev/null || break; sleep 2; done; }
sleep 20; wait_dialogs
echo "== start"; adb shell am start -n "$activity"; sleep 30; wait_dialogs; front; shot start
# A permission dialog in front? Allow it.
for _ in 1 2 3; do nodes | head -5; tap_text "Allow" || tap_text "Allow all" || break; sleep 3; done; wait_dialogs; shot after-permission

# UI_TAPS="x,y x,y …": taps in the app itself, a screenshot after each, to reach the picker the
# way a person does. When given, the app is not asked to open its picker by the test request.
# (packaging/android/emulator-taps.txt holds them for a run started by a push.)
[[ -z "${UI_TAPS:-}" && -f "$(dirname "$0")/emulator-taps.txt" ]] && UI_TAPS="$(cat "$(dirname "$0")/emulator-taps.txt")"
if [[ -n "${UI_TAPS:-}" ]]; then
    # Only the taps: the app's log streams into the job's log as it happens, so a crash that
    # takes the emulator down with it is still in the log.
    [[ -n "${ONLY_TAPS:-}" ]] && { adb logcat -c; adb logcat -v brief '*:W' 'SolidCraft:V' 'RustStdoutStderr:V' | sed 's/^/LIVE /' & }
    n=0
    for tap in $UI_TAPS; do
        n=$((n + 1))
        # "k:113+43" presses keys together (Ctrl+O); "x,y" taps.
        if [[ "$tap" == s:* ]]; then t="${tap#s:}"; adb shell input swipe "${t%,*}" "${t#*,}" "${t%,*}" "${t#*,}" 700   # a long press
        elif [[ "$tap" == k:* ]]; then adb shell input keycombination $(echo "${tap#k:}" | tr '+' ' '); else adb shell input tap "${tap%,*}" "${tap#*,}"; fi
        sleep 5; wait_dialogs || true; front || true; shot "tap-$n"
        if [[ -n "${ONLY_TAPS:-}" ]] && ! adb shell pidof "$pkg" >/dev/null; then echo "== the app closed after tap $n"; break; fi
    done
    if [[ -n "${ONLY_TAPS:-}" ]]; then
        # Only the taps: then how the app is (still running or not) and its log, crashes first.
        sleep 6; shot final
        adb shell pidof "$pkg" >/dev/null && echo "== the app is still running" || echo "== the app is NOT running"
        echo "== crash log"; adb logcat -d -b crash | tail -200 || true
        echo "== log"; adb logcat -d -v brief | grep -iE "$tag|solidcraft|AndroidRuntime|FATAL|DEBUG   |libc    |craft\.android|RustStdoutStderr|GPU" | tail -200
        exit 0
    fi
else
# PRE_TAPS="x,y x,y": taps that clear what is in front at first start (a notice, the tour), before the request.
n=0
for tap in ${PRE_TAPS:-}; do n=$((n + 1)); adb shell input swipe "${tap%,*}" "${tap#*,}" "${tap%,*}" "${tap#*,}" 150; sleep 4; shot "pre-$n"; done
echo "== ask the app to open its picker"
adb shell am start -n "$activity" --ez craft.test.pick true; sleep 3
adb shell input tap 3 3; sleep 8; wait_dialogs; front; shot picker
fi
nodes
# The picker lists files once Android has indexed them, which takes a while after the push:
# wait for the test file's row, then tap the middle of it.
in_picker() { front | grep -q documentsui; }
tap_row() {
    local line
    for _ in $(seq 1 6); do
        wait_dialogs
        line="$(nodes | grep " $1\$" | head -1)"
        if [[ -n "$line" ]]; then
            read -r x1 y1 x2 y2 <<< "$(echo "$line" | grep -o '[0-9]\+' | head -4 | tr '\n' ' ')"
            echo "row $1 at $x1,$y1 $x2,$y2"
            adb shell input tap $(( (x1 + x2) / 2 )) $(( (y1 + y2) / 2 ))
            return 0
        fi
        sleep 4
    done
    return 1
}
echo "== choose ${TEST_FILE:=prueba.pdf}"
if ! tap_row "$TEST_FILE"; then
    adb shell input tap 73 192; sleep 3; wait_dialogs      # the picker's drawer
    # Recent and Downloads list what Android has indexed, which may be nothing yet: the device's
    # own root lists the folders as they are.
    adb shell input tap 441 856; sleep 5; shot device      # the device, under Downloads in the drawer
    tap_row "Download"; sleep 4; shot download-folder
    tap_row "$TEST_FILE" || nodes | head -20
fi
sleep 14; wait_dialogs; front; shot after-pick
sleep 20; wait_dialogs; shot later
# POST_TAPS: taps after the pick (the app's own confirmation), a screenshot after each.
n=0
for tap in ${POST_TAPS:-}; do n=$((n + 1)); adb shell input swipe "${tap%,*}" "${tap#*,}" "${tap%,*}" "${tap#*,}" 150; sleep 12; shot "post-$n"; done

echo "== log"
adb logcat -d -v brief | grep -E "$tag|TEST|AndroidRuntime|FATAL|DEBUG   |libc    |craft\.android|RustStdoutStderr" | tail -150
