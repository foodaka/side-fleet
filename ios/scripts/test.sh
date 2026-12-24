#!/bin/sh
# Builds the app, runs its UI tests in demo mode on a simulator, and saves a picture of each stop in light
# and dark. On a Mac with Xcode 26 or newer.
#   scripts/test.sh [folder for the pictures]
#   DEVICE="iPhone 17e" LOOKS=light scripts/test.sh
#   DEVICE="iPhone 16" RUNTIME="iOS 18" ONLY=FlowTests scripts/test.sh
set -eu
cd "$(dirname "$0")/.."
out="${1:-build/screenshots}"
device="${DEVICE:-iPhone 17 Pro}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
derived="$PWD/build/derived"

# The newest simulator of that name, or the newest on RUNTIME.
udid="$(xcrun simctl list devices available | awk -v rt="-- ${RUNTIME:-iOS}" '/^--/ { on = index($0, rt) == 1 } on' | grep -F "    $device (" | tail -1 | sed -E 's/.*\(([0-9A-F-]{36})\).*/\1/')"
[ -n "$udid" ] || { echo "error: no $device simulator on ${RUNTIME:-iOS}" >&2; xcrun simctl list devices available >&2; exit 1; }

xcodebuild build-for-testing -project Sidefleet.xcodeproj -scheme SidefleetMobile -destination "id=$udid" -derivedDataPath "$derived"

xcrun simctl boot "$udid" 2>/dev/null || true
xcrun simctl bootstatus "$udid" -b >/dev/null
xcrun simctl status_bar "$udid" override --time "9:41" --batteryState charged --batteryLevel 100 --cellularBars 4 --wifiBars 3
# The first keyboard of a new simulator offers a tour, over the screen being tested.
xcrun simctl spawn "$udid" defaults write com.apple.keyboard.preferences DidShowContinuousPathIntroduction -bool true || true

failed=0
for look in ${LOOKS:-light dark}; do
  xcrun simctl ui "$udid" appearance "$look"
  rm -rf "build/$look.xcresult"
  TEST_RUNNER_SHOTS_DIR="$out" TEST_RUNNER_LOOK="$look" xcodebuild test-without-building -project Sidefleet.xcodeproj -scheme SidefleetMobile \
    -destination "id=$udid" -derivedDataPath "$derived" -resultBundlePath "build/$look.xcresult" ${ONLY:+-only-testing:SidefleetUITests/$ONLY} || failed=1
done
ls "$out"
exit $failed
