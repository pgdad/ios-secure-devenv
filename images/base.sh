#!/bin/zsh
# FINAL product, image build. Runs inside the guest as the admin user, started by Packer
# (images/guest.pkr.hcl). Not interactive. Sets up what does not depend on the policy:
# the non-admin user dev, Xcode, nono, herdr and Claude Code.
# Environment: DEV_PASSWORD (first password of dev), XCODE (path of Xcode in the image).
set -euo pipefail
HERE="${0:A:h}"
CLAUDE_TEAM_ID=Q6L2SF6YDW   # Anthropic PBC
: "${DEV_PASSWORD:?DEV_PASSWORD is not set}"
: "${XCODE:?XCODE is not set}"

[[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
sudo -n true || { echo "the admin user needs sudo without a password during the build" >&2; exit 1; }
[[ -d "$XCODE" ]] || { echo "no Xcode at $XCODE in the base image" >&2; exit 1; }

echo "== 1/4 non-admin user dev"
if ! id dev >/dev/null 2>&1; then
  sudo sysadminctl -addUser dev -fullName Developer -password "$DEV_PASSWORD"
  sudo createhomedir -c -u dev >/dev/null
fi
if dseditgroup -o checkmember -m dev admin >/dev/null 2>&1; then
  echo "dev must not be an admin" >&2; exit 1
fi

echo "== 2/4 Xcode"
sudo chown -R root:wheel "$XCODE"
sudo xcode-select -s "$XCODE/Contents/Developer"
sudo xcodebuild -license accept
sudo xcodebuild -runFirstLaunch

echo "== 3/4 nono and herdr"
# Homebrew must be in the base image; in the company it points at the internal mirror.
[[ -x /opt/homebrew/bin/brew ]] || { echo "no Homebrew in the base image" >&2; exit 1; }
NONINTERACTIVE=1 /opt/homebrew/bin/brew install nono herdr
echo /opt/homebrew/bin | sudo tee /etc/paths.d/homebrew >/dev/null
sudo xcode-select -s "$XCODE/Contents/Developer"   # a Homebrew install can switch it

echo "== 4/4 Claude Code (root-owned copy of the staged, signed binary)"
codesign --verify --strict -R="anchor apple generic and certificate leaf[subject.OU] = \"$CLAUDE_TEAM_ID\"" "$HERE/claude"
sudo install -d -o root -g wheel -m 755 /usr/local/bin
sudo install -o root -g wheel -m 755 "$HERE/claude" /usr/local/bin/claude

echo "== result"
xcodebuild -version
/opt/homebrew/bin/nono --version
/opt/homebrew/bin/herdr --version
/usr/local/bin/claude --version
id dev
