#!/bin/sh
# Prints the body of a CHANGELOG section: the lines after the heading that
# starts with `## [VERSION]`, up to the next line starting with `## ` or the
# end of the file, without blank lines at either end. Exits 1 with a message
# when the section is missing or empty.
# Usage: release-notes.sh VERSION [CHANGELOG]
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: release-notes.sh VERSION [CHANGELOG]" >&2
    exit 2
fi
version=$1
changelog=${2:-$root/CHANGELOG.md}

if [ ! -f "$changelog" ]; then
    echo "release-notes: no such file: $changelog" >&2
    exit 1
fi

status=0
# The heading is compared as plain text, and ends with `]`: 1.0.0 never
# matches 1.0.01 or 1.0.0-rc.1.
RELEASE_VERSION=$version awk '
    BEGIN {
        head = "## [" ENVIRON["RELEASE_VERSION"] "]"
        n = length(head)
    }
    substr($0, 1, 3) == "## " {
        if (inside) exit
        if (substr($0, 1, n) == head) { inside = 1; found = 1 }
        next
    }
    inside { lines[++count] = $0 }
    END {
        if (!found) exit 2
        first = 1
        while (first <= count && lines[first] ~ /^[ \t\r]*$/) first++
        last = count
        while (last >= first && lines[last] ~ /^[ \t\r]*$/) last--
        if (first > last) exit 3
        for (i = first; i <= last; i++) print lines[i]
    }
' "$changelog" || status=$?

case $status in
0) ;;
2)
    echo "release-notes: no section for $version in $changelog" >&2
    exit 1
    ;;
3)
    echo "release-notes: the section for $version in $changelog is empty" >&2
    exit 1
    ;;
*)
    echo "release-notes: awk failed ($status)" >&2
    exit 1
    ;;
esac
