# SPDX-FileCopyrightText: The hol authors
# SPDX-License-Identifier: AGPL-3.0-or-later
{
  description = "hol development shell";

  inputs = {
    devenvs.url = "git+https://github.com/jkorinth/devenvs";
    nixpkgs.follows = "devenvs/nixpkgs";
    flake-utils.follows = "devenvs/flake-utils";
    rust-overlay.follows = "devenvs/rust-overlay";
  };

  outputs =
    {
      devenvs,
      nixpkgs,
      flake-utils,
      rust-overlay,
      ...
    }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs {
          inherit system;
          overlays = [ rust-overlay.overlays.default ];
        };
        # The toolchain CI uses, with the wasm32 target for the web UI. It
        # comes first in PATH, before the toolchain of the base shell.
        toolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
      in
      {
        devShells.default = pkgs.mkShell {
          name = "hol";
          inputsFrom = [ devenvs.devShells.${system}.rust-dev ];
          packages = [
            toolchain
            pkgs.cargo-deny
          ];
        };
      }
    );
}
