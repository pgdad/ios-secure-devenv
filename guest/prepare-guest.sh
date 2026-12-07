#!/bin/zsh
# Plan steps 2 and 6 (development phase). Runs inside the guest as `admin`,
# not under sudo; it calls sudo itself. Safe to re-run.
# Needs beside it: authorized_key.pub (the host's public key for the VM), claude (the
# host's Claude Code binary), and check-pins.sh and pins, either beside it or in
# ../images as in the repository. Homebrew installs the newest nono and herdr, so they
# are compared with the pins and the script stops when one is not a reviewed build.
set -euo pipefail

HERE="${0:A:h}"
XCODE=/Applications/Xcode-27.2.0.app
CLAUDE_TEAM_ID=Q6L2SF6YDW   # Anthropic PBC

[[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
[[ "$(id -un)" == admin ]] || { echo "Run as admin." >&2; exit 1; }
PINDIR=""
for d in "$HERE" "$HERE/../images"; do
  [[ -r "$d/check-pins.sh" && -r "$d/pins" ]] && { PINDIR="$d"; break; }
done
[[ -n "$PINDIR" ]] || { echo "check-pins.sh and pins (from images/) must be beside this script." >&2; exit 1; }
for f in authorized_key.pub claude; do
  [[ -r "$HERE/$f" ]] || { echo "$HERE/$f is missing." >&2; exit 1; }
done
sudo -v

echo "== 1/6 non-admin user 'dev' (choose its password when asked)"
if ! id dev >/dev/null 2>&1; then
  sudo sysadminctl -addUser dev -fullName Developer -password -
  sudo createhomedir -c -u dev >/dev/null
fi
if dseditgroup -o checkmember -m dev admin >/dev/null 2>&1; then
  echo "dev must not be an admin" >&2; exit 1
fi
# let dev log in over SSH with the host's VM key
if dscl . -read /Groups/com.apple.access_ssh >/dev/null 2>&1; then
  sudo dseditgroup -o edit -a dev -t user com.apple.access_ssh
fi
sudo install -d -o dev -g staff -m 700 /Users/dev/.ssh
sudo install -o dev -g staff -m 600 "$HERE/authorized_key.pub" /Users/dev/.ssh/authorized_keys

echo "== 2/6 Xcode"
sudo chown -R root:wheel "$XCODE"
sudo xcode-select -s "$XCODE/Contents/Developer"
sudo xcodebuild -license          # read and accept
sudo xcodebuild -runFirstLaunch

echo "== 3/6 Homebrew, nono, herdr"
if [[ ! -x /opt/homebrew/bin/brew ]]; then
  installer="$(mktemp -d)/install.sh"
  curl -fsSL -o "$installer" https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh
  /bin/bash "$installer"
fi
/opt/homebrew/bin/brew install nono herdr
# not a reviewed build: stop before anything is set up to use it (see images/README.md, "Pinned tools")
zsh "$PINDIR/check-pins.sh" "$PINDIR/pins" /opt/homebrew/bin nono herdr
echo /opt/homebrew/bin | sudo tee /etc/paths.d/homebrew >/dev/null
# Homebrew's installer switches the developer directory to the Command Line Tools
sudo xcode-select -s "$XCODE/Contents/Developer"

echo "== 4/6 Claude Code (root-owned copy of the host's binary)"
codesign --verify --strict -R="anchor apple generic and certificate leaf[subject.OU] = \"$CLAUDE_TEAM_ID\"" "$HERE/claude"
sudo install -d -o root -g wheel -m 755 /usr/local/bin
sudo install -o root -g wheel -m 755 "$HERE/claude" /usr/local/bin/claude

echo "== 5/6 managed settings and launchers: installed later by provision-dev.sh on the host"

echo "== 6/6 iOS Simulator runtime (large download)"
xcodebuild -downloadPlatform iOS

echo "== result"
xcodebuild -version
/opt/homebrew/bin/nono --version
/opt/homebrew/bin/herdr --version
/usr/local/bin/claude --version
id dev
