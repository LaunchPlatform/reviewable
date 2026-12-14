#!/usr/bin/env bash
# Shared by release.sh and sign-release.sh.
# A cached PIN plus a touch policy of off or cached lets a plugged-in
# YubiKey sign with no prompt. Drop that cache, and refuse a card that
# will not ask for a PIN and a tap on every signature.

if [ -z "${GPG_SIGN_GUARD_GRIPS+x}" ]; then
  GPG_SIGN_GUARD_GRIPS=()
fi
GPG_SIGN_GUARD_CARD="${GPG_SIGN_GUARD_CARD:-0}"

gpg_sign_guard_uif_mode() {
  python3 - "$1" <<'PY'
import sys
import urllib.parse

payload = sys.argv[1].strip()
if not payload:
    raise SystemExit("empty UIF-1 status")
if payload.startswith("%"):
    payload = urllib.parse.unquote(payload)
raw = payload.encode("latin1")
# Some agents print the two bytes as hex text ("01 20") instead of raw bytes.
if (
    len(raw) >= 2
    and raw[:2].decode("ascii", "ignore").lower() in {"00", "01", "02", "03", "04"}
    and (len(raw) == 2 or raw[2:3] in {b" ", b"\t"})
):
    print(int(raw[:2], 16))
else:
    print(raw[0])
PY
}

gpg_sign_guard_uif_name() {
  case "$1" in
    0) printf '%s' "off" ;;
    1) printf '%s' "on" ;;
    2) printf '%s' "fixed" ;;
    3) printf '%s' "cached" ;;
    4) printf '%s' "cached-fixed" ;;
    *) printf 'unknown (%s)' "$1" ;;
  esac
}

# Prints the refusal, and returns 1, when the card would sign without a
# fresh PIN or without a tap. Mode 1 is "on" and mode 2 is "fixed".
# Mode 3 is "cached", which skips the tap for about 15 seconds.
gpg_sign_guard_check_card() {
  local forcepin="$1"
  local mode="$2"
  local bad=0
  local name

  if [ "$forcepin" != "1" ]; then
    echo "The card keeps the signature PIN verified while it stays plugged in." >&2
    echo "Force a PIN for every signature. forcesig toggles, so run list afterwards and confirm it says 'Signature PIN ....: forced':" >&2
    echo "  gpg --edit-card" >&2
    echo "  admin" >&2
    echo "  forcesig" >&2
    bad=1
  fi
  case "$mode" in
    1 | 2) ;;
    *)
      name="$(gpg_sign_guard_uif_name "$mode")"
      echo "The signature touch policy is ${name}. A plugged-in YubiKey can sign without a tap." >&2
      echo "Require a tap for every signature. Do not use cached:" >&2
      echo "  gpg --edit-card" >&2
      echo "  admin" >&2
      echo "  uif 1 on" >&2
      bad=1
      ;;
  esac
  return "$bad"
}

# stdin: `gpg --with-colons --list-secret-keys --with-keygrip` output.
# $1: primary fingerprint. Prints "card|file <keygrip>" for the key that
# will sign. An exact fingerprint match wins. Otherwise every usable
# signing subkey of that primary is listed.
gpg_sign_guard_select_keys() {
  # The program is an argument so the colon listing can stay on stdin.
  python3 -c '
import sys

wanted = sys.argv[1].replace(" ", "").lower()
current = None
usable = []
for line in sys.stdin.read().splitlines():
    parts = line.split(":")
    if not parts or not parts[0]:
        continue
    kind = parts[0]
    if kind.startswith("sec") or kind.startswith("ssb"):
        caps = parts[11] if len(parts) > 11 else ""
        current = [kind, caps, "", ""]
        continue
    if current is None:
        continue
    if kind == "fpr":
        current[2] = (parts[9] if len(parts) > 9 else "").replace(" ", "").lower()
    elif kind == "grp":
        current[3] = (parts[9] if len(parts) > 9 else "").replace(" ", "")
        rectype, caps, fpr, grip = current
        current = None
        if "#" in rectype or not grip or "s" not in caps:
            continue
        where = "card" if ">" in rectype else "file"
        usable.append((where, grip, fpr))

exact = [item for item in usable if item[2] == wanted]
chosen = exact or usable
for where, grip, _fpr in chosen:
    print(f"{where} {grip}")
' "$1"
}

