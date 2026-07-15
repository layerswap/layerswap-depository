#!/usr/bin/env bash
# Deploys the Layerswap Depository Soroban contract.
#
# Environment:
#   OWNER_ADDRESS          — initial contract owner (G... or C... address). Required.
#   WHITELISTED_ADDRESSES  — comma-separated initial receiver addresses.
#                            Optional; empty whitelist when unset.
#   SOURCE_ACCOUNT         — stellar-cli identity that signs the deployment
#                            (default: "default").
#   NETWORK                — testnet | mainnet | local (default: testnet).
#
# Usage:
#   OWNER_ADDRESS=G... WHITELISTED_ADDRESSES=G...,G... ./scripts/deploy.sh

set -euo pipefail
cd "$(dirname "$0")/.."

NETWORK="${NETWORK:-testnet}"
SOURCE_ACCOUNT="${SOURCE_ACCOUNT:-default}"

if [ -z "${OWNER_ADDRESS:-}" ]; then
  echo "error: OWNER_ADDRESS is required" >&2
  exit 1
fi

# Build the comma-separated list into a JSON array of strings.
INITIAL_ADDRESSES="[]"
if [ -n "${WHITELISTED_ADDRESSES:-}" ]; then
  INITIAL_ADDRESSES=$(python3 - <<EOF
addrs = [a.strip() for a in "${WHITELISTED_ADDRESSES}".split(",") if a.strip()]
import json; print(json.dumps(addrs))
EOF
)
fi

echo "Building contract..."
stellar contract build

WASM=target/wasm32v1-none/release/layerswap_depository.wasm

echo "Deploying to ${NETWORK} (owner: ${OWNER_ADDRESS}, whitelist: ${INITIAL_ADDRESSES})..."
CONTRACT_ID=$(stellar contract deploy \
  --wasm "$WASM" \
  --source-account "$SOURCE_ACCOUNT" \
  --network "$NETWORK" \
  -- \
  --owner "$OWNER_ADDRESS" \
  --initial_addresses "$INITIAL_ADDRESSES" | tail -1)

echo "LayerswapDepository deployed at: $CONTRACT_ID"
echo "Owner: $OWNER_ADDRESS"
