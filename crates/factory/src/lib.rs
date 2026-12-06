#![no_std]

use permitswap_common::{INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_TO};
use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype, xdr::ToXdr,
    Address, Bytes, BytesN, ContractExecutable, Env, String, Vec,
};

const LP_DECIMALS: u32 = 7;
const MAX_PAGE: u32 = 100;

// only the calls the factory makes, so neither contract is linked into this one
#[allow(dead_code)]
#[contractclient(name = "PoolInit")]
trait PoolInterface {
    fn initialize(
        env: Env,
        token_a: Address,
        token_b: Address,
        lp_token: Address,
        hook: Address,
        fee_bps: u32,
    );
}

#[allow(dead_code)]
#[contractclient(name = "LpInit")]
trait LpInterface {
    fn initialize(
        env: Env,
        pool: Address,
        hook: Address,
        decimals: u32,
        name: String,
        symbol: String,
    );
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum FactoryError {
    AlreadyInitialized = 1,
    NotInitialized = 2,
    SameToken = 3,
    PoolExists = 4,
}

#[contracttype]
#[derive(Clone)]
pub struct Wasm {
    pub pool: BytesN<32>,
    pub lp_token: BytesN<32>,
}

#[contracttype]
pub enum DataKey {
    Wasm,
    Count,
    ByKey(BytesN<32>),
    At(u32),
}

#[contractevent]
pub struct PoolCreated {
    #[topic]
    token_a: Address,
    #[topic]
    token_b: Address,
    pool: Address,
    lp_token: Address,
    hook: Address,
    fee_bps: u32,
}

fn sorted(a: Address, b: Address) -> (Address, Address) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

// a pool is identified by its pair, hook and fee, so the same pair can
// exist under different hooks but never twice under the same one
fn pool_key(env: &Env, a: &Address, b: &Address, hook: &Address, fee_bps: u32) -> BytesN<32> {
    let id = (a.clone(), b.clone(), hook.clone(), fee_bps).to_xdr(env);
    env.crypto().sha256(&id).into()
}

fn lp_salt(env: &Env, pool_salt: &BytesN<32>) -> BytesN<32> {
    let mut data = Bytes::from_array(env, &pool_salt.to_array());
    data.push_back(1);
    env.crypto().sha256(&data).into()
}

fn wasm(env: &Env) -> Result<Wasm, FactoryError> {
    env.storage()
        .instance()
        .get(&DataKey::Wasm)
        .ok_or(FactoryError::NotInitialized)
}

fn bump(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_BUMP_THRESHOLD, INSTANCE_BUMP_TO);
}

fn count(env: &Env) -> u32 {
    env.storage().instance().get(&DataKey::Count).unwrap_or(0)
}

#[contract]
pub struct Factory;

#[contractimpl]
impl Factory {
    pub fn initialize(
        env: Env,
        pool_wasm: BytesN<32>,
        lp_token_wasm: BytesN<32>,
    ) -> Result<(), FactoryError> {
        if env.storage().instance().has(&DataKey::Wasm) {
            return Err(FactoryError::AlreadyInitialized);
        }
        env.storage().instance().set(
            &DataKey::Wasm,
            &Wasm {
                pool: pool_wasm,
                lp_token: lp_token_wasm,
            },
        );
        bump(&env);
        Ok(())
    }

    /// Anyone can create a pool. Which pools are worth using is up to the
    /// frontend, the hook is part of what makes a pool the pool.
    pub fn create_pool(
        env: Env,
        token_a: Address,
        token_b: Address,
        hook: Address,
        fee_bps: u32,
    ) -> Result<Address, FactoryError> {
        let wasm = wasm(&env)?;
        bump(&env);
        if token_a == token_b {
            return Err(FactoryError::SameToken);
        }
        let (a, b) = sorted(token_a, token_b);
        let key = pool_key(&env, &a, &b, &hook, fee_bps);
        if env.storage().persistent().has(&DataKey::ByKey(key.clone())) {
            return Err(FactoryError::PoolExists);
        }

        let pool = env
            .deployer()
            .with_current_contract(key.clone())
            .deploy_contract(ContractExecutable::Wasm(wasm.pool), ());
        let lp_token = env
            .deployer()
            .with_current_contract(lp_salt(&env, &key))
            .deploy_contract(ContractExecutable::Wasm(wasm.lp_token), ());

        LpInit::new(&env, &lp_token).initialize(
            &pool,
            &hook,
            &LP_DECIMALS,
            &String::from_str(&env, "Permitswap LP"),
            &String::from_str(&env, "PSLP"),
        );
        // the pool registers itself with the hook in here, all in this transaction
        PoolInit::new(&env, &pool).initialize(&a, &b, &lp_token, &hook, &fee_bps);

        let n = count(&env);
        env.storage()
            .persistent()
            .set(&DataKey::ByKey(key.clone()), &pool);
        env.storage().persistent().set(&DataKey::At(n), &pool);
        env.storage().instance().set(&DataKey::Count, &(n + 1));
        env.storage().persistent().extend_ttl(
            &DataKey::ByKey(key),
            INSTANCE_BUMP_THRESHOLD,
            INSTANCE_BUMP_TO,
        );
        env.storage().persistent().extend_ttl(
            &DataKey::At(n),
            INSTANCE_BUMP_THRESHOLD,
            INSTANCE_BUMP_TO,
        );

        PoolCreated {
            token_a: a,
            token_b: b,
            pool: pool.clone(),
            lp_token,
            hook,
            fee_bps,
        }
        .publish(&env);
        Ok(pool)
    }

    pub fn get_pool(
        env: Env,
        token_a: Address,
        token_b: Address,
        hook: Address,
        fee_bps: u32,
    ) -> Option<Address> {
        bump(&env);
        let (a, b) = sorted(token_a, token_b);
        let key = pool_key(&env, &a, &b, &hook, fee_bps);
        env.storage().persistent().get(&DataKey::ByKey(key))
    }

    pub fn pool_count(env: Env) -> u32 {
        bump(&env);
        count(&env)
    }

    /// Pools in creation order, `limit` at a time (capped at 100).
    pub fn pools(env: Env, start: u32, limit: u32) -> Vec<Address> {
        bump(&env);
        let clamped = limit.min(MAX_PAGE);
        let end = count(&env).min(start.saturating_add(clamped));
        let mut out = Vec::new(&env);
        for i in start..end {
            if let Some(p) = env.storage().persistent().get(&DataKey::At(i)) {
                out.push_back(p);
            }
        }
        out
    }
}
