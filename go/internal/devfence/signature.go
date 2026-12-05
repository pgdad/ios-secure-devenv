package devfence

// Policy signatures, as in the Signature section of spec/policy.md.

import (
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"io/fs"
	"os"
	"regexp"
	"strings"
)

const signedPrefix = "devfence-policy-v1\n"

var (
	signaturePattern  = regexp.MustCompile(`\Adevfence-signature-v1\nkey: ([a-z0-9][a-z0-9-]{0,62})\nsignature: ([A-Za-z0-9+/]{86}==)\n\z`)
	trustedKeyPattern = regexp.MustCompile(`\A([a-z0-9][a-z0-9-]{0,62}) ([A-Za-z0-9+/]{43}=)\z`)
)

// loadTrustedKeys reads a trusted keys file. ok is false when it is unreadable or invalid.
func loadTrustedKeys(path string) (map[string][]byte, bool) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, false
	}
	keys := map[string][]byte{}
	for _, line := range strings.Split(string(data), "\n") {
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		m := trustedKeyPattern.FindStringSubmatch(line)
		if m == nil {
			return nil, false
		}
		key, err := base64.StdEncoding.Strict().DecodeString(m[2])
		if _, dup := keys[m[1]]; err != nil || dup {
			return nil, false
		}
		keys[m[1]] = key
	}
	return keys, true
}

// checkSignature verifies path+".sig" over the policy bytes and adds DF-S001 or DF-S002.
func (c *checker) checkSignature(policy, path string, data []byte, keys map[string][]byte) {
	file, err := os.ReadFile(path + ".sig")
	if errors.Is(err, fs.ErrNotExist) {
		c.add("error", "DF-S001", policy, "", "signature file is missing")
		return
	}
	m := signaturePattern.FindStringSubmatch(string(file))
	if err != nil || m == nil {
		c.add("error", "DF-S002", policy, "", "the signature file is not a devfence-signature-v1 file")
		return
	}
	signature, err := base64.StdEncoding.Strict().DecodeString(m[2])
	key, known := keys[m[1]]
	if err != nil || !known {
		c.add("error", "DF-S002", policy, "", "the signature names a key that is not trusted, or is not canonical base64")
		return
	}
	if !ed25519.Verify(ed25519.PublicKey(key), append([]byte(signedPrefix), data...), signature) {
		c.add("error", "DF-S002", policy, "", "the signature does not match the policy")
	}
}
