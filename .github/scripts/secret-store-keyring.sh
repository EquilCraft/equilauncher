#!/bin/sh
# Runs the OS secret store test against a throwaway gnome-keyring on a private
# D-Bus session, so no real keyring is touched. For CI and a Linux box with
# dbus-run-session and gnome-keyring installed.
set -eu

root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"

# Fixed on purpose: the keyring lives only as long as this script.
EQUIL_TEST_KEYRING_PASSWORD=equil-test-keyring
export EQUIL_TEST_KEYRING_PASSWORD

data=$(mktemp -d)
trap 'rm -rf "$data"' EXIT INT TERM
# gnome-keyring keeps its keyrings under XDG_DATA_HOME.
XDG_DATA_HOME=$data
export XDG_DATA_HOME

dbus-run-session -- sh -c '
set -eu
printf "%s" "$EQUIL_TEST_KEYRING_PASSWORD" |
    gnome-keyring-daemon --unlock --components=secrets >/dev/null
EQUIL_TEST_OS_SECRET_STORE=os \
    cargo test -p equil-core --test os_secret_store -- --nocapture
'
