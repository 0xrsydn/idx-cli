# `nix flake check -L`: the repository's gate.
{
  perSystem = { pkgs, lib, config, idx, ... }:
    let
      inherit (idx) root version rustToolchain craneLib rustFiles testSrc commonArgs
        cargoArtifacts appsPackage;
      idxPackage = config.packages.default;
      mcpPackage = config.packages.idx-mcp;
      ownershipPublisher = config.packages.ownership-publisher;
      installerSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions [ ../install.sh ../scripts/install-sh-test.sh ];
      };
      installerCheck = shell: pkgs.runCommand "idx-installer-${shell}" {
        nativeBuildInputs = with pkgs; [
          bash coreutils curl dash findutils gnugrep gnused gawk python3
        ];
      } ''
        cp -r ${installerSrc}/. .
        chmod -R u+w scripts
        patchShebangs scripts
        export HOME="$TMPDIR"
        INSTALL_SH_SHELL=${shell} bash scripts/install-sh-test.sh
        touch "$out"
      '';
      changelogSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions [
          ../CHANGELOG.md
          ../changes
          ../scripts/changelog.sh
          ../scripts/changelog-test.sh
        ];
      };
      releaseSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions [
          ../.github/workflows/release.yml
          ../scripts/changelog.sh
          ../scripts/release.sh
          ../scripts/release-test.sh
          ../scripts/install.js
          ../install.sh
          ../web/scripts/gen-changelog.sh
        ];
      };
      npmSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions [
          ../package.json
          ../scripts/idx.js
          ../scripts/install.js
          ../scripts/npm-smoke.sh
          ../npm/idx-mcp/package.json
          ../npm/idx-mcp/README.md
        ];
      };
      publisherTestSrc = lib.fileset.toSource {
        inherit root;
        fileset = lib.fileset.unions [
          ../scripts/publish-ownership-snapshot-test.sh
          ../scripts/publish-ownership-snapshot.sh
          ../scripts/build-latest-ownership-snapshot.sh
          ../scripts/build-ownership-snapshot.sh
        ];
      };
      verifyFmtSrc = lib.fileset.toSource {
        root = ../verify;
        fileset = lib.fileset.unions [
          ../verify/src
          ../verify/tests
        ];
      };
    in
    {
      checks = {
        default = idxPackage;
        idx-mcp = mcpPackage;
        ownership-publisher = pkgs.runCommand "idx-ownership-publisher-smoke" { } ''
          ${ownershipPublisher}/bin/idx-ownership-publish --help
          touch "$out"
        '';
        fmt = craneLib.cargoFmt { src = testSrc; pname = "idx-cli"; inherit version; };
        verify-fmt = pkgs.runCommand "idx-verify-fmt" {
          nativeBuildInputs = [ rustToolchain pkgs.findutils ];
        } ''
          find ${verifyFmtSrc} -name '*.rs' -print0 | xargs -0 rustfmt --edition 2024 --check
          touch "$out"
        '';
        clippy = craneLib.cargoClippy (commonArgs // {
          inherit cargoArtifacts;
          src = testSrc;
          doInstallCargoArtifacts = false;
          installPhaseCommand = "touch $out";
          cargoClippyExtraArgs = "--all-targets -- -D warnings";
        });
        test = craneLib.cargoTest (commonArgs // {
          inherit cargoArtifacts;
          src = testSrc;
          doInstallCargoArtifacts = false;
          installPhaseCommand = "touch $out";
          # Ownership discover tests point IDX_CURL_IMPERSONATE_BIN at plain
          # `curl` against a local fixture server.
          nativeCheckInputs = [ pkgs.curl ];
        });
        # `cargo package` verification: each published crate (per the
        # `include` lists in crates/*/Cargo.toml) must build on its own.
        package = craneLib.mkCargoDerivation (commonArgs // {
          inherit cargoArtifacts;
          pnameSuffix = "-package";
          src = lib.fileset.toSource {
            inherit root;
            fileset = lib.fileset.unions (rustFiles ++ [
              ../crates/idx-cli/tests
              ../crates/idx-core/LICENSE
              ../crates/idx-cli/LICENSE
              ../crates/idx-mcp/tests
              ../crates/idx-mcp/LICENSE
              ../LICENSE
              ../README.md
            ]);
          };
          buildPhaseCargoCommand = ''
            # idx-core: full `cargo package` verification.
            cargo package -p idx-core --registry crates-io --locked --offline --allow-dirty
            # idx-cli depends on idx-core, which is not on crates.io yet, so
            # cargo cannot resolve it from the vendored registry. Package
            # idx-cli without lockfile or verification, then build the
            # extracted tarball against the packaged idx-core. Real releases
            # publish idx-core first and package idx-cli normally.
            cargo package -p idx-cli --registry crates-io --no-verify --exclude-lockfile --offline --allow-dirty
            verify="$TMPDIR/package-verify"
            shared_target="$PWD/target"
            mkdir -p "$verify"
            tar -xzf target/package/idx-core-${version}.crate -C "$verify"
            tar -xzf target/package/idx-cli-${version}.crate -C "$verify"
            cp Cargo.lock "$verify/idx-cli-${version}/"
            (cd "$verify/idx-cli-${version}" && cargo build --offline \
              --config 'patch.crates-io.idx-core.path="../idx-core-${version}"' \
              --target-dir "$shared_target")
            # idx-mcp: same as idx-cli.
            cargo package -p idx-mcp --registry crates-io --no-verify --exclude-lockfile --offline --allow-dirty
            tar -xzf target/package/idx-mcp-${version}.crate -C "$verify"
            cp Cargo.lock "$verify/idx-mcp-${version}/"
            (cd "$verify/idx-mcp-${version}" && cargo build --offline \
              --config 'patch.crates-io.idx-core.path="../idx-core-${version}"' \
              --target-dir "$shared_target")
          '';
          doInstallCargoArtifacts = false;
          installPhaseCommand = "touch $out";
        });
        # Sanity check of the packaged (wrapped) binary; CLI behavior is
        # covered by tests/cli.rs.
        packaged-cli = pkgs.runCommand "idx-packaged-cli"
          { nativeBuildInputs = with pkgs; [ bash jq ]; }
          ''
            export HOME="$TMPDIR" XDG_CACHE_HOME="$TMPDIR/cache" XDG_CONFIG_HOME="$TMPDIR/config"
            ${idxPackage}/bin/idx -o json version | jq -e '.version | type == "string"'
            ${idxPackage}/bin/idx completions bash | bash -n
            # Release builds have no mock provider; an offline cache miss
            # exercises the JSON error contract and exit-code classes.
            set +e
            ${idxPackage}/bin/idx --offline -o json stocks quote BBCA 2>err.json
            status=$?
            set -e
            test "$status" -eq 3
            jq -e '.code == "CACHEMISS"' err.json
            touch "$out"
          '';
        # The packaged server answers initialize and lists its tools over
        # stdio; tool behavior is covered by crates/idx-mcp/tests.
        packaged-mcp = pkgs.runCommand "idx-packaged-mcp"
          { nativeBuildInputs = with pkgs; [ coreutils jq ]; }
          ''
            export HOME="$TMPDIR" XDG_CACHE_HOME="$TMPDIR/cache" XDG_CONFIG_HOME="$TMPDIR/config" XDG_DATA_HOME="$TMPDIR/data"
            {
              echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"check","version":"0"}}}'
              echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
              echo '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
              sleep 2
            } | timeout 30 ${mcpPackage}/bin/idx-mcp > out.jsonl
            # Count from the committed golden, minus the opt-in sync tool,
            # so adding a tool updates one place.
            count=$(jq '[.[] | select(.name != "ownership_sync")] | length' \
              ${../crates/idx-mcp/tests/golden/tools.json})
            jq -se "map(select(.id == 2))[0].result.tools | length == $count" out.jsonl
            touch "$out"
          '';
        # The website's generated pages match the CLI help, the MCP tools
        # golden and CHANGELOG.md; regenerate with web/scripts/gen-*.sh.
        web-generated = pkgs.runCommand "idx-web-generated"
          { nativeBuildInputs = with pkgs; [ bash coreutils diffutils gawk gnused jq ]; }
          ''
            export HOME="$TMPDIR" XDG_CACHE_HOME="$TMPDIR/cache" XDG_CONFIG_HOME="$TMPDIR/config"
            bash ${../web/scripts/gen-cli-reference.sh} ${idxPackage}/bin/idx > reference.md
            diff -u ${../web/src/content/docs/cli/reference.md} reference.md
            bash ${../web/scripts/gen-mcp-tools.sh} ${../crates/idx-mcp/tests/golden/tools.json} > tools.md
            diff -u ${../web/src/content/docs/mcp/tools.md} tools.md
            bash ${../web/scripts/gen-changelog.sh} ${../CHANGELOG.md} > changelog.md
            diff -u ${../web/src/content/docs/changelog.md} changelog.md
            touch "$out"
          '';
        # CHANGELOG.md and changes/unreleased/ entries are well formed, and
        # scripts/changelog.sh folds and extracts them as releases expect.
        changelog = pkgs.runCommand "idx-changelog" {
          nativeBuildInputs = with pkgs; [ bash coreutils diffutils findutils gawk gnugrep ];
        } ''
          cp -r ${changelogSrc}/. .
          chmod -R u+w .
          export HOME="$TMPDIR"
          bash scripts/changelog-test.sh
          touch "$out"
        '';
        # scripts/release.sh reads, bumps and verifies versions as a release
        # expects, against a scratch checkout and a fake gh.
        release = pkgs.runCommand "idx-release" {
          nativeBuildInputs = with pkgs; [
            bash coreutils diffutils findutils gawk git gnugrep gnused jq rustToolchain
          ];
        } ''
          cp -r ${releaseSrc}/. .
          chmod -R u+w .
          export HOME="$TMPDIR"
          bash scripts/release-test.sh
          touch "$out"
        '';
        npm-smoke = pkgs.runCommand "idx-npm-smoke" {
          nativeBuildInputs = with pkgs; [ bash coreutils gnugrep nodejs_22 ];
        } ''
          cp -r ${npmSrc}/. .
          chmod -R u+w .
          mkdir -p target/release
          cp ${appsPackage}/bin/idx ${appsPackage}/bin/idx-mcp target/release/
          patchShebangs scripts
          export HOME="$TMPDIR" npm_config_offline=true npm_config_update_notifier=false
          bash scripts/npm-smoke.sh
          touch "$out"
        '';
        install-script-sh = installerCheck "sh";
        install-script-dash = installerCheck "dash";
        shellcheck = pkgs.runCommand "idx-shellcheck" {
          nativeBuildInputs = [ pkgs.shellcheck ];
        } ''
          shellcheck -s sh ${installerSrc}/install.sh
          shellcheck ${installerSrc}/scripts/install-sh-test.sh
          shellcheck ${../scripts/live-smoke.sh}
          shellcheck ${changelogSrc}/scripts/changelog.sh ${changelogSrc}/scripts/changelog-test.sh
          shellcheck ${releaseSrc}/scripts/release.sh ${releaseSrc}/scripts/release-test.sh
          shellcheck ${../tests/agents/agent-smoke.sh}
          shellcheck ${../web/scripts/gen-cli-reference.sh} ${../web/scripts/gen-mcp-tools.sh} \
            ${../web/scripts/gen-changelog.sh}
          touch "$out"
        '';
        publisher-test = pkgs.runCommand "idx-publisher-test" {
          nativeBuildInputs = with pkgs; [
            bash coreutils findutils gawk gnugrep gnused jq sqlite
          ];
        } ''
          cp -r ${publisherTestSrc}/. .
          chmod -R u+w scripts
          patchShebangs scripts
          export HOME="$TMPDIR"
          bash scripts/publish-ownership-snapshot-test.sh
          touch "$out"
        '';
      };
    };
}
