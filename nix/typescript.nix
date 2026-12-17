{ lib, stdenvNoCC, fetchurl, nodejs_24, makeWrapper }:

stdenvNoCC.mkDerivation rec {
  pname = "typescript";
  version = "6.0.3";

  src = fetchurl {
    url = "https://registry.npmjs.org/typescript/-/typescript-${version}.tgz";
    hash = "sha256-M80O4b6qjJ6dFanag2xi3epMNKQtfC00nbyA2UFl0io=";
  };

  sourceRoot = "package";
  dontConfigure = true;
  dontBuild = true;
  nativeBuildInputs = [ makeWrapper ];

  installPhase = ''
    runHook preInstall
    mkdir -p "$out/lib/node_modules/typescript" "$out/bin"
    cp -r . "$out/lib/node_modules/typescript/"
    makeWrapper ${lib.getExe nodejs_24} "$out/bin/tsc" \
      --add-flags "$out/lib/node_modules/typescript/bin/tsc"
    makeWrapper ${lib.getExe nodejs_24} "$out/bin/tsserver" \
      --add-flags "$out/lib/node_modules/typescript/lib/tsserver.js"
    runHook postInstall
  '';

  meta = {
    description = "TypeScript compiler pinned to the primary version used by DSH";
    license = lib.licenses.asl20;
    mainProgram = "tsc";
  };
}
