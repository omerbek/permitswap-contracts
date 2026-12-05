# permitswap-contracts

Compliant liquidity for regulated assets on Stellar.

Permitswap is a hookable AMM on Soroban. Every pool attaches a hook when it is created, and the flagship hook lets an address trade or provide liquidity only if the asset issuer has already authorized it. The check reads the issuer's own list through the Stellar Asset Contract, so issuers keep the compliance setup they already have and there is no second KYC registry to maintain.

## Why

Regulated assets on Stellar (stablecoins, tokenized funds, securities) are issued with AUTH_REQUIRED, AUTH_REVOCABLE and often AUTH_CLAWBACK. The issuer decides who may hold the asset. Ordinary AMMs fit badly:

- They are either closed to these assets or they let anyone pick up exposure through the pool's LP token, which the issuer cannot control.
- They assume reserves only move through swaps and deposits, but an issuer can claw funds back out of a pool.
- Uniswap v4 style hooks need callbacks into the pool, and Soroban forbids re-entrancy.

Permitswap handles each of these.

## What it does

- **Hooks fixed at creation.** The hook is part of the pool's identity, so liquidity providers know the rules before they deposit and nobody can swap the hook later.
- **Sender and recipient are both checked.** A swap pays out to a recipient the trader names, so the hook checks the trader on the asset they pay with and the recipient on the asset they receive.
- **LP tokens are transfer-gated.** Shares are exposure to both assets, so both ends of every share transfer must be cleared on both assets. An unauthorized wallet cannot buy its way in through the LP token.
- **Clawback safe.** Reserves are the pool's live token balances, not a stored copy. If the issuer claws funds out of the pool, pricing follows the real balances, the constant product never shrinks across swaps, and providers share the loss pro rata when they exit.
- **No re-entrancy.** The pool calls the hook. The hook never calls the pool. Everything a hook needs is passed in as arguments, and each pool registers its tokens with the hook once, while it is being initialized.

## How a swap flows

```
trader --swap(sender, recipient, token_in, amount_in, min_out)--> pool
pool   --before_swap(pool, swap, base_fee)--> hook
hook   --authorized(sender)---> token_in  (Stellar Asset Contract)
hook   --authorized(recipient)-> token_out
hook   --> fee in basis points (or an error that aborts the whole transaction)
pool   pulls token_in from the sender and pays token_out to the recipient
pool   checks the product of the reserves did not shrink
pool   --after_swap(pool, swap, amount_out, reserve_a, reserve_b)--> hook
```

## Crates

| Crate | What it is |
|---|---|
| `hook-interface` | The `Hook` trait, shared types and error codes every hook implements. |
| `pool` | Constant product pool with add and remove liquidity and exact-in swaps. |
| `lp-token` | SEP-41 share token. Mint and burn are pool-only, transfers go through the hook. |
| `sac-auth-hook` | The flagship hook. Reads `authorized()` from the Stellar Asset Contract. |
| `factory` | Deploys a pool and its LP token, wires them to a hook and keeps a registry. |

Each contract builds to a wasm under 12 KB.

## Things worth knowing

**What the hook adds.** The Stellar Asset Contract already refuses to move a regulated asset to or from an address the issuer has not authorized. The hook adds what the asset contract cannot: it gates the LP token, which is not a Stellar asset, it fails early with a clear error naming whether the sender or the recipient was the problem, and it is the place to plug in other identity rules.

**The issuer authorizes the pool.** Under AUTH_REQUIRED a new pool address cannot hold the asset until the issuer authorizes it. Until then adding liquidity fails and nothing moves. `sac-auth-hook` exposes `pool_cleared(pool)` so a frontend can show a pool as waiting for the issuer.

**Deauthorized holders.** An address the issuer drops cannot trade, cannot move LP shares and cannot redeem them through the hook. That is the issuer's call to make, and it is what the hook is for.

**Other behavior.**

- The first deposit locks 1,000 shares in the pool address so the share price cannot be gamed. Those shares are never redeemable.
- If a clawback empties one side of a pool, swaps and new deposits fail and providers can still exit with what is left.
- Fees are capped at 10 percent. A hook may override the fee per swap within that cap.
- Swaps are exact-in only. Share math uses 256 bit intermediates and errors cleanly on overflow.
- Pools are created by anyone through the factory. A pool is identified by its token pair, hook and fee, so which pools are worth using is for frontends and integrators to decide.

This code has not been audited. Do not use it with real funds. See [SECURITY.md](SECURITY.md) for how to report vulnerabilities.

## Build and test

You need Rust with the `wasm32v1-none` target and stellar-cli 30 or newer (soroban-sdk 30 refuses to build a contract with an older CLI). See [CONTRIBUTING.md](CONTRIBUTING.md) for the full development guide.

```sh
make build   # stellar contract build
make test    # builds first, the factory tests deploy the real pool and lp wasm
make lint    # rustfmt and clippy with warnings denied
```

Set `STELLAR=/path/to/stellar` if the right CLI is not the one on your `PATH`.

The test suite covers the pool and LP token in isolation, the hook against real Stellar Asset Contracts with revocable, required and clawback flags set, the factory deploying real wasm, and property tests that run random sequences of swaps, deposits, withdrawals, share transfers and authorization changes while checking that tokens are conserved, shares add up, the share price never falls and an address the issuer has not authorized never receives shares.

## Deploy

```sh
scripts/deploy.sh <stellar-identity> testnet
```

This builds, uploads the pool and LP token wasm, deploys the hook and the factory, initializes the factory and writes the addresses to `deployments/testnet.json`. The identity is a name from `stellar keys ls`, the script never reads key material.

## Writing a hook

Implement the `Hook` trait from `hook-interface`. A hook is a singleton that keeps per-pool state keyed by the pool address, learns the pool's tokens from `on_pool_init`, and rejects an action by returning an error. Stateful hooks should call `pool.require_auth()` first so only the pool can write state on its behalf.

## License

Apache-2.0
