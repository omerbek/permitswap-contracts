use permitswap_factory::{Factory, FactoryClient, FactoryError};
use permitswap_hook_interface::HookError;
use permitswap_lp_token::LpTokenClient;
use permitswap_pool::{Amounts, PoolClient};
use permitswap_sac_auth_hook::{SacAuthHook, SacAuthHookClient};
use soroban_sdk::{
    testutils::{Address as _, IssuerFlags},
    token::{StellarAssetClient, TokenClient},
    Address, Bytes, Env, String,
};

const POOL_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/permitswap_pool.wasm");
const LP_WASM: &[u8] =
    include_bytes!("../../../target/wasm32v1-none/release/permitswap_lp_token.wasm");

struct World {
    env: Env,
    factory: FactoryClient<'static>,
    hook: Address,
    rwa: Address,
    usd: Address,
}

fn world() -> World {
    let env = Env::default();
    env.mock_all_auths();
    let rwa = env.register_stellar_asset_contract_v2(Address::generate(&env));
    let usd = env.register_stellar_asset_contract_v2(Address::generate(&env));
    rwa.issuer().set_flag(IssuerFlags::RevocableFlag);
    usd.issuer().set_flag(IssuerFlags::RevocableFlag);

    let hook = env.register(SacAuthHook, ());
    let factory = FactoryClient::new(&env, &env.register(Factory, ()));
    let pool_hash = env
        .deployer()
        .upload_contract_wasm(Bytes::from_slice(&env, POOL_WASM));
    let lp_hash = env
        .deployer()
        .upload_contract_wasm(Bytes::from_slice(&env, LP_WASM));
    factory.initialize(&pool_hash, &lp_hash);

    World {
        factory,
        hook,
        rwa: rwa.address(),
        usd: usd.address(),
        env,
    }
}

#[test]
fn creates_a_wired_pool() {
    let w = world();
    let pool = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    let client = PoolClient::new(&w.env, &pool);
    let cfg = client.config();

    let (lo, hi) = if w.rwa < w.usd {
        (w.rwa.clone(), w.usd.clone())
    } else {
        (w.usd.clone(), w.rwa.clone())
    };
    assert_eq!(cfg.token_a, lo);
    assert_eq!(cfg.token_b, hi);
    assert_eq!(cfg.hook, w.hook);
    assert_eq!(cfg.fee_bps, 30);

    let lp = LpTokenClient::new(&w.env, &cfg.lp_token);
    assert_eq!(lp.symbol(), String::from_str(&w.env, "PSLP"));
    assert_eq!(lp.decimals(), 7);

    // the pool told the hook about itself during creation
    let hook = SacAuthHookClient::new(&w.env, &w.hook);
    assert_eq!(
        hook.try_on_pool_init(&pool, &lo, &hi),
        Err(Ok(HookError::AlreadyRegistered))
    );
}

#[test]
fn token_order_does_not_matter_and_duplicates_are_refused() {
    let w = world();
    let pool = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    assert_eq!(
        w.factory.try_create_pool(&w.usd, &w.rwa, &w.hook, &30),
        Err(Ok(FactoryError::PoolExists))
    );
    assert_eq!(
        w.factory.get_pool(&w.usd, &w.rwa, &w.hook, &30),
        Some(pool.clone())
    );
    assert_eq!(w.factory.get_pool(&w.rwa, &w.usd, &w.hook, &30), Some(pool));
    assert_eq!(w.factory.get_pool(&w.rwa, &w.usd, &w.hook, &31), None);
}

#[test]
fn fee_and_hook_make_distinct_pools() {
    let w = world();
    let other_hook = w.env.register(SacAuthHook, ());
    let p1 = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    let p2 = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &100);
    let p3 = w.factory.create_pool(&w.rwa, &w.usd, &other_hook, &30);
    assert!(p1 != p2 && p1 != p3 && p2 != p3);
    assert_eq!(w.factory.pool_count(), 3);
}

