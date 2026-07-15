//! # LayerswapDepository (Stellar/Soroban)
//!
//! Forwards tokens to whitelisted Layerswap receiver addresses. Only
//! whitelisted addresses may receive funds; the owner manages the whitelist.
//! The contract never holds funds.

#![no_std]

mod errors;
mod events;
mod storage;

#[cfg(test)]
mod test;

use soroban_sdk::{
    contract, contractimpl, contractmeta, panic_with_error, token::TokenClient, Address, BytesN,
    Env, Vec,
};
use stellar_access::ownable::{self as ownable, Ownable, OwnableStorageKey};
use stellar_access::role_transfer::PendingTransfer;
use stellar_contract_utils::pausable::{self as pausable};
use stellar_macros::{only_owner, when_not_paused};

pub use crate::errors::DepositoryError;
pub use crate::events::{
    AddressRemovedFromWhitelist, AddressUpdatedInWhitelist, AddressWhitelisted, Deposited,
};
use crate::storage::{extend_instance_ttl, get_whitelist, set_whitelist};

contractmeta!(key = "binver", val = "1.0.0");

#[contract]
pub struct LayerswapDepository;

#[contractimpl]
impl LayerswapDepository {
    /// Sets the initial owner and seeds the whitelist. Each initial address
    /// goes through the same validation as `add_to_whitelist` and emits
    /// `AddressWhitelisted`, in input order.
    pub fn __constructor(e: &Env, owner: Address, initial_addresses: Vec<Address>) {
        ownable::set_owner(e, &owner);
        for addr in initial_addresses.iter() {
            Self::add_to_whitelist_unchecked(e, &addr);
        }
        extend_instance_ttl(e);
    }

    //////////////////////////////////////////////////////////////
    //                      DEPOSIT LOGIC                       //
    //////////////////////////////////////////////////////////////

    /// Forwards `amount` of `token` from `from` directly to a whitelisted
    /// `receiver`. Native XLM is deposited by passing the XLM Stellar Asset
    /// Contract as `token`.
    ///
    /// `from` must authorize this call and the nested `token.transfer`
    /// (one signed auth tree). The contract never holds funds.
    ///
    /// The emitted amount is the receiver's balance delta, so tokens that
    /// take a fee on transfer report the actually received amount.
    #[when_not_paused]
    pub fn deposit(
        e: &Env,
        from: Address,
        id: BytesN<32>,
        token: Address,
        receiver: Address,
        amount: i128,
    ) {
        from.require_auth();

        if !get_whitelist(e).contains(&receiver) {
            panic_with_error!(e, DepositoryError::NotWhitelisted);
        }
        if amount <= 0 {
            panic_with_error!(e, DepositoryError::ZeroAmount);
        }

        extend_instance_ttl(e);

        let client = TokenClient::new(e, &token);
        let balance_before = client.balance(&receiver);
        client.transfer(&from, &receiver, &amount);
        let received = client.balance(&receiver) - balance_before;
        if received < 0 {
            panic_with_error!(e, DepositoryError::NegativeDelta);
        }

        Deposited {
            id,
            token,
            receiver,
            amount: received,
        }
        .publish(e);
    }

    //////////////////////////////////////////////////////////////
    //                    WHITELIST MANAGEMENT                  //
    //////////////////////////////////////////////////////////////

    /// Add a single address to the whitelist. Owner only.
    #[only_owner]
    pub fn add_to_whitelist(e: &Env, addr: Address) {
        Self::add_to_whitelist_unchecked(e, &addr);
        extend_instance_ttl(e);
    }

    /// Remove an address from the whitelist. Owner only.
    #[only_owner]
    pub fn remove_from_whitelist(e: &Env, addr: Address) {
        let mut whitelist = get_whitelist(e);
        let Some(index) = whitelist.first_index_of(&addr) else {
            panic_with_error!(e, DepositoryError::NotWhitelisted);
        };
        whitelist.remove(index);
        set_whitelist(e, &whitelist);
        extend_instance_ttl(e);
        AddressRemovedFromWhitelist { addr }.publish(e);
    }

