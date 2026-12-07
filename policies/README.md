# Policies

The production policies and the public keys that may sign them: the company baseline, the
team overlays that narrow it, one signature file per policy, and `trusted-keys`. Everything
`devfence` enforces on a Mac comes from here, and a Mac accepts a policy only when its
signature verifies against the keys it was installed with.

This copy of the folder holds no policy yet: the examples in `spec/examples` have
placeholder host names, and a real signing key does not exist. Development uses
`spec/examples/dev-baseline.yaml`, which is not signed and never belongs here.

| File | What |
| --- | --- |
| `<name>.yaml` | A policy. The file is named after `metadata.name`. |
| `<name>.yaml.sig` | Its detached Ed25519 signature (`spec/policy.md`, Signature). |
| `trusted-keys` | The public keys that may sign, one line each. |

## Roles

- **Policy author:** anyone on the team; proposes a change in a pull request.
- **Reviewer:** a second person, from security for the baseline.
- **Signer:** holds the private signing key. Signs only what was reviewed.

The author and the signer may be the same person; the reviewer is always someone else.

## The signing key

Make it once, on the signer's machine, outside any repository:

```sh
zsh tools/new-signing-key.sh <key id> <private-key.pem>     # prints the trusted-keys line
```

- Add the printed line to `trusted-keys` in a reviewed pull request.
- Keep the private key in the company's secret store or on a hardware token, with a backup
  held by a second person. It never comes into this repository, an image or a package;
  `tools/check-policies.sh` fails when it finds a private key in this folder.
- The key id names the key, for example `policy-2027`. A new key gets a new id.

## Changing a policy

1. **Edit** the policy on a branch. Raise `metadata.serial` by one: a Mac refuses a policy
   whose serial is lower than the newest it has accepted, so the serial is what makes the
   new version replace the old one.
2. **Sign.** The signer runs:

   ```sh
   just policy-release <private-key.pem> <key id> policies/<name>.yaml
   ```

   It writes `<name>.yaml.sig` only when the policy passes `devfence policy validate` with
   the new signature, a production policy allows Bedrock only, the private key is the one
   `trusted-keys` names, and a changed policy has a higher serial than the committed one.
   A new overlay needs its baseline signed first.
3. **Check** the whole folder:

   ```sh
   just check-policies
   ```

4. **Open a pull request** with the policy and its signature in one commit. CI runs the
   same check and compares serials with the base of the pull request: a changed policy
   without a higher serial fails, and so does an older version put back.
5. **Review.** The reviewer reads the policy change, not the signature. The signature only
   says the signer approved these bytes; CI says it verifies.
6. **Merge**, then release (below).

A change to the baseline can make an overlay invalid, because an overlay may only narrow
its baseline. `just check-policies` validates every policy, so it shows that before the
merge. An overlay that did not change keeps its signature and its serial.

## Releasing to Macs

A merged policy reaches a Mac in two artefacts, both built from this folder:

```sh
just check-policies
just host-pkg    <policy name> policies policies/trusted-keys [<upstream CA>]   # host/README.md
just image-stage <policy name> policies policies/trusted-keys [<CA bundle>]     # images/README.md
```

- **Two copies.** The host and the guest each check their own copy of the policy against
  their own serial record, so they do not have to change at the same moment. While they
  differ, the guest self-test can fail on the gateway checks, because the guest expects
  the hosts of its policy and the gateway allows those of the host's.
- **What happens on the Mac.** The install runs `devfence policy accept`, which records the
  new serial. From then on the host commands, the pf daemon and the guest launchers refuse
  any older version of that policy.
- **Going back.** There is no way back to an older serial on a Mac that accepted a newer
  one. To undo a change, release the old content again under a new, higher serial.

## Replacing a key

1. Make the new key and add its line to `trusted-keys`; keep the old line.
2. Sign every policy again with the new key and release. The content and the serials stay
   as they are; only the signature files change.
3. When every Mac has the release, remove the old line and release once more. Until then a
   Mac with the old `trusted-keys` could not verify policies signed by the new key alone.

**A key that leaked** is treated the same way, without waiting in step 3: remove its line
at once and release. Anyone holding it can sign a policy that Macs with the old
`trusted-keys` accept, as long as its serial is not lower than the recorded one, so those
Macs are at risk until they have the release.

## What the checks cannot see

- Whether a change is wise. That is the review.
- A policy that never went through this repository. A Mac trusts whatever verifies
  against its installed keys, so the private key is the thing to protect.
- A serial raised too far by mistake. Macs then refuse every lower one, and later versions
  must go higher still.
