package devfence

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/pgdad/ios-secure-devenv/spec"
)

// Version is printed by `devfence version`.
const Version = "0.1.0"

const (
	exitOK = iota
	exitInternal
	exitUsage
	exitPolicy
	exitSignature
	exitIO
)

type options struct {
	command, file, policyDir, now, format, target string
	trustedKeys, minSerials                       string
	guestHome, vmNet, hostIP, iface               string
	noVerify                                      bool
	given                                         map[string]bool
}

var (
	ipv4Pattern  = regexp.MustCompile(`^([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})\.([0-9]{1,3})$`)
	ifacePattern = regexp.MustCompile(`^[a-z][a-z0-9]{0,14}$`)
	homePattern  = regexp.MustCompile(`^/[^\x00-\x1f"\\]*[^/\x00-\x1f"\\]$`)
)

func validIPv4(s string) bool {
	m := ipv4Pattern.FindStringSubmatch(s)
	if m == nil {
		return false
	}
	for _, part := range m[1:] {
		if n, _ := strconv.Atoi(part); n > 255 {
			return false
		}
	}
	return true
}

func validCIDR(s string) bool {
	ip, prefix, ok := strings.Cut(s, "/")
	if !ok || !validIPv4(ip) || len(prefix) == 0 || len(prefix) > 2 {
		return false
	}
	n, err := strconv.Atoi(prefix)
	return err == nil && n <= 32 && strconv.Itoa(n) == prefix
}

func parseArgs(args []string) (*options, error) {
	if len(args) < 2 || args[0] != "policy" || (args[1] != "validate" && args[1] != "render" && args[1] != "accept") {
		return nil, errors.New("unknown command")
	}
	o := &options{command: args[1], format: "text", guestHome: "/Users/dev", iface: "bridge100", given: map[string]bool{}}
	values := map[string]*string{
		"--policy-dir": &o.policyDir, "--now": &o.now, "--trusted-keys": &o.trustedKeys, "--format": &o.format, "--target": &o.target,
		"--min-serials": &o.minSerials,
		"--guest-home":  &o.guestHome, "--vm-net": &o.vmNet, "--host-ip": &o.hostIP, "--interface": &o.iface,
	}
	renderOnly := map[string]bool{"--target": true, "--guest-home": true, "--vm-net": true, "--host-ip": true, "--interface": true}
	rest := args[2:]
	var positional []string
	for i := 0; i < len(rest); i++ {
		a := rest[i]
		switch {
		case a == "--no-verify-signature":
			o.noVerify = true
		case values[a] != nil:
			if i+1 >= len(rest) {
				return nil, fmt.Errorf("%s needs a value", a)
			}
			if o.given[a] {
				return nil, fmt.Errorf("%s given twice", a)
			}
			if renderOnly[a] && o.command != "render" {
				return nil, fmt.Errorf("%s is only for policy render", a)
			}
			o.given[a] = true
			i++
			*values[a] = rest[i]
		case strings.HasPrefix(a, "-"):
			return nil, fmt.Errorf("unknown flag %s", a)
		default:
			positional = append(positional, a)
		}
	}
	if len(positional) != 1 {
		return nil, errors.New("exactly one policy file is needed")
	}
	o.file = positional[0]
	if o.format != "text" && o.format != "json" {
		return nil, errors.New("--format must be text or json")
	}
	if o.given["--now"] && !validDate(o.now) {
		return nil, errors.New("--now must be a date, YYYY-MM-DD")
	}
	if o.given["--trusted-keys"] == o.noVerify {
		return nil, errors.New("exactly one of --trusted-keys and --no-verify-signature is needed")
	}
	if o.command == "accept" && !o.given["--min-serials"] {
		return nil, errors.New("policy accept needs --min-serials")
	}
	if !homePattern.MatchString(o.guestHome) {
		return nil, errors.New("--guest-home must be an absolute path")
	}
	if o.command == "render" {
		switch o.target {
		case "nono-agent", "nono-test", "claude", "gw", "vm":
			if o.given["--vm-net"] || o.given["--host-ip"] || o.given["--interface"] {
				return nil, errors.New("--vm-net, --host-ip and --interface are only for --target pf")
			}
		case "pf":
			if !validCIDR(o.vmNet) || !validIPv4(o.hostIP) || !ifacePattern.MatchString(o.iface) {
				return nil, errors.New("--target pf needs a valid --vm-net and --host-ip")
			}
		default:
			return nil, errors.New("--target must be one of nono-agent, nono-test, claude, gw, vm, pf")
		}
	}
	if !o.given["--policy-dir"] {
		o.policyDir = filepath.Dir(o.file)
	}
	if !o.given["--now"] {
		o.now = time.Now().UTC().Format("2006-01-02")
	}
	return o, nil
}