    /// Replace an existing whitelisted address with a new one atomically.
    /// Owner only.
    #[only_owner]
    pub fn update_whitelisted_address(e: &Env, old_addr: Address, new_addr: Address) {
        if old_addr == new_addr {
            panic_with_error!(e, DepositoryError::SameAddress);
        }
        let mut whitelist = get_whitelist(e);
        let Some(index) = whitelist.first_index_of(&old_addr) else {
            panic_with_error!(e, DepositoryError::NotWhitelisted);
        };
        whitelist.remove(index);
        if new_addr == e.current_contract_address() {
            panic_with_error!(e, DepositoryError::InvalidReceiver);
        }
        if whitelist.contains(&new_addr) {
            panic_with_error!(e, DepositoryError::AlreadyWhitelisted);
        }
        whitelist.push_back(new_addr.clone());
        set_whitelist(e, &whitelist);
        extend_instance_ttl(e);
        AddressUpdatedInWhitelist { old_addr, new_addr }.publish(e);
    }

    /// Returns all currently whitelisted addresses (unspecified order).
    pub fn get_whitelisted_addresses(e: &Env) -> Vec<Address> {
        get_whitelist(e)
    }

    /// Returns true if the address is whitelisted.
    pub fn is_whitelisted(e: &Env, addr: Address) -> bool {
        get_whitelist(e).contains(&addr)
    }

    //////////////////////////////////////////////////////////////
    //                         PAUSABLE                         //
    //////////////////////////////////////////////////////////////

    /// Pauses deposits. Owner only. Reverts with `EnforcedPause` if
    /// already paused.
    #[only_owner]
    pub fn pause(e: &Env) {
        pausable::pause(e);
        extend_instance_ttl(e);
    }

    /// Unpauses deposits. Owner only. Reverts with `ExpectedPause` if not
    /// paused.
    #[only_owner]
    pub fn unpause(e: &Env) {
        pausable::unpause(e);
        extend_instance_ttl(e);
    }

    /// Returns true if deposits are paused.
    pub fn paused(e: &Env) -> bool {
        pausable::paused(e)
    }

    //////////////////////////////////////////////////////////////
    //                         OWNERSHIP                        //
    //////////////////////////////////////////////////////////////

    /// Returns the pending owner of an active (non-expired) two-step
    /// ownership transfer.
    pub fn pending_owner(e: &Env) -> Option<Address> {
        e.storage()
            .temporary()
            .get::<_, PendingTransfer>(&OwnableStorageKey::PendingOwner)
            .filter(|pending| e.ledger().sequence() <= pending.live_until_ledger)
            .map(|pending| pending.address)
    }

    //////////////////////////////////////////////////////////////
    //                        INTERNALS                         //
    //////////////////////////////////////////////////////////////

    /// Validates and appends `addr` to the whitelist without owner auth
    /// (callers gate access). Emits `AddressWhitelisted`.
    fn add_to_whitelist_unchecked(e: &Env, addr: &Address) {
        if *addr == e.current_contract_address() {
            panic_with_error!(e, DepositoryError::InvalidReceiver);
        }
        let mut whitelist = get_whitelist(e);
        if whitelist.contains(addr) {
            panic_with_error!(e, DepositoryError::AlreadyWhitelisted);
        }
        whitelist.push_back(addr.clone());
        set_whitelist(e, &whitelist);
        AddressWhitelisted { addr: addr.clone() }.publish(e);
    }
}

/// Exposes `get_owner`, `transfer_ownership(new_owner, live_until_ledger)`,
/// `accept_ownership`, and `renounce_ownership`.
#[contractimpl(contracttrait)]
impl Ownable for LayerswapDepository {}
