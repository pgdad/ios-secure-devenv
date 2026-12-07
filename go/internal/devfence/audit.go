package devfence

// Audit export, as in spec/audit.md.

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"
)

const exitAudit = 10

const auditUsage = `usage:
  devfence audit export [--gateway-log <file>]... [--nono-dir <dir>]... [--watch-log <file>]...
                        [--since <time>] [--until <time>]
`

var errJSON = errors.New("not a JSON object, or nested too deep")

// minifier copies one JSON value without the white space between tokens and
// remembers the first top-level member with the wanted name.
type minifier struct {
	in     []byte
	pos    int
	out    []byte
	want   string
	found  []byte
	hasKey bool
}

func (m *minifier) space() {
	for m.pos < len(m.in) && (m.in[m.pos] == ' ' || m.in[m.pos] == '\t' || m.in[m.pos] == '\n' || m.in[m.pos] == '\r') {
		m.pos++
	}
}

func (m *minifier) peek() byte {
	if m.pos < len(m.in) {
		return m.in[m.pos]
	}
	return 0
}

func (m *minifier) take() byte {
	c := m.peek()
	if m.pos < len(m.in) {
		m.pos++
		m.out = append(m.out, c)
	}
	return c
}

func isDigit(c byte) bool { return c >= '0' && c <= '9' }

func (m *minifier) digits() bool {
	if !isDigit(m.peek()) {
		return false
	}
	for isDigit(m.peek()) {
		m.take()
	}
	return true
}

func (m *minifier) str() bool {
	if m.take() != '"' {
		return false
	}
	for m.pos < len(m.in) {
		c := m.take()
		switch {
		case c == '"':
			return true
		case c < 0x20:
			return false
		case c == '\\':
			e := m.take()
			if e == 'u' {
				for i := 0; i < 4; i++ {
					h := m.take()
					if !(isDigit(h) || h >= 'a' && h <= 'f' || h >= 'A' && h <= 'F') {
						return false
					}
				}
			} else if !strings.ContainsRune(`"\/bfnrt`, rune(e)) || e == 0 {
				return false
			}
		}
	}
	return false
}

func (m *minifier) value(depth int) bool {
	m.space()
	switch c := m.peek(); {
	case c == '{' || c == '[':
		if depth == 64 {
			return false
		}
		closing := byte('}')
		if c == '[' {
			closing = ']'
		}
		m.take()
		m.space()
		if m.peek() == closing {
			m.take()
			return true
		}
		for {
			m.space()
			capture := false
			if c == '{' {
				start := len(m.out)
				if !m.str() {
					return false
				}
				capture = depth == 0 && !m.hasKey && string(m.out[start+1:len(m.out)-1]) == m.want
				m.space()
				if m.take() != ':' {
					return false
				}
			}
			start := len(m.out)
			if !m.value(depth + 1) {
				return false
			}
			if capture {
				m.found, m.hasKey = append([]byte(nil), m.out[start:]...), true
			}
			m.space()
			switch m.take() {
			case ',':
			case closing:
				return true
			default:
				return false
			}
		}
	case c == '"':
		return m.str()
	case c == '-' || isDigit(c):
		if c == '-' {
			m.take()
		}
		if m.peek() == '0' {
			m.take()
		} else if !m.digits() {
			return false
		}
		if m.peek() == '.' {
			m.take()
			if !m.digits() {
				return false
			}
		}
		if m.peek() == 'e' || m.peek() == 'E' {
			m.take()
			if m.peek() == '+' || m.peek() == '-' {
				m.take()
			}
			return m.digits()
		}
		return true
	}
	for _, word := range []string{"true", "false", "null"} {
		if bytes.HasPrefix(m.in[m.pos:], []byte(word)) {
			m.pos += len(word)
			m.out = append(m.out, word...)
			return true
		}
	}
	return false
}

// minifyObject returns the minified JSON object and the raw text of its member want.
func minifyObject(in []byte, want string) (out, member []byte, err error) {
	m := &minifier{in: in, want: want}
	m.space()
	if m.peek() != '{' || !m.value(0) {
		return nil, nil, errJSON
	}
	m.space()
	if m.pos != len(m.in) {
		return nil, nil, errJSON
	}
	return m.out, m.found, nil
}

