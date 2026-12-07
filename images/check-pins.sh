#!/bin/zsh
# FINAL product, image build. Compares installed programs with a pins file (images/pins):
#   zsh check-pins.sh <pins file> <folder of the programs> <tool>...
# A tool passes when a line of the pins file names it with the SHA-256 of the program
# file, and the program's `--version` ends in that line's version. The pins file must be
# well formed for the tool: every line of it has four fields. Any failure: a message per
# tool, exit 1.
set -uo pipefail
(( $# >= 3 )) || { echo "usage: zsh $0 <pins file> <folder of the programs> <tool>..." >&2; exit 2; }
pins=$1; dir=$2; shift 2
[[ -r "$pins" ]] || { echo "check-pins: cannot read $pins" >&2; exit 1; }
fail=0
bad() { echo "check-pins: $*" >&2; fail=1 }
for tool in "$@"; do
  lines=("${(@f)$(/usr/bin/awk -v t="$tool" '$1 == t' "$pins")}")
  [[ -n "${lines[1]:-}" ]] || { bad "$tool: no line in $pins"; continue; }
  program="$dir/$tool"
  [[ -f "$program" && -x "$program" ]] || { bad "$tool: no program at $program"; continue; }
  got=$(/usr/bin/shasum -a 256 "$program" | /usr/bin/awk '{print $1}')
  pinned="" malformed=0
  for line in $lines; do
    w=(${=line})
    [[ ${#w} == 4 && "$w[2]" =~ '^[0-9]+(\.[0-9]+){1,3}$' && "$w[3]" =~ '^[0-9a-f]{64}$' ]] || { malformed=1; break; }
    [[ "$w[3]" == "$got" ]] && pinned=$w[2] && build=$w[4]
  done
  (( malformed )) && { bad "$tool: bad line in $pins"; continue; }
  # the hash is judged first: a program that is not a pinned one is not run
  [[ -n "$pinned" ]] || { bad "$tool: SHA-256 is $got, which is not pinned"; continue; }
  version=$("$program" --version 2>/dev/null | /usr/bin/awk 'NR == 1 {print $NF}')
  [[ "$version" == "$pinned" ]] || { bad "$tool: version is ${version:-unknown}, pinned is $pinned"; continue; }
  echo "check-pins: $tool $pinned ($build) is a pinned program"
done
exit $fail
