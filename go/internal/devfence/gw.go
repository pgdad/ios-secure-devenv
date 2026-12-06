package devfence

// The gateway of spec/gw.md.

import (
	"bytes"
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	exitGateway    = 6
	maxHead        = 8192
	connectTimeout = 10 * time.Second
)

const gwUsage = `usage:
  devfence gw --listen <ipv4>[:<port>] [--allow-from <cidr>] [--connect-to <host>:<port>=<ipv4>:<port>]...
              [--head-timeout <seconds>] [--idle-timeout <seconds>] [--upstream-auth-helper <path>] [--upstream-ca <pem>]
              [--upstream-cert <pem> --upstream-key <pem>] [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
              (--trusted-keys <file> | --no-verify-signature) <file>
`

type gwOptions struct {
	policy                                options
	listen                                string
	allowFrom                             *net.IPNet
	connectTo                             map[string]string
	headTimeout                           time.Duration
	idleTimeout                           time.Duration
	fixedNow                              bool
	helper                                string
	upstreamCA, upstreamCert, upstreamKey string
}

// parsePort accepts 1 to 5 digits without a leading zero; zero itself only when allowed.
func parsePort(s string, zeroOK bool) (int, bool) {
	if len(s) < 1 || len(s) > 5 {
		return 0, false
	}
	for _, c := range []byte(s) {
		if c < '0' || c > '9' {
			return 0, false
		}
	}
	if s == "0" {
		return 0, zeroOK
	}
	n, _ := strconv.Atoi(s)
	return n, s[0] != '0' && n <= 65535
}

func validGatewayHost(s string) bool {
	if len(s) < 1 || len(s) > 253 {
		return false
	}
	for _, c := range []byte(s) {
		if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '.' || c == '-') {
			return false
		}
	}
	return true
}

func parseGwArgs(args []string) (*gwOptions, error) {
	g := &gwOptions{connectTo: map[string]string{}, headTimeout: 10 * time.Second, idleTimeout: 900 * time.Second}
	g.policy = options{command: "gw", format: "text", given: map[string]bool{}}
	o := &g.policy
	var listen, allowFrom, headTimeout, idleTimeout string
	single := map[string]*string{
		"--policy-dir": &o.policyDir, "--now": &o.now, "--format": &o.format, "--trusted-keys": &o.trustedKeys,
		"--min-serials": &o.minSerials,
		"--listen":      &listen, "--allow-from": &allowFrom, "--head-timeout": &headTimeout, "--idle-timeout": &idleTimeout,
		"--upstream-auth-helper": &g.helper, "--upstream-ca": &g.upstreamCA, "--upstream-cert": &g.upstreamCert, "--upstream-key": &g.upstreamKey,
	}
	var positional []string
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--no-verify-signature":
			o.noVerify = true
		case a == "--connect-to" || single[a] != nil:
			if i+1 >= len(args) {
				return nil, fmt.Errorf("%s needs a value", a)
			}
			i++
			if a == "--connect-to" {
				from, to, ok := strings.Cut(args[i], "=")
				host, port, ok2 := cutLast(from, ":")
				ip, toPort, ok3 := cutLast(to, ":")
				_, portOK := parsePort(port, false)
				_, toPortOK := parsePort(toPort, false)
				if !ok || !ok2 || !ok3 || !validGatewayHost(host) || host != strings.ToLower(host) || !portOK || !validIPv4(ip) || !toPortOK {
					return nil, errors.New("--connect-to must be <host>:<port>=<ipv4>:<port>")
				}
				if _, dup := g.connectTo[from]; dup {
					return nil, fmt.Errorf("--connect-to given twice for %s", from)
				}
				g.connectTo[from] = to
				continue
			}
			if o.given[a] {
				return nil, fmt.Errorf("%s given twice", a)
			}
			o.given[a] = true
			*single[a] = args[i]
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
	if !o.given["--listen"] {
		return nil, errors.New("--listen is needed")
	}
	ip, port, hasPort := strings.Cut(listen, ":")
	if !hasPort {
		port = strconv.Itoa(gatewayPort)
	}
	if _, ok := parsePort(port, true); !ok || !validIPv4(ip) {
		return nil, errors.New("--listen must be <ipv4>[:<port>]")
	}
	g.listen = ip + ":" + port
	if o.given["--allow-from"] {
		if !validCIDR(allowFrom) {
			return nil, errors.New("--allow-from must be a network, <ipv4>/<bits>")
		}
		_, network, err := net.ParseCIDR(allowFrom)
		if err != nil {
			return nil, errors.New("--allow-from must be a network, <ipv4>/<bits>")
		}
		g.allowFrom = network
	}
	if o.given["--head-timeout"] {
		n, ok := parsePort(headTimeout, false)
		if !ok || n > 300 {
			return nil, errors.New("--head-timeout must be 1 to 300 seconds")
		}
		g.headTimeout = time.Duration(n) * time.Second
	}
	if o.given["--idle-timeout"] {
		n, ok := parsePort(idleTimeout, false)
		if !ok {
			return nil, errors.New("--idle-timeout must be 1 to 65535 seconds")
		}
		g.idleTimeout = time.Duration(n) * time.Second
	}
	for flag, value := range map[string]string{"--upstream-auth-helper": g.helper, "--upstream-ca": g.upstreamCA, "--upstream-cert": g.upstreamCert, "--upstream-key": g.upstreamKey} {
		if o.given[flag] && !strings.HasPrefix(value, "/") {
			return nil, fmt.Errorf("%s must be an absolute path", flag)
		}
	}
	if o.given["--upstream-cert"] != o.given["--upstream-key"] {
		return nil, errors.New("--upstream-cert and --upstream-key go together")
	}
	if !o.given["--policy-dir"] {
		o.policyDir = filepath.Dir(o.file)
	}
	g.fixedNow = o.given["--now"]
	if !g.fixedNow {
		o.now = time.Now().UTC().Format("2006-01-02")
	}
	return g, nil
}

