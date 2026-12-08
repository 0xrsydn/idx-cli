{
  description = "Development-only inputs for idx-cli's devShells";

  # This flake only anchors inputs in ./flake.lock. The root flake loads them
  # into its `dev` partition (nix/devshells.nix), so the root flake.lock, and
  # every flake that consumes idx-cli, never sees them.
  inputs = {
    # Tier 2 verifier: the `ephyra` CLI for verify/. Pinned to the tag that
    # matches the crates.io `ephyra` verify/Cargo.toml depends on.
    ephyra = {
      url = "github:datadog-labs/ephyra/v0.0.1";
      flake = false;
    };
  };

  outputs = _: { };
}