const usage = `usage:
  devfence policy validate [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json] [--min-serials <file>]
                           (--trusted-keys <file> | --no-verify-signature) <file>
  devfence policy accept   --min-serials <file> [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                           (--trusted-keys <file> | --no-verify-signature) <file>
  devfence policy render --target nono-agent|nono-test|claude|gw|vm|pf [--policy-dir <dir>] [--now <YYYY-MM-DD>]
                         [--format text|json] [--min-serials <file>] (--trusted-keys <file> | --no-verify-signature) [--guest-home <path>]
                         [--vm-net <cidr> --host-ip <ipv4> [--interface <name>]] <file>
  devfence gw ... (see spec/gw.md)
  devfence vm up|status|down ... (see spec/vm.md)
  devfence run [--profile agent|test] -- <command>... (see spec/run.md)
  devfence doctor ... <file> (see spec/doctor.md)
  devfence watch --uid <number> ... (see spec/watch.md)
  devfence guard (see spec/run.md)
  devfence audit export ... (see spec/audit.md)
  devfence version
`

// loadDoc parses and schema-checks one file. ok is false when diagnostics were added.
func (c *checker) loadDoc(schema map[string]any, data []byte, fallbackName string) (*doc, bool) {
	value, err := parseYAML(data)
	if err != nil {
		c.add("error", "DF-P002", fallbackName, "", "not valid policy YAML: "+err.Error())
		return nil, false
	}
	name := fallbackName
	if meta, ok := obj(value, "metadata"); ok {
		if n, ok := str(meta, "name"); ok {
			name = n
		}
	}
	failures := schemaFailures(schema, value)
	for _, p := range failures {
		c.add("error", "DF-P001", name, p, "does not match the policy schema")
	}
	if len(failures) > 0 {
		return nil, false
	}
	return newDoc(value), true
}

// evaluate runs policy.md's evaluation order. It returns nil when errors stop it.
func (c *checker) evaluate(o *options) (*effective, error) {
	schemaValue, err := parseYAML([]byte(spec.PolicySchema))
	if err != nil {
		return nil, fmt.Errorf("embedded schema: %w", err)
	}
	schema := schemaValue.(map[string]any)
	data, err := os.ReadFile(o.file)
	if err != nil {
		return nil, err
	}
	top, ok := c.loadDoc(schema, data, "")
	if !ok {
		return nil, nil
	}
	if o.noVerify {
		if top.Env != "development" {
			c.add("error", "DF-S003", top.Name, "", "--no-verify-signature is only allowed for development policies")
		}
	}
	var keys map[string][]byte
	if !o.noVerify {
		if keys, ok = loadTrustedKeys(o.trustedKeys); !ok {
			c.add("error", "DF-S004", "", "", "the trusted keys file cannot be read or is invalid")
		} else {
			c.checkSignature(top.Name, o.file, data, keys)
		}
	}
	if o.given["--min-serials"] {
		if serials, ok := loadSerials(o.minSerials, o.command == "accept"); ok {
			c.serials = serials
		} else {
			c.add("error", "DF-S006", "", "", "the serial record cannot be read or is invalid")
		}
	}
	c.checkSerial(top)
	base, overlay := top, (*doc)(nil)
	if len(top.Extends) > 0 {
		overlay = top
		name := top.Extends[0]
		baseData, err := os.ReadFile(filepath.Join(o.policyDir, name+".yaml"))
		if err != nil {
			c.add("error", "DF-P010", top.Name, "/metadata/extends/0", "baseline "+name+" not found")
			return nil, nil
		}
		if base, ok = c.loadDoc(schema, baseData, name); !ok {
			return nil, nil
		}
		if keys != nil {
			c.checkSignature(base.Name, filepath.Join(o.policyDir, name+".yaml"), baseData, keys)
		}
		c.checkSerial(base)
		stop := false
		if base.Name != name {
			c.add("error", "DF-P013", top.Name, "/metadata/extends/0", "baseline file name and metadata.name differ")
			stop = true
		}
		if len(base.Extends) > 0 {
			c.add("error", "DF-P012", top.Name, "/metadata/extends/0", "the baseline itself has extends")
			stop = true
		}
		if stop {
			return nil, nil
		}
	}
	before := c.errorCount()
	c.ownChecks(base, nil)
	if overlay != nil {
		if c.errorCount() > before {
			return nil, nil
		}
		c.ownChecks(overlay, base)
		c.overlayChecks(overlay, base)
	}
	if c.errorCount() > before {
		return nil, nil
	}
	eff := c.resolve(overlay, base, o.now)
	if o.command == "render" && o.target == "vm" && overlay == nil {
		for i, s := range base.Shares {
			if !s.HasHost {
				c.add("error", "DF-P035", base.Name, idx("/filesystem/shares", i, ""), "share has no hostPath")
			}
		}
	}
	if c.errorCount() > 0 {
		return nil, nil
	}
	return eff, nil
}

