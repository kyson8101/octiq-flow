# Keep a log that only ever grows to a size.
#
# launchd appends the server's output to ~/.octiqflow/logs/server.log and
# server.err.log, and the restart helper appends to restart.log, for as long
# as the service is installed: nothing trimmed them (restart.log had reached
# 3.9 MB, server.err.log 2.9 MB). `rotate_log FILE` moves FILE to
# FILE-without-.log.previous.log once it is past the cap, replacing the one
# moved before, so at most about twice the cap is kept, and the last run's
# lines are still there to read. Called while nothing writes the file: the
# installer between stopping the old server and starting the new one, the
# restart helper before its first line.
#
# Sourced, not run. OCTIQ_LOG_CAP_BYTES overrides the cap (tests).

rotate_log() {
  local log="$1"
  local cap="${OCTIQ_LOG_CAP_BYTES:-5242880}"
  [[ -f "${log}" ]] || return 0
  local size
  size="$(wc -c < "${log}" 2>/dev/null | tr -d ' ')"
  [[ -n "${size}" ]] || return 0
  if (( size > cap )); then
    mv -f "${log}" "${log%.log}.previous.log" || true
  fi
  return 0
}
