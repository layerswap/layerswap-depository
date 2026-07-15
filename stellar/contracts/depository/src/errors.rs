use soroban_sdk::contracterror;

/// Codes 1–9 are reserved for this contract. The OpenZeppelin modules use
/// disjoint ranges: Pausable 1000+, Ownable 2100+, role transfer 2200+.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DepositoryError {
    /// Deposit receiver is not whitelisted, or the address to
    /// remove/replace is not in the whitelist.
    NotWhitelisted = 1,
    /// The address is already in the whitelist.
    AlreadyWhitelisted = 2,
    /// Deposit amount must be strictly positive.
    ZeroAmount = 3,
    /// The contract's own address cannot be whitelisted.
    InvalidReceiver = 4,
    /// `update_whitelisted_address` called with identical addresses.
    SameAddress = 5,
    /// The receiver's token balance decreased during the transfer.
    NegativeDelta = 6,
}
