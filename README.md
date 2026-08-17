# Layerswap Depository

On-chain depository programs for [Layerswap](https://layerswap.io). Each implementation accepts deposits from users, forwards funds immediately to a Layerswap receiver address, and emits an order-correlated event for the Layerswap backend.

**Non-custodial** — no implementation holds funds. All transfers are atomic.

## Implementations

| Chain | Stack | Directory |
|-------|-------|-----------|
| EVM (Ethereum, Arbitrum, Optimism, Base, Polygon, ...) | Solidity + Foundry | [`evm/`](evm/) |
| Solana | Rust + Anchor | [`solana/`](solana/) |

## Shared Design Principles

- **Non-custodial forwarding** — deposits are forwarded to the receiver atomically; contracts hold no balance
- **Order-correlated** — every deposit carries a unique `id` that maps to an off-chain Layerswap order

Implementation-specific behavior (receiver validation, admin controls) is documented in each subdirectory's `README.md`. The EVM contract is deposit-only with no admin surface — the backend validates the event's `receiver` off-chain; the Solana program uses an on-chain whitelist with pause and two-step ownership.

## Repository Layout

```
layerswap-depository/
  evm/          Foundry project — run forge/cast from this directory
  solana/       Anchor program  — run anchor from this directory
  .gitignore
  .gitmodules
```

## Quick Start

**EVM**
```bash
cd evm
forge install
forge test
```

**Solana**
```bash
cd solana
npm install
anchor build
anchor test
```

See each subdirectory's `README.md` for full setup, deployment, and management instructions.

## License

MIT
