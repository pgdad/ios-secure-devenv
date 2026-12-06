package devfence

// VM control, as in spec/vm.md.

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"syscall"
	"time"
)

const exitVM = 7

const vmUsage = `usage:
  devfence vm up     [--name <vm>] [--tart <program>] [--headless] [--dry-run] [--policy-dir <dir>]
                     [--now <YYYY-MM-DD>] [--format text|json] (--trusted-keys <file> | --no-verify-signature) <file>
  devfence vm status [--name <vm>] [--tart <program>]
  devfence vm down   [--name <vm>] [--tart <program>]
  devfence vm reset  [--name <vm>] [--tart <program>] [--yes] [--dry-run]
                     (--image <image> | [--policy-dir <dir>] [--now <YYYY-MM-DD>] [--format text|json]
                      (--trusted-keys <file> | --no-verify-signature) <file>)
`

var vmNamePattern = regexp.MustCompile(`\A[A-Za-z0-9][A-Za-z0-9._-]{0,62}\z`)

// A registry image pinned by digest: <repository>@sha256:<64 hex digits>.
var pinnedImagePattern = regexp.MustCompile(`\A[a-z0-9][a-z0-9._:-]*(/[a-z0-9._:-]+)+@sha256:[0-9a-f]{64}\z`)

func pinnedImage(image string) bool {
	return len(image) <= 327 && pinnedImagePattern.MatchString(image)
}

type vmOptions struct {
	policy           options
	action           string
	name, tart       string
	image            string
	headless, dryRun bool
	yes, fromPolicy  bool
}

