#!/bin/zsh
# Fails unless the agent profile (bank-claude) is a subset of the developer profile
# (bank-dev): every path, domain and raw rule the agent has, the developer profile has too,
# and every deny in bank-dev is also in bank-claude.
set -euo pipefail
cd "${0:A:h}/dev"
out=$(jq -n --slurpfile a bank-claude.json --slurpfile d bank-dev.json '
  ($a[0]) as $a | ($d[0]) as $d
  | { write:   ($a.filesystem.allow - $d.filesystem.allow),
      read:    ($a.filesystem.read - ($d.filesystem.read + $d.filesystem.allow)),
      files:   (($a.filesystem.allow_file // []) - ($d.filesystem.allow_file // [])),
      sockets: (($a.filesystem.unix_socket_subtree // []) - ($d.filesystem.unix_socket_subtree // [])),
      domains: ($a.network.allow_domain - $d.network.allow_domain),
      rules:   (($a.unsafe_macos_seatbelt_rules // []) - ($d.unsafe_macos_seatbelt_rules // [])),
      missing_denies: ($d.filesystem.deny - $a.filesystem.deny),
      signal:  (if ($a.security.signal_mode // "isolated") != "isolated" then ["agent signal_mode must stay isolated"] else [] end)
    } | with_entries(select(.value | length > 0))')
if [[ "$out" != "{}" ]]; then print -r -- "check-profiles: bank-claude exceeds bank-dev:" >&2; print -r -- "$out" >&2; exit 1; fi
echo "check-profiles: ok (bank-claude is a subset of bank-dev)"
