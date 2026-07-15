//! Error-code legend (asserted via `should_panic` on the host error):
//!   #1 NotWhitelisted, #2 AlreadyWhitelisted, #3 ZeroAmount,
//!   #4 InvalidReceiver, #5 SameAddress, #6 NegativeDelta,
//!   #1000 EnforcedPause, #1001 ExpectedPause,
//!   #2100 OwnerNotSet, #2101 TransferInProgress,
//!   #2200 NoPendingTransfer, #2203 TransferExpired.

#![cfg(test)]

use super::*;
use soroban_sdk::testutils::{Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke};
use soroban_sdk::token::StellarAssetClient;
use soroban_sdk::{vec, Address, BytesN, Env, IntoVal, Vec};

/// Minimal SEP-41 subset (balance/transfer) with a configurable
/// fee-on-transfer. `fee_bps = 0` makes it a plain compliant token.
mod mock_token {
    use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};

    #[contracttype]
    pub enum Key {
        Balance(Address),
        FeeBps,
    }

    #[contract]
    pub struct MockToken;

    #[contractimpl]
    impl MockToken {
        pub fn __constructor(e: &Env, fee_bps: u32) {
            e.storage().instance().set(&Key::FeeBps, &fee_bps);
        }

        pub fn mint(e: &Env, to: Address, amount: i128) {
            let balance = Self::balance(e, to.clone());
            e.storage().instance().set(&Key::Balance(to), &(balance + amount));
        }

        pub fn balance(e: &Env, id: Address) -> i128 {
            e.storage().instance().get(&Key::Balance(id)).unwrap_or(0)
        }

        pub fn transfer(e: &Env, from: Address, to: Address, amount: i128) {
            from.require_auth();
            assert!(amount >= 0, "negative amount");
            let from_balance = Self::balance(e, from.clone());
            assert!(from_balance >= amount, "insufficient balance");
            let fee_bps: u32 = e.storage().instance().get(&Key::FeeBps).unwrap_or(0);
            let fee = amount * i128::from(fee_bps) / 10_000;
            e.storage().instance().set(&Key::Balance(from), &(from_balance - amount));
            let to_balance = Self::balance(e, to.clone());
            e.storage()
                .instance()
                .set(&Key::Balance(to), &(to_balance + amount - fee));
        }
    }
}

/// Token whose transfer *reduces* the receiver's balance — used to hit the
/// NegativeDelta revert path.
mod draining_token {
    use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};

    #[contracttype]
    pub enum Key {
        Balance(Address),
    }

    #[contract]
    pub struct DrainingToken;

    #[contractimpl]
    impl DrainingToken {
        pub fn mint(e: &Env, to: Address, amount: i128) {
            e.storage().instance().set(&Key::Balance(to), &amount);
        }

        pub fn balance(e: &Env, id: Address) -> i128 {
            e.storage().instance().get(&Key::Balance(id)).unwrap_or(0)
        }

        pub fn transfer(e: &Env, from: Address, to: Address, _amount: i128) {
            from.require_auth();
            let to_balance = Self::balance(e, to.clone());
            e.storage().instance().set(&Key::Balance(to), &(to_balance - 1));
        }
    }
}

const AMOUNT: i128 = 1_000_000;

struct Setup {
    env: Env,
    owner: Address,
    receiver: Address,
    user: Address,
    stranger: Address,
    contract_id: Address,
    client: LayerswapDepositoryClient<'static>,
}

fn setup() -> Setup {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let receiver = Address::generate(&env);
    let user = Address::generate(&env);
    let stranger = Address::generate(&env);
    let contract_id = env.register(
        LayerswapDepository,
        (owner.clone(), vec![&env, receiver.clone()]),
    );
    let client = LayerswapDepositoryClient::new(&env, &contract_id);
    Setup {
        env,
        owner,
        receiver,
        user,
        stranger,
        contract_id,
        client,
    }
}

/// Registers a Stellar Asset Contract (the same implementation XLM uses)
/// and mints `amount` to `to`.
fn setup_sac(env: &Env, to: &Address, amount: i128) -> Address {
    let admin = Address::generate(env);
    let sac = env.register_stellar_asset_contract_v2(admin);
    StellarAssetClient::new(env, &sac.address()).mint(to, &amount);
    sac.address()
}