func parseVMArgs(args []string) (*vmOptions, error) {
	if len(args) == 0 || (args[0] != "up" && args[0] != "status" && args[0] != "down" && args[0] != "reset") {
		return nil, errors.New("vm needs up, status, down or reset")
	}
	v := &vmOptions{action: args[0], name: "ios-dev", tart: "tart"}
	v.policy = options{command: "render", target: "vm", format: "text", given: map[string]bool{}}
	o := &v.policy
	values := map[string]*string{"--name": &v.name, "--tart": &v.tart}
	withPolicy := v.action == "up" || v.action == "reset"
	if withPolicy {
		values["--policy-dir"], values["--now"], values["--format"], values["--trusted-keys"] = &o.policyDir, &o.now, &o.format, &o.trustedKeys
		values["--min-serials"] = &o.minSerials
	}
	if v.action == "reset" {
		values["--image"] = &v.image
	}
	var positional []string
	rest := args[1:]
	for i := 0; i < len(rest); i++ {
		a := rest[i]
		switch {
		case withPolicy && a == "--no-verify-signature":
			o.noVerify = true
		case v.action == "up" && a == "--headless":
			v.headless = true
		case (v.action == "up" || v.action == "reset") && a == "--dry-run":
			v.dryRun = true
		case v.action == "reset" && a == "--yes":
			v.yes = true
		case values[a] != nil:
			if i+1 >= len(rest) {
				return nil, fmt.Errorf("%s needs a value", a)
			}
			if o.given[a] {
				return nil, fmt.Errorf("%s given twice", a)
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
	if !vmNamePattern.MatchString(v.name) {
		return nil, errors.New("--name is not a valid VM name")
	}
	if v.tart == "" {
		return nil, errors.New("--tart needs a program")
	}
	if !withPolicy {
		if len(positional) != 0 {
			return nil, errors.New("vm " + v.action + " takes no policy file")
		}
		return v, nil
	}
	if v.action == "reset" && len(positional) == 0 {
		if !o.given["--image"] {
			return nil, errors.New("vm reset needs --image or a policy file")
		}
		if o.noVerify || o.given["--policy-dir"] || o.given["--now"] || o.given["--format"] || o.given["--trusted-keys"] || o.given["--min-serials"] {
			return nil, errors.New("policy flags need a policy file")
		}
		if !vmNamePattern.MatchString(v.image) && !pinnedImage(v.image) {
			return nil, errors.New("--image must be a local VM name or a registry image pinned with @sha256:<digest>")
		}
		if v.image == v.name {
			return nil, errors.New("--image and --name are the same VM")
		}
		return v, nil
	}
	if v.action == "reset" && o.given["--image"] {
		return nil, errors.New("--image cannot be given with a policy file; the policy names the image")
	}
	v.fromPolicy = true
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
	if !o.given["--policy-dir"] {
		o.policyDir = filepath.Dir(o.file)
	}
	if !o.given["--now"] {
		o.now = time.Now().UTC().Format("2006-01-02")
	}
	return v, nil
}

// unescapeSlashes turns the JSON escape \/ into /. Tart writes registry image names that
// way, and the YAML reader used for the list does not know the escape.
func unescapeSlashes(in []byte) []byte {
	out := make([]byte, 0, len(in))
	for i := 0; i < len(in); i++ {
		if in[i] == '\\' && i+1 < len(in) {
			if in[i+1] != '/' {
				out = append(out, in[i])
			}
			i++
		}
		out = append(out, in[i])
	}
	return out
}

// vmList reads the VM list.
func vmList(tart string) ([]any, error) {
	out, err := exec.Command(tart, "list", "--format", "json").Output()
	if err != nil {
		return nil, fmt.Errorf("cannot run %s list: %w", tart, err)
	}
	value, err := parseYAML(unescapeSlashes(out))
	list, isList := value.([]any)
	if err != nil || !isList {
		return nil, fmt.Errorf("%s list did not print a JSON list", tart)
	}
	return list, nil
}

// vmState finds a local VM in the list. found is false when there is none.
func vmState(list []any, tart, name string) (state string, found bool, err error) {
	for _, item := range list {
		entry, isMap := item.(map[string]any)
		if !isMap {
			return "", false, fmt.Errorf("%s list did not print a list of objects", tart)
		}
		entryName, _ := str(entry, "Name")
		source, _ := str(entry, "Source")
		if entryName == name && source == "local" {
			if state, ok := str(entry, "State"); ok {
				return state, true, nil
			}
			return "", false, fmt.Errorf("%s list gave no State for %s", tart, name)
		}
	}
	return "", false, nil
}

// replaceWith runs the command in place of this process. It only returns on failure.
func replaceWith(stderr io.Writer, command []string) int {
	program, err := exec.LookPath(command[0])
	if err == nil {
		err = syscall.Exec(program, command, os.Environ())
	}
	fmt.Fprintf(stderr, "devfence: cannot run %s: %v\n", command[0], err)
	return exitVM
}

func expandHome(path string) string {
	if path == "~" || strings.HasPrefix(path, "~/") {
		return os.Getenv("HOME") + path[1:]
	}
	return path
}

// runAndWait runs one Tart step and reports whether it ended with exit code 0.
func runAndWait(stderr io.Writer, command []string) bool {
	cmd := exec.Command(command[0], command[1:]...)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	if err := cmd.Run(); err != nil {
		fmt.Fprintf(stderr, "devfence: %s %s failed: %v\n", command[0], command[1], err)
		return false
	}
	return true
}

func vmReset(v *vmOptions, list []any, state string, found bool, stdout, stderr io.Writer) int {
	if found && state == "running" {
		fmt.Fprintf(stderr, "devfence: VM %s is running; stop it first\n", v.name)
		return exitVM
	}
	remote := pinnedImage(v.image)
	if !remote {
		imageState, imageFound, err := vmState(list, v.tart, v.image)
		if err != nil {
			fmt.Fprintf(stderr, "devfence: %v\n", err)
			return exitVM
		}
		if !imageFound {
			fmt.Fprintf(stderr, "devfence: there is no local VM named %s to use as the image\n", v.image)
			return exitVM
		}
		if imageState == "running" {
			fmt.Fprintf(stderr, "devfence: the image VM %s is running; stop it first\n", v.image)
			return exitVM
		}
	}
	var steps [][]string
	if remote {
		steps = append(steps, []string{v.tart, "pull", v.image})
	}
	if found {
		steps = append(steps, []string{v.tart, "delete", v.name})
	}
	steps = append(steps, []string{v.tart, "clone", v.image, v.name})
	if v.dryRun {
		commands := make([]any, len(steps))
		for i, step := range steps {
			commands[i] = strList(step)
		}
		io.WriteString(stdout, canonicalJSON(map[string]any{"commands": commands}))
		return exitOK
	}
	if found && !v.yes {
		fmt.Fprintf(stderr, "devfence: VM %s exists; reset deletes it and everything in it. Give --yes to go on\n", v.name)
		return exitVM
	}
	for _, step := range steps[:len(steps)-1] {
		if !runAndWait(stderr, step) {
			return exitVM
		}
	}
	return replaceWith(stderr, steps[len(steps)-1])
}

func vmMain(args []string, stdout, stderr io.Writer) int {
	v, err := parseVMArgs(args)
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n%s", err, vmUsage)
		return exitUsage
	}
	var shares []share
	if v.fromPolicy {
		c := &checker{}
		eff, err := c.evaluate(&v.policy)
		if err != nil {
			if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) || errors.As(err, new(*fs.PathError)) {
				fmt.Fprintf(stderr, "devfence: cannot read %s\n", v.policy.file)
				return exitIO
			}
			fmt.Fprintf(stderr, "devfence: internal error: %v\n", err)
			return exitInternal
		}
		if code := c.report(stderr, v.policy.format); code != exitOK || eff == nil {
			return code
		}
		shares = sortedShares(eff)
		if v.action == "reset" {
			if eff.Image == "" {
				fmt.Fprintf(stderr, "devfence: the policy names no image (vm.image)\n")
				return exitVM
			}
			v.image = eff.Image
		}
	}
	list, err := vmList(v.tart)
	var state string
	var found bool
	if err == nil {
		state, found, err = vmState(list, v.tart, v.name)
	}
	if err != nil {
		fmt.Fprintf(stderr, "devfence: %v\n", err)
		return exitVM
	}
	switch v.action {
	case "reset":
		return vmReset(v, list, state, found, stdout, stderr)
	case "status":
		if !found {
			state = "missing"
		}
		io.WriteString(stdout, canonicalJSON(map[string]any{"name": v.name, "state": state}))
		return exitOK
	case "down":
		if !found {
			fmt.Fprintf(stderr, "devfence: there is no VM named %s\n", v.name)
			return exitVM
		}
		if state != "running" {
			return exitOK
		}
		return replaceWith(stderr, []string{v.tart, "stop", v.name})
	}
	if !found {
		fmt.Fprintf(stderr, "devfence: there is no VM named %s\n", v.name)
		return exitVM
	}
	if state == "running" {
		fmt.Fprintf(stderr, "devfence: VM %s is already running\n", v.name)
		return exitVM
	}
	for i := range shares {
		shares[i].HostPath = expandHome(shares[i].HostPath)
		if info, err := os.Stat(shares[i].HostPath); err != nil || !info.IsDir() {
			fmt.Fprintf(stderr, "devfence: share %s: %s is not an existing folder\n", shares[i].Name, shares[i].HostPath)
			return exitVM
		}
	}
	command := []string{v.tart, "run", v.name}
	if v.headless {
		command = append(command, "--no-graphics")
	}
	command = append(command, tartArgs(shares)...)
	if v.dryRun {
		io.WriteString(stdout, canonicalJSON(map[string]any{"command": strList(command)}))
		return exitOK
	}
	return replaceWith(stderr, command)
}
