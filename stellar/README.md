# LayerswapDepository — Stellar

A Soroban contract that forwards XLM and Stellar tokens to whitelisted
Layerswap receiver addresses, matching the responsibilities of the EVM
depository.

## Overview

`layerswap-depository` is a non-custodial Soroban contract. It accepts
deposits from users and forwards funds immediately to pre-approved
(whitelisted) receiver addresses. The contract never holds funds — tokens move
directly from depositor to receiver within the depositor's own transaction.

### Key properties

- **Whitelist-gated** — only owner-approved receiver addresses can receive funds
- **Single asset path** — XLM is deposited through its Stellar Asset Contract
  (SAC) like any SEP-41 token; one `deposit` function covers native and issued assets
- **Order-correlated** — every deposit carries a `BytesN<32>` id mapping to an
  off-chain Layerswap order (opaque; uniqueness is not enforced on-chain)
- **Fee-on-transfer aware** — the emitted amount is the receiver's balance
  delta, not the requested amount
- **Non-custodial** — contract balance is zero at all times; no entry point
  can credit it
- **Pausable** — owner can halt deposits; whitelist/ownership management stays live
- **Two-step ownership** — OpenZeppelin Stellar Ownable (transfer + accept,
  with acceptance deadline)
- **No upgradeability** — no upgrade entry point; the WASM is immutable after deploy

## Contract structure

```
contracts/
  depository/
    src/
      lib.rs             — contract entry points (deposit, whitelist, pause, ownership)
      errors.rs          — DepositoryError (codes 1–6)
      events.rs          — Deposited, AddressWhitelisted, ...
      storage.rs         — instance-storage keys + TTL policy
      test.rs            — unit tests (every entry point and revert path)
    tests/
      property.rs        — model-based property tests (proptest)
scripts/
  deploy.sh              — build + deploy with constructor args
  integration_test.sh    — full lifecycle against testnet/local network
```

## Interface

| Function | Auth | Description |
|---|---|---|
| `__constructor(owner, initial_addresses)` | deploy-time | Sets owner, seeds whitelist |
| `deposit(from, id, token, receiver, amount)` | `from` | Forward `amount` of `token` from `from` to a whitelisted `receiver` |
| `add_to_whitelist(addr)` | owner | Add a receiver address |
| `remove_from_whitelist(addr)` | owner | Remove a receiver address |
| `update_whitelisted_address(old_addr, new_addr)` | owner | Atomic replace |
| `get_whitelisted_addresses()` | — | All whitelisted addresses (unspecified order) |
| `is_whitelisted(addr)` | — | Membership check |
| `pause()` / `unpause()` | owner | Deposit circuit breaker (idempotence guarded) |
| `paused()` | — | Pause state |
| `get_owner()` | — | `Some(owner)`, or `None` after renounce |
| `pending_owner()` | — | Pending owner of an active (non-expired) transfer |
| `transfer_ownership(new_owner, live_until_ledger)` | owner | Step 1; `live_until_ledger = 0` cancels a pending transfer |
| `accept_ownership()` | pending owner | Step 2 |
| `renounce_ownership()` | owner | Irreversible; blocked while a transfer is pending |

### Deposit semantics

- **Native XLM** is deposited by passing the XLM SAC address as `token`
  (`stellar contract id asset --asset native --network <net>`). The
  `Deposited` event's `token` field always carries the real token contract
  address — consumers identify native deposits by comparing against the
  network's XLM SAC address.
- **Authorization**: the depositor signs a single transaction covering
  `deposit(...)` and the nested `token.transfer(from, receiver, amount)`
  (SDKs and the CLI build this auth tree automatically from simulation).
  There is no separate approve step and no standing allowance.
- **Check order**: paused → receiver whitelisted → `amount > 0` → transfer →
  the emitted amount is `balance(receiver)` after − before. If the delta is
  negative (a token that debits the receiver during transfer), the deposit
  aborts with `NegativeDelta`.
- Duplicate `id`s are accepted; the backend treats `(tx hash, event index)`
  as the unique key and `id` as the order correlator.

### Ownership semantics

