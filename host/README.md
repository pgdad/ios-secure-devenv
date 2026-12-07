# Host package (final product)

One installer package puts everything a developer Mac needs on the host side, so that
after MDM has installed it the developer runs a single command, `devfence-up`.

## What it installs

| Path | What |
|---|---|
| `/usr/local/bin/devfence` | The tool |
| `/usr/local/bin/devfence-up` | The developer's one command |
| `/Library/DevFence/policy/`, `trusted-keys` | The signed policy (and its baseline) and the keys that verify it |
| `/Library/DevFence/host.conf` | Policy name, VM name |
| `/Library/DevFence/helpers/` | Credential helpers for the identity proxy (Kerberos, keychain) |
| `/Library/DevFence/libexec/pf-sync`, `vm-bridge`, `bridge-net` | The pf daemon's script, the lookup of the VM's bridge and the VM network arithmetic |
| `/Library/LaunchDaemons/com.devfence.pf-sync.plist` | Root daemon, runs `pf-sync` every 5 seconds |
| `/Library/DevFence/upstream-ca.pem` | Only when the identity proxy uses https |
| `/Library/DevFence/uninstall.sh` | Removes all of the above |

Everything is owned by root, so the developer (and anything running as them) cannot change
the policy, the keys or the scripts.

## How it works

- **pf without sudo.** Softnet picks a new network for the VM at every start, and the
  bridge interface is `bridge100` only for the first VM on the Mac. The root daemon finds
  the VM's bridge at every pass (the VM's MAC address from the `softnet` process, its
  address from the DHCP reservation, the bridge whose network holds it), renders the pf rules from the installed policy
  (the signature is verified at every render), loads them into the anchor `devfence`, and
  flushes the anchor when the bridge is gone. It also puts the anchor line back into
  `/etc/pf.conf` if a macOS update removed it. Its log is `/var/log/devfence-pf-sync.log`.
- **`devfence-up`** verifies the policy, creates the VM from the image the signed policy
  names (`vm.image`) if there is none (`devfence vm reset`), starts it (`devfence vm up`), waits until the daemon
  has loaded the anchor for the VM's network, and runs the gateway in the foreground as
  the developer, so the Kerberos ticket or keychain item is theirs. The gateway's
  identity proxy arguments follow from the policy's `identityProxy.auth.type`.
- **The install fails** if the installed policy does not verify against the installed keys,
  or if its serial is lower than one this Mac has accepted before. The record of accepted
  serials, `/Library/DevFence/state/min-serials`, is written only by the install
  (`devfence policy accept`) and is not part of the package, so an old package cannot lower
  it. `devfence-up` and the pf daemon check every policy against it; with a policy that
  fails, the daemon loads a rule that blocks the VM bridge and the gateway does not start.

## Build

```sh
just build-helpers
just host-pkg <policy name> <policy folder> <trusted keys> [<upstream CA>]
```

A policy that is not signed, not Bedrock only, or that names no VM image (`vm.image` in
the baseline, a registry image pinned by digest) is not packed. `PKG_SIGN_IDENTITY="Developer ID Installer: ..."` signs the package; MDM needs a
signed one. `VM_NAME` changes the default `ios-dev`.

The result is `host/build/devfence-host-<version>.pkg`.

## What the Mac must already have

- An M4 or newer Mac with macOS 15 or later.
- Tart and Softnet, with Softnet's set-uid bit set, as its installer does.
- For Kerberos: a ticket for the developer. For `basic-from-keychain`: the keychain item
  (see the helper's header). For `mtls`: the certificate at
  `/Library/DevFence/upstream-cert.pem` and the key at `~/.config/devfence/upstream-key.pem`.

## Check

`just check-host` builds the package from the example policies signed with the test key,
compares its contents with the expected list, and runs `pf-sync` and `devfence-up` in
their test modes, including against a tampered policy. It needs no root and installs nothing.

## Status

The package builds and `just check-host` passes. `just host-install-test` has installed it
on a development Mac with the example policy signed by the test key, and removed it again:

- the installed files are root's and the developer cannot change them; the install
  accepted the policy into the serial record and started the daemon
- `devfence-up` ran without sudo: the VM started, the daemon found the VM's bridge (the
  second one on that Mac, `bridge101`) and loaded the anchor, and the gateway started
- `devfence doctor` in the guest passed every check except `gateway-allows`, which cannot
  pass with the example's placeholder company hosts
- when the VM stopped the daemon emptied the anchor; `uninstall.sh` left nothing behind

Not yet done: an install by MDM of a signed package, a policy signed by a real key, and
the identity proxy. For up to about 25 seconds after a VM start the guest still names the
image build's address as `gateway.devfence`, so the gateway cannot be reached from the
guest in that time.
