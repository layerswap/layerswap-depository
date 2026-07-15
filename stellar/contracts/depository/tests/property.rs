//! The core test runs arbitrary operation sequences against the contract and
//! a reference model in lockstep, asserting after every step:
//!   1. Zero custody      — the contract's token balance is always 0
//!   2. Conservation      — every balance matches the model exactly
//!   3. Whitelist gating  — deposits succeed iff the model says they must
//!   4. Set integrity     — whitelist views agree with the model set
//!   5. Authorization     — owner-gated ops fail after renounce (OwnerNotSet)
//!   6. Pause soundness   — paused() matches; pause never touches whitelist
//!   7. Ownership safety  — get_owner() is Some(owner) until renounce, then None
//!   9. Id freedom        — deposit outcome is independent of the random id
//!
//! (Invariant 8 — no stranding — is implied by 1: the contract can never
//! accumulate a balance through its API. Auth-tree binding is covered by
//! unit tests; here all auths are mocked to explore state space freely.)

use layerswap_depository::{LayerswapDepository, LayerswapDepositoryClient};
use proptest::prelude::*;
use soroban_sdk::testutils::Address as _;
use soroban_sdk::token::{StellarAssetClient, TokenClient};
use soroban_sdk::{vec, Address, BytesN, Env, Vec as SorobanVec};
use std::collections::BTreeSet;
use std::vec::Vec as StdVec;

const POOL: usize = 5;
const INITIAL_BALANCE: i128 = 1_000_000;

// Error codes under test.
const NOT_WHITELISTED: u32 = 1;
const ALREADY_WHITELISTED: u32 = 2;
const ZERO_AMOUNT: u32 = 3;
const SAME_ADDRESS: u32 = 5;
const ENFORCED_PAUSE: u32 = 1000;
const EXPECTED_PAUSE: u32 = 1001;
const OWNER_NOT_SET: u32 = 2100;

#[derive(Clone, Debug)]
enum Op {
    Add(usize),
    Remove(usize),
    Update(usize, usize),
    Deposit {
        actor: usize,
        receiver: usize,
        amount: i128,
        id: [u8; 32],
    },
    Pause,
    Unpause,
    Renounce,
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0..POOL).prop_map(Op::Add),
        3 => (0..POOL).prop_map(Op::Remove),
        2 => (0..POOL, 0..POOL).prop_map(|(a, b)| Op::Update(a, b)),
        8 => (
            0..POOL,
            0..POOL,
            // Spans negative, zero, valid, and insufficient-balance amounts.
            -10i128..(INITIAL_BALANCE * 2),
            any::<[u8; 32]>()
        )
            .prop_map(|(actor, receiver, amount, id)| Op::Deposit {
                actor,
                receiver,
                amount,
                id
            }),
        1 => Just(Op::Pause),
        1 => Just(Op::Unpause),
        1 => Just(Op::Renounce),
    ]
}

/// Reference model of the contract.
struct Model {
    whitelist: BTreeSet<usize>,
    paused: bool,
    renounced: bool,
    balances: StdVec<i128>,
}

/// Expected outcome of an op: Ok, a specific contract error code, or any
/// failure (token-level errors whose exact code is out of scope).
enum Expect {
    Ok,
    Code(u32),
    AnyErr,
}

impl Model {
    fn new() -> Self {
        Model {
            whitelist: BTreeSet::new(),
            paused: false,
            renounced: false,
            balances: std::vec![INITIAL_BALANCE; POOL],
        }
    }

    /// Predicts the outcome and applies the state transition on success.
    /// Check ordering mirrors the contract exactly.
    fn apply(&mut self, op: &Op) -> Expect {
        match *op {
            Op::Add(i) => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                if !self.whitelist.insert(i) {
                    return Expect::Code(ALREADY_WHITELISTED);
                }
                Expect::Ok
            }
            Op::Remove(i) => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                if !self.whitelist.remove(&i) {
                    return Expect::Code(NOT_WHITELISTED);
                }
                Expect::Ok
            }
            Op::Update(old, new) => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                if old == new {
                    return Expect::Code(SAME_ADDRESS);
                }
                if !self.whitelist.contains(&old) {
                    return Expect::Code(NOT_WHITELISTED);
                }
                if self.whitelist.contains(&new) {
                    return Expect::Code(ALREADY_WHITELISTED);
                }
                self.whitelist.remove(&old);
                self.whitelist.insert(new);
                Expect::Ok
            }
            Op::Deposit {
                actor,
                receiver,
                amount,
                ..
            } => {
                if self.paused {
                    return Expect::Code(ENFORCED_PAUSE);
                }
                if !self.whitelist.contains(&receiver) {
                    return Expect::Code(NOT_WHITELISTED);
                }
                if amount <= 0 {
                    return Expect::Code(ZERO_AMOUNT);
                }
                if self.balances[actor] < amount {
                    return Expect::AnyErr; // token-level failure
                }
                self.balances[actor] -= amount;
                self.balances[receiver] += amount;
                Expect::Ok
            }
            Op::Pause => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                if self.paused {
                    return Expect::Code(ENFORCED_PAUSE);
                }
                self.paused = true;
                Expect::Ok
            }
            Op::Unpause => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                if !self.paused {
                    return Expect::Code(EXPECTED_PAUSE);
                }
                self.paused = false;
                Expect::Ok
            }
            Op::Renounce => {
                if self.renounced {
                    return Expect::Code(OWNER_NOT_SET);
                }
                self.renounced = true;
                Expect::Ok
            }
        }
    }
}

