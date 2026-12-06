mod common;

use common::*;
use permitswap_hook_interface::{HookError, SwapInfo};
use permitswap_pool::Amounts;
use soroban_sdk::{testutils::Address as _, Address};

#[test]
fn nobody_is_cleared_until_the_issuer_says_so() {
    let w = world_regulated();
    let fresh = Address::generate(&w.env);
    assert!(!w.rwa_admin.authorized(&fresh));
    assert!(!w.rwa_admin.authorized(&w.pool.address));

    let info = SwapInfo {
        sender: fresh.clone(),
        recipient: fresh.clone(),
        token_in: w.rwa.address.clone(),
        token_out: w.usd.address.clone(),
        amount_in: 100,
    };
    assert_eq!(
        w.hook.try_before_swap(&w.pool.address, &info, &30),
        Err(Ok(HookError::NotAuthorized))
    );
}

#[test]
fn a_new_pool_waits_for_the_issuer_before_it_can_take_liquidity() {
    let w = world_regulated();
    let alice = w.onboard(10_000, 10_000);

    assert!(!w.hook.pool_cleared(&w.pool.address));
    assert!(w
        .pool
        .try_add_liquidity(
            &alice,
            &alice,
            &Amounts {
                a: 10_000,
                b: 10_000
            },
            &NONE
        )
        .is_err());
    assert_eq!(w.rwa.balance(&alice), 10_000);
    assert_eq!(w.lp.total_supply(), 0);

    w.rwa_admin.set_authorized(&w.pool.address, &true);
    assert!(w.hook.pool_cleared(&w.pool.address));
    assert_eq!(w.provide(&alice, 10_000, 10_000), 9_000);
}

#[test]
fn only_the_regulated_leg_needs_clearance() {
    let w = world_regulated();
    w.rwa_admin.set_authorized(&w.pool.address, &true);
    let alice = w.onboard(10_000, 10_000);
    w.provide(&alice, 10_000, 10_000);

    // carol holds the open asset but was never cleared for the regulated one
    let carol = Address::generate(&w.env);
    w.usd_admin.mint(&carol, &1_000);

    // paying in the open asset is fine, receiving the regulated one is not
    let info = SwapInfo {
        sender: carol.clone(),
        recipient: carol.clone(),
        token_in: w.usd.address.clone(),
        token_out: w.rwa.address.clone(),
        amount_in: 1_000,
    };
    assert_eq!(
        w.hook.try_before_swap(&w.pool.address, &info, &30),
        Err(Ok(HookError::RecipientNotAuthorized))
    );
    assert!(w
        .pool
        .try_swap(&carol, &carol, &w.usd.address, &1_000, &0, &0u64)
        .is_err());

    // once the issuer clears her the same swap goes through
    w.rwa_admin.set_authorized(&carol, &true);
    assert!(
        w.pool
            .swap(&carol, &carol, &w.usd.address, &1_000, &0, &0u64)
            > 0
    );
}

#[test]
fn regulated_lifecycle_from_onboarding_to_clawback() {
    let w = world_regulated();
    let alice = w.onboard(10_000, 10_000);
    let bob = w.onboard(1_000, 1_000);
    w.rwa_admin.set_authorized(&w.pool.address, &true);

    let shares = w.provide(&alice, 10_000, 10_000);
    assert_eq!(
        w.pool.swap(&bob, &bob, &w.rwa.address, &1_000, &0, &0u64),
        906
    );

    // the issuer drops bob: he can neither trade nor take on LP exposure
    w.deauthorize(&bob);
    assert!(w
        .pool
        .try_swap(&bob, &bob, &w.usd.address, &100, &0, &0u64)
        .is_err());
    assert!(w.lp.try_transfer(&alice, &bob, &100).is_err());

    // and claws back part of the pool's holding, alice exits on what is left
    w.claw(&w.pool.address, 1_100);
    assert_eq!(w.pool.reserves(), (9_900, 9_094));
    let out = w.pool.remove_liquidity(&alice, &alice, &shares, &NONE);
    assert_eq!(out.a, 8_910);
    assert_eq!(out.b, 8_184);
}
