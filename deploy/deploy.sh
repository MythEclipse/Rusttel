#!/usr/bin/env bash
# ─── Rusttel host-side deploy ────────────────────────────────────────────────
#
# Runs ON the deployment host (orangevps) as the deploy user (code, passwordless
# sudo), invoked by .github/workflows/deploy.yml after it has shipped this file
# and a short-lived GitHub token over the SSH command channel.
#
# The runner never uploads the release payload. This script pulls the
# `rusttel-release` artifact of the current run from the GitHub API, verifies
# its sha256 digest, installs it under /opt/rusttel/releases/<sha>, points the
# `current` symlink at it, runs migrations through the app's BWS environment,
# restarts the web + scheduler units, checks /up and rolls back on failure.
#
# Usage: deploy.sh <artifact-id> <owner/repo> <git-sha>
set -Eeuo pipefail

log() { printf '[rusttel-deploy] %s\n' "$*"; }
die() { printf '[rusttel-deploy] ERROR: %s\n' "$*" >&2; exit 1; }

ARTIFACT_ID="${1:-}"
REPO="${2:-}"
SHA="${3:-}"
[[ "$ARTIFACT_ID" =~ ^[0-9]+$ ]] || die "usage: deploy.sh <artifact-id> <owner/repo> <sha>"
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "invalid repository '$REPO'"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || die "invalid sha '$SHA'"

APP_ROOT=/opt/rusttel
RELEASES="$APP_ROOT/releases"
CURRENT="$APP_ROOT/current"
APP_USER=rusttel
APP_GROUP=rusttel
STATE_DIR=/var/lib/rusttel
STORAGE_DIR="$STATE_DIR/storage"
HEALTH_URL=http://127.0.0.1:8000/up
KEEP_RELEASES="${KEEP_RELEASES:-3}"
TOKEN_FILE="${RUSTTEL_GH_TOKEN_FILE:-/tmp/rusttel-gh-token}"

[[ -r "$TOKEN_FILE" ]] || die "missing GitHub token file $TOKEN_FILE"
command -v curl >/dev/null 2>&1 || die "curl not found"
command -v unzip >/dev/null 2>&1 || die "unzip not found"

WORK="$(mktemp -d /tmp/rusttel-release.XXXXXX)"
trap 'rm -rf "$WORK"' EXIT

# ─── runtime user and persistent state ───────────────────────────────────────
if ! id "$APP_USER" >/dev/null 2>&1; then
  log "creating system user $APP_USER"
  sudo -n useradd --system --home-dir "$STATE_DIR" --shell /usr/sbin/nologin "$APP_USER"
fi
if getent group bws >/dev/null 2>&1; then
  sudo -n usermod -aG bws "$APP_USER" >/dev/null 2>&1 || true
fi
sudo -n mkdir -p "$STATE_DIR" "$STORAGE_DIR" "$RELEASES"
sudo -n chown -R "$APP_USER:$APP_GROUP" "$STATE_DIR"
sudo -n chmod 750 "$STATE_DIR" "$STORAGE_DIR"

# ─── pull the artifact of this run ───────────────────────────────────────────
TOKEN="$(tr -d '\r\n' < "$TOKEN_FILE")"
log "downloading artifact $ARTIFACT_ID from $REPO"
curl -L --fail --silent --show-error \
  --retry 3 --retry-delay 2 --retry-all-errors \
  --max-time 300 --connect-timeout 20 \
  -H "Authorization: Bearer $TOKEN" \
  -H "Accept: application/vnd.github+json" \
  -o "$WORK/artifact.zip" \
  "https://api.github.com/repos/${REPO}/actions/artifacts/${ARTIFACT_ID}/zip"

mkdir -p "$WORK/stage" "$WORK/payload"
unzip -q "$WORK/artifact.zip" -d "$WORK/stage"

expected="$(tr -d '[:space:]' < "$WORK/stage/payload.sha256")"
actual="$(sha256sum "$WORK/stage/payload.tar.gz" | awk '{print $1}')"
[[ "$actual" = "$expected" ]] || die "payload digest mismatch: got $actual want $expected"

tar -C "$WORK/payload" -xzf "$WORK/stage/payload.tar.gz"

