#!/usr/bin/env bash
# Integration test for the Layerswap Depository Soroban contract.
#
# Exercises the full contract lifecycle against a real network:
# deploy → views → XLM (native SAC) deposit → revert paths → pause/unpause →
# whitelist management → two-step ownership transfer → instance TTL extension.
#
# Usage:
#   NETWORK=testnet ./scripts/integration_test.sh   (default)
#   NETWORK=local   ./scripts/integration_test.sh   (Stellar Quickstart on :8000)
#
# Requires: stellar-cli >= 25.2, curl, python3. Identities are created and
# friendbot-funded on first run and reused afterwards.

set -euo pipefail
cd "$(dirname "$0")/.."

NETWORK="${NETWORK:-testnet}"
case "$NETWORK" in
  testnet) RPC_URL="https://soroban-testnet.stellar.org" ;;
  local)   RPC_URL="http://localhost:8000/soroban/rpc" ;;
  *) echo "unsupported NETWORK: $NETWORK" >&2; exit 1 ;;
esac

PASS=0
FAIL=0

ok()   { PASS=$((PASS+1)); echo "  ✅ $1"; }
fail() { FAIL=$((FAIL+1)); echo "  ❌ $1" >&2; }

assert_eq() { # desc expected actual
  if [ "$2" = "$3" ]; then ok "$1"; else fail "$1 (expected: $2, got: $3)"; fi
}

# Runs an invoke that must fail with the given contract error code.
expect_error() { # desc code cmd...
  local desc="$1" code="$2"; shift 2
  local out
  if out=$("$@" 2>&1); then
    fail "$desc (unexpectedly succeeded)"
  elif echo "$out" | grep -q "Error(Contract, #$code)"; then
    ok "$desc"
  else
    fail "$desc (failed without expected #$code): $(echo "$out" | tail -1)"
  fi
}

# Runs an invoke that must fail because a require_auth was not satisfied.
# The CLI surfaces this either as an Auth host error or, when simulation
# identifies the missing signer upfront, as "Missing signing key for account".
expect_auth_error() { # desc cmd...
  local desc="$1"; shift
  local out
  if out=$("$@" 2>&1); then
    fail "$desc (unexpectedly succeeded)"
  elif echo "$out" | grep -qiE "auth|missing signing key"; then
    ok "$desc"
  else
    fail "$desc (failed without auth error): $(echo "$out" | tail -1)"
  fi
}

invoke()      { stellar contract invoke --id "$CONTRACT" --network "$NETWORK" "$@"; }
view()        { invoke --source-account ls-user --send=no -- "$@" 2>/dev/null; }
xlm_balance() { stellar contract invoke --id "$XLM_SAC" --network "$NETWORK" --source-account ls-user --send=no -- balance --id "$1" 2>/dev/null; }

current_ledger() {
  curl -s -X POST -H 'Content-Type: application/json' \
    -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}' "$RPC_URL" \
    | python3 -c "import sys,json;print(json.load(sys.stdin)['result']['sequence'])"
}

ensure_key() {
  stellar keys address "$1" >/dev/null 2>&1 \
    || stellar keys generate "$1" --network "$NETWORK" --fund >/dev/null
}

echo "== Setup ($NETWORK) =="
stellar contract build >/dev/null 2>&1
WASM=target/wasm32v1-none/release/layerswap_depository.wasm

for k in ls-owner ls-user ls-receiver ls-newowner; do ensure_key "$k"; done
OWNER=$(stellar keys address ls-owner)
USER=$(stellar keys address ls-user)
RECEIVER=$(stellar keys address ls-receiver)
NEWOWNER=$(stellar keys address ls-newowner)

XLM_SAC=$(stellar contract id asset --asset native --network "$NETWORK")
echo "  XLM SAC: $XLM_SAC"

echo "== Deploy (constructor: owner + initial whitelist) =="
CONTRACT=$(stellar contract deploy --wasm "$WASM" --source-account ls-owner \
  --network "$NETWORK" -- \
  --owner "$OWNER" --initial_addresses "[\"$RECEIVER\"]" 2>/dev/null | tail -1)
echo "  Contract: $CONTRACT"

echo "== Views after deploy =="
assert_eq "get_owner"        "\"$OWNER\"" "$(view get_owner)"
assert_eq "is_whitelisted"   "true"       "$(view is_whitelisted --addr "$RECEIVER")"
assert_eq "paused"           "false"      "$(view paused)"
assert_eq "pending_owner"    "null"       "$(view pending_owner)"

echo "== Deposit: native XLM via SAC =="
ID_A=$(printf 'aa%.0s' $(seq 32))
AMOUNT=50000000 # 5 XLM in stroops
BAL_BEFORE=$(xlm_balance "$RECEIVER" | tr -d '"')
invoke --source-account ls-user -- deposit \
  --from "$USER" --id "$ID_A" --token "$XLM_SAC" \
  --receiver "$RECEIVER" --amount "$AMOUNT" >/dev/null 2>&1
BAL_AFTER=$(xlm_balance "$RECEIVER" | tr -d '"')
assert_eq "receiver balance delta == amount" "$AMOUNT" "$((BAL_AFTER - BAL_BEFORE))"
assert_eq "contract holds nothing" "\"0\"" "$(xlm_balance "$CONTRACT")"

echo "== Deposit: duplicate id allowed =="
invoke --source-account ls-user -- deposit \
  --from "$USER" --id "$ID_A" --token "$XLM_SAC" \
  --receiver "$RECEIVER" --amount "$AMOUNT" >/dev/null 2>&1 \
  && ok "duplicate id accepted" || fail "duplicate id rejected"

