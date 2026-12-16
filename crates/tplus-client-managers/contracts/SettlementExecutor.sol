// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

// Self-contained (no imports) so it compiles with a bare `solc`. The
// `Settlement` tuple layout MUST stay byte-identical to `DepositVault.Settlement`.

interface IERC20 {
    function approve(address spender, uint256 amount) external returns (bool);
}

interface ISettlementVault {
    type SettlementMode is uint8;

    struct Settlement {
        address tokenOut;
        uint256 amountOut;
        address tokenIn;
        uint256 amountIn;
        SettlementMode mode;
        bytes32 user;
        uint64 account;
        uint64 nonce;
        uint256 validUntil;
    }

    function executeAtomicSettlement(
        Settlement calldata order,
        bytes32 settler,
        bytes calldata data,
        bytes calldata signature
    ) external;
}

/// Minimal executor used by the end-to-end settlement tests/examples.
///
/// `DepositVault.executeAtomicSettlement` requires `msg.sender` to be a contract
/// implementing `onAtomicSettlement`; this stands in for the production settler's
/// smart-contract wallet. `run` approves the vault for `amountIn` and drives the
/// settlement; the callback returns the `amountIn` encoded in `data`.
contract SettlementExecutor {
    function onAtomicSettlement(address, uint256, bytes calldata data)
        external
        pure
        returns (uint256)
    {
        return abi.decode(data, (uint256));
    }

    function run(
        address vault,
        ISettlementVault.Settlement calldata order,
        bytes32 settler,
        bytes calldata data,
        bytes calldata signature
    ) external {
        IERC20(order.tokenIn).approve(vault, order.amountIn);
        ISettlementVault(vault).executeAtomicSettlement(order, settler, data, signature);
    }
}
