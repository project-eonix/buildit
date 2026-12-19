#!/usr/bin/env bash
set -euo pipefail

# Generate development-only signing keys for buildit (NEVER commit .dev-secrets/).
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${ROOT_DIR}/.dev-secrets"
mkdir -p "${OUT_DIR}/gpg" "${OUT_DIR}/abuild"
chmod 700 "${OUT_DIR}" "${OUT_DIR}/gpg" "${OUT_DIR}/abuild"

echo "[buildit] Generating dev Alpine RSA keypair..."
if [[ ! -f "${OUT_DIR}/abuild/buildit-dev.rsa" ]]; then
  openssl genrsa -out "${OUT_DIR}/abuild/buildit-dev.rsa" 4096
  openssl rsa -in "${OUT_DIR}/abuild/buildit-dev.rsa" -pubout -out "${OUT_DIR}/abuild/buildit-dev.rsa.pub"
  chmod 600 "${OUT_DIR}/abuild/buildit-dev.rsa"
  chmod 644 "${OUT_DIR}/abuild/buildit-dev.rsa.pub"
  echo "  -> created ${OUT_DIR}/abuild/buildit-dev.rsa(.pub)"
else
  echo "  -> already exists, skipping"
fi

echo "[buildit] Generating dev GPG keypair..."
if command -v gpg >/dev/null 2>&1; then
  if [[ ! -f "${OUT_DIR}/gpg/buildit-dev.pub.asc" ]]; then
    GNUPGHOME="${OUT_DIR}/gpg" gpg --batch --pinentry-mode loopback --passphrase "" \
      --quick-generate-key "buildit dev signing <dev@buildit.local>" rsa4096 sign never
    GNUPGHOME="${OUT_DIR}/gpg" gpg --armor --export "dev@buildit.local" > "${OUT_DIR}/gpg/buildit-dev.pub.asc"
    GNUPGHOME="${OUT_DIR}/gpg" gpg --armor --export-secret-keys "dev@buildit.local" > "${OUT_DIR}/gpg/buildit-dev.sec.asc"
    chmod 600 "${OUT_DIR}/gpg/buildit-dev.sec.asc"
    echo "  -> created ${OUT_DIR}/gpg/buildit-dev.{pub,sec}.asc"
  else
    echo "  -> already exists, skipping"
  fi
else
  echo "  -> gpg not installed on host; run inside docker/signer-Dockerfile when needed"
fi

echo "[buildit] Dev keys ready in .dev-secrets/ (gitignored)."
