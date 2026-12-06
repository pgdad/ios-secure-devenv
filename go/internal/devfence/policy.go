package devfence

import (
	"regexp"
	"sort"
	"strconv"
	"strings"
)

type diag struct {
	Severity, Code, Policy, Pointer, Message string
}

type rule struct {
	Path, Kind, Access, Scope string
}

type share struct {
	Name, HostPath, Mode string
	HasHost              bool
}

type direct struct {
	Host, Reason, ApprovedBy, Expires string
	Ports                             []int64
}

// doc is one policy file after it has passed the schema.
type doc struct {
	Name, Env string
	Serial    int64
	Extends   []string

	HasConstraints, AllowDirectOverlays, ForbidSub bool
	HasProxy                                       bool
	ProxyURL, AuthType, CABundle                   string
	HasAudit                                       bool
	Otlp                                           string
	HasVM                                          bool
	Image                                          string

	HasVia    bool
	Via       []string
	HasDirect bool
	Direct    []direct
	HasShares bool
	Shares    []share
	HasRules  bool
	Rules     []rule

	HasClaude, HasModel, HasMinVer, HasDeny bool
	Provider, Model, MinVer                 string
	DenyTools                               []string
	HerdrSet, Herdr, SimSet, Sim            bool
}

func obj(v any, key string) (map[string]any, bool) {
	m, ok := v.(map[string]any)
	if !ok {
		return nil, false
	}
	child, ok := m[key].(map[string]any)
	return child, ok
}

func str(m map[string]any, key string) (string, bool) {
	s, ok := m[key].(string)
	return s, ok
}

func list(m map[string]any, key string) ([]any, bool) {
	l, ok := m[key].([]any)
	return l, ok
}

func newDoc(v any) *doc {
	d := &doc{}
	root := v.(map[string]any)
	meta, _ := obj(root, "metadata")
	d.Name, _ = str(meta, "name")
	d.Env, _ = str(meta, "environment")
	d.Serial, _ = meta["serial"].(int64)
	if ext, ok := list(meta, "extends"); ok {
		for _, e := range ext {
			d.Extends = append(d.Extends, e.(string))
		}
	}
	if c, ok := obj(root, "constraints"); ok {
		d.HasConstraints = true
		d.AllowDirectOverlays, _ = c["allowDirectEgressOverlays"].(bool)
		d.ForbidSub, _ = c["forbidSubscription"].(bool)
	}
	if p, ok := obj(root, "identityProxy"); ok {
		d.HasProxy = true
		d.ProxyURL, _ = str(p, "url")
		auth, _ := obj(p, "auth")
		d.AuthType, _ = str(auth, "type")
		d.CABundle, _ = str(p, "caBundle")
	}
	if m, ok := obj(root, "vm"); ok {
		d.HasVM = true
		d.Image, _ = str(m, "image")
	}
	if a, ok := obj(root, "audit"); ok {
		d.HasAudit = true
		d.Otlp, _ = str(a, "otlpEndpoint")
	}
	if e, ok := obj(root, "egress"); ok {
		if via, ok := list(e, "viaProxy"); ok {
			d.HasVia = true
			for _, item := range via {
				h, _ := str(item.(map[string]any), "host")
				d.Via = append(d.Via, h)
			}
		}
		if dir, ok := list(e, "direct"); ok {
			d.HasDirect = true
			for _, item := range dir {
				m := item.(map[string]any)
				var x direct
				x.Host, _ = str(m, "host")
				x.Reason, _ = str(m, "reason")
				x.ApprovedBy, _ = str(m, "approvedBy")
				x.Expires, _ = str(m, "expires")
				ports, _ := list(m, "ports")
				for _, p := range ports {
					x.Ports = append(x.Ports, p.(int64))
				}
				sort.Slice(x.Ports, func(i, j int) bool { return x.Ports[i] < x.Ports[j] })
				d.Direct = append(d.Direct, x)
			}
		}
	}
	if f, ok := obj(root, "filesystem"); ok {
		if shares, ok := list(f, "shares"); ok {
			d.HasShares = true
			for _, item := range shares {
				m := item.(map[string]any)
				var s share
				s.Name, _ = str(m, "name")
				s.Mode, _ = str(m, "mode")
				s.HostPath, s.HasHost = str(m, "hostPath")
				d.Shares = append(d.Shares, s)
			}
		}
		if rules, ok := list(f, "rules"); ok {
			d.HasRules = true
			for _, item := range rules {
				m := item.(map[string]any)
				r := rule{Scope: "all"}
				r.Path, _ = str(m, "path")
				r.Kind, _ = str(m, "kind")
				r.Access, _ = str(m, "access")
				if s, ok := str(m, "scope"); ok {
					r.Scope = s
				}
				d.Rules = append(d.Rules, r)
			}
		}
	}
	if a, ok := obj(root, "agents"); ok {
		if c, ok := obj(a, "claude"); ok {
			d.HasClaude = true
			d.Provider, _ = str(c, "provider")
			d.Model, d.HasModel = str(c, "model")
			d.MinVer, d.HasMinVer = str(c, "minimumVersion")
			if tools, ok := list(c, "denyTools"); ok {
				d.HasDeny = true
				for _, t := range tools {
					d.DenyTools = append(d.DenyTools, t.(string))
				}
			}
		}
		if h, ok := obj(a, "herdr"); ok {
			d.Herdr, d.HerdrSet = h["enabled"].(bool)
		}
	}
	if t, ok := obj(root, "testRunner"); ok {
		d.Sim, d.SimSet = t["simulator"].(bool)
	}
	return d
}

