#!/usr/bin/env bash
#
# Regenerate the `DepositVault` and `CredentialManager` binding inputs + mock creation
# bytecode from `tplus-contracts`, so `tplus_evm::deposit_vault` and
# `tplus_evm::credential_manager` (`sol!` over the committed Foundry artifacts) stay
# in sync with the on-chain contracts.
#
# Source resolution:
#   * if $TPLUS_CONTRACTS_PATH is set and exists, build that checkout;
#   * otherwise shallow-clone `tplus-contracts` main from GitHub.
#
# Outputs (committed):
#   crates/tplus-evm/src/DepositVault.json                          (ABI + bytecode; drives the sol! binding)
#   crates/tplus-evm/src/CredentialManager.json                     (ABI + bytecode; drives the sol! binding)
#   crates/tplus-evm/src/ERC1967ProxyFactory.json                   (ABI + bytecode; drives the sol! binding)
#   crates/tplus-evm/src/DepositForwarderFactory.json               (ABI + bytecode; drives the sol! binding)
#   crates/tplus-client-managers/tests/artifacts/MockERC20.bin      (e2e test token)
#   crates/tplus-client-managers/tests/artifacts/SettlementExecutor.bin (e2e test executor)
#
# The hand-written helpers and re-exports in deposit_vault.rs and
# credential_manager.rs are NOT touched; only the artifact JSON is regenerated.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EVM_SRC="$REPO_ROOT/crates/tplus-evm/src"
ARTIFACTS="$REPO_ROOT/crates/tplus-client-managers/tests/artifacts"
EXECUTOR_SOL="$REPO_ROOT/crates/tplus-client-managers/contracts/SettlementExecutor.sol"
CONTRACTS_REMOTE="https://github.com/tpluslabs/tplus-contracts"

TMP_DIRS=()
cleanup() { for d in "${TMP_DIRS[@]:-}"; do [ -n "$d" ] && rm -rf "$d"; done; }

bytecode_to_bin() {
  # $1 = foundry artifact json, $2 = output .bin (hex, no 0x)
  python3 - "$1" "$2" <<'PY'
import json, sys
art = json.load(open(sys.argv[1]))
code = art["bytecode"]["object"]
open(sys.argv[2], "w").write(code[2:] if code.startswith("0x") else code)
PY
}

abi_and_bytecode() {
  # $1 = foundry artifact json, $2 = output json with only `abi` and `bytecode`
  python3 - "$1" "$2" <<'PY'
import json, sys
art = json.load(open(sys.argv[1]))
out = {"abi": art["abi"], "bytecode": {"object": art["bytecode"]["object"]}}
json.dump(out, open(sys.argv[2], "w"), separators=(",", ":"))
PY
}

resolve_contracts_checkout() {
  if [ -n "${TPLUS_CONTRACTS_PATH:-}" ] && [ -d "$TPLUS_CONTRACTS_PATH" ]; then
    CONTRACTS="$TPLUS_CONTRACTS_PATH"
    echo "Using TPLUS_CONTRACTS_PATH=$CONTRACTS"
  else
    CLONE_DIR="$(mktemp -d)"; TMP_DIRS+=("$CLONE_DIR")
    echo "Cloning $CONTRACTS_REMOTE (main) ..."
    git clone --depth 1 --recurse-submodules "$CONTRACTS_REMOTE" "$CLONE_DIR/tplus-contracts"
    CONTRACTS="$CLONE_DIR/tplus-contracts"
  fi
}

# DepositVault, CredentialManager (its constructor deploys its facets), the proxy factory it
# sits behind and the deposit forwarder factory drive the sol! bindings (ABI + creation bytecode).
sync_bindings() {
  cp "$CONTRACTS/out/DepositVault.sol/DepositVault.json" "$EVM_SRC/DepositVault.json"
  echo "updated $EVM_SRC/DepositVault.json"
  local name
  for name in CredentialManager ERC1967ProxyFactory DepositForwarderFactory; do
    abi_and_bytecode "$CONTRACTS/out/$name.sol/$name.json" "$EVM_SRC/$name.json"
    echo "updated $EVM_SRC/$name.json"
  done
}

sync_mock_token() {
  bytecode_to_bin "$CONTRACTS/out/MockERC20.sol/MockERC20.json" "$ARTIFACTS/MockERC20.bin"
  echo "updated $ARTIFACTS/MockERC20.bin"
}

# SettlementExecutor is self-contained; build it in a scratch Foundry project.
build_settlement_executor() {
  local scratch
  scratch="$(mktemp -d)"; TMP_DIRS+=("$scratch")
  mkdir -p "$scratch/src"
  cp "$EXECUTOR_SOL" "$scratch/src/"
  cat > "$scratch/foundry.toml" <<'TOML'
[profile.default]
src = "src"
out = "out"
optimizer = true
via_ir = true
TOML
  ( cd "$scratch" && forge build )
  bytecode_to_bin "$scratch/out/SettlementExecutor.sol/SettlementExecutor.json" "$ARTIFACTS/SettlementExecutor.bin"
  echo "updated $ARTIFACTS/SettlementExecutor.bin"
}

main() {
  command -v forge >/dev/null || { echo "error: forge (Foundry) is required" >&2; exit 1; }
  trap cleanup EXIT

  resolve_contracts_checkout
  ( cd "$CONTRACTS" && forge build )
  sync_bindings
  sync_mock_token
  build_settlement_executor

  echo
  echo "Done. Verify with:"
  echo "  cargo build --workspace && cargo test --workspace --features test-helpers -- --ignored"
}

main "$@"
