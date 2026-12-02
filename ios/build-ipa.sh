#!/usr/bin/env bash
# Build an unsigned wisp IPA for sideloading (iloader / SideStore sign it with your Apple ID).
# Needs Xcode and XcodeGen (brew install xcodegen). Output: dist/wisp-ios.ipa
set -euo pipefail
cd "$(dirname "$0")"
xcodegen generate
xcodebuild -project Wisp.xcodeproj -scheme Wisp -configuration Release -sdk iphoneos \
  -derivedDataPath build CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build
rm -rf build/ipa && mkdir -p build/ipa/Payload ../dist
cp -R build/Build/Products/Release-iphoneos/Wisp.app build/ipa/Payload/
rm -f ../dist/wisp-ios.ipa
(cd build/ipa && zip -qry ../../../dist/wisp-ios.ipa Payload)
echo "dist/wisp-ios.ipa"
