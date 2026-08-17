// SPDX-License-Identifier: MIT
pragma solidity ^0.8.29;

import {ERC20} from "solady/tokens/ERC20.sol";
import {SafeTransferLib} from "solady/utils/SafeTransferLib.sol";

/// @title LayerswapDepository
/// @notice Minimal deposit entry point for Layerswap orders. Forwards native and ERC20
///         tokens atomically to a caller-supplied receiver; the contract never holds funds.
///         The Layerswap backend validates the `receiver` off-chain from emitted events —
///         deposits sent to an unrecognized receiver are not credited.
/// @custom:version 2.0.0
contract LayerswapDepository {
    using SafeTransferLib for address;

    /// @notice Emitted when a deposit is forwarded
    /// @dev token is address(0) for native deposits
    /// @param id The id correlating with an off-chain Layerswap order
    /// @param token The token deposited (address(0) for native)
    /// @param receiver The address that received the funds
    /// @param amount The amount requested to transfer (fee-on-transfer tokens may deliver less)
    event Deposited(bytes32 id, address token, address receiver, uint256 amount);

    /// @notice Revert if forwarding native tokens to the receiver fails
    error TransferFailed();

    /// @notice Forward native tokens to `receiver` and emit a `Deposited` event
    /// @param id The id associated with the deposit
    /// @param receiver The address to receive the funds
    function depositNative(bytes32 id, address receiver) external payable {
        // Emit before external call (CEI pattern); reverts roll the event back on failure
        emit Deposited(id, address(0), receiver, msg.value);

        (bool success,) = receiver.call{value: msg.value}("");
        if (!success) revert TransferFailed();
    }

    /// @notice Forward ERC20 tokens from `msg.sender` to `receiver` and emit a `Deposited` event
    /// @param id The id associated with the deposit
    /// @param token The ERC20 token to deposit
    /// @param receiver The address to receive the tokens
    /// @param amount The amount to deposit
    function depositERC20(bytes32 id, address token, address receiver, uint256 amount) public {
        // Emit before external call (CEI pattern); reverts roll the event back on failure
        emit Deposited(id, token, receiver, amount);

        token.safeTransferFrom(msg.sender, receiver, amount);
    }

    /// @notice Forward `msg.sender`'s entire allowance granted to this contract to `receiver`
    /// @dev Do NOT use with infinite (`type(uint256).max`) approvals — transferring the full
    ///      allowance reverts on insufficient balance. Use the amount overload instead.
    /// @param id The id associated with the deposit
    /// @param token The ERC20 token to deposit
    /// @param receiver The address to receive the tokens
    function depositERC20(bytes32 id, address token, address receiver) external {
        depositERC20(id, token, receiver, ERC20(token).allowance(msg.sender, address(this)));
    }
}
