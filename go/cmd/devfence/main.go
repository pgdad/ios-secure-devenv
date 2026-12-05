package main

import (
	"os"

	"github.com/pgdad/ios-secure-devenv/go/internal/devfence"
)

func main() {
	os.Exit(devfence.Main(os.Args[1:], os.Stdout, os.Stderr))
}
