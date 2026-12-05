use soroban_sdk::{Env, U256};

use crate::types::PoolError;

pub const BPS: i128 = 10_000;
// first depositor can't own every share, keeps the share price from being gamed
pub const MIN_LIQUIDITY: i128 = 1_000;

fn wide(env: &Env, v: i128) -> Result<U256, PoolError> {
    if v < 0 {
        return Err(PoolError::InvalidAmount);
    }
    Ok(U256::from_u128(env, v as u128))
}

fn narrow(v: U256) -> Result<i128, PoolError> {
    let n = v.to_u128().ok_or(PoolError::Overflow)?;
    i128::try_from(n).map_err(|_| PoolError::Overflow)
}

fn mul(a: &U256, b: &U256) -> Result<U256, PoolError> {
    a.checked_mul(b).ok_or(PoolError::Overflow)
}

fn div(a: &U256, b: &U256) -> Result<U256, PoolError> {
    a.checked_div(b).ok_or(PoolError::Overflow)
}

pub fn mul_div(env: &Env, a: i128, b: i128, c: i128) -> Result<i128, PoolError> {
    if c <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    narrow(div(&mul(&wide(env, a)?, &wide(env, b)?)?, &wide(env, c)?)?)
}

fn isqrt(env: &Env, n: &U256) -> Result<U256, PoolError> {
    let zero = U256::from_u32(env, 0);
    if *n == zero {
        return Ok(zero);
    }
    let one = U256::from_u32(env, 1);
    let two = U256::from_u32(env, 2);
    let mut x = n.clone();
    let mut y = div(&x.checked_add(&one).ok_or(PoolError::Overflow)?, &two)?;
    while y < x {
        x = y;
        y = div(
            &x.checked_add(&div(n, &x)?).ok_or(PoolError::Overflow)?,
            &two,
        )?;
    }
    Ok(x)
}

/// Output for an exact input swap, fee taken from the input side.
pub fn get_amount_out(
    env: &Env,
    amount_in: i128,
    reserve_in: i128,
    reserve_out: i128,
    fee_bps: u32,
) -> Result<i128, PoolError> {
    if amount_in <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    if reserve_in <= 0 || reserve_out <= 0 {
        return Err(PoolError::InsufficientLiquidity);
    }
    let bps = wide(env, BPS)?;
    let in_after_fee = mul(&wide(env, amount_in)?, &wide(env, BPS - fee_bps as i128)?)?;
    let numerator = mul(&in_after_fee, &wide(env, reserve_out)?)?;
    let denominator = mul(&wide(env, reserve_in)?, &bps)?
        .checked_add(&in_after_fee)
        .ok_or(PoolError::Overflow)?;
    narrow(div(&numerator, &denominator)?)
}

/// Input required for an exact output swap, fee taken from the input side.
/// Returns the minimum amount_in that produces at least amount_out.
pub fn get_amount_in(
    env: &Env,
    amount_out: i128,
    reserve_in: i128,
    reserve_out: i128,
    fee_bps: u32,
) -> Result<i128, PoolError> {
    if amount_out <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    if amount_out >= reserve_out {
        return Err(PoolError::ExactOutTooLarge);
    }
    if reserve_in <= 0 || reserve_out <= 0 {
        return Err(PoolError::InsufficientLiquidity);
    }
    let numerator = mul(
        &wide(env, reserve_in)?,
        &mul(&wide(env, BPS)?, &wide(env, amount_out)?)?,
    )?;
    let denom = mul(
        &wide(env, reserve_out - amount_out)?,
        &wide(env, BPS - fee_bps as i128)?,
    )?;
    let floored = narrow(div(&numerator, &denom)?)?;
    let out_check = get_amount_out(env, floored, reserve_in, reserve_out, fee_bps)?;
    if out_check >= amount_out {
        Ok(floored)
    } else {
        Ok(floored + 1)
    }
}

