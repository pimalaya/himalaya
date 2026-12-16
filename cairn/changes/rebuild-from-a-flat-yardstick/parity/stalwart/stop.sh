#!/usr/bin/env bash
# Removes the Stalwart container started by start.sh, its data with it.

set -eu

export DOCKER_HOST="${DOCKER_HOST:-unix:///run/user/1000/docker.sock}"

docker rm -f himalaya-cmp-stalwart >/dev/null 2>&1 || true
echo "stalwart removed"
