use permitswap_hook_interface::{HookError, SwapInfo};
use permitswap_lp_token::{LpToken, LpTokenClient};
use soroban_sdk::{
    contract, contractimpl, symbol_short,
    testutils::Address as _,
    token::{StellarAssetClient, TokenClient},
    Address, Env, String,
};

use crate::{Amounts, Pool, PoolClient, PoolError};

#[contract]
pub struct MockHook;

#[contractimpl]
impl MockHook {
    pub fn on_pool_init(
        env: Env,
        pool: Address,
        token_a: Address,
        token_b: Address,
    ) -> Result<(), HookError> {
        pool.require_auth();
        env.storage()
            .instance()
            .set(&symbol_short!("init"), &(pool, token_a, token_b));
        Ok(())
    }

    pub fn init_args(env: Env) -> Option<(Address, Address, Address)> {
        env.storage().instance().get(&symbol_short!("init"))
    }

    pub fn set_fee(env: Env, fee_bps: u32) {
        env.storage()
            .instance()
            .set(&symbol_short!("fee"), &fee_bps);
    }

    pub fn last_swap(env: Env) -> (i128, i128, i128) {
        env.storage()
            .instance()
            .get(&symbol_short!("last"))
            .unwrap_or((0, 0, 0))
    }

    pub fn block(env: Env, who: Address) {
        env.storage()
            .instance()
            .set(&symbol_short!("blocked"), &who);
    }

    fn denied(env: &Env, who: &Address) -> bool {
        let blocked: Option<Address> = env.storage().instance().get(&symbol_short!("blocked"));
        blocked.as_ref() == Some(who)
    }

    pub fn before_swap(
        env: Env,
        _pool: Address,
        swap: SwapInfo,
        base_fee_bps: u32,
    ) -> Result<u32, HookError> {
        if Self::denied(&env, &swap.sender) {
            return Err(HookError::NotAuthorized);
        }
        if Self::denied(&env, &swap.recipient) {
            return Err(HookError::RecipientNotAuthorized);
        }
        let fee: Option<u32> = env.storage().instance().get(&symbol_short!("fee"));
        Ok(fee.unwrap_or(base_fee_bps))
    }

    pub fn after_swap(
        env: Env,
        _pool: Address,
        _swap: SwapInfo,
        amount_out: i128,
        reserve_a: i128,
        reserve_b: i128,
    ) -> Result<(), HookError> {
        env.storage()
            .instance()
            .set(&symbol_short!("last"), &(amount_out, reserve_a, reserve_b));
        Ok(())
    }

    pub fn before_add_liquidity(
        env: Env,
        _pool: Address,
        provider: Address,
        lp_recipient: Address,
    ) -> Result<(), HookError> {
        if Self::denied(&env, &provider) {
            return Err(HookError::NotAuthorized);
        }
        if Self::denied(&env, &lp_recipient) {
            return Err(HookError::RecipientNotAuthorized);
        }
        Ok(())
    }

    pub fn before_remove_liquidity(
        env: Env,
        _pool: Address,
        owner: Address,
        recipient: Address,
    ) -> Result<(), HookError> {
        if Self::denied(&env, &owner) {
            return Err(HookError::NotAuthorized);
        }
        if Self::denied(&env, &recipient) {
            return Err(HookError::RecipientNotAuthorized);
        }
        Ok(())
    }

    pub fn before_lp_transfer(
        env: Env,
        _pool: Address,
        from: Address,
        to: Address,
    ) -> Result<(), HookError> {
        if Self::denied(&env, &from) || Self::denied(&env, &to) {
            return Err(HookError::NotAuthorized);
        }
        Ok(())
    }
}

pub struct Ctx {
    pub env: Env,
    pub pool: PoolClient<'static>,
    pub lp: LpTokenClient<'static>,
    pub hook: MockHookClient<'static>,
    pub a: TokenClient<'static>,
    pub b: TokenClient<'static>,
    pub a_admin: StellarAssetClient<'static>,
    pub b_admin: StellarAssetClient<'static>,
}

pub fn setup() -> Ctx {
    let env = Env::default();
    env.mock_all_auths();
    let issuer = Address::generate(&env);
    let sac_a = env.register_stellar_asset_contract_v2(issuer.clone());
    let sac_b = env.register_stellar_asset_contract_v2(issuer);
    let hook_id = env.register(MockHook, ());
    let pool_id = env.register(Pool, ());
    let lp_id = env.register(LpToken, ());

    let lp = LpTokenClient::new(&env, &lp_id);
    lp.initialize(
        &pool_id,
        &hook_id,
        &7,
        &String::from_str(&env, "Permitswap LP"),
        &String::from_str(&env, "PSLP"),
    );
    let pool = PoolClient::new(&env, &pool_id);
    pool.initialize(&sac_a.address(), &sac_b.address(), &lp_id, &hook_id, &30);

    Ctx {
        pool,
        lp,
        hook: MockHookClient::new(&env, &hook_id),
        a: TokenClient::new(&env, &sac_a.address()),
        b: TokenClient::new(&env, &sac_b.address()),
        a_admin: StellarAssetClient::new(&env, &sac_a.address()),
        b_admin: StellarAssetClient::new(&env, &sac_b.address()),
        env,
    }
}

