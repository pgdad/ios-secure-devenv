# Guest image (final product)

The final guest image is built with Packer and the Tart plugin from a pinned base image
that already holds macOS and Xcode. It installs the Bedrock-only product; nothing from
`guest/dev` is ever staged.

## Build

```sh
# 1. Gather the files. The policy's signatures are verified first, and a policy that is
#    not Bedrock only is refused.
just image-stage <policy name> <policy folder> <trusted keys> [<CA bundle>]
#    with the production policies: just image-stage <policy name> policies policies/trusted-keys

# 2. Build. The PKR_VAR_ variables keep the passwords out of the command line.
packer init images
PKR_VAR_dev_password=... PKR_VAR_admin_new_password=... packer build \
  -var policy=<policy name> \
  -var base_image=<registry>/macos-xcode:<pinned tag> \
  images
```

The result is a local Tart VM named `ios-dev-final` (`-var vm_name=...` changes it). Keep it
as the image and make the working VM from it; the same command later replaces a used VM
with a fresh one:

```sh
devfence vm reset --image ios-dev-final [--yes]     # then: devfence vm up ...
```

From a registry the image is named by digest, `<repository>@sha256:<digest>`; a tag is refused.
On managed Macs the signed policy names it (`vm.image`), and `devfence vm reset <policy>`
uses that.

## What happens in the guest

1. `base.sh`: the non-admin user `dev`, Xcode licence and first launch, nono and herdr
   from Homebrew, and Claude Code as a root-owned copy of the staged binary, after its
   code signature is checked against Anthropic's team id. Homebrew installs whatever is
   newest, so the installed nono and herdr are then compared with `images/pins`
   (version and SHA-256 of the program); the build fails on any difference.
2. `guest/final/install.sh <policy> --image-build`: `devfence`, the trusted keys, the
   signed policy, and what is rendered from it (nono profiles, managed settings, gateway
   names), the CA bundle, the launchers (which check the policy's signature and
   serial at every start), `devfence-doctor`, the gateway name daemon and the watch daemon
   that ends agent processes started outside the sandbox. It ends with
   `devfence doctor`; the build fails if a check of the installed files fails. The four
   network checks are not judged, because a build guest has the build network and no gateway.
3. `finish.sh`: the admin user gets the password given as `admin_new_password` (at least
   12 characters) and the base image's password is checked to no longer work, automatic
   sign-in is turned off, and the staging folder is removed from the guest.

## Pinned tools

`images/pins` has one line per reviewed build: tool, version, SHA-256 of the installed
program, and the macOS release the build is for. Homebrew has a separate build per macOS
release, so a tool needs a line for each macOS a base image may have. The development
guest script `guest/prepare-guest.sh` runs the same check after its `brew install`. To add a version or a
macOS release, review it, install it on a Mac or VM, and add the values:

```sh
/opt/homebrew/bin/nono --version; shasum -a 256 /opt/homebrew/bin/nono
```

Claude Code is not in the file: its binary is staged from the host and its code signature
is checked.

## What the base image must have

- macOS 15 or later with Xcode, selected with `xcode-select` (or name it with `-var xcode_path=...`).
- Homebrew at `/opt/homebrew`, pointed at the company's mirror.
- An admin user that can use `sudo` without a password during the build
  (`admin_user`, `admin_password`).
- FileVault off, or SSH cannot reach the guest before someone signs in.
- No other agent tools. The public Cirrus Labs image ships Homebrew casks of Claude Code,
  Codex and Kiro; the build removes the casks named in `remove_casks`.

## After the build

- The admin password is the one given to the build; keep it with the image's owner. The
  admin user can still use `sudo` without a password if the base image allows that.
- The developer changes the `dev` password at first sign-in.
- Start the gateway and run `devfence doctor` in the guest; all checks must pass.

## Status

A test build has been run from the public image `ghcr.io/cirruslabs/macos-tahoe-xcode:27.2`
with the example `payments-ios-team` policy signed by the test key. In the built image the
base image's admin password is refused, the new one works, automatic sign-in is off, and
nono and herdr are the pinned programs. Started with
`devfence vm up` and a gateway, the image passed every `devfence doctor` check except
`gateway-allows`, which cannot pass with the example's placeholder company hosts; the
guard hook passed inside `devfence run` and blocked outside it.

Not yet done: a build from a company base image with a policy signed by a real key, and a
Claude Code session through Bedrock and the identity proxy (plan, Phase 0).