const shareRoot = "/Volumes/My Shared Files"

var reservedPaths = []string{
	"~/.claude", "~/.claude.json", "~/.config/devfence", "~/.ssh", "~/.aws",
	"~/Library/Keychains", "~/Library/Developer/CoreSimulator", "/private/var/tmp",
}

var bedrockHost = regexp.MustCompile(`^bedrock-runtime\.([a-z0-9-]+)\.amazonaws\.com$`)

func rank(access string) int {
	switch access {
	case "rw":
		return 2
	case "ro":
		return 1
	}
	return 0
}

var accessNames = []string{"none", "ro", "rw"}

func inScope(r rule, scope string) bool { return r.Scope == "all" || r.Scope == scope }

func scopesOverlap(a, b rule) bool { return a.Scope == "all" || b.Scope == "all" || a.Scope == b.Scope }

func atOrBelow(path, parent string) bool {
	return path == parent || strings.HasPrefix(path, parent+"/")
}

// accessAt applies "most specific path wins" for one scope.
func accessAt(rules []rule, scope, path string) string {
	best, access := -1, "none"
	for _, r := range rules {
		if !inScope(r, scope) {
			continue
		}
		if r.Path == path || (r.Kind == "dir" && strings.HasPrefix(path, r.Path+"/")) {
			if len(r.Path) > best {
				best, access = len(r.Path), r.Access
			}
		}
	}
	return access
}

// parentAccess returns the access of the nearest parent dir rule, and whether one exists.
func parentAccess(rules []rule, scope, path string) (string, bool) {
	best, access := -1, ""
	for _, r := range rules {
		if inScope(r, scope) && r.Kind == "dir" && strings.HasPrefix(path, r.Path+"/") && len(r.Path) > best {
			best, access = len(r.Path), r.Access
		}
	}
	return access, best >= 0
}

func isAnthropicHost(h string) bool {
	for _, d := range []string{"anthropic.com", "claude.ai", "claude.com"} {
		if h == d || strings.HasSuffix(h, "."+d) {
			return true
		}
	}
	return false
}

func validDate(s string) bool {
	if len(s) != 10 {
		return false
	}
	y, e1 := strconv.Atoi(s[0:4])
	m, e2 := strconv.Atoi(s[5:7])
	d, e3 := strconv.Atoi(s[8:10])
	if e1 != nil || e2 != nil || e3 != nil || s[4] != '-' || s[7] != '-' || m < 1 || m > 12 || d < 1 {
		return false
	}
	days := []int{31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31}[m-1]
	if m == 2 && (y%4 == 0 && (y%100 != 0 || y%400 == 0)) {
		days = 29
	}
	return d <= days
}

