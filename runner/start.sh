#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v node >/dev/null 2>&1; then
  echo "Node.js 18+ is required. Install it from https://nodejs.org and run this script again."
  exit 1
fi

echo "Starting Pale Blue Dot Runner at http://localhost:4180"
exec node src/index.js