impl Ctx {
    pub fn funded(&self, a: i128, b: i128) -> Address {
        let who = Address::generate(&self.env);
        self.a_admin.mint(&who, &a);
        self.b_admin.mint(&who, &b);
        who
    }

    pub fn seed(&self, a: i128, b: i128) -> Address {
        let lp_provider = self.funded(a, b);
        self.pool.add_liquidity(
            &lp_provider,
            &lp_provider,
            &Amounts { a, b },
            &Amounts { a: 0, b: 0 },
        );
        lp_provider
    }
}

const ZERO: Amounts = Amounts { a: 0, b: 0 };

#[test]
fn initialize_stores_config() {
    let c = setup();
    let cfg = c.pool.config();
    assert_eq!(cfg.token_a, c.a.address);
    assert_eq!(cfg.token_b, c.b.address);
    assert_eq!(cfg.lp_token, c.lp.address);
    assert_eq!(cfg.hook, c.hook.address);
    assert_eq!(cfg.fee_bps, 30);
    assert_eq!(c.pool.reserves(), (0, 0));
}

#[test]
fn pool_registers_itself_with_the_hook_on_init() {
    let c = setup();
    assert_eq!(
        c.hook.init_args(),
        Some((
            c.pool.address.clone(),
            c.a.address.clone(),
            c.b.address.clone()
        ))
    );
}

#[test]
fn cannot_initialize_twice() {
    let c = setup();
    let cfg = c.pool.config();
    let again = c
        .pool
        .try_initialize(&cfg.token_a, &cfg.token_b, &cfg.lp_token, &cfg.hook, &30);
    assert_eq!(again, Err(Ok(PoolError::AlreadyInitialized)));
}

#[test]
fn rejects_same_token_pair_and_high_fee() {
    let env = Env::default();
    let id = env.register(Pool, ());
    let pool = PoolClient::new(&env, &id);
    let (a, b, lp, hook) = (
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
        Address::generate(&env),
    );
    assert_eq!(
        pool.try_initialize(&a, &a, &lp, &hook, &30),
        Err(Ok(PoolError::SameToken))
    );
    assert_eq!(
        pool.try_initialize(&a, &b, &lp, &hook, &1_001),
        Err(Ok(PoolError::InvalidFee))
    );
}

#[test]
fn reads_fail_before_initialize() {
    let env = Env::default();
    let id = env.register(Pool, ());
    let pool = PoolClient::new(&env, &id);
    assert_eq!(pool.try_config(), Err(Ok(PoolError::NotInitialized)));
    assert_eq!(pool.try_reserves(), Err(Ok(PoolError::NotInitialized)));
}

#[test]
fn first_deposit_mints_shares_and_locks_minimum() {
    let c = setup();
    let alice = c.funded(10_000, 10_000);
    let shares = c.pool.add_liquidity(
        &alice,
        &alice,
        &Amounts {
            a: 10_000,
            b: 10_000,
        },
        &ZERO,
    );
    assert_eq!(shares, 9_000);
    assert_eq!(c.lp.balance(&alice), 9_000);
    assert_eq!(c.lp.balance(&c.pool.address), 1_000);
    assert_eq!(c.lp.total_supply(), 10_000);
    assert_eq!(c.pool.reserves(), (10_000, 10_000));
    assert_eq!(c.a.balance(&alice), 0);
}

#[test]
fn tiny_first_deposit_is_rejected() {
    let c = setup();
    let alice = c.funded(1_000, 1_000);
    let res = c
        .pool
        .try_add_liquidity(&alice, &alice, &Amounts { a: 1_000, b: 1_000 }, &ZERO);
    assert_eq!(res, Err(Ok(PoolError::InsufficientLiquidity)));
}

#[test]
fn second_deposit_is_proportional() {
    let c = setup();
    c.seed(10_000, 10_000);
    let bob = c.funded(1_000, 1_000);
    let shares = c
        .pool
        .add_liquidity(&bob, &bob, &Amounts { a: 1_000, b: 1_000 }, &ZERO);
    assert_eq!(shares, 1_000);
    assert_eq!(c.pool.reserves(), (11_000, 11_000));
}

