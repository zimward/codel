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
          rustc
          cargo
          rust-analyzer
          rustfmt
          clippy
          pkg-config
          openssl
        ];
        postHook = ''
          bash
        '';
      };
      packages.x86_64-linux.default = rustPlatform.buildRustPackage {
        name = "codel";
        src = ./.;
        nativeBuildInputs = with pkgs; [ pkg-config ];
        buildInputs = with pkgs; [
          openssl
        ];
        cargoLock.lockFile = ./Cargo.lock;
      };
    };
}
