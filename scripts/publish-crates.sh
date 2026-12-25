#!/usr/bin/env bash
# Publishes the workspace's crates to crates.io, dependencies first.
#
# A version that is already there is skipped: tinytop-link has its own version and
# does not change in every release, and a run that stopped half-way can be started
# again. Before anything is published, a skipped crate is compared with this
# checkout, because crates that build against an older one with the same number
# would only fail after the others are live.
#
# Needs CARGO_REGISTRY_TOKEN, cargo, curl and tar.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../agent"
# "name folder", in the order in which they depend on each other.
crates=(
  "tinytop-types crates/tinytop-types"
  "tinytop-collectors crates/tinytop-collectors"
  "tinytop-store crates/tinytop-store"
  "tinytop-link crates/tinytop-link"
  "tinytop ."
)

fail() {
  echo "::error::$*" >&2
  exit 1
}

[[ -n "${CARGO_REGISTRY_TOKEN:-}" ]] || fail "CARGO_REGISTRY_TOKEN secret is not configured"
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

# Whether crates.io has this version. Anything but a clear answer ends the run.
is_published() { # <name> <version>
  local name=$1 version=$2 status
  status=$(curl --silent --show-error --retry 3 --output "$work/index" --write-out '%{http_code}' \
    "https://index.crates.io/${name:0:2}/${name:2:2}/$name") || fail "crates.io can't be reached"
  case "$status" in
    200) grep --quiet --fixed-strings "\"vers\":\"$version\"" "$work/index" ;;
    404) return 1 ;;
    *) fail "crates.io answered $status for $name" ;;
  esac
}

# Fails when the published source is not the source in this checkout.
check_same() { # <name> <version> <folder>
  local name=$1 version=$2 folder=$3 file
  curl --silent --show-error --fail --location --retry 3 --output "$work/crate" \
    "https://static.crates.io/crates/$name/$name-$version.crate" ||
    fail "the published $name $version can't be downloaded"
  tar -xzf "$work/crate" -C "$work"
  # Cargo keeps the manifest as it was written under this name.
  mv "$work/$name-$version/Cargo.toml.orig" "$work/$name-$version/Cargo.toml"
  while IFS= read -r file; do
    cmp --silent "$work/$name-$version/$file" "$folder/$file" ||
      fail "$name $version is already published with another $file: give it a new version"
  done < <(cd "$work/$name-$version" && find . -name '*.rs' -o -path ./Cargo.toml)
}

missing=()
for crate in "${crates[@]}"; do
  read -r name folder <<<"$crate"
  version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$folder/Cargo.toml" | head -n 1)
  [[ -n "$version" ]] || fail "$folder/Cargo.toml names no version"
  if is_published "$name" "$version"; then
    check_same "$name" "$version" "$folder"
    echo "$name $version is already published"
  else
    missing+=("$name")
  fi
done

((${#missing[@]})) || exit 0
for name in "${missing[@]}"; do
  # Waits until the index has it, so the next one can depend on it.
  cargo publish --locked -p "$name"
done
