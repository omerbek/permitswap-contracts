#![no_std]

mod lp;
mod math;
mod storage;
mod types;

#[cfg(test)]
mod test;

use permitswap_hook_interface::{HookClient, SwapInfo};
use soroban_sdk::{contract, contractevent, contractimpl, token::TokenClient, Address, Env};

use lp::LpClient;
use math::MIN_LIQUIDITY;
pub use types::{Amounts, Config, PoolError, MAX_FEE_BPS};

#[contractevent]
pub struct LiquidityAdded {
    #[topic]
    provider: Address,
    lp_recipient: Address,
    amount_a: i128,
    amount_b: i128,
    shares: i128,
}

#[contractevent]
pub struct Swapped {
    #[topic]
    sender: Address,
    recipient: Address,
    token_in: Address,
    amount_in: i128,
    amount_out: i128,
    fee_bps: u32,
}

#[contractevent]
pub struct LiquidityRemoved {
    #[topic]
    owner: Address,
    recipient: Address,
    amount_a: i128,
    amount_b: i128,
    shares: i128,
}

// reserves are the pool's real token balances. an issuer clawback shrinks them
// and the pool prices off what is actually there, nothing stale to reconcile
fn balances(env: &Env, config: &Config) -> (i128, i128) {
    let me = env.current_contract_address();
    (
        TokenClient::new(env, &config.token_a).balance(&me),
        TokenClient::new(env, &config.token_b).balance(&me),
    )
}

#[contract]
pub struct Pool;

#[contractimpl]
impl Pool {
    /// Wire up a freshly deployed pool. The factory calls this in the same
    /// transaction as the deployment, so the hook address is locked in before
    /// anyone else can touch the contract.
    ///
    /// Auth: the pool calls `on_pool_init` on the hook, which typically requires
    /// pool auth (the pool authorises itself via the deployment transaction).
    ///
    /// Errors: `AlreadyInitialized`, `SameToken`, `InvalidFee`.
    pub fn initialize(
        env: Env,
        token_a: Address,
        token_b: Address,
        lp_token: Address,
        hook: Address,
        fee_bps: u32,
    ) -> Result<(), PoolError> {
        if storage::has_config(&env) {
            return Err(PoolError::AlreadyInitialized);
        }
        if token_a == token_b {
            return Err(PoolError::SameToken);
        }
        if fee_bps > MAX_FEE_BPS {
            return Err(PoolError::InvalidFee);
        }
        HookClient::new(&env, &hook).on_pool_init(
            &env.current_contract_address(),
            &token_a,
            &token_b,
        );
        storage::write_config(
            &env,
            &Config {
                token_a,
                token_b,
                lp_token,
                hook,
                fee_bps,
            },
        );
        storage::bump(&env);
        Ok(())
    }

    /// Returns the pool's static configuration: both token addresses, the LP
    /// token address, the hook address and the base fee in basis points.
    ///
    /// Auth: none required.
    /// Errors: `NotInitialized`.
    pub fn config(env: Env) -> Result<Config, PoolError> {
        storage::bump(&env);
        storage::read_config(&env)
    }

    /// Returns the pool's live token balances as `(reserve_a, reserve_b)`.
    /// These are the actual on-chain balances the pool prices off; a clawback
    /// by the issuer shrinks them and the price adjusts immediately.
    ///
    /// Auth: none required.
    /// Errors: `NotInitialized`.
    pub fn reserves(env: Env) -> Result<(i128, i128), PoolError> {
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        Ok(balances(&env, &config))
    }

    /// Read-only quote for an exact-input swap. No state changes, no auth required.
    /// Returns the amount of output token the caller would receive.
    /// Errors: `NotInitialized`, `UnknownToken`, `InvalidAmount`, `InsufficientLiquidity`, `ZeroOutput`.
    pub fn quote_swap(env: Env, token_in: Address, amount_in: i128) -> Result<i128, PoolError> {
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let a_to_b = if token_in == config.token_a {
            true
        } else if token_in == config.token_b {
            false
        } else {
            return Err(PoolError::UnknownToken);
        };
        let (ra, rb) = balances(&env, &config);
        let (reserve_in, reserve_out) = if a_to_b { (ra, rb) } else { (rb, ra) };
        math::get_amount_out(&env, amount_in, reserve_in, reserve_out, config.fee_bps)
    }

