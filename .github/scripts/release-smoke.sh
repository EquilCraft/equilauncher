#!/bin/sh
# Smoke-tests a built equil-publisher: its version must be the release
# version, and it must make a key, publish a one-profile repository and serve
# it, answering /meta with the spec version. Needs curl.
# Usage: release-smoke.sh PUBLISHER
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)

if [ $# -ne 1 ]; then
    echo "usage: release-smoke.sh PUBLISHER" >&2
    exit 2
fi
case $1 in
/*) publisher=$1 ;;
*) publisher=$(pwd)/$1 ;;
esac

version=$(sh "$root/.github/scripts/release-version.sh")
got=$("$publisher" --version)
if [ "$got" != "equil-publisher $version" ]; then
    echo "smoke: expected 'equil-publisher $version', got '$got'" >&2
    exit 1
fi

work=$(mktemp -d)
serve_pid=""

cleanup() {
    if [ -n "$serve_pid" ]; then
        kill "$serve_pid" 2>/dev/null || true
        wait "$serve_pid" 2>/dev/null || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

repo=$work/repo
mkdir -p "$repo/main/client/libraries" "$repo/runtimes/java17-linux-x86_64/bin"
cat >"$repo/main/profile.toml" <<'TOML'
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]

[java]
dir = "runtimes/java17"
executable = "bin/java"
TOML
printf 'library\n' >"$repo/main/client/libraries/lib.jar"
printf '#!java17\n' >"$repo/runtimes/java17-linux-x86_64/bin/java"
chmod 755 "$repo/runtimes/java17-linux-x86_64/bin/java"

"$publisher" keygen "$work/key" >/dev/null
"$publisher" publish --repo "$repo" --storage "$work/storage" --key-file "$work/key" >/dev/null

"$publisher" serve --memory --bind 127.0.0.1:0 --storage "$work/storage" \
    >"$work/serve.out" 2>"$work/serve.err" &
serve_pid=$!

url=""
tries=0
while [ -z "$url" ]; do
    url=$(sed -n 's/^listening on //p' "$work/serve.out" | head -n 1)
    [ -n "$url" ] && break
    if ! kill -0 "$serve_pid" 2>/dev/null; then
        echo "smoke: serve exited early:" >&2
        cat "$work/serve.err" >&2
        exit 1
    fi
    tries=$((tries + 1))
    if [ "$tries" -gt 300 ]; then
        echo "smoke: serve did not report its address within 30 s" >&2
        exit 1
    fi
    sleep 0.1
done

meta=$(curl -fsS -H 'Equil-Spec-Version: 1' "${url}meta")
case $meta in
*'"spec_version":1'*) ;;
*)
    echo "smoke: unexpected /meta answer: $meta" >&2
    exit 1
    ;;
esac

echo "smoke: ok"
