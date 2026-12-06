mod common;

use common::*;
use permitswap_pool::{Amounts, PoolError};
use soroban_sdk::{testutils::Address as _, Address};

#[test]
fn clawback_from_the_pool_shrinks_reserves_and_pricing_follows() {
    let w = world_with_clawback();
    let alice = w.wallet(10_000, 10_000);
    w.provide(&alice, 10_000, 10_000);

    w.claw(&w.pool.address, 2_000);
    assert_eq!(w.pool.reserves(), (8_000, 10_000));

    // 1000 usd in against 8000 rwa out-reserve:
    // 9_970_000 * 8_000 / (100_000_000 + 9_970_000) = 725
    let bob = w.wallet(0, 1_000);
    let out = w.pool.swap(&bob, &bob, &w.usd.address, &1_000, &0, &0u64);
    assert_eq!(out, 725);
    assert_eq!(w.pool.reserves(), (7_275, 11_000));
}

#[test]
fn the_product_never_shrinks_across_swaps_after_a_clawback() {
    let w = world_with_clawback();
    let alice = w.wallet(50_000, 80_000);
    w.provide(&alice, 50_000, 80_000);
    w.claw(&w.pool.address, 7_000);

    let trader = w.wallet(1_000_000, 1_000_000);
    let (ra, rb) = w.pool.reserves();
    let mut k = ra * rb;
    for i in 0..16 {
        let token = if i % 2 == 0 {
            &w.rwa.address
        } else {
            &w.usd.address
        };
        w.pool
            .swap(&trader, &trader, token, &(900 + i * 211), &0, &0u64);
        let (ra, rb) = w.pool.reserves();
        assert!(ra * rb >= k);
        k = ra * rb;
    }
}

#[test]
fn providers_share_the_loss_pro_rata_on_exit() {
    let w = world_with_clawback();
    let alice = w.wallet(10_000, 10_000);
    let shares = w.provide(&alice, 10_000, 10_000);
    w.claw(&w.pool.address, 2_000);

    // 9_000 of 10_000 shares (1_000 are locked)
    let out = w.pool.remove_liquidity(&alice, &alice, &shares, &NONE);
    assert_eq!(out.a, 7_200);
    assert_eq!(out.b, 9_000);
    assert_eq!(w.rwa.balance(&alice), 7_200);
}

#[test]
fn a_fully_clawed_back_side_can_be_exited_but_not_traded_or_topped_up() {
    let w = world_with_clawback();
    let alice = w.wallet(20_000, 10_000);
    let shares = w.provide(&alice, 10_000, 10_000);
    w.claw(&w.pool.address, 10_000);
    assert_eq!(w.pool.reserves(), (0, 10_000));

    let bob = w.wallet(1_000, 1_000);
    assert_eq!(
        w.pool.try_swap(&bob, &bob, &w.usd.address, &100, &0, &0u64),
        Err(Ok(PoolError::InsufficientLiquidity))
    );
    assert_eq!(
        w.pool.try_swap(&bob, &bob, &w.rwa.address, &100, &0, &0u64),
        Err(Ok(PoolError::InsufficientLiquidity))
    );
    assert_eq!(
        w.pool
            .try_add_liquidity(&alice, &alice, &Amounts { a: 100, b: 100 }, &NONE),
        Err(Ok(PoolError::InsufficientLiquidity))
    );

    let out = w.pool.remove_liquidity(&alice, &alice, &shares, &NONE);
    assert_eq!(out.a, 0);
    assert_eq!(out.b, 9_000);
}

#[test]
fn clawback_from_a_provider_wallet_leaves_the_pool_and_shares_alone() {
    let w = world_with_clawback();
    let alice = w.wallet(15_000, 10_000);
    let shares = w.provide(&alice, 10_000, 10_000);
    w.claw(&alice, 5_000);

    assert_eq!(w.pool.reserves(), (10_000, 10_000));
    assert_eq!(w.lp.balance(&alice), shares);
    assert_eq!(w.lp.total_supply(), 10_000);
}

#[test]
fn a_pool_the_issuer_deauthorized_freezes_without_losing_state() {
    let w = world_with_clawback();
    let alice = w.wallet(10_000, 10_000);
    w.provide(&alice, 10_000, 10_000);
    let bob = w.wallet(1_000, 1_000);

    w.deauthorize(&w.pool.address);
    assert!(w
        .pool
        .try_swap(&bob, &bob, &w.usd.address, &100, &0, &0u64)
        .is_err());
    assert!(w
        .pool
        .try_swap(&bob, &bob, &w.rwa.address, &100, &0, &0u64)
        .is_err());
    assert_eq!(w.usd.balance(&bob), 1_000);
    assert_eq!(w.rwa.balance(&bob), 1_000);

    w.reauthorize(&w.pool.address);
    let out = w.pool.swap(&bob, &bob, &w.rwa.address, &100, &0, &0u64);
    assert!(out > 0);
}

#[test]
fn clawing_back_from_an_unrelated_wallet_changes_nothing_in_the_pool() {
    let w = world_with_clawback();
    let alice = w.wallet(10_000, 10_000);
    w.provide(&alice, 10_000, 10_000);
    let bystander = Address::generate(&w.env);
    w.rwa_admin.mint(&bystander, &500);
    w.claw(&bystander, 500);
    assert_eq!(w.pool.reserves(), (10_000, 10_000));
}
