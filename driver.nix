{ lib, stdenv, fetchurl, makeWrapper, autoPatchelfHook, libxkbcommon, libx11, libxi
, wayland, libei, pipewire, wtype, grim, imagemagick }:

stdenv.mkDerivation rec {
  pname = "cua-driver";
  version = "0.73.7";
  src = fetchurl {
    url = "https://github.com/trycua/cua/releases/download/cua-driver-rs-v${version}/cua-driver-rs-${version}-linux-x86_64-binary.tar.gz";
    hash = "sha256-3R/nZghJYbexMRe4cyHX/FAazocOstUDMO+UkhuhCB4=";
  };
  nativeBuildInputs = [ autoPatchelfHook makeWrapper ];
  buildInputs = [ libxkbcommon libx11 libxi stdenv.cc.cc.lib ];
  # Loaded at runtime, absent from DT_NEEDED.
  runtimeDependencies = [ wayland libei pipewire ];
  dontUnpack = true;
  dontConfigure = true;
  dontBuild = true;
  installPhase = ''
    runHook preInstall
    tar -xzf "$src" cua-driver
    install -Dm755 cua-driver "$out/bin/cua-driver"
    wrapProgram "$out/bin/cua-driver" \
      --set-default CUA_DRIVER_RS_ENABLE_WAYLAND 1 \
      --prefix PATH : ${lib.makeBinPath [ wtype grim imagemagick ]}
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    "$out/bin/cua-driver" mcp --help >/dev/null
  '';
  meta = {
    description = "Cua Driver with Linux desktop runtime dependencies";
    homepage = "https://github.com/trycua/cua";
    mainProgram = "cua-driver";
    platforms = [ "x86_64-linux" ];
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
  };
}
