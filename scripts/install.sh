#!/usr/bin/env bash
set -euo pipefail

if [[ $EUID -ne 0 ]]; then
  echo "Please run install.sh as root (sudo bash install.sh)"
  exit 1
fi

if ! grep -qiE 'ubuntu|debian' /etc/os-release; then
  echo "loneCP supports Ubuntu and Debian only."
  exit 1
fi

echo "[loneCP] Checking minimal OS prerequisites (git, curl, ca-certificates)..."
MISSING_PKGS=()
for cmd in git curl; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    MISSING_PKGS+=("$cmd")
  fi
done
if [[ ${#MISSING_PKGS[@]} -gt 0 ]]; then
  DEBIAN_FRONTEND=noninteractive apt-get update -y
  DEBIAN_FRONTEND=noninteractive apt-get install -y "${MISSING_PKGS[@]}" ca-certificates
fi

echo "[loneCP] Preparing directories..."
mkdir -p /opt/lonecp /etc/lonecp/certs /var/lib/lonecp/backups /var/log/lonecp /var/www/lonecp-apps
chmod 700 /etc/lonecp /etc/lonecp/certs

if [[ -f "./target/release/lonecp" ]]; then
  cp ./target/release/lonecp /opt/lonecp/lonecp.new
elif [[ -f "./lonecp" ]]; then
  cp ./lonecp /opt/lonecp/lonecp.new
else
  echo "Build or place the 'lonecp' Linux binary in ./lonecp or ./target/release/lonecp first."
  exit 1
fi

chmod 755 /opt/lonecp/lonecp.new
/opt/lonecp/lonecp.new version
mv -f /opt/lonecp/lonecp.new /opt/lonecp/lonecp

cp "$(dirname "$0")/lonecp.service" /etc/systemd/system/lonecp.service

cat >/etc/logrotate.d/lonecp <<'EOF'
/var/log/lonecp/*.log {
    daily
    rotate 14
    compress
    delaycompress
    missingok
    notifempty
    copytruncate
}
EOF

systemctl daemon-reload
systemctl enable lonecp
systemctl restart lonecp

sleep 2
SERVER_IP=$(hostname -I | awk '{print $1}')
echo ""
echo "======================================================"
echo " loneCP installed & running safely (isolated service)"
echo " URL : https://${SERVER_IP}:8443"
echo " First-run password (if new install):"
journalctl -u lonecp -n 20 --no-pager | grep -E "Username|Password" || true
echo "======================================================"
