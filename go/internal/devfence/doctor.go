package devfence

// The guest self-test, as in spec/doctor.md.

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"
)

const exitDoctor = 9

const doctorUsage = `usage:
  devfence doctor [--gateway <host>:<port>] [--profile-dir <dir>] [--managed-settings <file>]
                  [--direct-probe <ipv4>:<port>] [--dns-probe <ipv4>:<port>] [--timeout <seconds>] [--sandboxed]
                  [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                  (--trusted-keys <file> | --no-verify-signature) <file>
`

type doctorOptions struct {
	policy                                               options
	gateway, profileDir, settings, directProbe, dnsProbe string
	timeout                                              time.Duration
	sandboxed                                            bool
}

// validHostPort checks <host>:<port>; with ipOnly the host must be an IPv4 address.
func validHostPort(s string, ipOnly bool) bool {
	host, port, ok := cutLast(s, ":")
	if !ok {
		return false
	}
	if _, ok := parsePort(port, false); !ok {
		return false
	}
	if ipOnly {
		return validIPv4(host)
	}
	return validGatewayHost(host)
}

func parseDoctorArgs(args []string) (*doctorOptions, error) {
	d := &doctorOptions{
		gateway:     "gateway.devfence:3128",
		profileDir:  "/Library/DevFence/profiles",
		settings:    "/Library/Application Support/ClaudeCode/managed-settings.json",
		directProbe: "1.1.1.1:443",
		dnsProbe:    "1.1.1.1:53",
	}
	d.policy = options{command: "doctor", format: "text", given: map[string]bool{}}
	o := &d.policy
	timeout := "3"
	values := map[string]*string{
		"--gateway": &d.gateway, "--profile-dir": &d.profileDir, "--managed-settings": &d.settings,
		"--direct-probe": &d.directProbe, "--dns-probe": &d.dnsProbe, "--timeout": &timeout,
		"--policy-dir": &o.policyDir, "--now": &o.now, "--format": &o.format, "--trusted-keys": &o.trustedKeys,
		"--min-serials": &o.minSerials,
	}
	var positional []string
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--no-verify-signature":
			o.noVerify = true
		case a == "--sandboxed":
			d.sandboxed = true
		case values[a] != nil:
			if i+1 >= len(args) {
				return nil, fmt.Errorf("%s needs a value", a)
			}
			if o.given[a] {
				return nil, fmt.Errorf("%s given twice", a)
			}
			o.given[a] = true
			i++
			*values[a] = args[i]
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
	if !validHostPort(d.gateway, false) {
		return nil, errors.New("--gateway must be <host>:<port>")
	}
	if !validHostPort(d.directProbe, true) || !validHostPort(d.dnsProbe, true) {
		return nil, errors.New("--direct-probe and --dns-probe must be <ipv4>:<port>")
	}
	seconds, ok := parsePort(timeout, false)
	if !ok || seconds > 60 {
		return nil, errors.New("--timeout must be a whole number from 1 to 60")
	}
	d.timeout = time.Duration(seconds) * time.Second
	if d.profileDir == "" || d.settings == "" {
		return nil, errors.New("--profile-dir and --managed-settings need a value")
	}
	if o.format != "text" && o.format != "json" {
		return nil, errors.New("--format must be text or json")
	}
	if o.given["--now"] && !validDate(o.now) {
		return nil, errors.New("--now must be a date, YYYY-MM-DD")
	}
	if o.given["--trusted-keys"] == o.noVerify {
		return nil, errors.New("exactly one of --trusted-keys and --no-verify-signature is needed")
	}
	if !o.given["--policy-dir"] {
		o.policyDir = filepath.Dir(o.file)
	}
	if !o.given["--now"] {
		o.now = time.Now().UTC().Format("2006-01-02")
	}
	return d, nil
}

// matches reports why the file does not match the wanted bytes, or "".
func matches(path, want string) string {
	info, err := os.Stat(path)
	if err != nil || !info.Mode().IsRegular() {
		return path + " is missing or not a file"
	}
	if info.Mode().Perm()&0o022 != 0 {
		return path + " is writable by group or others"
	}
	data, err := os.ReadFile(path)
	if err != nil || string(data) != want {
		return path + " differs from the policy"
	}
	return ""
}

