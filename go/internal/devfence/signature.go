package devfence

// Policy signatures, as in the Signature section of spec/policy.md.

import (
	"crypto/ed25519"
	"encoding/base64"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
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

var serialPattern = regexp.MustCompile(`\A([a-z][a-z0-9-]{0,62}) ([1-9][0-9]{0,11})\z`)

// loadSerials reads a serial record. A missing file is an empty record when missingOK.
func loadSerials(path string, missingOK bool) (map[string]int64, bool) {
	data, err := os.ReadFile(path)
	if err != nil {
		return map[string]int64{}, missingOK && errors.Is(err, fs.ErrNotExist)
	}
	serials := map[string]int64{}
	for _, line := range strings.Split(string(data), "\n") {
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		m := serialPattern.FindStringSubmatch(line)
		if m == nil {
			return nil, false
		}
		if _, dup := serials[m[1]]; dup {
			return nil, false
		}
		serials[m[1]], _ = strconv.ParseInt(m[2], 10, 64)
	}
	return serials, true
}

// checkSerial adds DF-S005 when the policy is older than the record allows.
func (c *checker) checkSerial(d *doc) {
	c.read = append(c.read, d)
	if c.serials != nil && d.Serial < c.serials[d.Name] {
		c.add("error", "DF-S005", d.Name, "", "serial "+strconv.FormatInt(d.Serial, 10)+" is lower than the newest accepted serial "+strconv.FormatInt(c.serials[d.Name], 10))
	}
}

// writeSerials replaces the serial record with one raised to the policies that were read.
func (c *checker) writeSerials(path string) error {
	for _, d := range c.read {
		if d.Serial > c.serials[d.Name] {
			c.serials[d.Name] = d.Serial
		}
	}
	names := make([]string, 0, len(c.serials))
	for name := range c.serials {
		names = append(names, name)
	}
	sort.Strings(names)
	var b strings.Builder
	for _, name := range names {
		b.WriteString(name + " " + strconv.FormatInt(c.serials[name], 10) + "\n")
	}
	tmp, err := os.CreateTemp(filepath.Dir(path), ".min-serials-*")
	if err != nil {
		return err
	}
	_, err = tmp.WriteString(b.String())
	if err == nil {
		err = tmp.Chmod(0o644)
	}
	if closeErr := tmp.Close(); err == nil {
		err = closeErr
	}
	if err == nil {
		err = os.Rename(tmp.Name(), path)
	}
	if err != nil {
		os.Remove(tmp.Name())
	}
	return err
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