[ -x "$WORK/payload/rusttel" ] || die "payload has no executable rusttel"
[ -f "$WORK/payload/public/build/manifest.json" ] || die "payload is missing public/build/manifest.json"
[ -f "$WORK/payload/resources/views/app.html" ] || die "payload is missing resources/views/app.html"
[ -f "$WORK/payload/config/scrape.yaml" ] || die "payload is missing config/scrape.yaml"
[ -f "$WORK/payload/deploy/systemd/rusttel.service" ] || die "payload is missing systemd units"

# ─── install the release directory ───────────────────────────────────────────
REL="$RELEASES/$SHA"
sudo -n rm -rf "$REL.new" "$REL"
sudo -n mkdir -p "$REL.new"
sudo -n cp -a "$WORK/payload/." "$REL.new/"
sudo -n chown -R root:root "$REL.new"
sudo -n chmod -R a+rX "$REL.new"
sudo -n chmod 0755 "$REL.new/rusttel"
# Persistent storage lives outside the release; the app writes through this
# symlink (storage/app/telemetry, storage/cache/blocks, storage/backups).
sudo -n ln -sfn "$STORAGE_DIR" "$REL.new/storage"
sudo -n mv "$REL.new" "$REL"
log "release $SHA installed at $REL"

# ─── install systemd units ───────────────────────────────────────────────────
sudo -n install -m 0644 "$REL/deploy/systemd/rusttel.service" /etc/systemd/system/rusttel.service
sudo -n install -m 0644 "$REL/deploy/systemd/rusttel-scheduler.service" /etc/systemd/system/rusttel-scheduler.service
sudo -n systemctl daemon-reload

# ─── migrations with the new binary, before it serves ────────────────────────
log "running migrations"
if ! sudo -n -u "$APP_USER" bash -c "cd '$REL' && exec /usr/local/bin/bws-exec rusttel '$REL/rusttel' migrate --force"; then
  die "migration failed — current symlink untouched, service left on the previous release"
fi

# ─── flip the symlink atomically and restart ─────────────────────────────────
prev="$(readlink -f "$CURRENT" 2>/dev/null || true)"
sudo -n ln -sfn "$REL" "$APP_ROOT/current.next"
sudo -n mv -Tf "$APP_ROOT/current.next" "$CURRENT"
sudo -n systemctl enable rusttel rusttel-scheduler >/dev/null 2>&1 || true
sudo -n systemctl restart rusttel rusttel-scheduler

# ─── health: the unit being active is not enough, /up must answer 200 ────────
ok=0
for _ in $(seq 1 30); do
  code="$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 "$HEALTH_URL" || true)"
  if [ "$code" = "200" ]; then ok=1; break; fi
  sleep 1
done

if [ "$ok" != "1" ]; then
  log "health check failed: $HEALTH_URL returned ${code:-no response}"
  sudo -n systemctl --no-pager -l status rusttel rusttel-scheduler | head -50 || true
  sudo -n journalctl -u rusttel -n 60 --no-pager || true
  sudo -n journalctl -u rusttel-scheduler -n 30 --no-pager || true
  if [ -n "$prev" ] && [ -d "$prev" ]; then
    sudo -n ln -sfn "$prev" "$APP_ROOT/current.next"
    sudo -n mv -Tf "$APP_ROOT/current.next" "$CURRENT"
    sudo -n systemctl restart rusttel rusttel-scheduler || true
    log "rolled back to $prev"
  fi
  die "deploy of $SHA failed the /up health check"
fi

sudo -n systemctl is-active --quiet rusttel || die "rusttel.service is not active"
sudo -n systemctl is-active --quiet rusttel-scheduler || die "rusttel-scheduler.service is not active"

# ─── keep the last N releases, never deleting the live one ───────────────────
live="$(readlink -f "$CURRENT")"
# shellcheck disable=SC2012
ls -1dt "$RELEASES"/*/ 2>/dev/null | tail -n +"$((KEEP_RELEASES + 1))" | while read -r old; do
  [ "$(readlink -f "$old")" = "$live" ] && continue
  sudo -n rm -rf "$old"
done

log "deployed $SHA — $HEALTH_URL is 200"
