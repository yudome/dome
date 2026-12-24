#!/bin/sh
set -eu
cd "$(dirname "$0")"
cargo build --release --locked
cargo build --locked
app=target/Lupa.app set=target/lupa.iconset
rm -rf "$app" "$set"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$set"
for size in 16 32 128 256 512; do
	for scale in 1 2; do
		name="$set/icon_${size}x${size}"
		[ "$scale" = 1 ] || name="$name@2x"
		target/debug/lupa-app --scene icon-mac --settle --size "${size}x${size}" --scale "$scale" --snap "$name.png" >/dev/null 2>&1
	done
done
iconutil -c icns -o "$app/Contents/Resources/lupa.icns" "$set"
cp target/release/lupa-app "$app/Contents/MacOS/lupa-app"
cat > "$app/Contents/Info.plist" <<'END'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Lupa</string>
<key>CFBundleIdentifier</key><string>dome.lupa</string>
<key>CFBundleExecutable</key><string>lupa-app</string>
<key>CFBundleIconFile</key><string>lupa</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>NSMicrophoneUsageDescription</key><string>Lupa listens only while the microphone button is on, and sends what you say to your PC.</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
END
codesign --force --sign - "$app"
echo "$app"
