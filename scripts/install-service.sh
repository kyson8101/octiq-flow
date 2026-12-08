#!/usr/bin/env bash
#
# Install the OctiqFlow backend as a launchd user agent.
#
# It starts at login, restarts if it dies, and needs no window — so agents keep
# working with the app closed. It does NOT survive the lid closing: the Mac
# sleeps and everything on it sleeps too. That is a property of the machine,
# not of this service.
#
#   ./scripts/install-service.sh            # loopback only (for a tunnel)
#   ./scripts/install-service.sh 0.0.0.0    # network bind; needs Cloudflare Access config
#
# Undo with:  ./scripts/install-service.sh --uninstall
set -euo pipefail

LABEL="com.kyson.octiqflow.server"
HOME_DIR="${HOME}"
INSTALL_DIR="${HOME_DIR}/.octiqflow/bin"
LOG_DIR="${HOME_DIR}/.octiqflow/logs"
PLIST="${HOME_DIR}/Library/LaunchAgents/${LABEL}.plist"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

if [[ "${1:-}" == "--uninstall" ]]; then
  launchctl bootout "gui/$(id -u)/${LABEL}" 2>/dev/null || true
  rm -f "${PLIST}"
  echo "Removed ${LABEL}. The binary is still at ${INSTALL_DIR}/octiq-server."
  exit 0
fi

BIND="${1:-127.0.0.1}"
PORT="${OCTIQ_WEB_PORT:-1421}"

BUILT="${REPO}/src-tauri/target/release-local/octiq-server"
# Pin the target directory even when CARGO_TARGET_DIR is inherited. Never copy
# an old binary after Cargo successfully builds somewhere else.
# The installed binary is copied out of target/, so an existing local file
# says nothing about whether it reflects this checkout. Always rebuild before
# replacing a service; otherwise a frontend/source edit can look deployed while
# launchd quietly keeps running yesterday's server.
echo "Building the server…"
(cd "${REPO}/src-tauri" && cargo build --profile release-local --bin octiq-server --target-dir "${REPO}/src-tauri/target")

# The browser bundle is served directly from web/dist. Building it as part of
# installation keeps a frontend edit and backend restart from deploying a
# mismatched protocol by accident.
if ! command -v pnpm >/dev/null 2>&1; then
  echo "pnpm is required to build the browser client before installation." >&2
  exit 1
fi
echo "Building the browser client…"
(cd "${REPO}/web" && pnpm build)

mkdir -p "${INSTALL_DIR}" "${LOG_DIR}" "$(dirname "${PLIST}")"

# Copied rather than pointed at, so a `cargo clean` or a rebuild mid-session
# cannot pull the binary out from under a running service.
cp "${BUILT}" "${INSTALL_DIR}/octiq-server"

# Write down WHICH COMMIT just became the thing that runs.
#
# Nothing else records it. The binary carries no version of its source, and
# mtimes only ever say "newer than", so "is my fix actually live?" had no
# answer — which is the question the chat status line's Release row asks. This
# is the only moment that answer exists, so it is written here, next to the
# copy that makes it true.
COMMIT="$(git -C "${REPO}" rev-parse HEAD 2>/dev/null || true)"
if [[ -n "${COMMIT}" ]]; then
  printf '{"commit":"%s","branch":"%s","shippedAt":"%s"}\n' \
    "${COMMIT}" \
    "$(git -C "${REPO}" rev-parse --abbrev-ref HEAD 2>/dev/null || echo unknown)" \
    "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    > "${HOME_DIR}/.octiqflow/live-build.json"
fi

# Sign it, so macOS stops asking for the same folder after every build.
#
# A privacy prompt ("… would like to access files in your Downloads folder") is
# remembered against the binary's code signature. Cargo leaves an AD-HOC one,
# which is a hash of the contents — so every rebuild is a different program to
# macOS, the old grant does not apply, and the prompt comes back. Worse, the
# prompt is attributed to this process rather than to `claude`, because TCC
# blames the RESPONSIBLE process, and a launchd job is the responsible process
# for everything it spawns. Answered on a desktop nobody is watching, it stalls
# a chat with no card and nothing in the log.
#
# `--identifier` is pinned deliberately: cargo's default identifier carries a
# hash (`octiq_server-759ccb88730a5c8d`) and the grant is keyed on the
# identifier as well as the signer.
#
# Best-effort. There is no signing identity on a fresh machine and this must
# not stop an install — an ad-hoc binary works fine, it just asks more often.
SIGN_ID="${OCTIQ_SIGN_ID:-optiqFlow}"
if security find-identity -p codesigning 2>/dev/null | grep -q "\"${SIGN_ID}\""; then
  codesign --force --sign "${SIGN_ID}" \
    --identifier net.pandaworks.octiqflow.server \
    "${INSTALL_DIR}/octiq-server" >/dev/null 2>&1 &&
    echo "Signed as ${SIGN_ID}." ||
    echo "Could not sign; carrying on unsigned." >&2
