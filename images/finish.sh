#!/bin/zsh
# FINAL product, image build. The last step in the guest, as the admin user, started by
# Packer (images/guest.pkr.hcl). Closes what the build needed open:
#   1. gives the admin user a new password (the base image's is known to everyone who
#      knows the base image) and checks that the old one no longer works
#   2. turns off automatic sign-in, so nobody gets an admin session by starting the VM
#   3. removes the staging folder, this script included
# Environment: ADMIN_OLD_PASSWORD (the base image's), ADMIN_NEW_PASSWORD.
set -euo pipefail
STAGE="${0:A:h}"   # read here: inside a function $0 is the function's name
main() {
  local stage="$STAGE" user
  user=$(/usr/bin/id -un)
  : "${ADMIN_OLD_PASSWORD:?ADMIN_OLD_PASSWORD is not set}"
  : "${ADMIN_NEW_PASSWORD:?ADMIN_NEW_PASSWORD is not set}"
  [[ "$(sysctl -n kern.hv_vmm_present)" == 1 ]] || { echo "Not a VM; refusing to run." >&2; exit 1; }
  (( ${#ADMIN_NEW_PASSWORD} >= 12 )) || { echo "the new admin password needs at least 12 characters" >&2; exit 1; }
  [[ "$ADMIN_NEW_PASSWORD" != "$ADMIN_OLD_PASSWORD" ]] || { echo "the new admin password equals the base image's" >&2; exit 1; }
  sudo -n true || { echo "the admin user needs sudo without a password during the build" >&2; exit 1; }

  echo "== 1/3 new password for $user"
  # macOS wants the old password even from root
  /usr/bin/dscl . -passwd "/Users/$user" "$ADMIN_OLD_PASSWORD" "$ADMIN_NEW_PASSWORD"
  /usr/bin/dscl . -authonly "$user" "$ADMIN_NEW_PASSWORD" || { echo "the new admin password does not work" >&2; exit 1; }
  if /usr/bin/dscl . -authonly "$user" "$ADMIN_OLD_PASSWORD" >/dev/null 2>&1; then
    echo "the base image's admin password still works" >&2; exit 1
  fi

  echo "== 2/3 no automatic sign-in"
  sudo /usr/bin/defaults delete /Library/Preferences/com.apple.loginwindow autoLoginUser 2>/dev/null || true
  sudo /bin/rm -f /etc/kcpassword
  if sudo /usr/bin/defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser >/dev/null 2>&1; then
    echo "automatic sign-in is still on" >&2; exit 1
  fi

  echo "== 3/3 staging folder removed"
  [[ "${stage:t}" == devfence-stage ]] || { echo "unexpected staging folder $stage" >&2; exit 1; }
  /bin/rm -r "$stage"
  echo "finish: ok"
}
main "$@"
