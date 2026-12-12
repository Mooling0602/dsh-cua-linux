{
  description = "Linux computer use backend for DeepSeek Harness Desktop";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixos-unstable/nixexprs.tar.zst";
  outputs = { nixpkgs, ... }: let
    system = "x86_64-linux";
    pkgs = nixpkgs.legacyPackages.${system};
  in {
    packages.${system}.default = pkgs.callPackage ./helper.nix { };
    lib.mkBackend = { pkgs, provider }: pkgs.callPackage ./default.nix { inherit provider; };
  };
}
