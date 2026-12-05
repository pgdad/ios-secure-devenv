// Package spec exposes the policy schema to the Go implementation.
package spec

import _ "embed"

// PolicySchema is spec/policy.schema.json.
//
//go:embed policy.schema.json
var PolicySchema string
