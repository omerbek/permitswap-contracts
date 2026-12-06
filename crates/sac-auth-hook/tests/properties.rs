mod common;

use common::*;
use permitswap_pool::Amounts;
use proptest::prelude::*;
use soroban_sdk::Address;

const ACTORS: usize = 4;

#[derive(Clone, Debug)]
enum Op {
    Swap {
        who: usize,
        rwa_in: bool,
        amount: i128,
    },
    Add {
        who: usize,
        to: usize,
        a: i128,
        b: i128,
    },
    Remove {
        who: usize,
        to: usize,
        bps: i128,
    },
    Transfer {
        from: usize,
        to: usize,
        bps: i128,
    },
    Deauthorize {
        who: usize,
    },
    Authorize {
        who: usize,
    },
}

fn op() -> impl Strategy<Value = Op> {
    let who = 0..ACTORS;
    prop_oneof![
        (who.clone(), any::<bool>(), 1i128..200_000).prop_map(|(who, rwa_in, amount)| Op::Swap {
            who,
            rwa_in,
            amount
        }),
        (who.clone(), who.clone(), 1i128..500_000, 1i128..500_000)
            .prop_map(|(who, to, a, b)| Op::Add { who, to, a, b }),
        (who.clone(), who.clone(), 1i128..=10_000).prop_map(|(who, to, bps)| Op::Remove {
            who,
            to,
            bps
        }),
        (who.clone(), who.clone(), 1i128..=10_000).prop_map(|(from, to, bps)| Op::Transfer {
            from,
            to,
            bps
        }),
        who.clone().prop_map(|who| Op::Deauthorize { who }),
        who.prop_map(|who| Op::Authorize { who }),
    ]
}

struct Sim {
    w: World,
    actors: [Address; ACTORS],
    total_rwa: i128,
    total_usd: i128,
}

impl Sim {
    fn new() -> Sim {
        let w = world();
        let actors = [
            w.wallet(1_000_000, 1_000_000),
            w.wallet(1_000_000, 1_000_000),
            w.wallet(1_000_000, 1_000_000),
            w.wallet(1_000_000, 1_000_000),
        ];
        // seed so swaps have something to trade against
        w.provide(&actors[0], 100_000, 100_000);
        Sim {
            total_rwa: 4_000_000,
            total_usd: 4_000_000,
            actors,
            w,
        }
    }

    fn cleared(&self, i: usize) -> bool {
        self.w.rwa_admin.authorized(&self.actors[i])
    }

    // value of one share in units of the product, scaled so integers compare
    fn share_price_ok(&self, before: (i128, i128, i128)) -> bool {
        let (ra, rb) = self.w.pool.reserves();
        let supply = self.w.lp.total_supply();
        let (pra, prb, psupply) = before;
        // (ra*rb)/supply^2 >= (pra*prb)/psupply^2, cross multiplied in u128
        let lhs = (ra as u128) * (rb as u128) * (psupply as u128) * (psupply as u128);
        let rhs = (pra as u128) * (prb as u128) * (supply as u128) * (supply as u128);
        lhs >= rhs
    }

    fn snapshot(&self) -> (i128, i128, i128) {
        let (ra, rb) = self.w.pool.reserves();
        (ra, rb, self.w.lp.total_supply())
    }

