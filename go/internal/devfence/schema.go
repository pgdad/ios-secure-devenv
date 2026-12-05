package devfence

import (
	"regexp"
	"strconv"
	"strings"
	"unicode/utf8"
)

// schemaCheck interprets the subset of JSON Schema 2020-12 that
// spec/policy.schema.json uses and collects the failing instance locations.
type schemaCheck struct {
	root     map[string]any
	failures map[string]bool
	patterns map[string]*regexp.Regexp
}

func escapePointer(s string) string {
	return strings.ReplaceAll(strings.ReplaceAll(s, "~", "~0"), "/", "~1")
}

func (c *schemaCheck) match(pattern, s string) bool {
	re, ok := c.patterns[pattern]
	if !ok {
		re = regexp.MustCompile(pattern)
		c.patterns[pattern] = re
	}
	return re.MatchString(s)
}

func typeOf(v any) string {
	switch v.(type) {
	case nil:
		return "null"
	case bool:
		return "boolean"
	case int64:
		return "integer"
	case string:
		return "string"
	case []any:
		return "array"
	default:
		return "object"
	}
}

// valid reports whether inst matches schema; failures are recorded when record is true.
func (c *schemaCheck) valid(schema map[string]any, inst any, ptr string, record bool) bool {
	ok := true
	fail := func() {
		ok = false
		if record {
			c.failures[ptr] = true
		}
	}
	if ref, has := schema["$ref"].(string); has {
		target := c.root["$defs"].(map[string]any)[strings.TrimPrefix(ref, "#/$defs/")].(map[string]any)
		if !c.valid(target, inst, ptr, record) {
			ok = false
		}
	}
	if t, has := schema["type"].(string); has && typeOf(inst) != t {
		fail()
		return false
	}
	if want, has := schema["const"]; has && canonicalJSON(want) != canonicalJSON(inst) {
		fail()
	}
	if options, has := schema["enum"].([]any); has {
		found := false
		for _, o := range options {
			if canonicalJSON(o) == canonicalJSON(inst) {
				found = true
			}
		}
		if !found {
			fail()
		}
	}
	if sub, has := schema["not"].(map[string]any); has && c.valid(sub, inst, ptr, false) {
		fail()
	}
	switch v := inst.(type) {
	case string:
		if p, has := schema["pattern"].(string); has && !c.match(p, v) {
			fail()
		}
		if n, has := schema["maxLength"].(int64); has && int64(utf8.RuneCountInString(v)) > n {
			fail()
		}
		if n, has := schema["minLength"].(int64); has && int64(utf8.RuneCountInString(v)) < n {
			fail()
		}
	case int64:
		if n, has := schema["minimum"].(int64); has && v < n {
			fail()
		}
		if n, has := schema["maximum"].(int64); has && v > n {
			fail()
		}
	case []any:
		if n, has := schema["maxItems"].(int64); has && int64(len(v)) > n {
			fail()
		}
		if n, has := schema["minItems"].(int64); has && int64(len(v)) < n {
			fail()
		}
		if u, has := schema["uniqueItems"].(bool); has && u {
			seen := map[string]bool{}
			for _, e := range v {
				key := canonicalJSON(e)
				if seen[key] {
					fail()
					break
				}
				seen[key] = true
			}
		}
		if items, has := schema["items"].(map[string]any); has {
			for i, e := range v {
				if !c.valid(items, e, ptr+"/"+strconv.Itoa(i), record) {
					ok = false
				}
			}
		}
	case map[string]any:
		if req, has := schema["required"].([]any); has {
			for _, r := range req {
				if _, present := v[r.(string)]; !present {
					fail()
				}
			}
		}
		props, _ := schema["properties"].(map[string]any)
		for _, k := range sortedKeys(v) {
			if sub, has := props[k].(map[string]any); has {
				if !c.valid(sub, v[k], ptr+"/"+escapePointer(k), record) {
					ok = false
				}
			} else if ap, has := schema["additionalProperties"].(bool); has && !ap {
				fail()
			}
		}
	}
	return ok
}

// schemaFailures returns the failing instance locations, unsorted.
func schemaFailures(schema map[string]any, inst any) []string {
	c := &schemaCheck{root: schema, failures: map[string]bool{}, patterns: map[string]*regexp.Regexp{}}
	c.valid(schema, inst, "", true)
	out := make([]string, 0, len(c.failures))
	for p := range c.failures {
		out = append(out, p)
	}
	return out
}