echo "== Deposit revert paths =="
expect_error "non-whitelisted receiver -> NotWhitelisted" 1 \
  invoke --source-account ls-user -- deposit \
    --from "$USER" --id "$ID_A" --token "$XLM_SAC" --receiver "$USER" --amount "$AMOUNT"
expect_error "zero amount -> ZeroAmount" 3 \
  invoke --source-account ls-user -- deposit \
    --from "$USER" --id "$ID_A" --token "$XLM_SAC" --receiver "$RECEIVER" --amount 0

echo "== Pause gates deposits only =="
invoke --source-account ls-owner -- pause >/dev/null 2>&1
assert_eq "paused" "true" "$(view paused)"
expect_error "deposit while paused -> EnforcedPause" 1000 \
  invoke --source-account ls-user -- deposit \
    --from "$USER" --id "$ID_A" --token "$XLM_SAC" --receiver "$RECEIVER" --amount "$AMOUNT"
expect_error "double pause -> EnforcedPause" 1000 \
  invoke --source-account ls-owner -- pause
# Whitelist management stays live while paused.
invoke --source-account ls-owner -- add_to_whitelist --addr "$NEWOWNER" >/dev/null 2>&1 \
  && ok "whitelist add works while paused" || fail "whitelist add blocked while paused"
invoke --source-account ls-owner -- remove_from_whitelist --addr "$NEWOWNER" >/dev/null 2>&1
invoke --source-account ls-owner -- unpause >/dev/null 2>&1
assert_eq "unpaused" "false" "$(view paused)"
expect_error "double unpause -> ExpectedPause" 1001 \
  invoke --source-account ls-owner -- unpause

echo "== Whitelist management =="
expect_auth_error "non-owner add_to_whitelist -> auth failure" \
  invoke --source-account ls-user -- add_to_whitelist --addr "$USER"
expect_auth_error "non-owner pause -> auth failure" \
  invoke --source-account ls-user -- pause
invoke --source-account ls-owner -- update_whitelisted_address \
  --old_addr "$RECEIVER" --new_addr "$NEWOWNER" >/dev/null 2>&1
assert_eq "update: old removed" "false" "$(view is_whitelisted --addr "$RECEIVER")"
assert_eq "update: new added"   "true"  "$(view is_whitelisted --addr "$NEWOWNER")"
expect_error "update same address -> SameAddress" 5 \
  invoke --source-account ls-owner -- update_whitelisted_address \
    --old_addr "$NEWOWNER" --new_addr "$NEWOWNER"
expect_error "remove absent -> NotWhitelisted" 1 \
  invoke --source-account ls-owner -- remove_from_whitelist --addr "$RECEIVER"
expect_error "add duplicate -> AlreadyWhitelisted" 2 \
  invoke --source-account ls-owner -- add_to_whitelist --addr "$NEWOWNER"
expect_error "whitelist own contract -> InvalidReceiver" 4 \
  invoke --source-account ls-owner -- add_to_whitelist --addr "$CONTRACT"
# Restore the original receiver.
invoke --source-account ls-owner -- update_whitelisted_address \
  --old_addr "$NEWOWNER" --new_addr "$RECEIVER" >/dev/null 2>&1
assert_eq "restored receiver" "true" "$(view is_whitelisted --addr "$RECEIVER")"

echo "== Two-step ownership transfer =="
LIVE_UNTIL=$(( $(current_ledger) + 1000 ))
invoke --source-account ls-owner -- transfer_ownership \
  --new_owner "$NEWOWNER" --live_until_ledger "$LIVE_UNTIL" >/dev/null 2>&1
assert_eq "pending owner set"   "\"$NEWOWNER\"" "$(view pending_owner)"
assert_eq "owner unchanged"     "\"$OWNER\""    "$(view get_owner)"
invoke --source-account ls-newowner -- accept_ownership >/dev/null 2>&1
assert_eq "ownership accepted"  "\"$NEWOWNER\"" "$(view get_owner)"
assert_eq "pending cleared"     "null"          "$(view pending_owner)"
expect_error "accept without pending -> NoPendingTransfer" 2200 \
  invoke --source-account ls-newowner -- accept_ownership
# New owner has privileges; then hand ownership back for re-runnability.
LIVE_UNTIL=$(( $(current_ledger) + 1000 ))
invoke --source-account ls-newowner -- transfer_ownership \
  --new_owner "$OWNER" --live_until_ledger "$LIVE_UNTIL" >/dev/null 2>&1
invoke --source-account ls-owner -- accept_ownership >/dev/null 2>&1
assert_eq "ownership returned" "\"$OWNER\"" "$(view get_owner)"

echo "== Instance TTL extension =="
# Anyone can extend the instance TTL (state can never become unreachable
# while someone keeps it alive); deposits also bump it when below threshold.
NEW_TTL=$(stellar contract extend --id "$CONTRACT" --ledgers-to-extend 100000 \
  --source-account ls-user --network "$NETWORK" --ttl-ledger-only 2>/dev/null)
CURRENT=$(current_ledger)
if [ "$NEW_TTL" -gt "$CURRENT" ]; then
  ok "instance TTL extended (live until ledger $NEW_TTL, current $CURRENT)"
else
  fail "TTL extension did not raise live-until ($NEW_TTL <= $CURRENT)"
fi

echo
echo "== Result: $PASS passed, $FAIL failed =="
[ "$FAIL" -eq 0 ]
