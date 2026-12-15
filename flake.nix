{
  description = "Linux computer use backend for DeepSeek Harness Desktop";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-unstable/nixexprs.tar.zst";
  outputs = { nixpkgs, ... }: let
    systems = [ "x86_64-linux" "aarch64-linux" ];
    forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
  in {
    packages = forAllSystems (pkgs: let
      rustHelper = pkgs.callPackage ./nix/helper-rust.nix { };
      typescript = pkgs.callPackage ./nix/typescript.nix { };
    in {
      default = rustHelper;
      helper-rust = rustHelper;
      inherit typescript;
    });
    devShells = forAllSystems (pkgs: {
      default = pkgs.mkShell {
        packages = [ pkgs.nodejs_24 (pkgs.callPackage ./nix/typescript.nix { }) ];
      };
    });
    lib.mkBackend = { pkgs, provider }: pkgs.callPackage ./nix/default.nix { inherit provider; };
  };
}