func cutLast(s, sep string) (string, string, bool) {
	i := strings.LastIndex(s, sep)
	if i < 0 {
		return s, "", false
	}
	return s[:i], s[i+len(sep):], true
}

type gateway struct {
	opts     *gwOptions
	via      map[string]bool
	direct   map[string]direct
	upstream string      // host:port, or empty
	authType string      // kerberos or basic-from-keychain when the helper is needed, else empty
	tls      *tls.Config // for an https identity proxy, else nil
	out      io.Writer
	mu       sync.Mutex
}

type field struct {
	key   string
	value any // string or int64
}

func (g *gateway) log(event string, fields ...field) {
	var b strings.Builder
	b.WriteString(`{"time":`)
	quoteJSON(&b, time.Now().UTC().Format("2006-01-02T15:04:05Z"))
	b.WriteString(`,"event":`)
	quoteJSON(&b, event)
	for _, f := range fields {
		b.WriteByte(',')
		quoteJSON(&b, f.key)
		b.WriteByte(':')
		switch v := f.value.(type) {
		case string:
			quoteJSON(&b, v)
		case int64:
			b.WriteString(strconv.FormatInt(v, 10))
		}
	}
	b.WriteString("}\n")
	g.mu.Lock()
	io.WriteString(g.out, b.String())
	g.mu.Unlock()
}

var errHeadTimeout = errors.New("head timeout")

// readHead reads up to the first blank line. It returns the head and any bytes after it.
func readHead(conn net.Conn, timeout time.Duration) (head, rest []byte, err error) {
	conn.SetReadDeadline(time.Now().Add(timeout))
	defer conn.SetReadDeadline(time.Time{})
	buf := make([]byte, 0, maxHead)
	for {
		if i := bytes.Index(buf, []byte("\r\n\r\n")); i >= 0 {
			return buf[:i+4], buf[i+4:], nil
		}
		if len(buf) == maxHead {
			return nil, nil, errors.New("head too large")
		}
		n, err := conn.Read(buf[len(buf):maxHead])
		buf = buf[:len(buf)+n]
		if err != nil && n == 0 {
			var ne net.Error
			if errors.As(err, &ne) && ne.Timeout() {
				return nil, nil, errHeadTimeout
			}
			return nil, nil, err
		}
	}
}

// firstLine gives the parts of a head's first line, or nothing when it holds a byte
// outside 0x20 to 0x7E.
func firstLine(head []byte) []string {
	line, _, _ := bytes.Cut(head, []byte("\r\n"))
	for _, c := range line {
		if c < 0x20 || c > 0x7e {
			return nil
		}
	}
	return strings.Split(string(line), " ")
}

var statusText = map[int]string{400: "Bad Request", 403: "Forbidden", 405: "Method Not Allowed", 408: "Request Timeout", 502: "Bad Gateway"}

func (g *gateway) dial(hostPort string) (net.Conn, error) {
	address := hostPort
	if to, ok := g.opts.connectTo[hostPort]; ok {
		address = to
	}
	return net.DialTimeout("tcp", address, connectTimeout)
}

