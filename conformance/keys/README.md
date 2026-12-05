# Test signing keys

**For tests only.** The private keys here are public by being in this repository; they
sign the policies of the conformance cases and nothing else. `test-key-a` is in
`trusted-keys`; `test-key-b` is not, for the cases about an untrusted signer.

Sign a new case's policy with `tools/sign-policy.sh conformance/keys/test-key-a.pem test-key-a <file>`.
