#!/bin/zsh
# Run on the HOST (plan step 4). Starts the VM with default-deny egress.
# Softnet picks a different private /29 network at every start, so rules use @host
# (the VM network's gateway address, i.e. this Mac) instead of a fixed address:
#   - the VM may open TCP connections to the host on port 3128 only (the gateway)
#   - the host may open TCP connections to the VM on port 22 only (SSH)
# After the VM is up, start the gateway in a second terminal: zsh gateway/run-dev.sh
set -euo pipefail

APP="$HOME/dev/devfence-sample"   # shared read-write
SPECS="$HOME/dev/devfence-specs"  # shared read-only
mkdir -p "$APP/Config" "$SPECS"
# dummy secret for the step 8 "denied file inside a writable folder" check
[[ -e "$APP/Config/Secrets.xcconfig" ]] || echo "DUMMY_SECRET = not-a-real-secret" > "$APP/Config/Secrets.xcconfig"

exec tart run ios-dev \
  --net-softnet-block=0.0.0.0/0 \
  '--net-softnet-allow=out proto tcp @host port 3128,in proto tcp @host port 22' \
  --dir="app:${APP}" \
  --dir="specs:${SPECS}:ro"