func bedrockHosts(hosts []string) []string {
	var out []string
	for _, h := range hosts {
		if bedrockHost.MatchString(h) {
			out = append(out, h)
		}
	}
	return out
}

type checker struct {
	diags []diag
	// the serial record, when --min-serials was given and the file is valid
	serials map[string]int64
	// the policies that were read, for policy accept
	read []*doc
}

func (c *checker) add(severity, code, policy, pointer, message string) {
	c.diags = append(c.diags, diag{severity, code, policy, pointer, message})
}

func (c *checker) errorCount() int {
	n := 0
	for _, d := range c.diags {
		if d.Severity == "error" {
			n++
		}
	}
	return n
}

func idx(prefix string, i int, suffix string) string {
	return prefix + "/" + strconv.Itoa(i) + suffix
}

// ownChecks runs the checks of policy.md steps 4 and 5 that look at one file.
func (c *checker) ownChecks(d, base *doc) {
	e := func(code, pointer, message string) { c.add("error", code, d.Name, pointer, message) }
	provider, forbid, shares := d.Provider, d.ForbidSub, d.Shares
	if base != nil {
		forbid = base.ForbidSub
		if !d.HasClaude && base.HasClaude {
			provider = base.Provider
		}
		if !d.HasShares {
			shares = base.Shares
		}
	}
	seenVia := map[string]bool{}
	for i, h := range d.Via {
		if seenVia[h] {
			e("DF-P022", idx("/egress/viaProxy", i, "/host"), "host is listed twice")
		}
		seenVia[h] = true
		if provider == "bedrock" && isAnthropicHost(h) {
			e("DF-P050", idx("/egress/viaProxy", i, "/host"), "Anthropic or Claude host listed while the provider is Bedrock")
		}
	}
	seenDirect := map[string]bool{}
	for i, x := range d.Direct {
		if seenDirect[x.Host] || seenVia[x.Host] {
			e("DF-P022", idx("/egress/direct", i, "/host"), "host is listed twice")
		}
		seenDirect[x.Host] = true
		if !validDate(x.Expires) {
			e("DF-P023", idx("/egress/direct", i, "/expires"), "expires is not a real date")
		}
		if provider == "bedrock" && isAnthropicHost(x.Host) {
			e("DF-P050", idx("/egress/direct", i, "/host"), "Anthropic or Claude host listed while the provider is Bedrock")
		}
	}
	seenShare := map[string]bool{}
	for i, s := range d.Shares {
		if seenShare[s.Name] {
			e("DF-P034", idx("/filesystem/shares", i, "/name"), "share name is listed twice")
		}
		seenShare[s.Name] = true
	}
	for i, r := range d.Rules {
		if r.Access == "rw" {
			for _, s := range shares {
				if s.Mode == "ro" && atOrBelow(r.Path, shareRoot+"/"+s.Name) {
					e("DF-P031", idx("/filesystem/rules", i, "/access"), "read-write rule inside a read-only share")
					break
				}
			}
		}
		for j := 0; j < i; j++ {
			if d.Rules[j].Path == r.Path && scopesOverlap(d.Rules[j], r) {
				e("DF-P032", idx("/filesystem/rules", i, "/path"), "path is listed twice in one scope")
				break
			}
		}
		for _, reserved := range reservedPaths {
			if atOrBelow(r.Path, reserved) {
				e("DF-P038", idx("/filesystem/rules", i, "/path"), "path is managed by devfence")
				break
			}
		}
		if r.Access != "none" {
			for _, scope := range []string{"agent", "test"} {
				if !inScope(r, scope) {
					continue
				}
				if access, ok := parentAccess(d.Rules, scope, r.Path); ok && access == "none" {
					e("DF-P037", idx("/filesystem/rules", i, "/access"), "grant below a denied folder")
					break
				}
			}
		}
	}
	if d.HasClaude && d.Provider == "subscription" {
		if forbid {
			e("DF-P040", "/agents/claude/provider", "subscription provider is forbidden by the baseline")
		}
		if d.Env != "development" {
			e("DF-P041", "/agents/claude/provider", "subscription provider needs a development environment")
		}
	}
	if base == nil && d.HasClaude && d.Provider == "bedrock" {
		if !d.HasModel {
			e("DF-P044", "/agents/claude", "bedrock provider needs a model")
		}
		if len(bedrockHosts(d.Via)) != 1 {
			e("DF-P046", "/agents/claude", "bedrock provider needs exactly one bedrock-runtime host in egress.viaProxy")
		}
	}
}