fn assert_expected<T: core::fmt::Debug + PartialEq>(
    expect: &Expect,
    result: &Result<
        Result<T, <T as soroban_sdk::TryFromVal<Env, soroban_sdk::Val>>::Error>,
        Result<soroban_sdk::Error, soroban_sdk::InvokeError>,
    >,
    op: &Op,
) where
    T: soroban_sdk::TryFromVal<Env, soroban_sdk::Val>,
{
    match expect {
        Expect::Ok => assert!(result.is_ok(), "expected Ok for {op:?}, got {result:?}"),
        Expect::Code(code) => assert_eq!(
            result.as_ref().err().map(|e| e.clone()),
            Some(Ok(soroban_sdk::Error::from_contract_error(*code))),
            "expected error #{code} for {op:?}"
        ),
        Expect::AnyErr => assert!(result.is_err(), "expected Err for {op:?}, got Ok"),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn model_based_invariants(ops in proptest::collection::vec(op_strategy(), 1..30)) {
        let env = Env::default();
        env.mock_all_auths();

        let owner = Address::generate(&env);
        let pool: StdVec<Address> =
            (0..POOL).map(|_| Address::generate(&env)).collect();

        let contract_id = env.register(
            LayerswapDepository,
            (owner.clone(), SorobanVec::<Address>::new(&env)),
        );
        let client = LayerswapDepositoryClient::new(&env, &contract_id);

        let sac_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(sac_admin);
        let token = sac.address();
        let sac_client = StellarAssetClient::new(&env, &token);
        for addr in &pool {
            sac_client.mint(addr, &INITIAL_BALANCE);
        }
        let token_client = TokenClient::new(&env, &token);

        let mut model = Model::new();

        for op in &ops {
            let expect = model.apply(op);

            match *op {
                Op::Add(i) => {
                    let r = client.try_add_to_whitelist(&pool[i]);
                    assert_expected(&expect, &r, op);
                }
                Op::Remove(i) => {
                    let r = client.try_remove_from_whitelist(&pool[i]);
                    assert_expected(&expect, &r, op);
                }
                Op::Update(a, b) => {
                    let r = client.try_update_whitelisted_address(&pool[a], &pool[b]);
                    assert_expected(&expect, &r, op);
                }
                Op::Deposit { actor, receiver, amount, id } => {
                    let r = client.try_deposit(
                        &pool[actor],
                        &BytesN::from_array(&env, &id),
                        &token,
                        &pool[receiver],
                        &amount,
                    );
                    assert_expected(&expect, &r, op);
                }
                Op::Pause => {
                    let r = client.try_pause();
                    assert_expected(&expect, &r, op);
                }
                Op::Unpause => {
                    let r = client.try_unpause();
                    assert_expected(&expect, &r, op);
                }
                Op::Renounce => {
                    let r = client.try_renounce_ownership();
                    assert_expected(&expect, &r, op);
                }
            }

            // Invariant 1 — zero custody.
            prop_assert_eq!(token_client.balance(&contract_id), 0);

            // Invariant 2 — conservation: all balances match the model.
            for (i, addr) in pool.iter().enumerate() {
                prop_assert_eq!(token_client.balance(addr), model.balances[i]);
            }

            // Invariant 4 — set integrity.
            let listed = client.get_whitelisted_addresses();
            prop_assert_eq!(listed.len() as usize, model.whitelist.len());
            for (i, addr) in pool.iter().enumerate() {
                let in_model = model.whitelist.contains(&i);
                prop_assert_eq!(client.is_whitelisted(addr), in_model);
                prop_assert_eq!(listed.contains(addr), in_model);
            }

            // Invariant 6 — pause state matches the model.
            prop_assert_eq!(client.paused(), model.paused);

            // Invariant 7 — ownership safety.
            let expected_owner = if model.renounced { None } else { Some(owner.clone()) };
            prop_assert_eq!(client.get_owner(), expected_owner);
        }
    }

    /// Invariant 9 — id freedom: a deposit's outcome and effects are
    /// independent of the id; duplicate ids are always accepted.
    #[test]
    fn deposit_id_freedom(id1 in any::<[u8; 32]>(), id2 in any::<[u8; 32]>(), amount in 1i128..=INITIAL_BALANCE / 3) {
        let env = Env::default();
        env.mock_all_auths();

        let owner = Address::generate(&env);
        let receiver = Address::generate(&env);
        let user = Address::generate(&env);
        let contract_id = env.register(
            LayerswapDepository,
            (owner, vec![&env, receiver.clone()]),
        );
        let client = LayerswapDepositoryClient::new(&env, &contract_id);

        let sac_admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(sac_admin);
        let token = sac.address();
        StellarAssetClient::new(&env, &token).mint(&user, &INITIAL_BALANCE);

        client.deposit(&user, &BytesN::from_array(&env, &id1), &token, &receiver, &amount);
        client.deposit(&user, &BytesN::from_array(&env, &id2), &token, &receiver, &amount);
        // Same id again — no uniqueness constraint.
        client.deposit(&user, &BytesN::from_array(&env, &id1), &token, &receiver, &amount);

        let token_client = TokenClient::new(&env, &token);
        prop_assert_eq!(token_client.balance(&receiver), amount * 3);
        prop_assert_eq!(token_client.balance(&contract_id), 0);
    }
}
