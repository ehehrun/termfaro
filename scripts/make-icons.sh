#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
output=$(mktemp -d)
trap 'rm -rf "$output"' EXIT
npm run tauri -- icon branding/termfaro.svg --output "$output" --ios-color '#16263D'
cp "$output"/*.{png,ico,icns} src-tauri/icons/
preview="$output/128x128@2x.png"
cp "$preview" public/termfaro.png
mkdir -p mobile/android/app/src/main/res/drawable-nodpi
cp "$preview" mobile/android/app/src/main/res/drawable-nodpi/ic_termfaro.png

node --input-type=module - "$preview" <<'EMBED_BANNER_ICON'
import { readFileSync, writeFileSync } from 'node:fs';

const bannerPath = '.github/assets/termfaro-hero.svg';
const banner = readFileSync(bannerPath, 'utf8');
const embeddedImage = /href="data:image\/png;base64,[^"]*"/;
if (!embeddedImage.test(banner)) throw new Error('README banner is missing its embedded icon');
const icon = readFileSync(process.argv[2]).toString('base64');
writeFileSync(bannerPath, banner.replace(embeddedImage, 'href="data:image/png;base64,' + icon + '"'));
EMBED_BANNER_ICON

if [[ $OSTYPE == darwin* ]]; then
  xcrun swift - "$output/ios/AppIcon-512@2x.png" "$output/AppIcon.png" <<'IOS_ICON'
import Foundation
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers

let input = URL(fileURLWithPath: CommandLine.arguments[1])
let output = URL(fileURLWithPath: CommandLine.arguments[2])
guard let source = CGImageSourceCreateWithURL(input as CFURL, nil),
      let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
    fatalError("Cannot read the generated iOS icon")
}
// Draw into an opaque RGB bitmap before encoding, keeping all color channels.
guard let context = CGContext(
    data: nil, width: image.width, height: image.height,
    bitsPerComponent: 8, bytesPerRow: 0,
    space: CGColorSpace(name: CGColorSpace.sRGB)!,
    bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
) else {
    fatalError("Cannot create the iOS icon bitmap")
}
context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
guard let icon = context.makeImage(),
      let destination = CGImageDestinationCreateWithURL(
          output as CFURL, UTType.png.identifier as CFString, 1, nil
      ) else {
    fatalError("Cannot create the iOS icon PNG")
}
CGImageDestinationAddImage(destination, icon, nil)
precondition(CGImageDestinationFinalize(destination), "Cannot write the iOS icon PNG")
IOS_ICON
  cp "$output/AppIcon.png" mobile/ios/Resources/Assets.xcassets/AppIcon.appiconset/AppIcon.png
fi
