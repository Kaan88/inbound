#!/usr/bin/env bash
# For a throwaway CI machine only: has Google Chrome install the packed .crx, which checks its header and signature.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
id=$(node scripts/pack-crx.mjs "$work/key.pem" "$work/test.crx" | sed -n 's/.*(ID \([a-p]*\)).*/\1/p')
version=$(node -p 'require("./manifest.json").version')
chmod -R a+rX "$work"
sudo mkdir -p /opt/google/chrome/extensions
install_json() { echo "{\"external_crx\": \"$1\", \"external_version\": \"$version\"}" | sudo tee "/opt/google/chrome/extensions/$id.json" > /dev/null; }

# $1: the crx, $2: a fresh profile. Succeeds when Chrome unpacked it into the profile.
installs() {
  install_json "$1"
  timeout 40 xvfb-run -a google-chrome --no-first-run --no-default-browser-check --user-data-dir="$2" about:blank > "$2.log" 2>&1 &
  local run=$!
  for _ in $(seq 60); do
    if compgen -G "$2/Default/Extensions/$id/*/manifest.json" > /dev/null; then kill "$run" 2> /dev/null || true; wait "$run" 2> /dev/null || true; return 0; fi
    sleep 0.5
  done
  wait "$run" 2> /dev/null || true
  return 1
}

installs "$work/test.crx" "$work/good" || { tail -20 "$work/good.log"; echo "Chrome did not install the packed extension"; exit 1; }
# The same file with one byte changed must be refused, or the check above proves nothing about the signature.
cp "$work/test.crx" "$work/bad.crx"
printf '\x01' | dd of="$work/bad.crx" bs=1 seek=$(($(stat -c %s "$work/bad.crx") - 30)) conv=notrunc status=none
cmp -s "$work/test.crx" "$work/bad.crx" && { echo "the changed file is the same"; exit 1; }
if installs "$work/bad.crx" "$work/bad"; then echo "Chrome installed a changed file"; exit 1; fi
echo "ok: Chrome installed the packed extension ($id) and refused a changed one"
