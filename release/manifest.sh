#!/bin/sh
# Writes the signed list that AB+ finds updates in:
#   UPDATE_SIGNING_KEY=… release/manifest.sh 0.2.1 2001 notes.md https://…/v0.2.1 darwin-aarch64=ABplus.zip … > latest.json
# Only sh, jq and OpenSSL 3 run beside the key. What is signed is described in rune-update's `trust.rs`: `target_signing_message`.
set -eu
version=$1 number=$2 notes=$3 address=$4
shift 4
openssl=${OPENSSL:-openssl}
sum() { "$openssl" dgst -sha256 -r "$1" | cut -d ' ' -f 1; }

umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# An Ed25519 key in PKCS#8 is these 16 bytes and the 32 of the secret.
{
  printf '\060\056\002\001\000\060\005\006\003\053\145\160\004\042\004\040'
  printf %s "$UPDATE_SIGNING_KEY" | base64 -d
} > "$tmp/key"
unset UPDATE_SIGNING_KEY
theirs=${ABP_PUBLIC_KEY:-$(sed -n 's/^const KEY: &str = "\(.*\)";$/\1/p' "$(dirname "$0")/../src/update.rs")}
ours=$("$openssl" pkey -inform DER -in "$tmp/key" -pubout -outform DER | tail -c 32 | base64)
[ "$ours" = "$theirs" ] || { echo "This key does not belong to the one in src/update.rs." >&2; exit 1; }

# The signature doesn't cover the notes, but it covers this name.
artifact="notes-$(sum "$notes")"
echo '{}' > "$tmp/targets"
for target in "$@"; do
  system=${target%%=*} file=${target#*=}
  size=$(wc -c < "$file" | tr -d ' ') sum=$(sum "$file")
  printf '%s\000' rune-update-v1 target abplus "$artifact" stable "$number" "$version" "$system" "$size" "sha256:$sum" > "$tmp/message"
  "$openssl" pkeyutl -sign -rawin -keyform DER -inkey "$tmp/key" -in "$tmp/message" -out "$tmp/signature"
  jq --arg system "$system" --arg url "$address/$(basename "$file")" --argjson size "$size" --arg sum "$sum" \
    --arg signature "$(base64 < "$tmp/signature" | tr -d '\n')" \
    '.[$system] = { url: $url, size: $size, sha256: $sum, signature: $signature }' "$tmp/targets" > "$tmp/more"
  mv "$tmp/more" "$tmp/targets"
done
jq -n --arg version "$version" --argjson number "$number" --rawfile notes "$notes" --arg artifact "$artifact" --slurpfile targets "$tmp/targets" \
  '{ schema: 1, app: "abplus", artifact: $artifact, channel: "stable", sequence: $number,
     release: { version: $version, rollout_percent: 100, notes: $notes, targets: $targets[0] } }'
