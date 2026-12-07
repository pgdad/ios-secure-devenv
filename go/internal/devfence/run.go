package devfence

// The guest launcher, as in spec/run.md.

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"
)

const (
	exitRun    = 8
	sharesRoot = "/Volumes/My Shared Files"
)

const runUsage = `usage:
  devfence run [--profile agent|test] [--profile-dir <dir>] [--nono <program>] [--dry-run]
               [--policy <file> (--trusted-keys <file> | --no-verify-signature) [--min-serials <file>]
                [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--managed-settings <file>]]
               -- <command> [<argument>...]
`

type runOptions struct {
	profile, profileDir, nono, settings string
	dryRun                              bool
	command                             []string
	policy                              options // used when --policy is given
	hasPolicy                           bool
}

func parseRunArgs(args []string) (*runOptions, error) {
	r := &runOptions{profile: "agent", profileDir: "/Library/DevFence/profiles", nono: "/opt/homebrew/bin/nono",
		settings: "/Library/Application Support/ClaudeCode/managed-settings.json"}
	given := map[string]bool{}
	r.policy = options{command: "run", format: "text", given: given}
	o := &r.policy
	values := map[string]*string{"--profile": &r.profile, "--profile-dir": &r.profileDir, "--nono": &r.nono, "--managed-settings": &r.settings,
		"--policy": &o.file, "--trusted-keys": &o.trustedKeys, "--min-serials": &o.minSerials, "--policy-dir": &o.policyDir, "--now": &o.now}
	for i := 0; i < len(args); i++ {
		a := args[i]
		switch {
		case a == "--":
			r.command = args[i+1:]
			if len(r.command) == 0 {
				return nil, errors.New("a command is needed after --")
			}
			if r.profile != "agent" && r.profile != "test" {
				return nil, errors.New("--profile must be agent or test")
			}
			if r.profileDir == "" || r.nono == "" {
				return nil, errors.New("--profile-dir and --nono need a value")
			}
			r.hasPolicy = given["--policy"]
			if !r.hasPolicy {
				if o.noVerify || given["--trusted-keys"] || given["--min-serials"] || given["--policy-dir"] || given["--now"] || given["--managed-settings"] {
					return nil, errors.New("the policy flags need --policy")
				}
				return r, nil
			}
			if o.file == "" {
				return nil, errors.New("--policy needs a value")
			}
			if r.settings == "" {
				return nil, errors.New("--managed-settings needs a value")
			}
			if given["--now"] && !validDate(o.now) {
				return nil, errors.New("--now must be a date, YYYY-MM-DD")
			}
			if given["--trusted-keys"] == o.noVerify {
				return nil, errors.New("exactly one of --trusted-keys and --no-verify-signature is needed")
			}
			if !given["--policy-dir"] {
				o.policyDir = filepath.Dir(o.file)
			}
			if !given["--now"] {
				o.now = time.Now().UTC().Format("2006-01-02")
			}
			return r, nil
		case a == "--dry-run":
			r.dryRun = true
		case a == "--no-verify-signature":
			o.noVerify = true
		case values[a] != nil:
			if i+1 >= len(args) {
				return nil, fmt.Errorf("%s needs a value", a)
			}
			if given[a] {
				return nil, fmt.Errorf("%s given twice", a)
			}
			given[a] = true
			i++
			*values[a] = args[i]
		default:
			return nil, fmt.Errorf("unexpected %s before --", a)
		}
	}
	return nil, errors.New("a command is needed after --")
}

// projectFolder reports whether the working folder may be made writable.
func projectFolder(home string) bool {
	cwd, err := os.Getwd()
	if err == nil {
		cwd, err = filepath.EvalSymlinks(cwd)
	}
	if err != nil {
		return false
	}
	if work, err := filepath.EvalSymlinks(filepath.Join(home, "work")); err == nil && (cwd == work || strings.HasPrefix(cwd, work+"/")) {
		return true
	}
	// a share or below one: /Volumes/My Shared Files/<share>[/...]
	rest, below := strings.CutPrefix(cwd, sharesRoot+"/")
	return below && rest != ""
}

func runMain(args []string, stdout, stderr io.Writer) int {
	r, err := parseRunArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n%s", err, runUsage)
		return exitUsage
	}
	fail := func(message string) int {
		fmt.Fprintf(stderr, "devfence: %s\n", message)
		return exitRun
	}
	var eff *effective
	if r.hasPolicy {
		c := &checker{}
		eff, err = c.evaluate(&r.policy)
		if err != nil {
			if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) || errors.As(err, new(*fs.PathError)) {
				fmt.Fprintf(stderr, "devfence: cannot read %s\n", r.policy.file)
				return exitIO
			}
			fmt.Fprintf(stderr, "devfence: internal error: %v\n", err)
			return exitInternal
		}
		if code := c.report(stderr, r.policy.format); code != exitOK || eff == nil {
			return code
		}
	}
	home := os.Getenv("HOME")
	if home == "" {
		return fail("HOME is not set")
	}
	if !projectFolder(home) {
		return fail("run from inside ~/work or a VM share")
	}
	profile := filepath.Join(r.profileDir, "nono-"+r.profile+".json")
	if info, err := os.Stat(profile); err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0o022 != 0 {
		return fail("profile " + profile + " is missing or writable by group or others")
	}
	if eff != nil {
		if !homePattern.MatchString(home) {
			return fail("HOME is not set to a usable folder")
		}
		if data, err := os.ReadFile(profile); err != nil || string(data) != renderNono(eff, r.profile, home) {
			return fail("profile " + profile + " differs from the policy")
		}
		if eff.HasClaude {
			if problem := matches(r.settings, renderClaude(eff)); problem != "" {
				return fail("managed settings: " + problem)
			}
		}
	}
	command := []string{r.nono, "run"}
	if r.profile == "test" {
		command = append(command, "-s", "--profile", profile, "--allow-cwd", "--")
	} else {
		command = append(command, "--profile", profile, "--allow-cwd", "--audit-integrity", "--")
	}
	command = append(command, r.command...)
	set := map[string]any{"CLAUDE_CONFIG_DIR": home + "/.claude"}
	if r.profile == "agent" && os.Getenv("HERDR_ENV") == "1" {
		set["HERDR_AGENT"] = "claude"
	}
	if r.dryRun {
		io.WriteString(stdout, canonicalJSON(map[string]any{"command": strList(command), "environment": set}))
		return exitOK
	}
	var env []string
	for _, entry := range os.Environ() {
		name, _, _ := strings.Cut(entry, "=")
		if _, replaced := set[name]; !replaced && name != "CLAUDE_CODE_OAUTH_TOKEN" && name != "ANTHROPIC_API_KEY" {
			env = append(env, entry)
		}
	}
	for _, name := range sortedKeys(set) {
		env = append(env, name+"="+set[name].(string))
	}
	program, err := exec.LookPath(r.nono)
	if err == nil {
		err = syscall.Exec(program, command, env)
	}
	return fail(fmt.Sprintf("cannot run %s: %v", r.nono, err))
}

// guardMain is `devfence guard`: exit 0 only inside the sandbox, else 2 (spec/run.md).
func guardMain(args []string, stderr io.Writer) int {
	home := os.Getenv("HOME")
	if len(args) == 0 && home != "" && pathState(home+"/Library/Keychains") == "denied" {
		return exitOK
	}
	fmt.Fprintln(stderr, "devfence: this process is not inside the nono sandbox; start Claude Code with claude-safe")
	return exitUsage
}