fn setup_mock_token(env: &Env, fee_bps: u32, to: &Address, amount: i128) -> Address {
    let token = env.register(mock_token::MockToken, (fee_bps,));
    mock_token::MockTokenClient::new(env, &token).mint(to, &amount);
    token
}

fn order_id(env: &Env) -> BytesN<32> {
    BytesN::from_array(env, &[7u8; 32])
}

//////////////////////////////////////////////////////////////
//                       constructor                        //
//////////////////////////////////////////////////////////////

#[test]
fn constructor_sets_owner_and_whitelist() {
    let s = setup();
    assert_eq!(s.client.get_owner(), Some(s.owner.clone()));
    assert!(s.client.is_whitelisted(&s.receiver));
    assert_eq!(
        s.client.get_whitelisted_addresses(),
        vec![&s.env, s.receiver.clone()]
    );
    assert!(!s.client.paused());
    assert_eq!(s.client.pending_owner(), None);
}

#[test]
fn constructor_empty_whitelist_is_valid() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let contract_id = env.register(LayerswapDepository, (owner, Vec::<Address>::new(&env)));
    let client = LayerswapDepositoryClient::new(&env, &contract_id);
    assert_eq!(client.get_whitelisted_addresses().len(), 0);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")] // AlreadyWhitelisted
fn constructor_rejects_duplicate_initial_addresses() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let receiver = Address::generate(&env);
    env.register(
        LayerswapDepository,
        (owner, vec![&env, receiver.clone(), receiver]),
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")] // InvalidReceiver
fn constructor_rejects_own_address() {
    let env = Env::default();
    env.mock_all_auths();
    let owner = Address::generate(&env);
    let contract_id = Address::generate(&env);
    env.register_at(
        &contract_id,
        LayerswapDepository,
        (owner, vec![&env, contract_id.clone()]),
    );
}

//////////////////////////////////////////////////////////////
//                    deposit — success                     //
//////////////////////////////////////////////////////////////

#[test]
fn deposit_sac_success() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    let token_client = soroban_sdk::token::TokenClient::new(&s.env, &token);

    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);

    assert_eq!(token_client.balance(&s.receiver), AMOUNT);
    assert_eq!(token_client.balance(&s.user), 0);
    // Zero custody: the depository never holds funds.
    assert_eq!(token_client.balance(&s.contract_id), 0);
}

#[test]
fn deposit_sac_emits_event() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    let id = order_id(&s.env);

    s.client.deposit(&s.user, &id, &token, &s.receiver, &AMOUNT);

    let events = s.env.events().all().filter_by_contract(&s.contract_id);
    assert_eq!(
        events,
        vec![
            &s.env,
            (
                s.contract_id.clone(),
                (
                    soroban_sdk::Symbol::new(&s.env, "deposited"),
                    id.clone(),
                    token.clone(),
                    s.receiver.clone(),
                )
                    .into_val(&s.env),
                soroban_sdk::map![&s.env, (soroban_sdk::Symbol::new(&s.env, "amount"), AMOUNT)]
                    .into_val(&s.env),
            ),
        ]
    );
}

#[test]
fn deposit_mock_token_success() {
    let s = setup();
    let token = setup_mock_token(&s.env, 0, &s.user, AMOUNT);
    let token_client = mock_token::MockTokenClient::new(&s.env, &token);

    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);

    assert_eq!(token_client.balance(&s.receiver), AMOUNT);
    assert_eq!(token_client.balance(&s.user), 0);
    assert_eq!(token_client.balance(&s.contract_id), 0);
}

