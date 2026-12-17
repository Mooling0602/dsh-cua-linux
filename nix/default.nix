{ lib, callPackage, stdenvNoCC, nodejs_24, provider }:
let
  manifest = lib.importJSON ../package.json;
  driver = callPackage ./cua-driver.nix { };
  typescript = callPackage ./typescript.nix { };
in
stdenvNoCC.mkDerivation {
  pname = "dsh-cua-linux";
  inherit (manifest) version;
  dontUnpack = true;
  dontConfigure = true;
  nativeBuildInputs = [ typescript ];
  buildPhase = ''
    runHook preBuild
    mkdir -p src node_modules/@deepseek-ai
    cp ${../src/index.ts} src/index.ts
    cp ${../src/node-shims.d.ts} src/node-shims.d.ts
    cp ${../tsconfig.json} tsconfig.json
    cp ${../package.json} package.json
    ln -s ${provider} node_modules/@deepseek-ai/dsh-cua
    ln -s ${provider}/node_modules/@deepseek-ai/schemastery node_modules/@deepseek-ai/schemastery
    tsc --project tsconfig.json
    runHook postBuild
  '';
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/node_modules/@deepseek-ai" "$out/bin" "$out/dist"
    cp ${../package.json} "$out/package.json"
    cp dist/index.js "$out/dist/index.js"
    cp -r ${../locale} "$out/locale"
    cp -r ${../skills} "$out/skills"
    ln -s ${provider} "$out/node_modules/@deepseek-ai/dsh-cua"
    ln -s ${provider}/node_modules/@deepseek-ai/schemastery "$out/node_modules/@deepseek-ai/schemastery"
    ln -s ${driver}/bin/dsh-cua-atspi "$out/bin/dsh-cua-atspi"
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    ${lib.getExe nodejs_24} --expose-internals ${../tests/test.mjs} "$out"
  '';
  meta.platforms = [ "x86_64-linux" "aarch64-linux" ];
}