#[test]
fn rejects_the_same_token_twice() {
    let w = world();
    assert_eq!(
        w.factory.try_create_pool(&w.rwa, &w.rwa, &w.hook, &30),
        Err(Ok(FactoryError::SameToken))
    );
}

#[test]
fn a_failed_creation_leaves_nothing_behind() {
    let w = world();
    assert!(w
        .factory
        .try_create_pool(&w.rwa, &w.usd, &w.hook, &1_001)
        .is_err());
    assert_eq!(w.factory.pool_count(), 0);
    assert_eq!(w.factory.get_pool(&w.rwa, &w.usd, &w.hook, &1_001), None);
    w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    assert_eq!(w.factory.pool_count(), 1);
}

#[test]
fn lists_pools_in_creation_order() {
    let w = world();
    let first = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &10);
    w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &20);
    let third = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    assert_eq!(w.factory.pools(&0, &2).len(), 2);
    assert_eq!(w.factory.pools(&0, &1).get(0), Some(first));
    let tail = w.factory.pools(&2, &10);
    assert_eq!(tail.len(), 1);
    assert_eq!(tail.get(0), Some(third));
    assert_eq!(w.factory.pools(&5, &10).len(), 0);
}

#[test]
fn factory_must_be_initialized_once() {
    let env = Env::default();
    let factory = FactoryClient::new(&env, &env.register(Factory, ()));
    let t = Address::generate(&env);
    assert_eq!(
        factory.try_create_pool(&t, &Address::generate(&env), &t, &30),
        Err(Ok(FactoryError::NotInitialized))
    );

    let w = world();
    let hash = w
        .env
        .deployer()
        .upload_contract_wasm(Bytes::from_slice(&w.env, LP_WASM));
    assert_eq!(
        w.factory.try_initialize(&hash, &hash),
        Err(Ok(FactoryError::AlreadyInitialized))
    );
}

#[test]
fn a_factory_pool_trades_and_gates_like_a_hand_built_one() {
    let w = world();
    let pool_addr = w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &30);
    let pool = PoolClient::new(&w.env, &pool_addr);
    let lp = LpTokenClient::new(&w.env, &pool.config().lp_token);
    let rwa = TokenClient::new(&w.env, &w.rwa);
    let rwa_admin = StellarAssetClient::new(&w.env, &w.rwa);
    let usd_admin = StellarAssetClient::new(&w.env, &w.usd);

    let alice = Address::generate(&w.env);
    rwa_admin.mint(&alice, &10_000);
    usd_admin.mint(&alice, &10_000);
    let none = Amounts { a: 0, b: 0 };
    let shares = pool.add_liquidity(
        &alice,
        &alice,
        &Amounts {
            a: 10_000,
            b: 10_000,
        },
        &none,
    );
    assert_eq!(shares, 9_000);

    let bob = Address::generate(&w.env);
    rwa_admin.mint(&bob, &1_000);
    assert_eq!(pool.swap(&bob, &bob, &w.rwa, &1_000, &0, &0u64), 906);
    assert_eq!(rwa.balance(&bob), 0);

    let mallory = Address::generate(&w.env);
    rwa_admin.mint(&mallory, &1);
    rwa_admin.set_authorized(&mallory, &false);
    assert!(lp.try_transfer(&alice, &mallory, &100).is_err());
    assert_eq!(lp.balance(&mallory), 0);
}

#[test]
fn huge_limit_returns_exactly_100_pools() {
    let w = world();
    // Create 101 pools by varying the fee
    w.env.cost_estimate().budget().reset_unlimited();
    for i in 0..=100 {
        w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &i);
    }
    assert_eq!(w.factory.pool_count(), 101);
    let page = w.factory.pools(&0, &999);
    assert_eq!(page.len(), 100);
}

#[test]
fn start_beyond_count_returns_empty_list() {
    let w = world();
    w.factory.create_pool(&w.rwa, &w.usd, &w.hook, &10);
    assert_eq!(w.factory.pool_count(), 1);
    assert_eq!(w.factory.pools(&5, &10).len(), 0);
    assert_eq!(w.factory.pools(&100, &50).len(), 0);
}