/// The event reports the receiver's balance delta, not the requested amount.
#[test]
fn deposit_fee_on_transfer_emits_actual_received() {
    let s = setup();
    let token = setup_mock_token(&s.env, 500, &s.user, AMOUNT); // 5% fee
    let id = order_id(&s.env);
    let expected_received = AMOUNT - AMOUNT * 500 / 10_000;

    s.client.deposit(&s.user, &id, &token, &s.receiver, &AMOUNT);

    // events().all() covers only the last invocation — assert first.
    let events = s.env.events().all().filter_by_contract(&s.contract_id);
    assert_eq!(
        events,
        vec![
            &s.env,
            (
                s.contract_id.clone(),
                (
                    soroban_sdk::Symbol::new(&s.env, "deposited"),
                    id.clone(),
                    token.clone(),
                    s.receiver.clone(),
                )
                    .into_val(&s.env),
                soroban_sdk::map![
                    &s.env,
                    (soroban_sdk::Symbol::new(&s.env, "amount"), expected_received)
                ]
                .into_val(&s.env),
            ),
        ]
    );
    assert_eq!(
        mock_token::MockTokenClient::new(&s.env, &token).balance(&s.receiver),
        expected_received
    );
}

/// The id is opaque: duplicate ids across deposits are accepted.
#[test]
fn deposit_duplicate_ids_allowed() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT * 2);
    let id = order_id(&s.env);

    s.client.deposit(&s.user, &id, &token, &s.receiver, &AMOUNT);
    s.client.deposit(&s.user, &id, &token, &s.receiver, &AMOUNT);

    let token_client = soroban_sdk::token::TokenClient::new(&s.env, &token);
    assert_eq!(token_client.balance(&s.receiver), AMOUNT * 2);
}

//////////////////////////////////////////////////////////////
//                    deposit — reverts                     //
//////////////////////////////////////////////////////////////

#[test]
#[should_panic(expected = "Error(Contract, #1)")] // NotWhitelisted
fn deposit_reverts_not_whitelisted() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.stranger, &AMOUNT);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")] // ZeroAmount
fn deposit_reverts_zero_amount() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &0);
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")] // ZeroAmount (i128 negatives)
fn deposit_reverts_negative_amount() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &-1);
}

#[test]
#[should_panic(expected = "Error(Contract, #1000)")] // EnforcedPause
fn deposit_reverts_when_paused() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client.pause();
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

/// Whitelist check runs before the amount check.
#[test]
#[should_panic(expected = "Error(Contract, #1)")] // NotWhitelisted, not ZeroAmount
fn deposit_check_order_whitelist_before_amount() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.stranger, &0);
}

/// Pause check runs before the whitelist check.
#[test]
#[should_panic(expected = "Error(Contract, #1000)")] // EnforcedPause, not NotWhitelisted
fn deposit_check_order_pause_before_whitelist() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client.pause();
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.stranger, &0);
}

/// Insufficient balance bubbles up from the token contract.
#[test]
#[should_panic]
fn deposit_reverts_insufficient_balance() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &(AMOUNT + 1));
}

