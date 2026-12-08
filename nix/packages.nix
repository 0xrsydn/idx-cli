# Packages, the default app, and the build pieces checks.nix and
# devshells.nix share through the `idx` perSystem module argument.
{ inputs, ... }:
{
  perSystem = { system, pkgs, lib, config, ... }:
    let
      root = ../.;
      cargoManifest = builtins.fromTOML (builtins.readFile ../Cargo.toml);
      version = cargoManifest.workspace.package.version;
      rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
      devToolchain = rustToolchain.override {
        extensions = [ "rustfmt" "clippy" "rust-src" "rust-analyzer" ];
      };
      craneLib = (inputs.crane.mkLib pkgs).overrideToolchain (_: rustToolchain);
      runtimeDeps = with pkgs; [
        curl-impersonate
        mupdf
      ];
      # Keep integration-test edits out of the installed package's inputs.
      # Fixtures stay here because provider code embeds some of them.
      rustFiles = [
        ../Cargo.toml
        ../Cargo.lock
        ../crates/idx-core/Cargo.toml
        ../crates/idx-core/src
        ../crates/idx-core/tests/fixtures
        ../crates/idx-cli/Cargo.toml
        ../crates/idx-cli/src
        ../crates/idx-mcp/Cargo.toml
        ../crates/idx-mcp/src
      ];
      testSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions (rustFiles ++ [
          ../clippy.toml
          ../package.json
          ../npm/idx-mcp/package.json
          ../crates/idx-cli/tests
          ../crates/idx-mcp/tests
        ]);
      };
      src = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions rustFiles;
      };
      commonArgs = {
        inherit src;
        pname = "idx-cli";
        inherit version;
        CARGO_PROFILE = "dev";
        strictDeps = true;
        nativeBuildInputs = with pkgs; [ pkg-config ];
        buildInputs = with pkgs; [ openssl ];
      };
      # Checks and cargo package verification use dev artifacts; the shipped
      # application has a separate release dependency cache.
      cargoArtifacts = craneLib.buildDepsOnly (commonArgs // { src = testSrc; });
      releaseCargoArtifacts = craneLib.buildDepsOnly (commonArgs // {
        CARGO_PROFILE = "release";
        doCheck = false;
      });
      appsPackage = craneLib.buildPackage (commonArgs // {
        pname = "idx-apps";
        cargoArtifacts = releaseCargoArtifacts;
        CARGO_PROFILE = "release";
        cargoExtraArgs = "--locked -p idx-cli -p idx-mcp";
        doCheck = false;
        nativeBuildInputs = commonArgs.nativeBuildInputs ++ [ pkgs.makeWrapper ];
        postInstall = ''
          for bin in idx idx-mcp; do
            wrapProgram "$out/bin/$bin" --prefix PATH : "${lib.makeBinPath runtimeDeps}"
          done
        '';
      });
      appBinary = pname: bin: pkgs.runCommand "${pname}-${version}" { meta.mainProgram = bin; } ''
        mkdir -p "$out/bin"
        ln -s ${appsPackage}/bin/${bin} "$out/bin/${bin}"
      '';
      idxPackage = appBinary "idx-cli" "idx";
      mcpPackage = appBinary "idx-mcp" "idx-mcp";
      # Self-contained ownership snapshot publisher for scheduled hosts
      # (e.g. a NixOS systemd timer): no checkout, `nix develop` or cargo
      # build at run time. Wraps the repo scripts with a pinned `idx`.
      publisherTools = with pkgs; [
        bash
        coreutils
        curl
        gawk
        gh
        gnugrep
        gnused
        jq
        sqlite
      ];
      publisherScripts = [
        ../scripts/build-ownership-snapshot.sh
        ../scripts/build-latest-ownership-snapshot.sh
        ../scripts/publish-ownership-snapshot.sh
        ../scripts/check-ownership-snapshot-freshness.sh
      ];
      ownershipPublisher = pkgs.stdenvNoCC.mkDerivation {
        pname = "idx-ownership-publisher";
        inherit version;
        src = lib.fileset.toSource {
          inherit root;
          fileset = lib.fileset.unions publisherScripts;
        };
        nativeBuildInputs = [ pkgs.makeWrapper ];
        dontBuild = true;
        installPhase = ''
          runHook preInstall
          mkdir -p "$out/libexec/idx-ownership" "$out/bin"
          cp ${lib.concatMapStringsSep " " (script: "scripts/${baseNameOf script}") publisherScripts} \
            "$out/libexec/idx-ownership/"
          chmod +x "$out"/libexec/idx-ownership/*.sh
          patchShebangs "$out/libexec/idx-ownership"

          makeWrapper "$out/libexec/idx-ownership/publish-ownership-snapshot.sh" \
            "$out/bin/idx-ownership-publish" \
            --prefix PATH : "${lib.makeBinPath ([ idxPackage ] ++ publisherTools)}" \
            --add-flags "--idx-bin ${idxPackage}/bin/idx"
          makeWrapper "$out/libexec/idx-ownership/check-ownership-snapshot-freshness.sh" \
            "$out/bin/idx-ownership-freshness" \
            --prefix PATH : "${lib.makeBinPath publisherTools}"
          runHook postInstall
        '';
        meta.mainProgram = "idx-ownership-publish";
      };
    in
    {
      _module.args.pkgs = import inputs.nixpkgs {
        inherit system;
        overlays = [ (import inputs.rust-overlay) ];
      };

      _module.args.idx = {
        inherit
          root
          version
          rustToolchain
          devToolchain
          craneLib
          runtimeDeps
          rustFiles
          testSrc
          commonArgs
          cargoArtifacts
          appsPackage
          ;
      };

      packages.default = idxPackage;
      packages.idx-mcp = mcpPackage;
      packages.ownership-publisher = ownershipPublisher;

      apps.default = {
        type = "app";
        program = "${idxPackage}/bin/idx";
        meta.description = "idx CLI";
      };
    };
}
