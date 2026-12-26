#!/usr/bin/env bash
# Removes the Stalwart container started by start.sh, its data with it
# (its anonymous volumes too, which docker rm otherwise leaves behind).

set -eu

export DOCKER_HOST="${DOCKER_HOST:-unix:///run/user/1000/docker.sock}"

docker rm -f -v himalaya-cmp-stalwart >/dev/null 2>&1 || true
echo "stalwart removed"