const (
	helperTimeout = 10 * time.Second
	maxCredential = 16384
)

// validCredential checks a helper's output and returns the credential.
func validCredential(out []byte, authType string) (string, bool) {
	prefix := "Basic "
	if authType == "kerberos" {
		prefix = "Negotiate "
	}
	out = bytes.TrimSuffix(out, []byte("\n"))
	if len(out) <= len(prefix) || len(out) > maxCredential || !bytes.HasPrefix(out, []byte(prefix)) {
		return "", false
	}
	for _, c := range out {
		if c < 0x20 || c > 0x7e {
			return "", false
		}
	}
	return string(out), true
}

// credential runs the helper for one upstream connection.
func (g *gateway) credential() (string, bool) {
	ctx, cancel := context.WithTimeout(context.Background(), helperTimeout)
	defer cancel()
	cmd := exec.CommandContext(ctx, g.opts.helper, g.authType, g.upstream)
	cmd.Stderr = os.Stderr
	cmd.WaitDelay = time.Second
	out, err := cmd.Output()
	if err != nil {
		return "", false
	}
	return validCredential(out, g.authType)
}

// activityReader notes the time of every read that brought bytes.
type activityReader struct {
	r    io.Reader
	last *atomic.Int64
}

func (a activityReader) Read(p []byte) (int, error) {
	n, err := a.r.Read(p)
	if n > 0 {
		a.last.Store(time.Now().UnixNano())
	}
	return n, err
}

func closeWrite(c net.Conn) {
	if t, ok := c.(*tls.Conn); ok {
		t.CloseWrite()
		c = t.NetConn()
	}
	if t, ok := c.(*net.TCPConn); ok {
		t.CloseWrite()
	}
}

// upstreamTLS builds the TLS settings for an https identity proxy.
func upstreamTLS(opts *gwOptions, host string, clientCert bool) (*tls.Config, error) {
	pem, err := os.ReadFile(opts.upstreamCA)
	if err != nil {
		return nil, err
	}
	config := &tls.Config{RootCAs: x509.NewCertPool(), ServerName: host, MinVersion: tls.VersionTLS12}
	if !config.RootCAs.AppendCertsFromPEM(pem) {
		return nil, errors.New("no certificate in " + opts.upstreamCA)
	}
	if clientCert {
		pair, err := tls.LoadX509KeyPair(opts.upstreamCert, opts.upstreamKey)
		if err != nil {
			return nil, err
		}
		config.Certificates = []tls.Certificate{pair}
	}
	return config, nil
}

var forwardMethods = map[string]bool{"GET": true, "HEAD": true, "POST": true, "PUT": true, "PATCH": true, "DELETE": true, "OPTIONS": true}

var droppedHeaders = map[string]bool{"host": true, "connection": true, "proxy-connection": true, "proxy-authorization": true, "keep-alive": true}

func asciiLower(b []byte) string {
	out := make([]byte, len(b))
	for i, c := range b {
		if c >= 'A' && c <= 'Z' {
			c += 'a' - 'A'
		}
		out[i] = c
	}
	return string(out)
}

// forwardHead builds the head sent to the target of a forward. ok is false when a
// header line is malformed.
func forwardHead(head []byte, requestLine, hostHeader string) ([]byte, bool) {
	lines := bytes.Split(head[:len(head)-4], []byte("\r\n"))
	var b bytes.Buffer
	b.WriteString(requestLine + "\r\nHost: " + hostHeader + "\r\n")
	for _, line := range lines[1:] {
		colon := bytes.IndexByte(line, ':')
		if colon < 1 || bytes.ContainsAny(line, "\r\n") {
			return nil, false
		}
		if droppedHeaders[asciiLower(line[:colon])] {
			continue
		}
		b.Write(line)
		b.WriteString("\r\n")
	}
	b.WriteString("Connection: close\r\n\r\n")
	return b.Bytes(), true
}