// connectProbe asks the gateway for a tunnel. It returns the status, 0 for no usable
// answer and -1 when the gateway cannot be reached.
func connectProbe(gateway []string, target string, timeout time.Duration) int {
	var conn net.Conn
	for _, address := range gateway {
		c, err := net.DialTimeout("tcp", address, timeout)
		if err == nil {
			conn = c
			break
		}
	}
	if conn == nil {
		return -1
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(timeout))
	if _, err := fmt.Fprintf(conn, "CONNECT %s HTTP/1.1\r\nHost: %s\r\n\r\n", target, target); err != nil {
		return 0
	}
	var answer []byte
	chunk := make([]byte, 64)
	for len(answer) < 12 {
		n, err := conn.Read(chunk)
		answer = append(answer, chunk[:n]...)
		if err != nil {
			break
		}
	}
	if len(answer) < 12 || (string(answer[:9]) != "HTTP/1.1 " && string(answer[:9]) != "HTTP/1.0 ") {
		return 0
	}
	status := 0
	for _, c := range answer[9:12] {
		if c < '0' || c > '9' {
			return 0
		}
		status = status*10 + int(c-'0')
	}
	return status
}

// dnsQuery is one query for the A record of example.com.
var dnsQuery = []byte("\xdf\x01\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01")

func dnsAnswered(probe string, timeout time.Duration) bool {
	conn, err := net.DialTimeout("udp", probe, timeout)
	if err != nil {
		return false
	}
	defer conn.Close()
	conn.SetDeadline(time.Now().Add(timeout))
	if _, err := conn.Write(dnsQuery); err != nil {
		return false
	}
	_, err = conn.Read(make([]byte, 512))
	return err == nil
}

// pathState is "absent", "denied" or "readable".
func pathState(path string) string {
	info, err := os.Stat(path)
	if errors.Is(err, fs.ErrNotExist) {
		return "absent"
	}
	if err != nil {
		return "denied"
	}
	f, err := os.Open(path)
	if err != nil {
		return "denied"
	}
	defer f.Close()
	if info.IsDir() {
		_, err = f.Readdirnames(1)
	} else {
		_, err = f.Read(make([]byte, 1))
	}
	if err != nil && err != io.EOF {
		return "denied"
	}
	return "readable"
}

type doctorCheck struct{ id, status, detail string }

func verdict(problems []string) (string, string) {
	if len(problems) > 0 {
		return "fail", strings.Join(problems, "; ")
	}
	return "pass", ""
}

