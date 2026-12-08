# devShells, evaluated in the `dev` partition: `inputs` here also holds the
# inputs of ../dev/flake.nix (e.g. `inputs.ephyra`).
{ inputs, ... }:
{
  perSystem = { system, pkgs, lib, config, idx, ... }:
    let
      inherit (idx) devToolchain craneLib runtimeDeps appsPackage;

      ephyraCargo = craneLib.crateNameFromCargoToml {
        cargoToml = "${inputs.ephyra}/crates/ephyra-cli/Cargo.toml";
      };
      # The `ephyra` command (crate ephyra-cli), built from the pinned source
      # with the repository's toolchain.
      ephyraCli = craneLib.buildPackage {
        inherit (ephyraCargo) pname version;
        src = inputs.ephyra;
        strictDeps = true;
        cargoExtraArgs = "--locked -p ephyra-cli";
        doCheck = false;
        meta.mainProgram = "ephyra";
      };
    in
    {
      devShells = {
        default = pkgs.mkShell {
          inputsFrom = [ appsPackage ];
          packages = with pkgs; [
            devToolchain
            nodejs_22
            cargo-watch
            cargo-nextest
            prek
            jq
            diffutils
          ] ++ runtimeDeps;

          shellHook = ''
            export PATH="$PWD/target/debug:$PATH"
          '';

          env = {
            RUST_BACKTRACE = "1";
          };
        };

        # `nix develop .#web`: bun for the website in web/.
        web = pkgs.mkShell {
          packages = with pkgs; [ bun nodejs_22 jq ];
        };

        # `nix develop .#agents`: the default shell plus coding-agent CLIs for
        # tests/agents/agent-smoke.sh. They are appended to PATH, so agents
        # already installed (and logged in) on the host take precedence.
        # pi and Hermes Agent are not in the pinned nixpkgs; use host installs.
        agents =
          let
            agentPkgs = import inputs.nixpkgs {
              inherit system;
              config.allowUnfreePredicate = pkg: lib.getName pkg == "claude-code";
            };
          in
          config.devShells.default.overrideAttrs (old: {
            shellHook = (old.shellHook or "") + ''
              export PATH="$PATH:${lib.makeBinPath (with agentPkgs; [ claude-code codex opencode ])}"
            '';
          });

        # `nix develop .#verify`: the default shell plus the `ephyra` CLI for
        # the Tier 2 property suite in verify/ (see docs/ARCHITECTURE.md).
        verify = config.devShells.default.overrideAttrs (old: {
          nativeBuildInputs = (old.nativeBuildInputs or [ ]) ++ [ ephyraCli ];
        });
      } // lib.optionalAttrs pkgs.stdenv.isLinux {
        # `nix develop .#agents-fhs` (Linux): the agents shell, with every agent
        # run inside an FHS sandbox. Hermes runs a bare `npx` with its own
        # generic-Linux Node, which NixOS cannot load, so testing the
        # `npx -y idx-mcp` setup users have needs this on NixOS.
        # `agent-fhs <cmd>` runs any command (e.g. an interactive `hermes`) inside it.
        agents-fhs =
          let
            agentFhs = pkgs.buildFHSEnv {
              name = "agent-fhs";
              targetPkgs = p: [ p.stdenv.cc.cc.lib p.zlib p.openssl ];
              runScript = pkgs.writeShellScript "agent-fhs-run" ''exec "''${@:-bash}"'';
            };
          in
          config.devShells.agents.overrideAttrs (old: {
            shellHook = (old.shellHook or "") + ''
              export PATH="${agentFhs}/bin:$PATH"
              export IDX_AGENT_EXEC_PREFIX="''${IDX_AGENT_EXEC_PREFIX:+$IDX_AGENT_EXEC_PREFIX }agent-fhs"
            '';
          });
      };
    };
}
