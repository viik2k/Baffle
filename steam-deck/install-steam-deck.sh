#!/bin/bash
# Installs Baffle on a Steam Deck, or updates it: downloads the newest AppImage, adds it to Steam
# and starts it. Baffle makes its own menu entry and desktop icon the first time it starts.
# Needs no password, and touches nothing outside your home folder.
set -euo pipefail

repo=https://github.com/viik2k/Baffle

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
fail() { printf '\n\033[1;31m%s\033[0m\n' "$*" >&2; exit 1; }

part= # not local: it's still needed when the script ends
trap 'rm -f "$part"' EXIT

# In a function, so that half a download of this script does nothing.
main() {
  [ "$(uname -m)" = x86_64 ] || fail "Baffle needs a 64-bit PC or Steam Deck."
  [ "$(id -u)" != 0 ] || fail "Run this as yourself, not with sudo."

  say "Looking for the newest Baffle"
  local latest version target old log pid where="on your desktop"
  latest=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$repo/releases/latest") || fail "Can't reach GitHub. Is the Deck online?"
  version=${latest##*/v}
  [[ $version =~ ^[0-9]+(\.[0-9]+)+$ ]] || fail "GitHub gave an unexpected answer. Try again later."

  # Where it already is, so the icons and the entry in Steam keep working.
  target=$HOME/Applications/Baffle.AppImage
  old=$(sed -n 's/^TryExec=//p' "$HOME/.local/share/applications/baffle.desktop" 2>/dev/null | head -n 1 || true)
  if [ -n "$old" ] && [ -f "$old" ] && [ -w "$old" ]; then target=$old; fi

  say "Downloading Baffle $version"
  mkdir -p "$(dirname "$target")"
  part=$target.part
  curl -fL --retry 3 --progress-bar -o "$part" "$repo/releases/download/v$version/Baffle_${version}_amd64.AppImage" \
    || fail "The download didn't finish. Check the connection and the free space, then try again."
  [ "$(head -c 4 "$part" | tail -c 3)" = ELF ] || fail "The download is damaged. Try again."
  chmod +x "$part"
  mv -f "$part" "$target"

  local both="$where, and in Game Mode under Non-Steam games"
  if grep -qsaF "$target" "$HOME"/.local/share/Steam/userdata/*/config/shortcuts.vdf; then
    where=$both
  elif [ -x /usr/bin/steamos-add-to-steam ]; then
    say "Adding it to Steam"
    if /usr/bin/steamos-add-to-steam "$target" >/dev/null 2>&1; then where=$both
    else echo "That didn't work. In Baffle, press the three dots and then Add Baffle to Steam."; fi
  fi

  say "Starting Baffle"
  log=$(mktemp)
  setsid "$target" >"$log" 2>&1 </dev/null &
  pid=$!
  sleep 6
  if ! kill -0 "$pid" 2>/dev/null; then
    tail -n 15 "$log"
    fail "Baffle is installed, but it stopped right away. Please send the lines above to $repo/issues"
  fi
  rm -f "$log"
  say "Done. Baffle $version is $where."
}

main "$@"
