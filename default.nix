{ lib, callPackage, stdenvNoCC, nodejs_24, provider, driver ? callPackage ./driver.nix { } }:
let
  manifest = lib.importJSON ./package.json;
  peer = "@deepseek-ai/dsh-experimental-computer-use-cua-driver-mcp";
in
stdenvNoCC.mkDerivation {
  pname = "dsh-cua-linux";
  inherit (manifest) version;
  dontUnpack = true;
  dontConfigure = true;
  dontBuild = true;
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/node_modules/@deepseek-ai" "$out/bin"
    cp ${./package.json} "$out/package.json"
    cp ${./index.js} "$out/index.js"
    cp -r ${./locale} "$out/locale"
    ln -s ${provider} "$out/node_modules/${peer}"
    ln -s ${lib.getExe driver} "$out/bin/cua-driver"
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    ${lib.getExe nodejs_24} ${./test.mjs} "$out"
  '';
  meta.platforms = [ "x86_64-linux" ];
}
