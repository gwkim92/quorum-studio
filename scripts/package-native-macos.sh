#!/bin/sh
# Build into a new directory. Never replace a running app or its data.
set -eu
test "$(uname -s)" = Darwin || { echo 'macOS required' >&2; exit 1; }
cd "$(dirname "$0")/.."
out=${1:-target/Quorum Native.app}
case "$out" in *.app) ;; *) echo 'Expected a new .app path' >&2; exit 1;; esac
cargo build --release --locked --target-dir target -p quorum-native
mkdir "$out"
mkdir -p "$out/Contents/MacOS" "$out/Contents/Resources"
cp target/release/quorum-native "$out/Contents/MacOS/quorum-native"
cat > "$out/Contents/MacOS/launch" <<'LAUNCH'
#!/bin/sh
export PATH="$HOME/.local/bin:/opt/homebrew/bin:/usr/local/bin:/Applications/Codex.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS:/Applications/Codex.app/Contents/Resources:/usr/bin:/bin:/usr/sbin:/sbin"
exec "$(dirname "$0")/quorum-native" desktop
LAUNCH
chmod 755 "$out/Contents/MacOS/launch"
cat > "$out/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>studio.quorum.native</string>
<key>CFBundleExecutable</key><string>launch</string>
<key>CFBundleName</key><string>Quorum Native</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
plutil -lint "$out/Contents/Info.plist"
codesign --force --sign - "$out/Contents/MacOS/quorum-native"
codesign --force --sign - "$out"
codesign --verify --strict "$out"
