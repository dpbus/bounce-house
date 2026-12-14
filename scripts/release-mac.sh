#!/usr/bin/env bash
# Builds the Mac app as a signed, notarized DMG to hand out: archives it,
# signs it with the team's Developer ID, packages it, then has Apple
# notarize it and staples the ticket on. Notarizing uses credentials
# saved in the keychain once, by hand, with
#   xcrun notarytool store-credentials bounce-house-notary
# so none pass through here. --no-notarize stops after signing, to check
# the build without sending it to Apple.
set -euo pipefail
cd "$(dirname "$0")/.."

notarize=true
[ "${1:-}" = --no-notarize ] && notarize=false
profile=${NOTARY_PROFILE:-bounce-house-notary}
team=52QETEH324
project=macos/BounceHouse.xcodeproj
out=target/release-mac

if [ -n "$(git status --porcelain)" ]; then
  echo "Commit first: a release is built from what's committed." >&2
  exit 1
fi

version=$(xcodebuild -project "$project" -scheme BounceHouse -configuration Release \
  -showBuildSettings 2>/dev/null | awk '$1 == "MARKETING_VERSION" { print $3 }')
dmg="$out/Bounce-House-$version.dmg"

rm -rf "$out"
mkdir -p "$out"

xcodebuild -quiet -project "$project" -scheme BounceHouse -configuration Release \
  -destination "generic/platform=macOS" -derivedDataPath target/xcode-release \
  -archivePath "$out/BounceHouse.xcarchive" archive \
  CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="Developer ID Application" \
  DEVELOPMENT_TEAM="$team" OTHER_CODE_SIGN_FLAGS=--timestamp
xcodebuild -quiet -exportArchive -archivePath "$out/BounceHouse.xcarchive" \
  -exportPath "$out/export" -exportOptionsPlist macos/Config/ExportOptions.plist

app="$out/export/Bounce House.app"
codesign --verify --strict --deep "$app"

# The app beside a shortcut to Applications, to drag it onto.
stage="$out/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
hdiutil create -quiet -volname "Bounce House" -srcfolder "$stage" -format UDZO "$dmg"
codesign --sign "Developer ID Application: Pixel Bus, LLC ($team)" --timestamp "$dmg"

if $notarize; then
  xcrun notarytool submit "$dmg" --keychain-profile "$profile" --wait
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose "$dmg"
fi
echo "$dmg"
