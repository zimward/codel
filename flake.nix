{
  description = "A very basic flake";

  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
      rustPlatform = nixpkgs.legacyPackages.x86_64-linux.rustPlatform;
    in
    {
      devShells.x86_64-linux.default = pkgs.mkShell {
        buildInputs = with pkgs; [
          pkg-config
          openssl
          rustc
          cargo
          rust-analyzer
          clippy
          rustfmt
        ];
      };
      packages.x86_64-linux.default = rustPlatform.buildRustPackage {
        name = "codel";
        src = ./.;
        nativeBuildInputs = with pkgs; [
          pkg-config
          rustfmt
          clippy
          rust-analyzer
        ];
        buildInputs = with pkgs; [
          openssl
        ];
        cargoLock.lockFile = ./Cargo.lock;
        RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        shellHook = ''
          export CARGO_HOME="$HOME/.cargo"
          export PATH="$CARGO_HOME/bin:$PATH"
        '';
      };
    };
}