- `transfer_ownership(new_owner, live_until_ledger)` starts a pending
  transfer that **expires** at `live_until_ledger`; the new owner must call
  `accept_ownership()` before then (`TransferExpired` afterwards).
  Re-calling replaces the pending transfer; `live_until_ledger = 0` with the
  same address cancels it (`NoPendingTransfer` if nothing is pending).
- `renounce_ownership()` permanently disables every owner-gated function —
  including `unpause`. **Renouncing while paused disables deposits forever.**
  It is blocked while a transfer is pending (`TransferInProgress`).

## Events

Topics/data as emitted on-chain (`#[contractevent]` defaults: snake-cased
name as first topic, `#[topic]` fields follow, remaining fields in a data map):

| Event | Topics | Data |
|---|---|---|
| `deposited` | `(id: BytesN<32>, token: Address, receiver: Address)` | `{amount: i128}` — receiver's balance delta |
| `address_whitelisted` | `(addr)` | `{}` |
| `address_removed_from_whitelist` | `(addr)` | `{}` |
| `address_updated_in_whitelist` | `(old_addr, new_addr)` | `{}` (single event; no add/remove pair) |
| `paused` / `unpaused` | — | `{}` (OpenZeppelin Pausable) |
| `ownership_transfer` | — | `{old_owner, new_owner, live_until_ledger}` |
| `ownership_transfer_completed` | — | `{new_owner}` |
| `ownership_renounced` | — | `{old_owner}` |

RPC providers retain events ~7 days; the contract keeps no deposit history in
storage, so events must be ingested within the retention window.

## Errors

| Code | Name | Trigger |
|---|---|---|
| 1 | `NotWhitelisted` | deposit to a non-whitelisted receiver; remove/update of an absent address |
| 2 | `AlreadyWhitelisted` | add/update-new of a present address; duplicate constructor address |
| 3 | `ZeroAmount` | deposit with `amount <= 0` |
| 4 | `InvalidReceiver` | whitelisting the contract's own address |
| 5 | `SameAddress` | `update_whitelisted_address(x, x)` (checked before membership) |
| 6 | `NegativeDelta` | receiver balance decreased during the token transfer |
| 1000 | `EnforcedPause` | deposit or `pause()` while paused |
| 1001 | `ExpectedPause` | `unpause()` while not paused |
| 2100 | `OwnerNotSet` | owner-gated call after `renounce_ownership` |
| 2101 | `TransferInProgress` | renounce while a transfer is pending |
| 2102 | `OwnerAlreadySet` | re-initialization guard |
| 2200 | `NoPendingTransfer` | accept/cancel with nothing pending |
| 2201 | `InvalidLiveUntilLedger` | `live_until_ledger` in the past or beyond the max TTL |
| 2202 | `InvalidPendingAccount` | cancel naming a different address than the pending one |
| 2203 | `TransferExpired` | accept after `live_until_ledger` |

Codes 1000+/2100+/2200+ come from the OpenZeppelin modules
(`stellar-contract-utils` Pausable, `stellar-access` Ownable/role-transfer).
Failed token transfers abort the transaction with the token contract's own
error. Unauthorized callers fail host authorization (`require_auth`), not a
contract error.

## Security & design notes

- **Storage & TTL**: all state (owner, paused flag, whitelist `Vec`) lives in
  instance storage sharing one TTL; every non-view entry point extends it
  (threshold 30 days, target 120 days). If the instance ever expires it is
  archived, not deleted — any later transaction restores it automatically
  (protocol 23+), so state cannot become permanently inaccessible. Anyone may
  extend any entry's TTL (`ExtendFootprintTTLOp`); extension is floor-only
  and no logic keys off TTL values, so there is no griefing vector.
- **Pending ownership transfer** lives in temporary storage with its deadline
  stored *in the value* and checked explicitly on accept — enforcement never
  relies on storage lifetime. If the entry is deleted at expiry, the owner
  (unchanged) simply starts a new transfer.
- **Authorization**: `deposit` requires `from`'s auth at the top level, so an
  attacker cannot invoke it on a victim's behalf to consume a pre-signed
  nested transfer. Privileged functions auth the *stored* owner
  (`#[only_owner]`), never a caller-supplied address. The host provides
  replay protection (per-auth-entry nonce + expiry).