    /// Read-only quote for a deposit. Returns the actual amounts that would be taken
    /// and the shares that would be minted, given the pool as it is now.
    /// Errors: `NotInitialized`, `InvalidAmount`, `InsufficientLiquidity`.
    pub fn quote_add_liquidity(env: Env, desired: Amounts) -> Result<(Amounts, i128), PoolError> {
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let lp = LpClient::new(&env, &config.lp_token);
        let supply = lp.total_supply();
        let (reserve_a, reserve_b) = balances(&env, &config);
        if supply == 0 {
            let shares = math::initial_shares(&env, desired.a, desired.b)?;
            return Ok((desired, shares));
        }
        let (amount_a, amount_b) = optimal_amounts(&env, desired, reserve_a, reserve_b)?;
        let shares =
            math::shares_for_deposit(&env, amount_a, amount_b, reserve_a, reserve_b, supply)?;
        Ok((
            Amounts {
                a: amount_a,
                b: amount_b,
            },
            shares,
        ))
    }

    /// Read-only quote for a withdrawal. Returns what the caller would receive
    /// for burning `shares` at the current reserves.
    /// Errors: `NotInitialized`, `InvalidAmount`, `InsufficientLiquidity`.
    pub fn quote_remove_liquidity(env: Env, shares: i128) -> Result<Amounts, PoolError> {
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let lp = LpClient::new(&env, &config.lp_token);
        let (reserve_a, reserve_b) = balances(&env, &config);
        let (a, b) =
            math::amounts_for_shares(&env, shares, reserve_a, reserve_b, lp.total_supply())?;
        Ok(Amounts { a, b })
    }

    /// Deposit tokens into the pool and receive LP shares in return.
    /// Deposits at the current ratio; if `desired` amounts are off-ratio only
    /// the matching portion is taken. `min` guards against the price moving
    /// between signing and landing on-chain.
    ///
    /// Auth: `provider.require_auth()`.
    /// Returns: shares minted to `lp_recipient`.
    /// Errors: `NotInitialized`, `InvalidAmount`, `InsufficientLiquidity`,
    ///         `SlippageExceeded`, `ZeroOutput`.
    pub fn add_liquidity(
        env: Env,
        provider: Address,
        lp_recipient: Address,
        desired: Amounts,
        min: Amounts,
    ) -> Result<i128, PoolError> {
        provider.require_auth();
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let pool = env.current_contract_address();

        HookClient::new(&env, &config.hook).before_add_liquidity(&pool, &provider, &lp_recipient);

        let lp = LpClient::new(&env, &config.lp_token);
        let supply = lp.total_supply();
        let (reserve_a, reserve_b) = balances(&env, &config);

        let (amount_a, amount_b, shares) = if supply == 0 {
            let shares = math::initial_shares(&env, desired.a, desired.b)?;
            (desired.a, desired.b, shares)
        } else {
            let (a, b) = optimal_amounts(&env, desired, reserve_a, reserve_b)?;
            let shares = math::shares_for_deposit(&env, a, b, reserve_a, reserve_b, supply)?;
            (a, b, shares)
        };
        if amount_a < min.a || amount_b < min.b {
            return Err(PoolError::SlippageExceeded);
        }
        if shares <= 0 {
            return Err(PoolError::ZeroOutput);
        }

        TokenClient::new(&env, &config.token_a).transfer(&provider, &pool, &amount_a);
        TokenClient::new(&env, &config.token_b).transfer(&provider, &pool, &amount_b);

        if supply == 0 {
            lp.pool_mint(&pool, &MIN_LIQUIDITY);
        }
        lp.pool_mint(&lp_recipient, &shares);

        LiquidityAdded {
            provider,
            lp_recipient,
            amount_a,
            amount_b,
            shares,
        }
        .publish(&env);
        Ok(shares)
    }

