# Shared by tools/release-policy.sh and tools/check-policies.sh; sourced, not run.
# Needs: ROOT (the repository), BIN (the devfence binary).

pick_devfence() {
  case "${DEVFENCE_IMPL:-go}" in
    go)   BIN="$ROOT/go/bin/devfence" ;;
    rust) BIN="$ROOT/rust/target/release/devfence" ;;
    *)    echo "DEVFENCE_IMPL must be go or rust" >&2; return 1 ;;
  esac
  [[ -x "$BIN" ]] || { echo "$BIN is not built; run just build-${DEVFENCE_IMPL:-go}" >&2; return 1; }
}

# serial_of <folder> <policy name> [<trusted keys>]: prints the serial of a signed, valid
# policy (0 when it has none). Fails when the policy does not pass with its signature.
serial_of() {
  local record serial
  record=$(/usr/bin/mktemp -t devfence-serial) || return 1
  /bin/rm -f "$record"   # policy accept starts a record that does not exist
  if ! "$BIN" policy accept --min-serials "$record" --trusted-keys "${3:-$1/trusted-keys}" "$1/$2.yaml" >/dev/null 2>&1; then
    /bin/rm -f "$record"; return 1
  fi
  serial=$(/usr/bin/awk -v n="$2" '$1 == n {print $2}' "$record" 2>/dev/null)
  /bin/rm -f "$record"
  print -r -- "${serial:-0}"
}

# folder_at <git ref> <folder> <target>: copies the folder's policies, signatures and
# trusted keys as they were at the ref into <target>. Files the ref does not have are left out.
folder_at() {
  local ref=$1 dir=$2 out=$3 f
  /bin/mkdir -p "$out"
  for f in $(/usr/bin/git -C "$dir" ls-tree --name-only "$ref" ./ 2>/dev/null); do
    f=${f:t}
    [[ "$f" == *.yaml || "$f" == *.yaml.sig || "$f" == trusted-keys ]] || continue
    /usr/bin/git -C "$dir" show "$ref:./$f" > "$out/$f" 2>/dev/null || /bin/rm -f "$out/$f"
  done
}