/// True when the product of the reserves did not shrink.
pub fn k_holds(env: &Env, old: (i128, i128), new: (i128, i128)) -> Result<bool, PoolError> {
    let before = mul(&wide(env, old.0)?, &wide(env, old.1)?)?;
    let after = mul(&wide(env, new.0)?, &wide(env, new.1)?)?;
    Ok(after >= before)
}

pub fn initial_shares(env: &Env, amount_a: i128, amount_b: i128) -> Result<i128, PoolError> {
    if amount_a <= 0 || amount_b <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    let root = narrow(isqrt(
        env,
        &mul(&wide(env, amount_a)?, &wide(env, amount_b)?)?,
    )?)?;
    if root <= MIN_LIQUIDITY {
        return Err(PoolError::InsufficientLiquidity);
    }
    Ok(root - MIN_LIQUIDITY)
}

/// Shares for a deposit into a pool that already has liquidity. Takes the
/// smaller side so a lopsided deposit can't dilute anyone.
pub fn shares_for_deposit(
    env: &Env,
    amount_a: i128,
    amount_b: i128,
    reserve_a: i128,
    reserve_b: i128,
    total_supply: i128,
) -> Result<i128, PoolError> {
    if amount_a <= 0 || amount_b <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    if reserve_a <= 0 || reserve_b <= 0 || total_supply <= 0 {
        return Err(PoolError::InsufficientLiquidity);
    }
    let by_a = mul_div(env, amount_a, total_supply, reserve_a)?;
    let by_b = mul_div(env, amount_b, total_supply, reserve_b)?;
    Ok(by_a.min(by_b))
}