# Read the whole agent reply. Do not exit awk early: under pipefail that
# SIGPIPE aborts the release the same way `git log | head` did.
gpg_sign_guard_uif_payload() {
  awk '
    /^S UIF-1 / { sub(/^S UIF-1 /, ""); payload = $0; found = 1; next }
    /^D / && !found { sub(/^D /, ""); data = $0 }
    END { if (found) print payload; else if (data != "") print data }
  '
}

gpg_sign_guard_agent_ok() {
  awk 'BEGIN { found = 0 } /^OK/ { found = 1 } END { exit !found }'
}

gpg_sign_guard_clear() {
  local grip output

  if [ "${#GPG_SIGN_GUARD_GRIPS[@]}" -eq 0 ]; then
    return 0
  fi
  for grip in "${GPG_SIGN_GUARD_GRIPS[@]}"; do
    output="$(gpg-connect-agent --quiet "CLEAR_PASSPHRASE ${grip}" /bye)" || true
    if ! printf '%s\n' "$output" | gpg_sign_guard_agent_ok; then
      echo "Could not drop the cached passphrase for signing key ${grip}." >&2
      printf '%s\n' "$output" >&2
      return 1
    fi
  done
  if [ "$GPG_SIGN_GUARD_CARD" = "1" ]; then
    # Slot 1 is the OpenPGP signature PIN. Clearing it locks the card
    # again without dropping an authentication session used by SSH.
    output="$(gpg-connect-agent --quiet 'SCD PASSWD --clear 1' /bye 2>&1)" || true
    if ! printf '%s\n' "$output" | gpg_sign_guard_agent_ok; then
      if ! gpgconf --kill scdaemon; then
        echo "Could not lock the card signature PIN. Unplug the YubiKey before leaving it in the machine." >&2
        printf '%s\n' "$output" >&2
        return 1
      fi
    fi
  fi
}

gpg_sign_guard_prepare() {
  local fpr="$1"
  local listing selected kind grip card forcepin payload mode

  if ! command -v gpg-connect-agent >/dev/null 2>&1; then
    echo "gpg-connect-agent is required to drop a cached signing PIN." >&2
    return 1
  fi

  listing="$(gpg --batch --with-colons --list-secret-keys --with-keygrip "$fpr")"
  selected="$(printf '%s\n' "$listing" | gpg_sign_guard_select_keys "$fpr")"
  if [ -z "$selected" ]; then
    echo "No usable signing key for ${fpr}." >&2
    return 1
  fi

  GPG_SIGN_GUARD_GRIPS=()
  GPG_SIGN_GUARD_CARD=0
  while read -r kind grip; do
    [ -n "$kind" ] || continue
    GPG_SIGN_GUARD_GRIPS+=("$grip")
    if [ "$kind" = "card" ]; then
      GPG_SIGN_GUARD_CARD=1
    fi
  done <<<"$selected"

  if [ "$GPG_SIGN_GUARD_CARD" = "1" ]; then
    if ! card="$(gpg --batch --with-colons --card-status 2>/dev/null)"; then
      echo "The signing key is on a card, but no card is available. Insert the YubiKey and run this again." >&2
      return 1
    fi
    forcepin="$(printf '%s\n' "$card" | awk -F: '/^forcepin:/{print $2; exit}')"
    payload="$(gpg-connect-agent --quiet 'SCD GETATTR UIF-1' /bye | gpg_sign_guard_uif_payload)"
    if [ -z "$payload" ]; then
      echo "Could not read the signature touch policy from the card." >&2
      return 1
    fi
    mode="$(gpg_sign_guard_uif_mode "$payload")"
    gpg_sign_guard_check_card "$forcepin" "$mode"
  fi

  gpg_sign_guard_clear
  if [ "$GPG_SIGN_GUARD_CARD" = "1" ]; then
    echo "Dropped the cached signing PIN. This signature asks for the PIN and a tap."
  else
    echo "Dropped the cached signing passphrase."
  fi
}

