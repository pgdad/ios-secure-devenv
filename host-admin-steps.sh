#!/bin/zsh
# Host install steps that need your password or Apple Account.
# Run in a normal terminal as yourself (not with sudo):  zsh host-admin-steps.sh
# Safe to re-run.
set -euo pipefail

GO_PKG="$HOME/Downloads/go-installer.cprsip/go1.27.4.darwin-arm64.pkg"
GO_SHA=2c13315bb6e702283547083be8f43803d178355ff74e9e7ff2692175b1655760
XCODE_VERSION=27.2

echo "== 1/3 Go 1.27.4"
if [[ "$(/usr/local/go/bin/go env GOVERSION)" != go1.27.4 ]]; then
  echo "$GO_SHA  $GO_PKG" | shasum -a 256 -c -
  sudo installer -pkg "$GO_PKG" -target /
fi
/usr/local/go/bin/go version

echo "== 2/3 Softnet privilege (SUID root, plan step 1)"
# Homebrew upgrades of softnet reset this; re-run the script afterwards.
SOFTNET="$(realpath /opt/homebrew/bin/softnet)"
sudo chown root:wheel "$SOFTNET"
sudo chmod u+s "$SOFTNET"
ls -l "$SOFTNET"

echo "== 3/3 Xcode $XCODE_VERSION (asks for your Apple Account)"
if ! xcodes installed 2>/dev/null | grep -q "^$XCODE_VERSION "; then
  xcodes install "$XCODE_VERSION" --data-source xcodeReleases --experimental-unxip --select
fi
XCODE_PATH="$(xcodes installed | awk -F'\t' -v v="$XCODE_VERSION" 'index($1, v" ")==1 {print $NF}')"
[[ -d "$XCODE_PATH" ]] || { echo "Xcode $XCODE_VERSION not found" >&2; exit 1; }
sudo xcode-select -s "$XCODE_PATH/Contents/Developer"
sudo xcodebuild -license          # read and accept
sudo xcodebuild -runFirstLaunch
xcodebuild -downloadPlatform iOS  # Simulator runtime
xcodebuild -version
xcrun simctl list runtimes
echo "Done."