// parseTime returns milliseconds since 1970 in UTC for a time of spec/audit.md.
func parseTime(s string) (int64, bool) {
	num := func(from, to int) (int, bool) {
		n := 0
		for i := from; i < to; i++ {
			if i >= len(s) || !isDigit(s[i]) {
				return 0, false
			}
			n = n*10 + int(s[i]-'0')
		}
		return n, true
	}
	if len(s) < 20 || s[4] != '-' || s[7] != '-' || s[10] != 'T' || s[13] != ':' || s[16] != ':' {
		return 0, false
	}
	year, ok1 := num(0, 4)
	month, ok2 := num(5, 7)
	day, ok3 := num(8, 10)
	hour, ok4 := num(11, 13)
	minute, ok5 := num(14, 16)
	second, ok6 := num(17, 19)
	if !(ok1 && ok2 && ok3 && ok4 && ok5 && ok6) || year < 1970 || month < 1 || month > 12 || hour > 23 || minute > 59 || second > 59 {
		return 0, false
	}
	if day < 1 || day > time.Date(year, time.Month(month)+1, 0, 0, 0, 0, 0, time.UTC).Day() {
		return 0, false
	}
	i, millis := 19, 0
	if s[i] == '.' {
		i++
		start := i
		for i < len(s) && isDigit(s[i]) {
			if i-start < 3 {
				millis = millis*10 + int(s[i]-'0')
			}
			i++
		}
		if i == start || i-start > 9 {
			return 0, false
		}
		for n := i - start; n < 3; n++ {
			millis *= 10
		}
	}
	offset := 0
	switch {
	case i == len(s)-1 && s[i] == 'Z':
	case i == len(s)-6 && (s[i] == '+' || s[i] == '-') && s[i+3] == ':':
		hh, okH := num(i+1, i+3)
		mm, okM := num(i+4, i+6)
		if !okH || !okM || hh > 23 || mm > 59 {
			return 0, false
		}
		offset = hh*60 + mm
		if s[i] == '-' {
			offset = -offset
		}
	default:
		return 0, false
	}
	ms := time.Date(year, time.Month(month), day, hour, minute, second, 0, time.UTC).Unix()*1000 + int64(millis) - int64(offset)*60000
	return ms, ms >= 0
}

func formatTime(ms int64) string {
	return time.UnixMilli(ms).UTC().Format("2006-01-02T15:04:05.000Z")
}

type auditRecord struct {
	ms     int64
	source int // 0 gateway, 1 nono, 2 watch
	record []byte
}

func auditMain(args []string, stdout, stderr io.Writer) int {
	usage := func(message string) int {
		fmt.Fprintf(stderr, "devfence: %s\n%s", message, auditUsage)
		return exitUsage
	}
	if len(args) == 0 || args[0] != "export" {
		return usage("audit needs export")
	}
	type input struct {
		source int
		path   string
	}
	var inputs []input
	since, until := int64(-1), int64(-1)
	for i := 1; i < len(args); i++ {
		a := args[i]
		if a != "--gateway-log" && a != "--nono-dir" && a != "--watch-log" && a != "--since" && a != "--until" {
			return usage("unexpected " + a)
		}
		if i+1 >= len(args) {
			return usage(a + " needs a value")
		}
		i++
		switch a {
		case "--gateway-log", "--nono-dir", "--watch-log":
			if args[i] == "" {
				return usage(a + " needs a value")
			}
			inputs = append(inputs, input{map[string]int{"--gateway-log": 0, "--nono-dir": 1, "--watch-log": 2}[a], args[i]})
		default:
			bound := &since
			if a == "--until" {
				bound = &until
			}
			ms, ok := parseTime(args[i])
			if *bound != -1 {
				return usage(a + " given twice")
			}
			if !ok {
				return usage(a + " is not a valid time")
			}
			*bound = ms
		}
	}
	if len(inputs) == 0 {
		return usage("at least one --gateway-log, --nono-dir or --watch-log is needed")
	}
	var records []auditRecord
	add := func(data []byte, member, where string, source int) bool {
		out, raw, err := minifyObject(data, member)
		if err == nil {
			var ms int64
			ok := len(raw) >= 2 && raw[0] == '"' && !bytes.ContainsRune(raw, '\\')
			if ok {
				ms, ok = parseTime(string(raw[1 : len(raw)-1]))
			}
			if ok {
				records = append(records, auditRecord{ms, source, out})
				return true
			}
			err = errors.New("no valid time in member " + member)
		}
		fmt.Fprintf(stderr, "devfence: %s: %v\n", where, err)
		return false
	}
	for _, in := range inputs {
		if in.source != 1 {
			data, err := os.ReadFile(in.path)
			if err != nil {
				fmt.Fprintf(stderr, "devfence: cannot read %s\n", in.path)
				return exitIO
			}
			for n, line := range bytes.Split(data, []byte("\n")) {
				if len(line) > 0 && !add(line, "time", fmt.Sprintf("%s:%d", in.path, n+1), in.source) {
					return exitAudit
				}
			}
			continue
		}
		entries, err := os.ReadDir(in.path)
		if err != nil {
			fmt.Fprintf(stderr, "devfence: cannot read %s\n", in.path)
			return exitIO
		}
		var names []string
		for _, entry := range entries {
			if strings.HasSuffix(entry.Name(), ".json") && !entry.IsDir() {
				names = append(names, entry.Name())
			}
		}
		sort.Strings(names)
		for _, name := range names {
			path := filepath.Join(in.path, name)
			data, err := os.ReadFile(path)
			if err != nil {
				fmt.Fprintf(stderr, "devfence: cannot read %s\n", path)
				return exitIO
			}
			if !add(data, "started", path, 1) {
				return exitAudit
			}
		}
	}
	sort.SliceStable(records, func(i, j int) bool {
		if records[i].ms != records[j].ms {
			return records[i].ms < records[j].ms
		}
		return records[i].source < records[j].source
	})
	var out bytes.Buffer
	for _, r := range records {
		if (since != -1 && r.ms < since) || (until != -1 && r.ms >= until) {
			continue
		}
		source := [...]string{"gateway", "nono", "watch"}[r.source]
		fmt.Fprintf(&out, `{"source":"%s","time":"%s","record":%s}`+"\n", source, formatTime(r.ms), r.record)
	}
	stdout.Write(out.Bytes())
	return exitOK
}