func sameDirect(a, b direct) bool {
	if a.Host != b.Host || a.Reason != b.Reason || a.ApprovedBy != b.ApprovedBy || a.Expires != b.Expires || len(a.Ports) != len(b.Ports) {
		return false
	}
	for i := range a.Ports {
		if a.Ports[i] != b.Ports[i] {
			return false
		}
	}
	return true
}

// overlayChecks runs the checks that compare an overlay with its baseline.
func (c *checker) overlayChecks(o, b *doc) {
	e := func(code, pointer, message string) { c.add("error", code, o.Name, pointer, message) }
	if o.Env != b.Env {
		e("DF-P014", "/metadata/environment", "environment differs from the baseline")
	}
	if o.HasConstraints {
		e("DF-P011", "/constraints", "only a baseline may set this section")
	}
	if o.HasProxy {
		e("DF-P011", "/identityProxy", "only a baseline may set this section")
	}
	if o.HasAudit {
		e("DF-P011", "/audit", "only a baseline may set this section")
	}
	if o.HasVM {
		e("DF-P011", "/vm", "only a baseline may set this section")
	}
	baseVia := map[string]bool{}
	for _, h := range b.Via {
		baseVia[h] = true
	}
	for i, h := range o.Via {
		if !baseVia[h] {
			e("DF-P020", idx("/egress/viaProxy", i, "/host"), "host is not in the baseline")
		}
	}
	if !b.AllowDirectOverlays {
		for i, x := range o.Direct {
			found := false
			for _, y := range b.Direct {
				found = found || sameDirect(x, y)
			}
			if !found {
				e("DF-P021", idx("/egress/direct", i, ""), "the baseline does not allow overlays to add direct egress")
			}
		}
	}
	baseShare := map[string]share{}
	for _, s := range b.Shares {
		baseShare[s.Name] = s
	}
	if o.HasShares {
		for i, s := range o.Shares {
			bs, known := baseShare[s.Name]
			if !known || (s.Mode == "rw" && bs.Mode == "ro") {
				e("DF-P033", idx("/filesystem/shares", i, ""), "share is not in the baseline, or has a wider mode")
			}
			if !s.HasHost && !(known && bs.HasHost) {
				e("DF-P035", idx("/filesystem/shares", i, ""), "share has no hostPath")
			}
		}
	} else {
		for _, s := range b.Shares {
			if !s.HasHost {
				e("DF-P035", "/metadata/extends/0", "a baseline share has no hostPath and the overlay sets none")
				break
			}
		}
	}
	for i, r := range o.Rules {
		for _, scope := range []string{"agent", "test"} {
			if inScope(r, scope) && rank(accessAt(b.Rules, scope, r.Path)) < rank(r.Access) {
				e("DF-P030", idx("/filesystem/rules", i, "/access"), "rule grants more than the baseline")
				break
			}
		}
		for _, br := range b.Rules {
			if br.Path == r.Path && scopesOverlap(br, r) && br.Kind != r.Kind {
				e("DF-P036", idx("/filesystem/rules", i, "/kind"), "kind differs from the baseline rule for this path")
				break
			}
		}
	}
	if o.HasClaude {
		if !b.HasClaude || o.Provider != b.Provider {
			e("DF-P043", "/agents/claude/provider", "an overlay cannot change the provider")
		}
		if o.HasModel && (!b.HasModel || o.Model != b.Model) {
			e("DF-P043", "/agents/claude/model", "an overlay cannot change the model")
		}
		if o.HasMinVer && (!b.HasMinVer || o.MinVer != b.MinVer) {
			e("DF-P043", "/agents/claude/minimumVersion", "an overlay cannot change the minimum version")
		}
		if o.HasDeny {
			have := map[string]bool{}
			for _, t := range o.DenyTools {
				have[t] = true
			}
			for _, t := range b.DenyTools {
				if !have[t] {
					e("DF-P042", "/agents/claude/denyTools", "overlay drops a tool the baseline denies")
					break
				}
			}
		}
	}
	if o.HerdrSet && o.Herdr && !b.Herdr {
		e("DF-P045", "/agents/herdr/enabled", "an overlay cannot turn herdr on")
	}
	if o.SimSet && o.Sim && !b.Sim {
		e("DF-P045", "/testRunner/simulator", "an overlay cannot turn the Simulator grants on")
	}
	if o.HasVia && b.HasClaude && b.Provider == "bedrock" && len(bedrockHosts(o.Via)) != 1 {
		e("DF-P046", "/egress/viaProxy", "bedrock provider needs exactly one bedrock-runtime host")
	}
}