#[test]
fn lopsided_deposit_only_takes_the_matching_part() {
    let c = setup();
    c.seed(10_000, 10_000);
    let bob = c.funded(2_000, 500);
    c.pool
        .add_liquidity(&bob, &bob, &Amounts { a: 2_000, b: 500 }, &ZERO);
    assert_eq!(c.a.balance(&bob), 1_500);
    assert_eq!(c.b.balance(&bob), 0);
    assert_eq!(c.pool.reserves(), (10_500, 10_500));
}

#[test]
fn min_amounts_protect_the_provider() {
    let c = setup();
    c.seed(10_000, 10_000);
    let bob = c.funded(2_000, 500);
    let res = c.pool.try_add_liquidity(
        &bob,
        &bob,
        &Amounts { a: 2_000, b: 500 },
        &Amounts { a: 1_000, b: 0 },
    );
    assert_eq!(res, Err(Ok(PoolError::SlippageExceeded)));
    assert_eq!(c.a.balance(&bob), 2_000);
}

#[test]
fn hook_can_refuse_the_share_recipient() {
    let c = setup();
    let alice = c.funded(10_000, 10_000);
    let outsider = Address::generate(&c.env);
    c.hook.block(&outsider);
    let res = c.pool.try_add_liquidity(
        &alice,
        &outsider,
        &Amounts {
            a: 10_000,
            b: 10_000,
        },
        &ZERO,
    );
    assert!(res.is_err());
    assert_eq!(c.a.balance(&alice), 10_000);
    assert_eq!(c.lp.total_supply(), 0);
}

#[test]
fn remove_half_returns_proportional_amounts() {
    let c = setup();
    // sqrt(40_000 * 90_000) = 60_000 shares, 1_000 of them locked
    let alice = c.seed(40_000, 90_000);
    let out = c.pool.remove_liquidity(&alice, &alice, &30_000, &ZERO);
    assert_eq!(
        out,
        Amounts {
            a: 20_000,
            b: 45_000
        }
    );
    assert_eq!(c.a.balance(&alice), 20_000);
    assert_eq!(c.b.balance(&alice), 45_000);
    assert_eq!(c.pool.reserves(), (20_000, 45_000));
}

#[test]
fn full_exit_leaves_the_locked_minimum_behind() {
    let c = setup();
    let alice = c.seed(10_000, 10_000);
    let shares = c.lp.balance(&alice);
    c.pool.remove_liquidity(&alice, &alice, &shares, &ZERO);
    assert_eq!(c.lp.balance(&alice), 0);
    assert_eq!(c.lp.total_supply(), 1_000);
    assert_eq!(c.pool.reserves(), (1_000, 1_000));
}

#[test]
fn removal_can_go_to_another_address() {
    let c = setup();
    let alice = c.seed(10_000, 10_000);
    let carol = Address::generate(&c.env);
    c.pool.remove_liquidity(&alice, &carol, &900, &ZERO);
    assert_eq!(c.a.balance(&carol), 900);
    assert_eq!(c.b.balance(&carol), 900);
}

#[test]
fn removal_slippage_and_bad_amounts() {
    let c = setup();
    let alice = c.seed(10_000, 10_000);
    let high = Amounts { a: 901, b: 0 };
    assert_eq!(
        c.pool.try_remove_liquidity(&alice, &alice, &900, &high),
        Err(Ok(PoolError::SlippageExceeded))
    );
    assert_eq!(
        c.pool.try_remove_liquidity(&alice, &alice, &0, &ZERO),
        Err(Ok(PoolError::InvalidAmount))
    );
    assert_eq!(
        c.pool.try_remove_liquidity(&alice, &alice, &10_001, &ZERO),
        Err(Ok(PoolError::InsufficientLiquidity))
    );
}

#[test]
fn cannot_redeem_more_than_you_hold() {
    let c = setup();
    c.seed(10_000, 10_000);
    let bob = Address::generate(&c.env);
    assert!(c
        .pool
        .try_remove_liquidity(&bob, &bob, &100, &ZERO)
        .is_err());
    // the locked minimum belongs to the pool address and has no way out
    let pool_addr = c.pool.address.clone();
    assert_eq!(
        c.pool.try_remove_liquidity(&pool_addr, &bob, &100, &ZERO),
        Err(Ok(PoolError::LockedLiquidity))
    );
}

#[test]
fn hook_can_refuse_the_payout_address() {
    let c = setup();
    let alice = c.seed(10_000, 10_000);
    let outsider = Address::generate(&c.env);
    c.hook.block(&outsider);
    assert!(c
        .pool
        .try_remove_liquidity(&alice, &outsider, &900, &ZERO)
        .is_err());
    assert_eq!(c.lp.balance(&alice), 9_000);
}

#[test]
fn swap_a_for_b_pays_out_and_keeps_the_fee_in_the_pool() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    let out = c
        .pool
        .swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64);
    assert_eq!(out, 906);
    assert_eq!(c.a.balance(&trader), 0);
    assert_eq!(c.b.balance(&trader), 906);
    assert_eq!(c.pool.reserves(), (11_000, 9_094));
}