func (c *checker) report(w io.Writer, format string) int {
	sort.Slice(c.diags, func(i, j int) bool {
		a, b := c.diags[i], c.diags[j]
		if a.Policy != b.Policy {
			return a.Policy < b.Policy
		}
		if a.Pointer != b.Pointer {
			return a.Pointer < b.Pointer
		}
		return a.Code < b.Code
	})
	policyErrors, signatureErrors := false, false
	for i, d := range c.diags {
		if i > 0 {
			p := c.diags[i-1]
			if p.Policy == d.Policy && p.Pointer == d.Pointer && p.Code == d.Code {
				continue
			}
		}
		if d.Severity == "error" {
			if strings.HasPrefix(d.Code, "DF-S") {
				signatureErrors = true
			} else {
				policyErrors = true
			}
		}
		if format == "json" {
			var b strings.Builder
			b.WriteString(`{"severity":`)
			quoteJSON(&b, d.Severity)
			b.WriteString(`,"code":`)
			quoteJSON(&b, d.Code)
			b.WriteString(`,"policy":`)
			quoteJSON(&b, d.Policy)
			b.WriteString(`,"pointer":`)
			quoteJSON(&b, d.Pointer)
			b.WriteString(`,"message":`)
			quoteJSON(&b, d.Message)
			b.WriteString("}\n")
			io.WriteString(w, b.String())
		} else {
			fmt.Fprintf(w, "%s %s %s#%s: %s\n", d.Severity, d.Code, d.Policy, d.Pointer, d.Message)
		}
	}
	switch {
	case policyErrors:
		return exitPolicy
	case signatureErrors:
		return exitSignature
	}
	return exitOK
}

// Main runs the command line and returns the exit code.
func Main(args []string, stdout, stderr io.Writer) int {
	if len(args) == 1 && args[0] == "version" {
		fmt.Fprintf(stdout, "devfence %s\n", Version)
		return exitOK
	}
	if len(args) > 0 && args[0] == "gw" {
		return gwMain(args[1:], stdout, stderr)
	}
	if len(args) > 0 && args[0] == "vm" {
		return vmMain(args[1:], stdout, stderr)
	}
	if len(args) > 0 && args[0] == "audit" {
		return auditMain(args[1:], stdout, stderr)
	}
	if len(args) > 0 && args[0] == "watch" {
		return watchMain(args[1:], stdout, stderr)
	}
	if len(args) > 0 && args[0] == "guard" {
		return guardMain(args[1:], stderr)
	}
	if len(args) > 0 && args[0] == "doctor" {
		return doctorMain(args[1:], stdout, stderr)
	}
	if len(args) > 0 && args[0] == "run" {
		return runMain(args[1:], stdout, stderr)
	}
	o, err := parseArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n%s", err, usage)
		return exitUsage
	}
	c := &checker{}
	eff, err := c.evaluate(o)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) || errors.As(err, new(*fs.PathError)) {
			fmt.Fprintf(stderr, "devfence: cannot read %s\n", o.file)
			return exitIO
		}
		fmt.Fprintf(stderr, "devfence: internal error: %v\n", err)
		return exitInternal
	}
	code := c.report(stderr, o.format)
	if code == exitOK && eff != nil && o.command == "accept" {
		if err := c.writeSerials(o.minSerials); err != nil {
			fmt.Fprintf(stderr, "devfence: cannot write %s: %v\n", o.minSerials, err)
			return exitIO
		}
	}
	if code != exitOK || eff == nil || o.command != "render" {
		return code
	}
	var out string
	switch o.target {
	case "nono-agent":
		out = renderNono(eff, "agent", o.guestHome)
	case "nono-test":
		out = renderNono(eff, "test", o.guestHome)
	case "claude":
		out = renderClaude(eff)
	case "gw":
		out = renderGateway(eff)
	case "vm":
		out = renderVM(eff)
	case "pf":
		out = renderPF(eff, o.vmNet, o.hostIP, o.iface)
	}
	io.WriteString(stdout, out)
	return exitOK
}