- **Reentrancy**: blocked by the Soroban host at the protocol level; `deposit`
  still validates everything before the external token calls.
- **Amounts are `i128`** (SEP-41): `amount <= 0` is rejected before touching
  the token; `overflow-checks = true` in the release profile; the
  `NegativeDelta` guard prevents a malicious token from producing a negative
  emitted amount.
- **Untrusted tokens**: `deposit` accepts any token address. A malicious
  token cannot touch contract state (no custody, host-blocked reentrancy);
  fee-on-transfer is absorbed by the delta; a token lying consistently in
  `balance` can misreport the event amount, so the backend credits only
  known-good token addresses. SAC transfers to `G...` receivers require a
  trustline — a missing/unauthorized trustline aborts the whole deposit, and
  no funds move.
- **Owner powers**: whitelist management, pause, ownership transfer — never
  access to funds. Whitelisting a token contract or SAC address as a receiver
  would be an owner error; owner diligence required.

## Prerequisites

```bash
rustup target add wasm32v1-none        # Rust ≥ 1.84
cargo install --locked stellar-cli     # ≥ 25.2 (or grab a release binary)
```

## Build

```bash
cd stellar
stellar contract build                 # → target/wasm32v1-none/release/layerswap_depository.wasm
```

(Plain `cargo build` will not work for the WASM target — the OpenZeppelin
dependencies require building through `stellar contract build`.)

## Test

```bash
cargo test                             # unit + property tests (native target)
./scripts/integration_test.sh         # full lifecycle on testnet (funds via friendbot)
NETWORK=local ./scripts/integration_test.sh   # against Stellar Quickstart on :8000
```

If `cargo test` fails inside `soroban-env-host` with `ed25519_dalek` trait
errors, pin the transitive dep: `cargo update ed25519-dalek@3.0.0 --precise 2.2.0`.

## Deploy

```bash
stellar keys generate deployer --network testnet --fund

OWNER_ADDRESS=G... \
WHITELISTED_ADDRESSES=G...,G... \
SOURCE_ACCOUNT=deployer \
NETWORK=testnet \
./scripts/deploy.sh
```

For mainnet set `NETWORK=mainnet` and use a funded `SOURCE_ACCOUNT`.

### Constructor arguments

The constructor runs once, atomically, at deploy time — there is no separate
initialize step and no re-initialization path.

- `OWNER_ADDRESS` (required) — becomes the contract owner (whitelist
  management, pause, ownership transfer). May be a `G...` account or a `C...`
  contract address (e.g. a multisig smart account — recommended for mainnet).
  The owner never has access to funds.
- `WHITELISTED_ADDRESSES` (optional) — comma-separated receiver addresses
  seeded into the whitelist. Omit to deploy with an empty whitelist and add
  receivers later via `add_to_whitelist` (deposits fail `NotWhitelisted`
  until then). Duplicate entries abort the deployment (`AlreadyWhitelisted`).
- `SOURCE_ACCOUNT` — the stellar-cli identity that signs and pays for the
  deployment. The deployer is **not** the owner and holds no rights
  afterwards; the two can be entirely different addresses.

Equivalent raw CLI invocation (constructor args go after the `--` separator;
`--initial_addresses` is a JSON array, `'[]'` for empty):

```bash
stellar contract deploy \
  --wasm target/wasm32v1-none/release/layerswap_depository.wasm \
  --source-account deployer \
  --network testnet \
  -- \
  --owner G... \
  --initial_addresses '["G...","G..."]'
```

## Depositing (client side)

```bash
XLM_SAC=$(stellar contract id asset --asset native --network testnet)

stellar contract invoke --id <CONTRACT_ID> --source-account user --network testnet -- \
  deposit \
  --from <USER_ADDRESS> \
  --id <32_BYTE_HEX_ORDER_ID> \
  --token "$XLM_SAC" \
  --receiver <WHITELISTED_ADDRESS> \
  --amount 50000000    # 5 XLM (stroops)
```
