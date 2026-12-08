{
  description = "idx-cli — CLI tool for Indonesian stock market (IDX) analysis";

  # Production inputs only. Development-only inputs (e.g. ephyra for the
  # verify shell) live in ./dev/flake.nix, so they never enter this lock file
  # or the closure of flakes that consume this one.
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts = {
      url = "github:hercules-ci/flake-parts";
      inputs.nixpkgs-lib.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];

      imports = [
        flake-parts.flakeModules.partitions
        ./nix/packages.nix
        ./nix/checks.nix
      ];

      # devShells come from the `dev` partition, which adds ./dev/flake.nix's
      # inputs. Evaluating packages, apps or checks never fetches them.
      partitionedAttrs.devShells = "dev";
      partitions.dev = {
        extraInputsFlake = ./dev;
        module = ./nix/devshells.nix;
      };
    };
}