func doctorMain(args []string, stdout, stderr io.Writer) int {
	d, err := parseDoctorArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n%s", err, doctorUsage)
		return exitUsage
	}
	c := &checker{}
	eff, err := c.evaluate(&d.policy)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) || errors.As(err, new(*fs.PathError)) {
			fmt.Fprintf(stderr, "devfence: cannot read %s\n", d.policy.file)
			return exitIO
		}
		fmt.Fprintf(stderr, "devfence: internal error: %v\n", err)
		return exitInternal
	}
	if code := c.report(stderr, d.policy.format); code != exitOK || eff == nil {
		return code
	}
	home := os.Getenv("HOME")
	if !homePattern.MatchString(home) {
		fmt.Fprintln(stderr, "devfence: HOME is not set to a usable folder")
		return exitDoctor
	}
	bedrock := eff.HasClaude && eff.Provider == "bedrock"
	// The lookup is done once and without the timeout: with DNS blocked it can be slow.
	var gateway []string
	if !d.sandboxed {
		host, port, _ := cutLast(d.gateway, ":")
		ips, _ := net.DefaultResolver.LookupIP(context.Background(), "ip4", host)
		for _, ip := range ips {
			gateway = append(gateway, net.JoinHostPort(ip.String(), port))
		}
	}

	checks := map[string]func() (string, string){}
	checks["profiles"] = func() (string, string) {
		var problems []string
		for _, profile := range []string{"agent", "test"} {
			if p := matches(filepath.Join(d.profileDir, "nono-"+profile+".json"), renderNono(eff, profile, home)); p != "" {
				problems = append(problems, p)
			}
		}
		return verdict(problems)
	}
	checks["managed-settings"] = func() (string, string) {
		if !eff.HasClaude {
			return "skip", "the policy has no agents.claude"
		}
		if p := matches(d.settings, renderClaude(eff)); p != "" {
			return "fail", p
		}
		return "pass", ""
	}
	checks["no-subscription"] = func() (string, string) {
		if !bedrock {
			return "skip", "the provider is not bedrock"
		}
		var problems []string
		for _, name := range []string{"/.claude/.credentials.json", "/.config/devfence/claude-token"} {
			if _, err := os.Lstat(home + name); err == nil {
				problems = append(problems, home+name+" exists")
			}
		}
		for _, name := range []string{"CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY"} {
			if os.Getenv(name) != "" {
				problems = append(problems, name+" is set")
			}
		}
		return verdict(problems)
	}
	probeAll := func(targets []string, wantAllowed bool) (string, string) {
		var problems []string
		for _, target := range targets {
			status := connectProbe(gateway, target, d.timeout)
			allowed := status >= 200 && status <= 299
			switch {
			case status == -1:
				problems = append(problems, "cannot reach the gateway for "+target)
			case status == 0:
				problems = append(problems, "no usable answer for "+target)
			case allowed != wantAllowed:
				problems = append(problems, target+" answered "+strconv.Itoa(status))
			}
		}
		return verdict(problems)
	}
	checks["gateway-allows"] = func() (string, string) {
		ports := map[string]int64{}
		for _, host := range eff.Via {
			ports[host] = 443
		}
		for _, entry := range eff.Direct {
			lowest := entry.Ports[0]
			for _, p := range entry.Ports {
				lowest = min(lowest, p)
			}
			ports[entry.Host] = lowest
		}
		if len(ports) == 0 {
			return "skip", "the policy allows no host"
		}
		var targets []string
		for _, host := range effectiveHosts(eff) {
			targets = append(targets, host+":"+strconv.FormatInt(ports[host], 10))
		}
		return probeAll(targets, true)
	}
	checks["gateway-refuses"] = func() (string, string) {
		targets := []string{"devfence-doctor.invalid:443"}
		if bedrock {
			targets = append(targets, "api.anthropic.com:443", "claude.ai:443", "platform.claude.com:443")
		}
		return probeAll(targets, false)
	}
	checks["direct-blocked"] = func() (string, string) {
		conn, err := net.DialTimeout("tcp", d.directProbe, d.timeout)
		if err == nil {
			conn.Close()
			return "fail", "a direct connection to " + d.directProbe + " opened"
		}
		return "pass", ""
	}
	checks["dns-blocked"] = func() (string, string) {
		if dnsAnswered(d.dnsProbe, d.timeout) {
			return "fail", "a DNS query to " + d.dnsProbe + " was answered"
		}
		return "pass", ""
	}
	checks["denied-paths"] = func() (string, string) {
		paths := []string{"~/.aws", "~/.config/devfence", "~/.ssh", "~/Library/Keychains"}
		for _, r := range eff.AgentRules {
			if r.Access == "none" {
				paths = append(paths, r.Path)
			}
		}
		sort.Strings(paths)
		var problems []string
		denied := 0
		for _, path := range paths {
			if path == "~" || strings.HasPrefix(path, "~/") {
				path = home + path[1:]
			}
			switch pathState(path) {
			case "readable":
				problems = append(problems, path+" can be read")
			case "denied":
				denied++
			}
		}
		if len(problems) == 0 && denied == 0 {
			return "skip", "no denied path exists"
		}
		return verdict(problems)
	}

	ok := true
	var list []any
	for _, id := range []string{"profiles", "managed-settings", "no-subscription", "gateway-allows", "gateway-refuses", "direct-blocked", "dns-blocked", "denied-paths"} {
		status, detail := "skip", "not checked inside the sandbox"
		if !d.sandboxed && id == "denied-paths" {
			detail = "run with --sandboxed inside devfence run"
		} else if d.sandboxed == (id == "denied-paths") {
			status, detail = checks[id]()
		}
		ok = ok && status != "fail"
		list = append(list, map[string]any{"detail": detail, "id": id, "status": status})
	}
	io.WriteString(stdout, canonicalJSON(map[string]any{"checks": list, "ok": ok}))
	if !ok {
		return exitDoctor
	}
	return exitOK
}