pub fn amounts_for_shares(
    env: &Env,
    shares: i128,
    reserve_a: i128,
    reserve_b: i128,
    total_supply: i128,
) -> Result<(i128, i128), PoolError> {
    if shares <= 0 {
        return Err(PoolError::InvalidAmount);
    }
    if total_supply <= 0 || shares > total_supply {
        return Err(PoolError::InsufficientLiquidity);
    }
    Ok((
        mul_div(env, shares, reserve_a, total_supply)?,
        mul_div(env, shares, reserve_b, total_supply)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn amount_out_matches_hand_calc() {
        let env = Env::default();
        // 100 in, 30 bps: 997000 * 1000 / (10_000_000 + 997000) = 90
        assert_eq!(get_amount_out(&env, 100, 1_000, 1_000, 30), Ok(90));
    }

    #[test]
    fn zero_fee_is_plain_constant_product() {
        let env = Env::default();
        assert_eq!(get_amount_out(&env, 500, 1_000, 1_000, 0), Ok(333));
    }

    #[test]
    fn swap_never_lowers_k() {
        let env = Env::default();
        for (rin, rout, amt, fee) in [
            (1_000i128, 1_000i128, 1i128, 30u32),
            (5_000_000, 90_000, 12_345, 100),
            (7, 9_999_999, 3, 0),
            (1_000_000_000_000, 1_000_000, 999_999_999, 1_000),
        ] {
            let out = get_amount_out(&env, amt, rin, rout, fee).unwrap();
            assert!((rin + amt) * (rout - out) >= rin * rout);
            assert!(out < rout);
        }
    }

    #[test]
    fn amount_out_rejects_bad_input() {
        let env = Env::default();
        assert_eq!(
            get_amount_out(&env, 0, 10, 10, 30),
            Err(PoolError::InvalidAmount)
        );
        assert_eq!(
            get_amount_out(&env, -5, 10, 10, 30),
            Err(PoolError::InvalidAmount)
        );
        assert_eq!(
            get_amount_out(&env, 5, 0, 10, 30),
            Err(PoolError::InsufficientLiquidity)
        );
    }

    #[test]
    fn large_reserves_work_and_extreme_ones_error_cleanly() {
        let env = Env::default();
        let big = 1_000_000_000_000_000_000_000_000_000_000i128;
        let out = get_amount_out(&env, big / 10, big, big, 30).unwrap();
        assert!(out > 0 && out < big);
        let max = i128::MAX / 2;
        assert_eq!(
            get_amount_out(&env, max, max, max, 30),
            Err(PoolError::Overflow)
        );
    }

    #[test]
    fn k_check_catches_a_shrinking_product() {
        let env = Env::default();
        assert_eq!(k_holds(&env, (1_000, 1_000), (1_100, 910)), Ok(true));
        assert_eq!(k_holds(&env, (1_000, 1_000), (1_100, 900)), Ok(false));
    }

    #[test]
    fn first_deposit_locks_min_liquidity() {
        let env = Env::default();
        assert_eq!(initial_shares(&env, 10_000, 10_000), Ok(9_000));
        assert_eq!(initial_shares(&env, 4_000, 9_000), Ok(5_000));
        assert_eq!(
            initial_shares(&env, 1_000, 1_000),
            Err(PoolError::InsufficientLiquidity)
        );
    }

    #[test]
    fn isqrt_is_exact_on_squares_and_floors_otherwise() {
        let env = Env::default();
        for n in [
            0u128,
            1,
            2,
            3,
            4,
            15,
            16,
            17,
            1 << 64,
            (1 << 64) + 1,
            u128::MAX,
        ] {
            let r = isqrt(&env, &U256::from_u128(&env, n))
                .unwrap()
                .to_u128()
                .unwrap();
            assert!(r * r <= n);
            assert!(r == u64::MAX as u128 || (r + 1) * (r + 1) > n);
        }
    }

    #[test]
    fn amount_in_inverts_amount_out() {
        let env = Env::default();
        let amt_in = get_amount_in(&env, 90, 1_000, 1_000, 30).unwrap();
        let check = get_amount_out(&env, amt_in, 1_000, 1_000, 30).unwrap();
        assert!(check >= 90);
    }

    #[test]
    fn amount_in_rejects_out_gte_reserve() {
        let env = Env::default();
        assert_eq!(
            get_amount_in(&env, 1_000, 1_000, 1_000, 30),
            Err(PoolError::ExactOutTooLarge)
        );
        assert_eq!(
            get_amount_in(&env, 1_001, 1_000, 1_000, 30),
            Err(PoolError::ExactOutTooLarge)
        );
    }

    #[test]
    fn deposit_takes_the_smaller_side() {
        let env = Env::default();
        // pool 1000/2000 with 1000 shares, deposit 100 and 400: a side gives 100, b side gives 200
        assert_eq!(
            shares_for_deposit(&env, 100, 400, 1_000, 2_000, 1_000),
            Ok(100)
        );
    }

    #[test]
    fn shares_convert_back_proportionally() {
        let env = Env::default();
        assert_eq!(
            amounts_for_shares(&env, 250, 1_000, 4_000, 1_000),
            Ok((250, 1_000))
        );
        assert_eq!(
            amounts_for_shares(&env, 1_001, 1_000, 4_000, 1_000),
            Err(PoolError::InsufficientLiquidity)
        );
    }

    proptest! {
        #[test]
        fn mul_div_matches_u128_reference(a in 0i128..=i64::MAX as i128, b in 0i128..=i64::MAX as i128, c in 1i128..=i64::MAX as i128) {
            let env = Env::default();
            let result = mul_div(&env, a, b, c).unwrap();
            let expected = ((a as u128) * (b as u128) / (c as u128)) as i128;
            prop_assert_eq!(result, expected);
        }

        #[test]
        fn mul_div_overflows_near_max(a in i128::MAX / 2.., b in 2i128..) {
            let env = Env::default();
            let result = mul_div(&env, a, b, 1);
            prop_assert_eq!(result, Err(PoolError::Overflow));
        }

        #[test]
        fn isqrt_satisfies_bounds(n in 0u128..=u64::MAX as u128) {
            let env = Env::default();
            let s = isqrt(&env, &U256::from_u128(&env, n)).unwrap().to_u128().unwrap();
            prop_assert!(s * s <= n);
            if s < u64::MAX as u128 {
                prop_assert!((s + 1) * (s + 1) > n);
            }
        }
    }
}