gpg_sign_guard_test() {
  local mode failed
  failed=0

  local payload
  payload="$(printf '%s\n' 'S UIF-1 %03%20' 'OK' | gpg_sign_guard_uif_payload)"
  mode="$(gpg_sign_guard_uif_mode "$payload")"
  [ "$mode" = "3" ] || { echo "agent reply parsed as ${mode}" >&2; failed=1; }
  payload="$(printf '%s\n' 'D %01%20' 'OK' | gpg_sign_guard_uif_payload)"
  mode="$(gpg_sign_guard_uif_mode "$payload")"
  [ "$mode" = "1" ] || { echo "data reply parsed as ${mode}" >&2; failed=1; }

  mode="$(gpg_sign_guard_uif_mode '%01%20')"
  [ "$mode" = "1" ] || { echo "percent-encoded on parsed as ${mode}" >&2; failed=1; }
  mode="$(gpg_sign_guard_uif_mode '%02%20')"
  [ "$mode" = "2" ] || { echo "fixed parsed as ${mode}" >&2; failed=1; }
  mode="$(gpg_sign_guard_uif_mode '%03%20')"
  [ "$mode" = "3" ] || { echo "cached parsed as ${mode}" >&2; failed=1; }
  mode="$(gpg_sign_guard_uif_mode '01 20')"
  [ "$mode" = "1" ] || { echo "hex on parsed as ${mode}" >&2; failed=1; }
  mode="$(gpg_sign_guard_uif_mode "$(printf '\001\040')")"
  [ "$mode" = "1" ] || { echo "raw on parsed as ${mode}" >&2; failed=1; }

  gpg_sign_guard_check_card 1 1 >/dev/null || { echo "on + forced was refused" >&2; failed=1; }
  gpg_sign_guard_check_card 1 2 >/dev/null || { echo "fixed + forced was refused" >&2; failed=1; }
  if gpg_sign_guard_check_card 0 1 >/dev/null 2>&1; then
    echo "unforced PIN was accepted" >&2
    failed=1
  fi
  if gpg_sign_guard_check_card 1 3 >/dev/null 2>&1; then
    echo "cached touch was accepted" >&2
    failed=1
  fi
  if gpg_sign_guard_check_card 1 0 >/dev/null 2>&1; then
    echo "touch off was accepted" >&2
    failed=1
  fi

  local selected
  # Capabilities are field 12. Fingerprints and keygrips are field 10.
  selected="$(
    {
      printf '%s\n' 'sec#:::::::::::c:'
      printf '%s\n' 'fpr:::::::::primaryfpr:'
      printf '%s\n' 'grp:::::::::primarygrip:'
      printf '%s\n' 'ssb>:::::::::::s:'
      printf '%s\n' 'fpr:::::::::subfpr:'
      printf '%s\n' 'grp:::::::::cardgrip:'
    } | gpg_sign_guard_select_keys primaryfpr
  )"
  [ "$selected" = "card cardgrip" ] || { echo "card subkey select got: ${selected}" >&2; failed=1; }

  selected="$(
    {
      printf '%s\n' 'sec:::::::::::sc:'
      printf '%s\n' 'fpr:::::::::primaryfpr:'
      printf '%s\n' 'grp:::::::::filegrip:'
      printf '%s\n' 'ssb>:::::::::::s:'
      printf '%s\n' 'fpr:::::::::subfpr:'
      printf '%s\n' 'grp:::::::::cardgrip:'
    } | gpg_sign_guard_select_keys primaryfpr
  )"
  [ "$selected" = "file filegrip" ] || { echo "exact primary select got: ${selected}" >&2; failed=1; }

  if [ "$failed" -ne 0 ]; then
    echo "gpg-sign-guard tests failed" >&2
    return 1
  fi
  echo "gpg-sign-guard tests passed"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  set -euo pipefail
  if [ "${1:-}" != "--test" ]; then
    echo "Source this file from release.sh, or run it with --test." >&2
    exit 1
  fi
  gpg_sign_guard_test
fi