    /// Burn `shares` and receive a proportional slice of both reserves.
    /// The 1 000 shares locked at the first deposit are permanently locked
    /// and cannot be redeemed here.
    ///
    /// Auth: `owner.require_auth()`.
    /// Returns: `Amounts` paid out to `recipient`.
    /// Errors: `NotInitialized`, `LockedLiquidity`, `InvalidAmount`,
    ///         `InsufficientLiquidity`, `SlippageExceeded`, `ZeroOutput`.
    pub fn remove_liquidity(
        env: Env,
        owner: Address,
        recipient: Address,
        shares: i128,
        min: Amounts,
    ) -> Result<Amounts, PoolError> {
        owner.require_auth();
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let pool = env.current_contract_address();
        if owner == pool {
            return Err(PoolError::LockedLiquidity);
        }

        HookClient::new(&env, &config.hook).before_remove_liquidity(&pool, &owner, &recipient);

        let lp = LpClient::new(&env, &config.lp_token);
        let (reserve_a, reserve_b) = balances(&env, &config);
        let (amount_a, amount_b) =
            math::amounts_for_shares(&env, shares, reserve_a, reserve_b, lp.total_supply())?;
        if amount_a < min.a || amount_b < min.b {
            return Err(PoolError::SlippageExceeded);
        }
        if amount_a == 0 && amount_b == 0 {
            return Err(PoolError::ZeroOutput);
        }

        lp.pool_burn(&owner, &shares);
        TokenClient::new(&env, &config.token_a).transfer(&pool, &recipient, &amount_a);
        TokenClient::new(&env, &config.token_b).transfer(&pool, &recipient, &amount_b);

        LiquidityRemoved {
            owner,
            recipient,
            amount_a,
            amount_b,
            shares,
        }
        .publish(&env);
        Ok(Amounts {
            a: amount_a,
            b: amount_b,
        })
    }

    /// Exact input swap. The hook sees the sender and the recipient before
    /// anything moves, and may change the fee for this swap.
    /// Pass `deadline = 0` to skip the deadline check.
    /// Errors: `NotInitialized`, `DeadlineExceeded`, `UnknownToken`, `InvalidFee`,
    /// `ZeroOutput`, `SlippageExceeded`, `InvariantViolated`.
    pub fn swap(
        env: Env,
        sender: Address,
        recipient: Address,
        token_in: Address,
        amount_in: i128,
        min_out: i128,
        deadline: u64,
    ) -> Result<i128, PoolError> {
        if deadline > 0 && env.ledger().timestamp() > deadline {
            return Err(PoolError::DeadlineExceeded);
        }
        sender.require_auth();
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let pool = env.current_contract_address();

        let a_to_b = if token_in == config.token_a {
            true
        } else if token_in == config.token_b {
            false
        } else {
            return Err(PoolError::UnknownToken);
        };
        let token_out = if a_to_b {
            config.token_b.clone()
        } else {
            config.token_a.clone()
        };
        let info = SwapInfo {
            sender: sender.clone(),
            recipient: recipient.clone(),
            token_in: token_in.clone(),
            token_out: token_out.clone(),
            amount_in,
        };

        let hook = HookClient::new(&env, &config.hook);
        let fee_bps = hook.before_swap(&pool, &info, &config.fee_bps);
        if fee_bps > MAX_FEE_BPS {
            return Err(PoolError::InvalidFee);
        }

        let before = balances(&env, &config);
        let (reserve_in, reserve_out) = if a_to_b { before } else { (before.1, before.0) };
        let amount_out = math::get_amount_out(&env, amount_in, reserve_in, reserve_out, fee_bps)?;
        if amount_out == 0 {
            return Err(PoolError::ZeroOutput);
        }
        if amount_out < min_out {
            return Err(PoolError::SlippageExceeded);
        }

        TokenClient::new(&env, &token_in).transfer(&sender, &pool, &amount_in);
        TokenClient::new(&env, &token_out).transfer(&pool, &recipient, &amount_out);

        let after = balances(&env, &config);
        if !math::k_holds(&env, before, after)? {
            return Err(PoolError::InvariantViolated);
        }
        hook.after_swap(&pool, &info, &amount_out, &after.0, &after.1);

        Swapped {
            sender,
            recipient,
            token_in,
            amount_in,
            amount_out,
            fee_bps,
        }
        .publish(&env);
        Ok(amount_out)
    }