    fn apply(&self, op: &Op) {
        let w = &self.w;
        let a = &self.actors;
        match op {
            Op::Swap {
                who,
                rwa_in,
                amount,
            } => {
                let token = if *rwa_in {
                    &w.rwa.address
                } else {
                    &w.usd.address
                };
                let before = self.snapshot();
                let held = if *rwa_in {
                    w.rwa.balance(&a[*who])
                } else {
                    w.usd.balance(&a[*who])
                };
                let res =
                    w.pool
                        .try_swap(&a[*who], &a[*who], token, &(*amount).min(held), &0, &0u64);
                if res.is_ok() {
                    // trading fees can only grow what a share is worth
                    assert!(self.share_price_ok(before));
                    assert!(self.cleared(*who));
                }
            }
            Op::Add {
                who,
                to,
                a: x,
                b: y,
            } => {
                let x = (*x).min(w.rwa.balance(&a[*who]));
                let y = (*y).min(w.usd.balance(&a[*who]));
                if x == 0 || y == 0 {
                    return;
                }
                let before = w.lp.balance(&a[*to]);
                let res =
                    w.pool
                        .try_add_liquidity(&a[*who], &a[*to], &Amounts { a: x, b: y }, &NONE);
                if res.is_ok() {
                    assert!(self.cleared(*who) && self.cleared(*to));
                } else {
                    assert_eq!(w.lp.balance(&a[*to]), before);
                }
            }
            Op::Remove { who, to, bps } => {
                let held = w.lp.balance(&a[*who]);
                let shares = held * bps / 10_000;
                if shares == 0 {
                    return;
                }
                let before = self.snapshot();
                let res = w
                    .pool
                    .try_remove_liquidity(&a[*who], &a[*to], &shares, &NONE);
                if res.is_ok() {
                    assert!(self.cleared(*who) && self.cleared(*to));
                    // withdrawals are rounded down, the pool never pays out extra per share
                    assert!(self.share_price_ok(before));
                }
            }
            Op::Transfer { from, to, bps } => {
                let amount = w.lp.balance(&a[*from]) * bps / 10_000;
                if amount == 0 {
                    return;
                }
                let before = w.lp.balance(&a[*to]);
                let res = w.lp.try_transfer(&a[*from], &a[*to], &amount);
                if res.is_ok() {
                    assert!(self.cleared(*from) && self.cleared(*to));
                } else {
                    assert_eq!(w.lp.balance(&a[*to]), before);
                }
            }
            Op::Deauthorize { who } => w.deauthorize(&a[*who]),
            Op::Authorize { who } => w.reauthorize(&a[*who]),
        }
    }

    fn check_books(&self) {
        let w = &self.w;
        // every share is either held by an actor or locked in the pool
        let held: i128 = self.actors.iter().map(|x| w.lp.balance(x)).sum();
        assert_eq!(held + w.lp.balance(&w.pool.address), w.lp.total_supply());

        // no tokens appear or vanish
        let (ra, rb) = w.pool.reserves();
        let rwa: i128 = self.actors.iter().map(|x| w.rwa.balance(x)).sum();
        let usd: i128 = self.actors.iter().map(|x| w.usd.balance(x)).sum();
        assert_eq!(rwa + ra, self.total_rwa);
        assert_eq!(usd + rb, self.total_usd);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn random_sequences_keep_the_books_and_the_gate(ops in prop::collection::vec(op(), 1..40)) {
        let sim = Sim::new();
        for o in &ops {
            sim.apply(o);
            sim.check_books();
        }
    }

    #[test]
    fn a_round_trip_through_the_pool_never_pays(amount in 1i128..90_000, fee_hook in any::<bool>()) {
        let _ = fee_hook;
        let sim = Sim::new();
        let w = &sim.w;
        let who = &sim.actors[1];
        let start = w.rwa.balance(who);
        let out = w.pool.swap(who, who, &w.rwa.address, &amount, &0, &0u64);
        w.pool.swap(who, who, &w.usd.address, &out, &0, &0u64);
        prop_assert!(w.rwa.balance(who) <= start);
    }

    #[test]
    fn deposit_then_withdraw_never_returns_more(a in 1_000i128..400_000, b in 1_000i128..400_000) {
        let sim = Sim::new();
        let w = &sim.w;
        let who = &sim.actors[2];
        let (ra, ub) = (w.rwa.balance(who), w.usd.balance(who));
        let shares = w.pool.add_liquidity(who, who, &Amounts { a, b }, &NONE);
        w.pool.remove_liquidity(who, who, &shares, &NONE);
        prop_assert!(w.rwa.balance(who) <= ra);
        prop_assert!(w.usd.balance(who) <= ub);
    }
}
