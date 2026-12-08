#!/usr/bin/env bash
# The service's logs are kept to a size: one past the cap is moved aside
# (replacing the one before), one at the cap or under it is left alone.
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
scratch="$(mktemp -d "${TMPDIR:-/tmp}/octiq-log-rotate-test.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }
# shellcheck source=log-rotate.sh
source "${REPO}/scripts/log-rotate.sh"
export OCTIQ_LOG_CAP_BYTES=10

printf '0123456789' > "$scratch/at-cap.log"
rotate_log "$scratch/at-cap.log"
[[ -f "$scratch/at-cap.log" && ! -e "$scratch/at-cap.previous.log" ]] || fail "a log at the cap was moved"

printf 'older run\n' > "$scratch/server.err.previous.log"
printf '0123456789A' > "$scratch/server.err.log"
rotate_log "$scratch/server.err.log"
[[ ! -e "$scratch/server.err.log" ]] || fail "a log past the cap was kept"
[[ "$(cat "$scratch/server.err.previous.log")" == "0123456789A" ]] || fail "the last run's lines were not kept"

rotate_log "$scratch/missing.log" || fail "a missing log is not an error"
echo "log rotation: ok"
