use soroban_sdk::{contracttype, Address, Env, Vec};

/// All contract state lives in instance storage so it shares one TTL with
/// the contract instance. The whitelist is a small set of Layerswap solver
/// addresses, so a `Vec` with linear membership checks is deliberate.
#[contracttype]
#[derive(Clone)]
pub enum DataKey {
    Whitelist,
}

pub const DAY_IN_LEDGERS: u32 = 17280;
/// `extend_ttl` threshold: bump only when the remaining TTL drops below this.
pub const TTL_THRESHOLD: u32 = 30 * DAY_IN_LEDGERS;
/// Target TTL after a bump.
pub const TTL_EXTEND_TO: u32 = 120 * DAY_IN_LEDGERS;

pub fn get_whitelist(e: &Env) -> Vec<Address> {
    e.storage()
        .instance()
        .get(&DataKey::Whitelist)
        .unwrap_or_else(|| Vec::new(e))
}

pub fn set_whitelist(e: &Env, whitelist: &Vec<Address>) {
    e.storage().instance().set(&DataKey::Whitelist, whitelist);
}

/// Keeps the contract instance (owner, paused flag, whitelist) alive.
/// Called from every non-view entry point; archived instances are
/// auto-restored on the next invocation (protocol 23+), so state can never
/// become permanently inaccessible.
pub fn extend_instance_ttl(e: &Env) {
    e.storage()
        .instance()
        .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
}
