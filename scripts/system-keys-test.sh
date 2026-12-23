#!/usr/bin/env bash
# Tests SystemKeyStore of rust/circlepost against a real key store.
#
# Linux: GNOME Keyring on a D-Bus of its own, with all its files in a temporary
# directory; the keyring of the person who runs this is not touched. Needs
# gnome-keyring and dbus (dbus-run-session).
# macOS and Windows: the login keychain and the Credential Manager of this
# user. The tests delete the entries they write.
set -euo pipefail
cd "$(dirname "$0")/.."

tests() { cargo test --locked --manifest-path rust/Cargo.toml -p circlepost --test system_keys -- --ignored --exact "$@"; }
round_trip=(keys_are_kept_apart_replaced_and_deleted works_on_the_blocking_pool)

if [ "$(uname -s)" != Linux ]; then
  tests "${round_trip[@]}"
  exit
fi

if [ "${1:-}" = --in-session ]; then
  # With a password the login keyring is created or unlocked; without one it
  # stays locked.
  daemon() {
    if [ $# -gt 0 ]; then
      printf '%s' "$1" | gnome-keyring-daemon --unlock --components=secrets --foreground >/dev/null 2>&1 &
    else
      gnome-keyring-daemon --start --components=secrets --foreground >/dev/null 2>&1 &
    fi
    pid=$!
    for _ in $(seq 50); do
      if dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner \
        string:org.freedesktop.secrets | grep -q 'boolean true'; then return; fi
      sleep 0.1
    done
    echo "gnome-keyring did not start" >&2
    exit 1
  }
  tests a_missing_store_is_an_error
  daemon test
  trap 'kill "$pid" 2>/dev/null || true' EXIT
  tests "${round_trip[@]}"
  tests leave_a_key_behind
  kill "$pid"; wait "$pid" 2>/dev/null || true
  daemon
  tests a_locked_store_is_an_error_and_never_a_missing_key
  exit
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
mkdir -m 700 "$dir/data" "$dir/run" "$dir/config" "$dir/services"
# A bus that starts no services: the missing store is then really missing.
cat > "$dir/bus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$dir/run</listen>
  <servicedir>$dir/services</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
# HOME stays, for cargo; the keyring only looks at the XDG directories.
XDG_DATA_HOME="$dir/data" XDG_RUNTIME_DIR="$dir/run" XDG_CONFIG_HOME="$dir/config" \
  timeout 600 dbus-run-session --config-file="$dir/bus.conf" -- "$0" --in-session
