package devfence

// Watch for agent processes outside the sandbox, as in spec/watch.md.

import (
	"fmt"
	"io"
	"os/exec"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"
)

const (
	exitUnsandboxed = 11
	exitProcessList = 12
)

const watchUsage = `usage:
  devfence watch --uid <number> [--ps <program>] [--agent <name>]... [--sandbox <path>]...
`

var (
	psLinePattern = regexp.MustCompile(`\A *([0-9]{1,10}) +([0-9]{1,10}) +(-?[0-9]{1,10}) +(.+)\z`)
	uidPattern    = regexp.MustCompile(`\A[0-9]{1,10}\z`)
)

type process struct {
	pid, ppid, uid int64
	comm           string
}

func watchMain(args []string, stdout, stderr io.Writer) int {
	usage := func(message string) int {
		fmt.Fprintf(stderr, "devfence: %s\n%s", message, watchUsage)
		return exitUsage
	}
	uid, ps := "", ""
	var agents, sandboxes []string
	for i := 0; i < len(args); i++ {
		a := args[i]
		if a != "--uid" && a != "--ps" && a != "--agent" && a != "--sandbox" {
			return usage("unknown argument " + a)
		}
		if i+1 >= len(args) || args[i+1] == "" {
			return usage(a + " needs a value")
		}
		i++
		value := args[i]
		switch a {
		case "--uid":
			if uid != "" {
				return usage("--uid given twice")
			}
			if !uidPattern.MatchString(value) {
				return usage("--uid must be a number")
			}
			uid = value
		case "--ps":
			if ps != "" {
				return usage("--ps given twice")
			}
			ps = value
		case "--agent":
			if strings.Contains(value, "/") {
				return usage("--agent is a program name without /")
			}
			agents = append(agents, value)
		case "--sandbox":
			if !strings.HasPrefix(value, "/") {
				return usage("--sandbox must be an absolute path")
			}
			sandboxes = append(sandboxes, value)
		}
	}
	if uid == "" {
		return usage("--uid is needed")
	}
	if ps == "" {
		ps = "/bin/ps"
	}
	if agents == nil {
		agents = []string{"claude"}
	}
	if sandboxes == nil {
		sandboxes = []string{"/opt/homebrew/bin/nono"}
	}
	wantedUID, _ := strconv.ParseInt(uid, 10, 64)

	bad := func(message string) int {
		fmt.Fprintf(stderr, "devfence: %s\n", message)
		return exitProcessList
	}
	out, err := exec.Command(ps, "-axo", "pid=,ppid=,uid=,comm=").Output()
	if err != nil {
		return bad(fmt.Sprintf("cannot run %s: %v", ps, err))
	}
	if !utf8.Valid(out) {
		return bad("the process list is not UTF-8")
	}
	byPid := map[int64]process{}
	var list []process
	for _, line := range strings.Split(string(out), "\n") {
		if line == "" {
			continue
		}
		m := psLinePattern.FindStringSubmatch(line)
		if m == nil {
			return bad("the process list has a line of another shape")
		}
		var p process
		p.pid, _ = strconv.ParseInt(m[1], 10, 64)
		p.ppid, _ = strconv.ParseInt(m[2], 10, 64)
		p.uid, _ = strconv.ParseInt(m[3], 10, 64)
		p.comm = m[4]
		if _, dup := byPid[p.pid]; dup {
			return bad("the process list names a process twice")
		}
		byPid[p.pid] = p
		list = append(list, p)
	}

	in := func(names []string, s string) bool {
		for _, n := range names {
			if n == s {
				return true
			}
		}
		return false
	}
	found := []any{}
	sort.Slice(list, func(i, j int) bool { return list[i].pid < list[j].pid })
	for _, p := range list {
		if p.uid != wantedUID || !in(agents, p.comm[strings.LastIndex(p.comm, "/")+1:]) {
			continue
		}
		sandboxed := false
		parent := p.ppid
		for steps := 0; steps < len(list); steps++ {
			ancestor, ok := byPid[parent]
			if !ok {
				break
			}
			if in(sandboxes, ancestor.comm) {
				sandboxed = true
				break
			}
			parent = ancestor.ppid
		}
		if !sandboxed {
			found = append(found, map[string]any{"comm": p.comm, "pid": p.pid, "ppid": p.ppid})
		}
	}
	io.WriteString(stdout, canonicalJSON(map[string]any{"unsandboxed": found}))
	if len(found) > 0 {
		fmt.Fprintf(stderr, "devfence: %d agent process(es) outside the sandbox\n", len(found))
		return exitUnsandboxed
	}
	return exitOK
}
