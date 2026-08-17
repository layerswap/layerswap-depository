// SPDX-License-Identifier: MIT
pragma solidity ^0.8.29;

import {Script, console} from "forge-std/Script.sol";
import {LayerswapDepository} from "../src/LayerswapDepository.sol";

contract DeployLayerswapDepository is Script {
    function run() external {
        vm.startBroadcast();
        LayerswapDepository depository = new LayerswapDepository();
        vm.stopBroadcast();

        console.log("LayerswapDepository deployed at:", address(depository));
    }
}
