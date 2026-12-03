{
  description = "Summarize your shell history";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = { nixpkgs, ... }:
    let
      forLinuxSystems = f: nixpkgs.lib.genAttrs [ "x86_64-linux" "aarch64-linux" ] (
        system: f nixpkgs.legacyPackages.${system}
      );
      manifest = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package;
    in
    {
      packages = forLinuxSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = manifest.name;
          inherit (manifest) version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          env.LINUX_WRAPPED_NIX_PACKAGES = pkgs.writeText "linux-wrapped-nix-package-names" (
            builtins.concatStringsSep "\n" (builtins.attrNames pkgs)
          );
          meta.mainProgram = manifest.name;
          meta.license = pkgs.lib.licenses.eupl12;
        };
      });

      devShells = forLinuxSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc rustfmt ];
        };
      });
    };
}
