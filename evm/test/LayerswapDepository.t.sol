// SPDX-License-Identifier: MIT
pragma solidity ^0.8.29;

import {Test} from "forge-std/Test.sol";
import {LayerswapDepository} from "../src/LayerswapDepository.sol";
import {ERC20Mock} from "@openzeppelin/contracts/mocks/token/ERC20Mock.sol";
import {ERC20} from "@openzeppelin/contracts/token/ERC20/ERC20.sol";

/// @dev Mock ERC20 that takes a percentage fee on every transfer
contract FeeOnTransferToken is ERC20 {
    uint256 public feeBps; // e.g. 500 = 5%

    constructor(uint256 _feeBps) ERC20("FeeToken", "FEE") {
        feeBps = _feeBps;
    }

    function mint(address to, uint256 amount) external {
        _mint(to, amount);
    }

    function _update(address from, address to, uint256 amount) internal override {
        if (from != address(0) && to != address(0)) {
            uint256 fee = (amount * feeBps) / 10_000;
            super._update(from, to, amount - fee);
            if (fee > 0) super._update(from, address(0), fee); // burn fee
        } else {
            super._update(from, to, amount);
        }
    }
}

/// @dev Receiver that rejects all native transfers
contract RevertingReceiver {
    receive() external payable {
        revert("no thanks");
    }
}

/// @dev Receiver that accepts native transfers
contract PayableReceiver {
    receive() external payable {}
}