    /// Exact-output swap: the caller specifies how much `token_out` they want.
    /// `max_in` is the most `token_in` they are willing to pay.
    /// Pass `deadline = 0` to skip the deadline check.
    /// Errors: `NotInitialized`, `DeadlineExceeded`, `UnknownToken`, `InvalidFee`,
    /// `ExactOutTooLarge`, `ZeroOutput`, `SlippageExceeded`, `InvariantViolated`.
    pub fn swap_exact_out(
        env: Env,
        sender: Address,
        recipient: Address,
        token_out: Address,
        amount_out: i128,
        max_in: i128,
        deadline: u64,
    ) -> Result<i128, PoolError> {
        if deadline > 0 && env.ledger().timestamp() > deadline {
            return Err(PoolError::DeadlineExceeded);
        }
        sender.require_auth();
        let config = storage::read_config(&env)?;
        storage::bump(&env);
        let pool = env.current_contract_address();

        let b_to_a = if token_out == config.token_a {
            true
        } else if token_out == config.token_b {
            false
        } else {
            return Err(PoolError::UnknownToken);
        };
        let token_in = if b_to_a {
            config.token_b.clone()
        } else {
            config.token_a.clone()
        };

        let info = SwapInfo {
            sender: sender.clone(),
            recipient: recipient.clone(),
            token_in: token_in.clone(),
            token_out: token_out.clone(),
            amount_in: 0,
        };
        let hook = HookClient::new(&env, &config.hook);
        let fee_bps = hook.before_swap(&pool, &info, &config.fee_bps);
        if fee_bps > MAX_FEE_BPS {
            return Err(PoolError::InvalidFee);
        }

        let before = balances(&env, &config);
        let (reserve_in, reserve_out) = if b_to_a { (before.1, before.0) } else { before };
        let amount_in = math::get_amount_in(&env, amount_out, reserve_in, reserve_out, fee_bps)?;
        if amount_in == 0 {
            return Err(PoolError::ZeroOutput);
        }
        if amount_in > max_in {
            return Err(PoolError::SlippageExceeded);
        }

        TokenClient::new(&env, &token_in).transfer(&sender, &pool, &amount_in);
        TokenClient::new(&env, &token_out).transfer(&pool, &recipient, &amount_out);

        let after = balances(&env, &config);
        if !math::k_holds(&env, before, after)? {
            return Err(PoolError::InvariantViolated);
        }
        let final_info = SwapInfo {
            sender: sender.clone(),
            recipient: recipient.clone(),
            token_in: token_in.clone(),
            token_out: token_out.clone(),
            amount_in,
        };
        hook.after_swap(&pool, &final_info, &amount_out, &after.0, &after.1);

        Swapped {
            sender,
            recipient,
            token_in,
            amount_in,
            amount_out,
            fee_bps,
        }
        .publish(&env);
        Ok(amount_in)
    }
}

fn optimal_amounts(
    env: &Env,
    desired: Amounts,
    reserve_a: i128,
    reserve_b: i128,
) -> Result<(i128, i128), PoolError> {
    if reserve_a <= 0 || reserve_b <= 0 {
        return Err(PoolError::InsufficientLiquidity);
    }
    let b_for_a = math::mul_div(env, desired.a, reserve_b, reserve_a)?;
    if b_for_a <= desired.b {
        return Ok((desired.a, b_for_a));
    }
    let a_for_b = math::mul_div(env, desired.b, reserve_a, reserve_b)?;
    Ok((a_for_b, desired.b))
}
