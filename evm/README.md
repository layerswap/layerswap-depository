# LayerswapDepository — EVM

A minimal Solidity contract that forwards native and ERC20 token deposits to a caller-supplied receiver address.

## Overview

`LayerswapDepository` acts as an on-chain entry point for Layerswap bridge orders. It accepts deposits from users and forwards funds immediately to the receiver address supplied with the call. The contract never holds funds — all assets are forwarded atomically in the same transaction.

The receiver is not restricted on-chain: the Layerswap backend validates the `receiver` field of the emitted event off-chain and only credits deposits sent to a recognized Layerswap address.

### Key properties

- **Deposit-only surface** — exactly three functions: native, ERC20 with amount, ERC20 full allowance
- **Non-custodial** — contract holds zero balance at all times; funds go straight to the receiver
- **Order-correlated** — every deposit includes a `bytes32 id` that maps to an off-chain Layerswap order
- **No admin** — no owner, no pause, no configuration; behavior is immutable
- **Deterministic deployments** — no constructor args, so CREATE2 yields the same address on every chain

## Files

| File | Description |
|------|-------------|
| [`src/LayerswapDepository.sol`](src/LayerswapDepository.sol) | Main contract |
| [`script/DeployLayerswapDepository.s.sol`](script/DeployLayerswapDepository.s.sol) | Deployment script |
| [`script/VerifyAllFromBroadcast.ps1`](script/VerifyAllFromBroadcast.ps1) | Batch verification across all Etherscan V2 networks |
| [`test/LayerswapDepository.t.sol`](test/LayerswapDepository.t.sol) | Unit + fuzz tests (16 tests) |
| [`test/LayerswapDepository.gas.t.sol`](test/LayerswapDepository.gas.t.sol) | Gas benchmarks |

## Architecture

```
User
 │
 ├─ depositNative(id, receiver) ──────────────────► receiver (ETH forwarded instantly)
 │                                                      │
 ├─ depositERC20(id, token, receiver, amount) ────► receiver (ERC20 forwarded instantly)
 │                                                      │
 └─ depositERC20(id, token, receiver) ────────────► receiver (entire allowance forwarded)
                                                        │
                                      emits Deposited(id, token, receiver, amount)
                                            (token = address(0) for native deposits)
                                                        │
                                      Layerswap backend picks up the event, checks the
                                      receiver, and fulfills the order on the dst chain
```

Notes:

- The `Deposited` event has no indexed parameters — all fields are in the data payload.
- The full-allowance overload forwards `allowance(msg.sender, address(this))`. **Do not use it with infinite (`type(uint256).max`) approvals** — the transfer reverts on insufficient balance. Use the amount overload instead.
- For fee-on-transfer tokens the event carries the *requested* amount; the receiver may get less.

## Dependencies

| Library | Version | Used by |
|---------|---------|---------|
| [Solady](https://github.com/Vectorized/solady) | v0.1.26 | Contract (`SafeTransferLib`, `ERC20`) |
| [OpenZeppelin Contracts](https://github.com/OpenZeppelin/openzeppelin-contracts) | v5.6.1 | Tests only (mock tokens) |
| [forge-std](https://github.com/foundry-rs/forge-std) | v1.15.0 | Tests + scripts |

## Setup

All commands below must be run from the `evm/` directory.

```bash
# Install Foundry
curl -L https://foundry.paradigm.xyz | bash && foundryup

# From repo root — clone and enter the evm directory
git clone <repo>
cd layerswap-depository/evm
forge install
```

## Environment

Copy `.env.example` to `.env` and fill in the values:

```bash
cp .env.example .env
```

| Variable | Description |
|----------|-------------|
| `PRIVATE_KEY` | Deployer wallet private key |
| `RPC_*` | RPC endpoint per network |
| `ETHERSCAN_API_KEY` | Unified Etherscan V2 API key (covers all supported networks) |
| `CONTRACT_ADDRESS` | Deployed contract address (for verification) |
| `CONSTRUCTOR_ARGS` | Leave empty — the contract has no constructor args |
| `VERIFY_CHAINS` | Comma-separated list of networks to verify on |

## Build & Test

```bash
# Build
forge build

# Run all tests
forge test -vvv

# Run with more fuzz iterations (CI profile)
FOUNDRY_PROFILE=ci forge test

# Format check
forge fmt --check
```

## Gas Benchmarks

```bash
# Save baseline
forge snapshot --match-contract GasTest

# Check for regressions
forge snapshot --check
```

| Operation | Gas |
|-----------|-----|
| `depositNative` | ~55,600 |
| `depositERC20` (amount) | ~52,000 |
| `depositERC20` (full allowance) | ~55,600 |
| Deploy | ~216,600 |

## Deploy

**Dry-run (no broadcast):**
```bash
forge script script/DeployLayerswapDepository.s.sol --rpc-url sepolia --private-key $PRIVATE_KEY
```

**Deploy + verify in one command:**
```bash
forge script script/DeployLayerswapDepository.s.sol \
  --rpc-url sepolia \
  --private-key $PRIVATE_KEY \
  --broadcast \
  --verify \
  --etherscan-api-key $ETHERSCAN_API_KEY
```

## Batch Verification (all Etherscan V2 networks)

Fill `CONTRACT_ADDRESS` and `VERIFY_CHAINS` in `.env` (leave `CONSTRUCTOR_ARGS` empty), then:

```powershell
.\script\VerifyAllFromBroadcast.ps1
```

Supports all 71 Etherscan V2 networks with a single unified API key.

## Depositing via cast

The two `depositERC20` overloads require full function signatures:

```bash
# Native — deposit 1 ETH
cast send <CONTRACT> "depositNative(bytes32,address)" <ID> <RECEIVER> \
  --value 1ether --rpc-url mainnet --private-key $PRIVATE_KEY

# ERC20 — exact amount (requires prior approval of the depository)
cast send <CONTRACT> "depositERC20(bytes32,address,address,uint256)" \
  <ID> <TOKEN> <RECEIVER> <AMOUNT> \
  --rpc-url mainnet --private-key $PRIVATE_KEY

# ERC20 — forward the entire approved allowance (do not use with infinite approvals)
cast send <CONTRACT> "depositERC20(bytes32,address,address)" <ID> <TOKEN> <RECEIVER> \
  --rpc-url mainnet --private-key $PRIVATE_KEY
```

## License

MIT
