#!/usr/bin/env bash
# Build against the distro's GTK 3; the resulting helper uses it at runtime.
set -euo pipefail
src="$(cd "$(dirname "$0")" && pwd)"
output="${1:?usage: bash native/linux-drag/build.sh /path/to/inbound-drag}"

pkg-config --exists 'gtk+-3.0 >= 3.22' || {
  echo 'Building inbound-drag requires pkg-config and GTK 3 development headers (3.22+).' >&2
  exit 1
}
# pkg-config emits separate compiler/linker flags.
# shellcheck disable=SC2046
"${CC:-cc}" -std=c11 -O2 -Wall -Wextra -Werror \
  $(pkg-config --cflags gtk+-3.0) "$src/inbound-drag.c" -o "$output" \
  $(pkg-config --libs gtk+-3.0)
