{ lib, callPackage, stdenvNoCC, nodejs_24, provider }:
let
  manifest = lib.importJSON ./package.json;
  helper = callPackage ./helper.nix { };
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
    cp -r ${./skills} "$out/skills"
    ln -s ${provider} "$out/node_modules/@deepseek-ai/dsh-cua"
    ln -s ${helper}/bin/dsh-cua-atspi "$out/bin/dsh-cua-atspi"
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    ${lib.getExe nodejs_24} --expose-internals ${./test.mjs} "$out"
  '';
  meta.platforms = [ "x86_64-linux" ];
}
