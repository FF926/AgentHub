#!/usr/bin/env bash
# Build a self-contained native bundle with the Rust core linked into the AppKit process.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ "$(uname -s)" != Darwin ]]; then
  echo "macOS + Xcode Command Line Tools required to build the AppKit shell." >&2
  exit 2
fi
case "$(uname -m)" in
  arm64)  host=aarch64-apple-darwin ;;
  x86_64) host=x86_64-apple-darwin ;;
  *) echo "Unsupported host architecture" >&2; exit 2 ;;
esac
target="${TARGET:-$host}"
case "$target" in
  aarch64-apple-darwin) arch=arm64 ;;
  x86_64-apple-darwin) arch=x86_64 ;;
  *) echo "TARGET must be aarch64-apple-darwin or x86_64-apple-darwin" >&2; exit 2 ;;
esac

export MACOSX_DEPLOYMENT_TARGET=13.0
version="$(awk -F '"' '/^version[ ]*=/{print $2;exit}' Cargo.toml)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version" >&2; exit 2; }
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --release --target "$target" --lib --bin agenthub
built="$CARGO_TARGET_DIR/$target/release"
dist="$PWD/dist"
mkdir -p "$dist"
stage="$(mktemp -d "$dist/.mac.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/AgentHub.app"
mac="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$mac" "$res"
install -m 755 "$built/agenthub" "$mac/agenthub-cli"
install -m 644 assets/Lake.jpg "$res/Lake.jpg"
install -m 644 assets/otter.png "$res/otter.png"
install -m 644 THIRD_PARTY_NOTICES.txt assets/icons/LICENSE-lobehub.txt "$res/"
for icon in codex claude zcode antigravity; do
  install -m 644 "assets/icons/$icon.png" "$res/$icon.png"
done
# Use the same transparent pet image for Finder and menu bar previews.
icons="$stage/AgentHub.iconset"
mkdir -p "$icons"
for n in 16 32 128 256 512; do
  sips -z "$n" "$n" assets/otter.png --out "$icons/icon_${n}x${n}.png" >/dev/null
  double=$((n*2))
  sips -z "$double" "$double" assets/otter.png --out "$icons/icon_${n}x${n}@2x.png" >/dev/null
done
iconutil -c icns -o "$res/AgentHub.icns" "$icons"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>AgentHub</string>
  <key>CFBundleDisplayName</key><string>AgentHub</string>
  <key>CFBundleIdentifier</key><string>app.agenthub.desktop</string>
  <key>CFBundleExecutable</key><string>AgentHub</string>
  <key>CFBundleIconFile</key><string>AgentHub.icns</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleDevelopmentRegion</key><string>zh-Hans</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
xcrun --sdk macosx clang -O2 -fobjc-arc -fobjc-exceptions \
  -target "$arch-apple-macosx$MACOSX_DEPLOYMENT_TARGET" \
  -c macos/MaterialBlur.m -o "$stage/MaterialBlur.o"
xcrun --sdk macosx swiftc -swift-version 5 -O \
  -target "$arch-apple-macosx$MACOSX_DEPLOYMENT_TARGET" \
  -import-objc-header macos/Hub.h macos/*.swift "$stage/MaterialBlur.o" "$built/libagenthub.a" \
  -framework QuartzCore \
  -framework AppKit -framework SwiftUI -framework CoreFoundation \
  -framework CoreServices -framework Security -framework SystemConfiguration \
  -lresolv -lsqlite3 -liconv -lc++ -o "$mac/AgentHub"
chmod 755 "$mac/AgentHub"
codesign --force --sign - --timestamp=none "$mac/agenthub-cli"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict "$app"
bundle="AgentHub-macOS-$arch.zip"
ditto -c -k --keepParent "$app" "$stage/$bundle"
# Keep editable examples outside the signed app.
/usr/bin/zip -q -j "$stage/$bundle" examples/otter-apricot.json examples/otter-mint.json
# Check what ships, not just the signing input. CI will launch this extracted
# bundle so Bundle.main, SwiftUI and AppKit all read the archived resources.
ditto -x -k "$stage/$bundle" "$stage/unpacked"
app="$stage/unpacked/AgentHub.app"
codesign --verify --deep --strict "$app"
for icon in Lake.jpg otter.png codex.png claude.png zcode.png antigravity.png AgentHub.icns; do
  cmp "$res/$icon" "$app/Contents/Resources/$icon"
done
if [[ -e "$dist/AgentHub.app" ]]; then mv "$dist/AgentHub.app" "$stage/previous.app"; fi
mv "$app" "$dist/AgentHub.app"
mv "$stage/$bundle" "$dist/$bundle"
echo "Built $dist/$bundle (ad hoc signature, not notarized)"