contract LayerswapDepositoryTest is Test {
    LayerswapDepository public depository;
    ERC20Mock public token;

    address public receiver = makeAddr("receiver");
    address public user = makeAddr("user");

    uint256 constant AMOUNT = 1 ether;
    bytes32 constant ID = keccak256("test-order-id");

    function setUp() public {
        depository = new LayerswapDepository();
        token = new ERC20Mock();

        token.mint(user, 100 ether);
        vm.deal(user, 100 ether);
    }

    /// @dev Helper: approve the depository to spend `caller`'s tokens
    function _approveDepository(address caller, uint256 amount) internal {
        vm.prank(caller);
        token.approve(address(depository), amount);
    }

    //////////////////////////////////////////////////////////////
    //                     depositNative                        //
    //////////////////////////////////////////////////////////////

    function test_depositNative_success() public {
        uint256 balBefore = receiver.balance;
        vm.prank(user);
        depository.depositNative{value: AMOUNT}(ID, receiver);

        assertEq(receiver.balance, balBefore + AMOUNT);
        assertEq(address(depository).balance, 0); // contract never holds funds
    }

    function test_depositNative_emitsEvent() public {
        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(0), receiver, AMOUNT);
        vm.prank(user);
        depository.depositNative{value: AMOUNT}(ID, receiver);
    }

    function test_depositNative_zeroValue_succeeds() public {
        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(0), receiver, 0);
        vm.prank(user);
        depository.depositNative{value: 0}(ID, receiver);
    }

    function test_depositNative_contractReceiver_succeeds() public {
        PayableReceiver payableReceiver = new PayableReceiver();

        vm.prank(user);
        depository.depositNative{value: AMOUNT}(ID, address(payableReceiver));

        assertEq(address(payableReceiver).balance, AMOUNT);
    }

    function test_depositNative_revertingReceiver() public {
        RevertingReceiver revertingReceiver = new RevertingReceiver();

        vm.prank(user);
        vm.expectRevert(LayerswapDepository.TransferFailed.selector);
        depository.depositNative{value: AMOUNT}(ID, address(revertingReceiver));
    }

    //////////////////////////////////////////////////////////////
    //                depositERC20 (amount)                     //
    //////////////////////////////////////////////////////////////

    function test_depositERC20_success() public {
        _approveDepository(user, AMOUNT);

        uint256 balBefore = token.balanceOf(receiver);
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver, AMOUNT);

        assertEq(token.balanceOf(receiver), balBefore + AMOUNT);
        assertEq(token.balanceOf(address(depository)), 0); // contract never holds tokens
    }

    function test_depositERC20_emitsEvent() public {
        _approveDepository(user, AMOUNT);

        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(token), receiver, AMOUNT);
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver, AMOUNT);
    }

    function test_depositERC20_zeroAmount_succeeds() public {
        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(token), receiver, 0);
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver, 0);
    }

    function test_depositERC20_revertsWithoutApproval() public {
        // No approval given — safeTransferFrom must revert
        vm.prank(user);
        vm.expectRevert();
        depository.depositERC20(ID, address(token), receiver, AMOUNT);
    }

    //////////////////////////////////////////////////////////////
    //              depositERC20 (full allowance)               //
    //////////////////////////////////////////////////////////////

    function test_depositERC20_fullAllowance_success() public {
        _approveDepository(user, AMOUNT);

        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(token), receiver, AMOUNT);
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver);

        assertEq(token.balanceOf(receiver), AMOUNT);
        assertEq(token.allowance(user, address(depository)), 0);
    }

    function test_depositERC20_fullAllowance_zeroAllowance_transfersZero() public {
        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(token), receiver, 0);
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver);

        assertEq(token.balanceOf(receiver), 0);
    }

    function test_depositERC20_fullAllowance_maxAllowance_reverts() public {
        // Infinite approvals are incompatible with the full-allowance overload:
        // it attempts to transfer type(uint256).max and reverts on balance
        _approveDepository(user, type(uint256).max);

        vm.prank(user);
        vm.expectRevert();
        depository.depositERC20(ID, address(token), receiver);
    }

    //////////////////////////////////////////////////////////////
    //              depositERC20 — fee-on-transfer              //
    //////////////////////////////////////////////////////////////

    function test_depositERC20_feeOnTransfer_emitsRequestedAmount() public {
        FeeOnTransferToken feeToken = new FeeOnTransferToken(500); // 5% fee
        feeToken.mint(user, 100 ether);

        vm.prank(user);
        feeToken.approve(address(depository), AMOUNT);

        uint256 expectedReceived = AMOUNT - (AMOUNT * 500) / 10_000; // 0.95 ether

        // The event carries the requested amount; the receiver gets less
        vm.expectEmit(true, true, true, true);
        emit LayerswapDepository.Deposited(ID, address(feeToken), receiver, AMOUNT);
        vm.prank(user);
        depository.depositERC20(ID, address(feeToken), receiver, AMOUNT);

        assertEq(feeToken.balanceOf(receiver), expectedReceived);
        assertEq(feeToken.balanceOf(address(depository)), 0);
    }

    //////////////////////////////////////////////////////////////
    //                       Fuzz tests                         //
    //////////////////////////////////////////////////////////////

    function testFuzz_depositNative(bytes32 id, uint256 amount) public {
        amount = bound(amount, 0, 100 ether);
        vm.deal(user, amount);

        uint256 balBefore = receiver.balance;
        vm.prank(user);
        depository.depositNative{value: amount}(id, receiver);

        assertEq(receiver.balance, balBefore + amount);
        assertEq(address(depository).balance, 0);
    }

    function testFuzz_depositERC20(bytes32 id, uint256 amount) public {
        amount = bound(amount, 0, 100 ether);
        token.mint(user, amount);

        _approveDepository(user, amount);

        uint256 balBefore = token.balanceOf(receiver);
        vm.prank(user);
        depository.depositERC20(id, address(token), receiver, amount);

        assertEq(token.balanceOf(receiver), balBefore + amount);
        assertEq(token.balanceOf(address(depository)), 0);
    }

    function testFuzz_depositERC20_fullAllowance(bytes32 id, uint256 amount) public {
        amount = bound(amount, 0, 100 ether);

        _approveDepository(user, amount);

        uint256 balBefore = token.balanceOf(receiver);
        vm.prank(user);
        depository.depositERC20(id, address(token), receiver);

        assertEq(token.balanceOf(receiver), balBefore + amount);
        assertEq(token.allowance(user, address(depository)), 0);
    }
}