#[test]
fn swap_b_for_a_and_pay_a_different_recipient() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(0, 1_000);
    let friend = Address::generate(&c.env);
    let out = c
        .pool
        .swap(&trader, &friend, &c.b.address, &1_000, &0, &0u64);
    assert_eq!(out, 906);
    assert_eq!(c.a.balance(&friend), 906);
    assert_eq!(c.b.balance(&trader), 0);
}

#[test]
fn swap_respects_min_out() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    let res = c
        .pool
        .try_swap(&trader, &trader, &c.a.address, &1_000, &907, &0u64);
    assert_eq!(res, Err(Ok(PoolError::SlippageExceeded)));
    assert_eq!(c.a.balance(&trader), 1_000);
}

#[test]
fn swap_rejects_foreign_token_and_bad_amounts() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 1_000);
    let other = Address::generate(&c.env);
    assert_eq!(
        c.pool.try_swap(&trader, &trader, &other, &100, &0, &0u64),
        Err(Ok(PoolError::UnknownToken))
    );
    assert_eq!(
        c.pool
            .try_swap(&trader, &trader, &c.a.address, &0, &0, &0u64),
        Err(Ok(PoolError::InvalidAmount))
    );
    assert_eq!(
        c.pool
            .try_swap(&trader, &trader, &c.a.address, &-5, &0, &0u64),
        Err(Ok(PoolError::InvalidAmount))
    );
}

#[test]
fn swap_on_an_empty_pool_fails() {
    let c = setup();
    let trader = c.funded(1_000, 0);
    let res = c
        .pool
        .try_swap(&trader, &trader, &c.a.address, &100, &0, &0u64);
    assert_eq!(res, Err(Ok(PoolError::InsufficientLiquidity)));
}

#[test]
fn hook_checks_both_the_sender_and_the_recipient() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    let outsider = Address::generate(&c.env);

    c.hook.block(&outsider);
    assert!(c
        .pool
        .try_swap(&trader, &outsider, &c.a.address, &100, &0, &0u64)
        .is_err());

    let blocked_sender = c.funded(100, 0);
    c.hook.block(&blocked_sender);
    assert!(c
        .pool
        .try_swap(
            &blocked_sender,
            &blocked_sender,
            &c.a.address,
            &100,
            &0,
            &0u64
        )
        .is_err());
    assert_eq!(c.a.balance(&blocked_sender), 100);
    assert_eq!(c.pool.reserves(), (10_000, 10_000));
}

#[test]
fn hook_can_override_the_fee() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(2_000, 0);
    c.hook.set_fee(&0);
    // no fee: 1000 * 10000 / 11000 = 909
    assert_eq!(
        c.pool
            .swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64),
        909
    );
    c.hook.set_fee(&1_001);
    let res = c
        .pool
        .try_swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64);
    assert_eq!(res, Err(Ok(PoolError::InvalidFee)));
}

#[test]
fn hook_is_told_the_outcome_after_the_swap() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    c.pool
        .swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64);
    assert_eq!(c.hook.last_swap(), (906, 11_000, 9_094));
}

#[test]
fn repeated_swaps_never_shrink_the_product() {
    let c = setup();
    c.seed(50_000, 80_000);
    let trader = c.funded(1_000_000, 1_000_000);
    let mut k = 50_000i128 * 80_000;
    for i in 0..20 {
        let token = if i % 2 == 0 {
            &c.a.address
        } else {
            &c.b.address
        };
        c.pool
            .swap(&trader, &trader, token, &(1_000 + i * 137), &0, &0u64);
        let (ra, rb) = c.pool.reserves();
        assert!(ra * rb >= k);
        k = ra * rb;
    }
}

#[test]
fn swap_with_zero_fee_follows_pure_constant_product() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    c.hook.set_fee(&0);
    // 0 fee: pure constant product: 1000 * 10000 / 11000 = 909
    let out = c
        .pool
        .swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64);
    assert_eq!(out, 909);
    assert_eq!(c.pool.reserves(), (11_000, 9_091));
}

#[test]
fn swap_with_maximum_fee_keeps_10_percent() {
    let c = setup();
    c.seed(10_000, 10_000);
    let trader = c.funded(1_000, 0);
    c.hook.set_fee(&1_000);
    // 1000 bps = 10%: input after fee = 1000 * 9000 / 10000 = 900
    // output: 900 * 10000 / 10900 = 825
    let out = c
        .pool
        .swap(&trader, &trader, &c.a.address, &1_000, &0, &0u64);
    assert_eq!(out, 825);
    let (ra, rb) = c.pool.reserves();
    assert_eq!((ra, rb), (11_000, 9_175));
    assert!(ra * rb >= 10_000 * 10_000);
}
