// SPDX-License-Identifier: MIT
pragma solidity ^0.8.29;

import {Test} from "forge-std/Test.sol";
import {LayerswapDepository} from "../src/LayerswapDepository.sol";
import {ERC20Mock} from "@openzeppelin/contracts/mocks/token/ERC20Mock.sol";

/// @dev Run with: forge snapshot --match-contract GasTest
///      Compare runs: forge snapshot --check
contract LayerswapDepositoryGasTest is Test {
    LayerswapDepository internal depository;
    ERC20Mock internal token;

    address internal receiver = makeAddr("receiver");
    address internal user = makeAddr("user");

    bytes32 internal constant ID = keccak256("order-1");
    uint256 internal constant AMOUNT = 1 ether;

    function setUp() public {
        depository = new LayerswapDepository();

        token = new ERC20Mock();
        token.mint(user, 1000 ether);
        vm.deal(user, 1000 ether);

        vm.prank(user);
        token.approve(address(depository), type(uint256).max);
    }

    // ── Deposit hot paths ────────────────────────────────────────────────────

    function test_gas_depositNative() public {
        vm.prank(user);
        depository.depositNative{value: AMOUNT}(ID, receiver);
    }

    function test_gas_depositERC20() public {
        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver, AMOUNT);
    }

    function test_gas_depositERC20_fullAllowance() public {
        // The full-allowance overload needs an exact approval — the max approval
        // from setUp would make it attempt to transfer type(uint256).max
        vm.prank(user);
        token.approve(address(depository), AMOUNT);

        vm.prank(user);
        depository.depositERC20(ID, address(token), receiver);
    }

    // ── Deployment cost ──────────────────────────────────────────────────────

    function test_gas_deployment() public {
        new LayerswapDepository();
    }
}
