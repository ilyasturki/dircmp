{
  description = "Terminal TUI for comparing two directories side by side";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    # The last release that builds for Intel Macs; fetched only for them.
    nixpkgs-intel-mac.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";
  };

  outputs =
    {
      self,
      nixpkgs,
      nixpkgs-intel-mac,
    }:
    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems =
        output:
        nixpkgs.lib.genAttrs supportedSystems (
          system:
          output (if system == "x86_64-darwin" then nixpkgs-intel-mac else nixpkgs).legacyPackages.${system}
        );
    in
    {
      packages = forAllSystems (
        pkgs:
        let
          inherit (pkgs) lib;
        in
        {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "dircmp";
            version = (lib.importTOML ./Cargo.toml).package.version;
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./CHANGELOG.md
                ./src
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            # The tests drive the app in a terminal; CI runs them outside the sandbox.
            doCheck = false;
            nativeBuildInputs = [ pkgs.installShellFiles ];
            postInstall = lib.optionalString (pkgs.stdenv.buildPlatform.canExecute pkgs.stdenv.hostPlatform) ''
              installShellCompletion --cmd dircmp \
                --bash <($out/bin/dircmp completions bash) \
                --zsh <($out/bin/dircmp completions zsh) \
                --fish <($out/bin/dircmp completions fish)
            '';
            meta = {
              description = "Terminal TUI for comparing two directories side by side";
              homepage = "https://github.com/ilyasturki/dircmp";
              license = lib.licenses.mit;
              mainProgram = "dircmp";
            };
          };
        }
      );

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ self.packages.${pkgs.stdenv.hostPlatform.system}.default ];
          packages = with pkgs; [
            cargo-nextest
            clippy
            just
            nodejs
            rust-analyzer
            rustfmt
          ];
          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });
    };
}