func (g *gateway) handle(id int64, client net.Conn) {
	defer client.Close()
	clientIP := client.RemoteAddr().(*net.TCPAddr).IP
	method, host, port, route := "", "", int64(0), ""
	finish := func(decision, reason string, status int) {
		g.log("connect", field{"id", id}, field{"client", clientIP.String()}, field{"method", method}, field{"host", host},
			field{"port", port}, field{"decision", decision}, field{"route", route}, field{"reason", reason})
		if status != 0 {
			fmt.Fprintf(client, "HTTP/1.1 %d %s\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", status, statusText[status])
		}
	}
	if g.opts.allowFrom != nil && !g.opts.allowFrom.Contains(clientIP) {
		finish("deny", "client", 0)
		return
	}
	head, early, err := readHead(client, g.opts.headTimeout)
	if err == errHeadTimeout {
		finish("deny", "timeout", 408)
		return
	}
	if err != nil {
		finish("deny", "bad-request", 400)
		return
	}
	parts := firstLine(head)
	if len(parts) != 3 || parts[0] == "" || parts[1] == "" || (parts[2] != "HTTP/1.1" && parts[2] != "HTTP/1.0") {
		finish("deny", "bad-request", 400)
		return
	}
	forward := forwardMethods[parts[0]]
	if parts[0] != "CONNECT" && !forward {
		finish("deny", "method", 405)
		return
	}
	method = parts[0]
	var rawHost, rawPort, path string
	ok := false
	if forward {
		var rest string
		if rest, ok = strings.CutPrefix(parts[1], "http://"); ok {
			end := strings.IndexAny(rest, "/?")
			if end < 0 {
				end = len(rest)
			}
			path = rest[end:]
			if !strings.HasPrefix(path, "/") {
				path = "/" + path
			}
			var hasPort bool
			if rawHost, rawPort, hasPort = cutLast(rest[:end], ":"); !hasPort {
				rawPort = "80"
			}
		}
	} else {
		rawHost, rawPort, ok = cutLast(parts[1], ":")
	}
	portNumber, portOK := parsePort(rawPort, false)
	if !ok || !validGatewayHost(rawHost) || !portOK {
		finish("deny", "bad-request", 400)
		return
	}
	lowerHost := strings.ToLower(rawHost)
	target := lowerHost + ":" + rawPort
	if forward {
		hostHeader := target
		if portNumber == 80 {
			hostHeader = lowerHost
		}
		newHead, ok := forwardHead(head, method+" "+path+" "+parts[2], hostHeader)
		if !ok {
			finish("deny", "bad-request", 400)
			return
		}
		head = newHead
	}
	host, port = lowerHost, int64(portNumber)
	if g.via[host] {
		if port != 443 {
			finish("deny", "port", 403)
			return
		}
		route = "direct"
		if g.upstream != "" {
			route = "proxy"
		}
	} else if entry, ok := g.direct[host]; ok {
		today := g.opts.policy.now
		if !g.opts.fixedNow {
			today = time.Now().UTC().Format("2006-01-02")
		}
		if entry.Expires < today {
			finish("deny", "host", 403)
			return
		}
		found := false
		for _, p := range entry.Ports {
			found = found || p == port
		}
		if !found {
			finish("deny", "port", 403)
			return
		}
		route = "direct"
	} else {
		finish("deny", "host", 403)
		return
	}
	var server net.Conn
	var late []byte
	if route == "direct" {
		if server, err = g.dial(target); err != nil {
			finish("error", "connect-failed", 502)
			return
		}
		defer server.Close()
	} else {
		authLine := ""
		if g.authType != "" {
			value, ok := g.credential()
			if !ok {
				finish("error", "upstream-auth", 502)
				return
			}
			authLine = "Proxy-Authorization: " + value + "\r\n"
		}
		if server, err = g.dial(g.upstream); err != nil {
			finish("error", "upstream-unreachable", 502)
			return
		}
		defer server.Close()
		if g.tls != nil {
			secured := tls.Client(server, g.tls)
			ctx, cancel := context.WithTimeout(context.Background(), connectTimeout)
			err = secured.HandshakeContext(ctx)
			cancel()
			if err != nil {
				finish("error", "upstream-tls", 502)
				return
			}
			server = secured
		}
		var answer []byte
		_, err = fmt.Fprintf(server, "CONNECT %s HTTP/1.1\r\nHost: %s\r\n%s\r\n", target, target, authLine)
		if err == nil {
			answer, late, err = readHead(server, g.opts.headTimeout)
		}
		if err != nil {
			finish("error", "upstream-refused", 502)
			return
		}
		if status := firstLine(answer); len(status) < 2 || len(status[1]) != 3 || status[1][0] != '2' {
			if len(status) >= 2 && status[1] == "407" {
				finish("error", "upstream-auth", 502)
			} else {
				finish("error", "upstream-refused", 502)
			}
			return
		}
	}
	finish("allow", "ok", 0)
	// A forward sends its new head to the target; a tunnel answers the client.
	var err2 error
	if forward {
		_, err2 = server.Write(head)
	} else {
		_, err2 = io.WriteString(client, "HTTP/1.1 200 Connection established\r\n\r\n")
	}
	if err2 != nil {
		g.log("close", field{"id", id}, field{"bytesUp", int64(0)}, field{"bytesDown", int64(0)}, field{"reason", "end"})
		return
	}
	// Idle timeout: when neither side has sent a byte for that long, both connections are
	// ended, which ends the two copies below.
	var last atomic.Int64
	var idle atomic.Bool
	last.Store(time.Now().UnixNano())
	stop := make(chan struct{})
	go func() {
		for {
			wait := g.opts.idleTimeout - time.Since(time.Unix(0, last.Load()))
			if wait <= 0 {
				idle.Store(true)
				client.SetDeadline(time.Now())
				server.SetDeadline(time.Now())
				return
			}
			select {
			case <-stop:
				return
			case <-time.After(wait):
			}
		}
	}()
	var up, down int64
	done := make(chan struct{})
	go func() {
		n, err := server.Write(early)
		up = int64(n)
		if err == nil {
			copied, _ := io.Copy(server, activityReader{client, &last})
			up += copied
		}
		closeWrite(server)
		close(done)
	}()
	n, err := client.Write(late)
	down = int64(n)
	if err == nil {
		copied, _ := io.Copy(client, activityReader{server, &last})
		down += copied
	}
	closeWrite(client)
	<-done
	close(stop)
	reason := "end"
	if idle.Load() {
		reason = "idle"
	}
	g.log("close", field{"id", id}, field{"bytesUp", up}, field{"bytesDown", down}, field{"reason", reason})
}

