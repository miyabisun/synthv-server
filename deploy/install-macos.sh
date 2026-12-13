#!/usr/bin/env bash
set -euo pipefail

# Build synthv-server, bundle SynthVServer.app, sign with the persistent local
# code-signing certificate so macOS TCC permissions survive rebuilds, and reload
# the LaunchAgent.

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_DIR="$HOME/Applications/SynthVServer.app"
KC="$HOME/Library/Keychains/synthv-codesign.keychain-db"
KEYDIR="$HOME/.config/synthv-codesign"
CERT_NAME="SynthVServer Code Signing"
BUNDLE_ID="jp.sis.synthv-server"
SCRIPTS_DIR="$HOME/Library/Application Support/Dreamtonics/Synthesizer V Studio 2/scripts"

ulimit -n 4096 2>/dev/null || true
export PATH="/opt/homebrew/bin:$PATH"

cd "$REPO_DIR"
cargo build --release -j 8

mkdir -p "$APP_DIR/Contents/MacOS" "$HOME/Library/LaunchAgents" /tmp/synthv-server/exports
cp target/release/synthv-server "$APP_DIR/Contents/MacOS/synthv-server"

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>SynthVServer</string>
  <key>CFBundleDisplayName</key>
  <string>SynthVServer</string>
  <key>CFBundleIdentifier</key>
  <string>${BUNDLE_ID}</string>
  <key>CFBundleVersion</key>
  <string>0.1.0</string>
  <key>CFBundleShortVersionString</key>
  <string>0.1.0</string>
  <key>CFBundleExecutable</key>
  <string>synthv-server</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSUIElement</key>
  <true/>
</dict>
</plist>
EOF

if [ -f "$SCRIPTS_DIR" ] || [ -d "$SCRIPTS_DIR" ]; then
  cp scripts/SynthVServerBridge.lua scripts/StopSynthVServerBridge.lua "$SCRIPTS_DIR/"
fi

if [ -f "$KC" ] && [ -f "$KEYDIR/pass" ]; then
  PASS="$(cat "$KEYDIR/pass")"
  security unlock-keychain -p "$PASS" "$KC"
  codesign --force --deep --sign "$CERT_NAME" --keychain "$KC" --identifier "$BUNDLE_ID" "$APP_DIR"
else
  echo "ERROR: persistent code-signing keychain not found at $KC" >&2
  exit 1
fi

cp deploy/local.synthv-server.plist "$HOME/Library/LaunchAgents/local.synthv-server.plist"
UID_NUM="$(id -u)"
launchctl bootout "gui/$UID_NUM/local.synthv-server" 2>/dev/null || true
sleep 1
launchctl bootstrap "gui/$UID_NUM" "$HOME/Library/LaunchAgents/local.synthv-server.plist"
sleep 1
curl -sS http://127.0.0.1:5019/healthz
echo ""