// effective is the policy that gets rendered.
type effective struct {
	Name       string
	Via        []string
	Direct     []direct
	Shares     []share
	AgentRules []rule
	TestRules  []rule

	HasProxy                     bool
	ProxyURL, AuthType, CABundle string
	Otlp                         string
	Image                        string

	HasClaude               bool
	Provider, Model, MinVer string
	DenyTools               []string
	Sim                     bool
}

func effectiveRules(o, b *doc, scope string) []rule {
	kinds := map[string]string{}
	for _, r := range b.Rules {
		if inScope(r, scope) {
			kinds[r.Path] = r.Kind
		}
	}
	overlayRules := b.Rules
	if o != nil && o.HasRules {
		overlayRules = o.Rules
		for _, r := range o.Rules {
			if inScope(r, scope) {
				kinds[r.Path] = r.Kind
			}
		}
	}
	paths := make([]string, 0, len(kinds))
	for p := range kinds {
		paths = append(paths, p)
	}
	sort.Strings(paths)
	var kept []rule
	for _, p := range paths {
		level := rank(accessAt(b.Rules, scope, p))
		if l := rank(accessAt(overlayRules, scope, p)); l < level {
			level = l
		}
		access := accessNames[level]
		inherited, ok := parentAccess(kept, scope, p)
		if !ok {
			inherited = "none"
		}
		if access != inherited {
			kept = append(kept, rule{Path: p, Kind: kinds[p], Access: access, Scope: "all"})
		}
	}
	return kept
}

// resolve builds the effective policy and adds the expiry warnings.
func (c *checker) resolve(o, b *doc, now string) *effective {
	top := b
	if o != nil {
		top = o
	}
	eff := &effective{Name: top.Name, HasProxy: b.HasProxy, ProxyURL: b.ProxyURL, AuthType: b.AuthType,
		CABundle: b.CABundle, Otlp: b.Otlp, Image: b.Image, HasClaude: b.HasClaude, Provider: b.Provider, Model: b.Model,
		MinVer: b.MinVer, DenyTools: b.DenyTools, Sim: b.Sim, Via: b.Via, Shares: b.Shares}
	directOwner := b
	if o != nil {
		if o.HasVia {
			eff.Via = o.Via
		}
		if o.HasDirect {
			directOwner = o
		}
		if o.HasShares {
			eff.Shares = nil
			for _, s := range o.Shares {
				if !s.HasHost {
					for _, bs := range b.Shares {
						if bs.Name == s.Name {
							s.HostPath, s.HasHost = bs.HostPath, bs.HasHost
						}
					}
				}
				eff.Shares = append(eff.Shares, s)
			}
		}
		if o.HasClaude && o.HasDeny {
			eff.DenyTools = o.DenyTools
		}
		if o.SimSet {
			eff.Sim = o.Sim
		}
	}
	for i, x := range directOwner.Direct {
		if x.Expires < now {
			c.add("warning", "DF-W001", directOwner.Name, idx("/egress/direct", i, ""), "entry expired on "+x.Expires+" and was dropped")
		} else {
			eff.Direct = append(eff.Direct, x)
		}
	}
	eff.AgentRules = effectiveRules(o, b, "agent")
	eff.TestRules = effectiveRules(o, b, "test")
	return eff
}