else
  echo "No '${SIGN_ID}' signing identity — leaving the binary ad-hoc signed." >&2
  echo "  (macOS will re-ask for folder access after every rebuild.)" >&2
fi

# PATH matters: launchd starts with a bare one, and the agents are found
# through it. The login shell fixes this up for the agent processes themselves,
# but the server looks up `claude` and `codex` to report what is installed.
cat > "${PLIST}" <<PLIST_EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${LABEL}</string>

  <key>ProgramArguments</key>
  <array>
    <string>${INSTALL_DIR}/octiq-server</string>
  </array>

  <key>EnvironmentVariables</key>
  <dict>
    <key>OCTIQ_WEB</key>
    <string>1</string>
    <key>OCTIQ_WEB_BIND</key>
    <string>${BIND}</string>
    <key>OCTIQ_WEB_PORT</key>
    <string>${PORT}</string>
    <key>PATH</key>
    <string>${HOME_DIR}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    <key>SHELL</key>
    <string>${SHELL:-/bin/zsh}</string>
  </dict>

  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>10</integer>
  <key>ProcessType</key>
  <string>Background</string>

  <key>StandardOutPath</key>
  <string>${LOG_DIR}/server.log</string>
  <key>StandardErrorPath</key>
  <string>${LOG_DIR}/server.err.log</string>
</dict>
</plist>
PLIST_EOF

# Stopping and starting are not two commands, they are one command and a wait.
#
# `bootout` returns before launchd has finished releasing the label, so a
# `bootstrap` fired straight after it can lose the race and fail with
# "Bootstrap failed: 5: Input/output error". Under `set -e` that ends the
# script with the OLD server already stopped and the new one never started —
# the backend is simply down, and the one line of output does not say so. So:
# wait for the label to actually go, then retry a few times.
launchctl bootout "gui/$(id -u)/${LABEL}" 2>/dev/null || true

for _ in 1 2 3 4 5 6 7 8 9 10; do
  launchctl print "gui/$(id -u)/${LABEL}" >/dev/null 2>&1 || break
  sleep 0.5
done

# Nothing writes the server's logs between the stop above and the start
# below, so this is where they are kept to a size.
# shellcheck source=log-rotate.sh
source "${REPO}/scripts/log-rotate.sh"
rotate_log "${LOG_DIR}/server.log"
rotate_log "${LOG_DIR}/server.err.log"

started=""
for attempt in 1 2 3 4 5; do
  if launchctl bootstrap "gui/$(id -u)" "${PLIST}" 2>/dev/null; then
    started="yes"
    break
  fi
  echo "  bootstrap attempt ${attempt} failed, waiting for launchd…"
  sleep 1
done

if [[ -z "${started}" ]]; then
  echo
  echo "Could not start ${LABEL}. THE BACKEND IS NOT RUNNING." >&2
  echo "Try:  launchctl bootstrap gui/$(id -u) ${PLIST}" >&2
  exit 1
fi

# Started is not the same as listening. A binary that dies on startup leaves
# launchd happy and the port shut, and the next thing anyone does is wonder why
# the page will not load.
for _ in 1 2 3 4 5 6 7 8 9 10; do
  if lsof -nP -iTCP:"${PORT}" -sTCP:LISTEN >/dev/null 2>&1; then
    break
  fi
  sleep 0.5
done
if ! lsof -nP -iTCP:"${PORT}" -sTCP:LISTEN >/dev/null 2>&1; then
  echo
  echo "${LABEL} was started but nothing is listening on ${PORT}." >&2
  echo "The log will say why:  tail ${LOG_DIR}/server.err.log" >&2
  exit 1
fi

echo
echo "Installed ${LABEL}, bound to ${BIND}:${PORT}."
echo "  logs:    ${LOG_DIR}/server.log"
echo "  stop:    launchctl bootout gui/$(id -u)/${LABEL}"
echo "  remove:  $0 --uninstall"
echo
# The server is already listening by this point — the wait above saw to that —
# so the URL can simply be read out of the log rather than promised for later.
echo "Open:"
grep 'OctiqFlow: http' "${LOG_DIR}/server.log" | tail -1 | sed 's/^\[web\] OctiqFlow: /  /'