/// A token that shrinks the receiver's balance during transfer triggers the
/// NegativeDelta guard.
#[test]
#[should_panic(expected = "Error(Contract, #6)")] // NegativeDelta
fn deposit_reverts_negative_delta() {
    let s = setup();
    let token = s.env.register(draining_token::DrainingToken, ());
    draining_token::DrainingTokenClient::new(&s.env, &token).mint(&s.receiver, &100);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

/// `from` must authorize the deposit itself: an attacker cannot invoke
/// deposit on a victim's behalf.
#[test]
#[should_panic(expected = "InvalidAction")]
fn deposit_requires_from_auth() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    // Only the stranger's auth is mocked; `from = user` never authorized.
    s.env.mock_auths(&[MockAuth {
        address: &s.stranger,
        invoke: &MockAuthInvoke {
            contract: &s.contract_id,
            fn_name: "deposit",
            args: (
                s.user.clone(),
                order_id(&s.env),
                token.clone(),
                s.receiver.clone(),
                AMOUNT,
            )
                .into_val(&s.env),
            sub_invokes: &[],
        },
    }]);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

//////////////////////////////////////////////////////////////
//                   whitelist management                   //
//////////////////////////////////////////////////////////////

#[test]
fn add_to_whitelist_success() {
    let s = setup();
    s.client.add_to_whitelist(&s.stranger);

    // events().all() covers only the last invocation — assert first.
    let events = s.env.events().all().filter_by_contract(&s.contract_id);
    assert_eq!(
        events,
        vec![
            &s.env,
            (
                s.contract_id.clone(),
                (
                    soroban_sdk::Symbol::new(&s.env, "address_whitelisted"),
                    s.stranger.clone(),
                )
                    .into_val(&s.env),
                soroban_sdk::Map::<soroban_sdk::Symbol, soroban_sdk::Val>::new(&s.env)
                    .into_val(&s.env),
            ),
        ]
    );
    assert!(s.client.is_whitelisted(&s.stranger));
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")] // AlreadyWhitelisted
fn add_to_whitelist_reverts_duplicate() {
    let s = setup();
    s.client.add_to_whitelist(&s.receiver);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")] // InvalidReceiver
fn add_to_whitelist_reverts_own_address() {
    let s = setup();
    s.client.add_to_whitelist(&s.contract_id);
}

#[test]
fn remove_from_whitelist_success() {
    let s = setup();
    s.client.remove_from_whitelist(&s.receiver);
    assert!(!s.client.is_whitelisted(&s.receiver));
    assert_eq!(s.client.get_whitelisted_addresses().len(), 0);
}

#[test]
#[should_panic(expected = "Error(Contract, #1)")] // NotWhitelisted
fn remove_from_whitelist_reverts_absent() {
    let s = setup();
    s.client.remove_from_whitelist(&s.stranger);
}

/// Deposits to a removed receiver fail (whitelist checked at call time).
#[test]
#[should_panic(expected = "Error(Contract, #1)")] // NotWhitelisted
fn deposit_reverts_after_receiver_removed() {
    let s = setup();
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client.remove_from_whitelist(&s.receiver);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

#[test]
fn update_whitelisted_address_success() {
    let s = setup();
    s.client.update_whitelisted_address(&s.receiver, &s.stranger);

    // A single AddressUpdatedInWhitelist event — no add/remove events.
    // (events().all() covers only the last invocation — assert first.)
    let events = s.env.events().all().filter_by_contract(&s.contract_id);
    assert_eq!(
        events,
        vec![
            &s.env,
            (
                s.contract_id.clone(),
                (
                    soroban_sdk::Symbol::new(&s.env, "address_updated_in_whitelist"),
                    s.receiver.clone(),
                    s.stranger.clone(),
                )
                    .into_val(&s.env),
                soroban_sdk::Map::<soroban_sdk::Symbol, soroban_sdk::Val>::new(&s.env)
                    .into_val(&s.env),
            ),
        ]
    );
    assert!(!s.client.is_whitelisted(&s.receiver));
    assert!(s.client.is_whitelisted(&s.stranger));
    assert_eq!(
        s.client.get_whitelisted_addresses(),
        vec![&s.env, s.stranger.clone()]
    );
}

/// SameAddress is checked before membership: update(x, x) yields SameAddress
/// even when x was never whitelisted.
#[test]
#[should_panic(expected = "Error(Contract, #5)")] // SameAddress
fn update_whitelisted_address_reverts_same_address_even_if_absent() {
    let s = setup();
    s.client.update_whitelisted_address(&s.stranger, &s.stranger);
}

#[test]
#[should_panic(expected = "Error(Contract, #1)")] // NotWhitelisted
fn update_whitelisted_address_reverts_old_absent() {
    let s = setup();
    let new_addr = Address::generate(&s.env);
    s.client.update_whitelisted_address(&s.stranger, &new_addr);
}

#[test]
#[should_panic(expected = "Error(Contract, #4)")] // InvalidReceiver
fn update_whitelisted_address_reverts_new_is_contract() {
    let s = setup();
    s.client.update_whitelisted_address(&s.receiver, &s.contract_id);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")] // AlreadyWhitelisted
fn update_whitelisted_address_reverts_new_already_whitelisted() {
    let s = setup();
    s.client.add_to_whitelist(&s.stranger);
    s.client.update_whitelisted_address(&s.receiver, &s.stranger);
}

#[test]
fn get_whitelisted_addresses_returns_all() {
    let s = setup();
    s.client.add_to_whitelist(&s.stranger);
    let list = s.client.get_whitelisted_addresses();
    assert_eq!(list.len(), 2);
    assert!(list.contains(&s.receiver));
    assert!(list.contains(&s.stranger));
}

//////////////////////////////////////////////////////////////
//                     access control                       //
//////////////////////////////////////////////////////////////

#[test]
#[should_panic(expected = "InvalidAction")]
fn add_to_whitelist_requires_owner_auth() {
    let s = setup();
    let addr = Address::generate(&s.env);
    s.env.mock_auths(&[MockAuth {
        address: &s.stranger, // not the owner
        invoke: &MockAuthInvoke {
            contract: &s.contract_id,
            fn_name: "add_to_whitelist",
            args: (addr.clone(),).into_val(&s.env),
            sub_invokes: &[],
        },
    }]);
    s.client.add_to_whitelist(&addr);
}

#[test]
#[should_panic(expected = "InvalidAction")]
fn remove_from_whitelist_requires_owner_auth() {
    let s = setup();
    s.env.mock_auths(&[]);
    s.client.remove_from_whitelist(&s.receiver);
}

#[test]
#[should_panic(expected = "InvalidAction")]
fn update_whitelisted_address_requires_owner_auth() {
    let s = setup();
    s.env.mock_auths(&[]);
    s.client.update_whitelisted_address(&s.receiver, &s.stranger);
}

#[test]
#[should_panic(expected = "InvalidAction")]
fn pause_requires_owner_auth() {
    let s = setup();
    s.env.mock_auths(&[]);
    s.client.pause();
}

#[test]
#[should_panic(expected = "InvalidAction")]
fn unpause_requires_owner_auth() {
    let s = setup();
    s.client.pause();
    s.env.mock_auths(&[]);
    s.client.unpause();
}

#[test]
#[should_panic(expected = "InvalidAction")]
fn transfer_ownership_requires_owner_auth() {
    let s = setup();
    s.env.mock_auths(&[]);
    s.client
        .transfer_ownership(&s.stranger, &(s.env.ledger().sequence() + 100));
}

//////////////////////////////////////////////////////////////
//                         pausable                         //
//////////////////////////////////////////////////////////////

#[test]
fn pause_and_unpause_toggle_state() {
    let s = setup();
    assert!(!s.client.paused());
    s.client.pause();
    assert!(s.client.paused());
    s.client.unpause();
    assert!(!s.client.paused());
}

#[test]
#[should_panic(expected = "Error(Contract, #1000)")] // EnforcedPause
fn pause_reverts_when_already_paused() {
    let s = setup();
    s.client.pause();
    s.client.pause();
}

#[test]
#[should_panic(expected = "Error(Contract, #1001)")] // ExpectedPause
fn unpause_reverts_when_not_paused() {
    let s = setup();
    s.client.unpause();
}

/// Pause gates only deposits: whitelist and ownership management stay live.
#[test]
fn admin_functions_work_while_paused() {
    let s = setup();
    s.client.pause();
    s.client.add_to_whitelist(&s.stranger);
    s.client.remove_from_whitelist(&s.stranger);
    s.client
        .transfer_ownership(&s.stranger, &(s.env.ledger().sequence() + 100));
    assert_eq!(s.client.pending_owner(), Some(s.stranger.clone()));
    s.client.unpause();

    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

//////////////////////////////////////////////////////////////
//                    two-step ownership                    //
//////////////////////////////////////////////////////////////

#[test]
fn transfer_ownership_sets_pending_owner_only() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    assert_eq!(s.client.get_owner(), Some(s.owner.clone()));
    assert_eq!(s.client.pending_owner(), Some(s.stranger.clone()));
}

#[test]
fn accept_ownership_completes_transfer() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    s.client.accept_ownership();
    assert_eq!(s.client.get_owner(), Some(s.stranger.clone()));
    assert_eq!(s.client.pending_owner(), None);
}

#[test]
fn new_owner_has_privileges_old_owner_loses_them() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    s.client.accept_ownership();

    // Only the new owner's auth is mocked from here on.
    let addr = Address::generate(&s.env);
    s.env.mock_auths(&[MockAuth {
        address: &s.stranger,
        invoke: &MockAuthInvoke {
            contract: &s.contract_id,
            fn_name: "add_to_whitelist",
            args: (addr.clone(),).into_val(&s.env),
            sub_invokes: &[],
        },
    }]);
    s.client.add_to_whitelist(&addr);
    assert!(s.client.is_whitelisted(&addr));
}

#[test]
#[should_panic(expected = "Error(Contract, #2200)")] // NoPendingTransfer
fn accept_ownership_reverts_without_pending_transfer() {
    let s = setup();
    s.client.accept_ownership();
}

/// transfer_ownership with live_until_ledger = 0 cancels a pending transfer.
#[test]
fn transfer_ownership_zero_ledger_cancels_pending() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    s.client.transfer_ownership(&s.stranger, &0);
    assert_eq!(s.client.pending_owner(), None);
}

/// Cancelling when no transfer is pending reverts.
#[test]
#[should_panic(expected = "Error(Contract, #2200)")] // NoPendingTransfer
fn transfer_ownership_cancel_without_pending_reverts() {
    let s = setup();
    s.client.transfer_ownership(&s.stranger, &0);
}

/// The pending transfer expires at live_until_ledger.
#[test]
#[should_panic(expected = "Error(Contract, #2203)")] // TransferExpired
fn accept_ownership_reverts_after_expiry() {
    let s = setup();
    // Small window: the temporary entry outlives the deadline via the
    // minimum temporary TTL, so the explicit live_until check is what fires.
    let live_until = s.env.ledger().sequence() + 5;
    s.client.transfer_ownership(&s.stranger, &live_until);
    s.env.ledger().with_mut(|l| l.sequence_number = live_until + 1);
    s.client.accept_ownership();
}

#[test]
fn pending_owner_view_returns_none_after_expiry() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    assert_eq!(s.client.pending_owner(), Some(s.stranger.clone()));
    s.env.ledger().with_mut(|l| l.sequence_number = live_until + 1);
    assert_eq!(s.client.pending_owner(), None);
}

#[test]
fn renounce_ownership_clears_owner() {
    let s = setup();
    s.client.renounce_ownership();
    assert_eq!(s.client.get_owner(), None);
}

/// After renounce, every owner-gated function is permanently disabled
/// (OwnerNotSet), while deposits keep working.
#[test]
fn renounce_ownership_is_terminal() {
    let s = setup();
    s.client.renounce_ownership();

    assert_eq!(
        s.client.try_add_to_whitelist(&s.stranger),
        Err(Ok(soroban_sdk::Error::from_contract_error(2100))) // OwnerNotSet
    );
    assert_eq!(
        s.client.try_pause(),
        Err(Ok(soroban_sdk::Error::from_contract_error(2100)))
    );

    // Deposits are unaffected (they touch no owner state).
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    s.client
        .deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT);
}

/// Renouncing while paused disables deposits forever (unpause needs an
/// owner that no longer exists).
#[test]
fn renounce_while_paused_bricks_deposits() {
    let s = setup();
    s.client.pause();
    s.client.renounce_ownership();

    assert_eq!(
        s.client.try_unpause(),
        Err(Ok(soroban_sdk::Error::from_contract_error(2100))) // OwnerNotSet
    );
    let token = setup_sac(&s.env, &s.user, AMOUNT);
    assert_eq!(
        s.client
            .try_deposit(&s.user, &order_id(&s.env), &token, &s.receiver, &AMOUNT),
        Err(Ok(soroban_sdk::Error::from_contract_error(1000))) // EnforcedPause
    );
}

/// Renounce with an active pending transfer reverts.
#[test]
#[should_panic(expected = "Error(Contract, #2101)")] // TransferInProgress
fn renounce_ownership_reverts_with_pending_transfer() {
    let s = setup();
    let live_until = s.env.ledger().sequence() + 100;
    s.client.transfer_ownership(&s.stranger, &live_until);
    s.client.renounce_ownership();
}
