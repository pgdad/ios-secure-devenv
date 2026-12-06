# Guest image (final product)

The final guest image is built with Packer and the Tart plugin from a pinned base image
that already holds macOS and Xcode. It installs the Bedrock-only product; nothing from
`guest/dev` is ever staged.

## Build

```sh
# 1. Gather the files. The policy's signatures are verified first, and a policy that is
#    not Bedrock only is refused.
just image-stage <policy name> <policy folder> <trusted keys> [<CA bundle>]

# 2. Build. PKR_VAR_dev_password keeps the password out of the command line.
packer init images
PKR_VAR_dev_password=... packer build \
  -var policy=<policy name> \
  -var base_image=<registry>/macos-xcode:<pinned tag> \
  -var xcode_path=/Applications/Xcode.app \
  images
```

The result is a local Tart VM named `ios-dev-final` (`-var vm_name=...` changes it), ready
for `devfence vm up`.

## What happens in the guest

1. `base.sh`: the non-admin user `dev`, Xcode licence and first launch, nono and herdr
   from Homebrew, and Claude Code as a root-owned copy of the staged binary, after its
   code signature is checked against Anthropic's team id.
2. `guest/final/install.sh <policy> --image-build`: `devfence`, the trusted keys, the
   signed policy, and what is rendered from it (nono profiles, managed settings, gateway
   names), the CA bundle, the launchers and the gateway name daemon. It ends with
   `devfence doctor`; the build fails if any check fails other than the two that need the
   gateway, which is not there during a build.
3. The staging folder is removed from the guest.

## What the base image must have

- macOS 15 or later with Xcode at `xcode_path`.
- Homebrew at `/opt/homebrew`, pointed at the company's mirror.
- An admin user that can use `sudo` without a password during the build
  (`admin_user`, `admin_password`).
- FileVault off, or SSH cannot reach the guest before someone signs in.

## After the build

- Change the admin password, or remove the admin user's SSH access.
- The developer changes the `dev` password at first sign-in.
- Start the gateway and run `devfence doctor` in the guest; all checks must pass.

## Status

The template passes `packer validate` and the staging script has been run with the example
policies signed by the test key. A full build has not been run: it needs a base image
with Xcode, and the final product needs Bedrock access, the identity proxy and a real
signing key (plan, Phase 0).
