#!/bin/sh
# Runs a command in a container with Linux, such as `linux/run.sh cargo test --release -j 6`.
# The Blood core is made here first, because the container has no Blood. ABP_LINUX names another container, for a second checkout.
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.blood/bin:$PATH"
name=${ABP_LINUX:-abp-linux}
machine=$(docker version --format '{{.Server.Arch}}' | sed 's/arm64/aarch64/; s/amd64/x86_64/')
mkdir -p target/linux
# Otherwise the core needs a processor with AVX2.
if [ "$machine" = x86_64 ]; then export BLOOD_CPU=x86-64; fi
core=$PWD/target/linux/libviewcore.a
if [ ! -e "$core" ] || [ -n "$(find core -newer "$core")" ]; then
  (cd core && blood build viewcore --release --emit staticlib --target "$machine-unknown-linux-gnu" -o "$core")
fi
if ! docker container inspect "$name" >/dev/null 2>&1; then
  docker build -t "$name" linux
  # WebKit shuts pages in with user namespaces, which Docker forbids otherwise.
  docker run -d --init --name "$name" --security-opt "seccomp=$PWD/linux/seccomp.json" --security-opt systempaths=unconfined \
    --shm-size 512m -v "$PWD:/abplus" -v "$name-target:/target" "$name" sleep infinity
fi
docker start "$name" >/dev/null
exec docker exec "$name" "$@"