func gwMain(args []string, stdout, stderr io.Writer) int {
	opts, err := parseGwArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n%s", err, gwUsage)
		return exitUsage
	}
	c := &checker{}
	eff, err := c.evaluate(&opts.policy)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) || errors.As(err, new(*fs.PathError)) {
			fmt.Fprintf(stderr, "devfence: cannot read %s\n", opts.policy.file)
			return exitIO
		}
		fmt.Fprintf(stderr, "devfence: internal error: %v\n", err)
		return exitInternal
	}
	if code := c.report(stderr, opts.policy.format); code != exitOK || eff == nil {
		return code
	}
	g := &gateway{opts: opts, via: map[string]bool{}, direct: map[string]direct{}, out: stdout}
	for _, h := range eff.Via {
		g.via[h] = true
	}
	for _, d := range eff.Direct {
		g.direct[d.Host] = d
	}
	if eff.HasProxy {
		rest, secure := strings.CutPrefix(eff.ProxyURL, "https://")
		if !secure {
			rest = strings.TrimPrefix(eff.ProxyURL, "http://")
		}
		host := rest
		if i := strings.Index(rest, ":"); i >= 0 {
			host = rest[:i]
		} else if secure {
			rest += ":443"
		} else {
			rest += ":80"
		}
		g.upstream = rest
		mtls := eff.AuthType == "mtls"
		if mtls && (!secure || opts.upstreamCert == "") {
			fmt.Fprintln(stderr, "devfence: auth type mtls needs an https identity proxy, --upstream-cert and --upstream-key")
			return exitGateway
		}
		if secure {
			if opts.upstreamCA == "" {
				fmt.Fprintln(stderr, "devfence: an https identity proxy needs --upstream-ca")
				return exitGateway
			}
			if g.tls, err = upstreamTLS(opts, host, mtls); err != nil {
				fmt.Fprintf(stderr, "devfence: cannot set up TLS to the identity proxy: %v\n", err)
				return exitGateway
			}
		}
		if eff.AuthType == "kerberos" || eff.AuthType == "basic-from-keychain" {
			if info, err := os.Stat(opts.helper); opts.helper == "" || err != nil || !info.Mode().IsRegular() {
				fmt.Fprintf(stderr, "devfence: auth type %s needs --upstream-auth-helper naming a file\n", eff.AuthType)
				return exitGateway
			}
			g.authType = eff.AuthType
		}
	}
	listener, err := net.Listen("tcp4", opts.listen)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: cannot listen on %s: %v\n", opts.listen, err)
		return exitGateway
	}
	g.log("listening", field{"address", listener.Addr().String()}, field{"policy", eff.Name}, field{"upstream", g.upstream})
	for id := int64(1); ; id++ {
		conn, err := listener.Accept()
		if err != nil {
			fmt.Fprintf(stderr, "devfence: accept: %v\n", err)
			return exitInternal
		}
		go g.handle(id, conn)
	}
}
