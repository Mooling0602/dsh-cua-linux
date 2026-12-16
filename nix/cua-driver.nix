{ lib
, stdenv
, rustPlatform
, makeWrapper
, nodejs_24
, gst_all_1
, pipewire
, grim
, libxkbcommon
, xkeyboard-config
, dbus
, sway
, at-spi2-core
, librsvg
, fontconfig
, sarasa-gothic
}:
let
  plugins = with gst_all_1; [ gstreamer gst-plugins-base gst-plugins-good pipewire ];
  # Private desktop fixtures and their docs should not invalidate the driver.
  contract = lib.fileset.toSource {
    root = ../tests;
    fileset = lib.fileset.unions [ ../tests/native-contract.mjs ../tests/fixtures/offline.json ];
  };
  binPath = lib.makeBinPath [
    (lib.getBin gst_all_1.gstreamer)
    grim
    (lib.getBin libxkbcommon)
    dbus
    sway
    fontconfig
  ];
in
rustPlatform.buildRustPackage rec {
  pname = "dsh-cua-linux-driver";
  version = (builtins.fromTOML (builtins.readFile ../Cargo.toml)).package.version;
  # The Rust driver is self-contained: its UI translations are embedded
  # from src/cua-driver/ui/labels.json at compile time. No Python source is an input
  # to the build or part of the installed output.
  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src/cua-driver
    ];
  };
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ makeWrapper ];

  # Keep the unwrapped executables together: the driver locates its sibling
  # dsh-cua-ui next to current_exe. Both public entry points receive the same
  # private-session environment so direct UI launches behave identically.
  postInstall = ''
    mkdir -p "$out/libexec/dsh-cua"
    mv "$out/bin/dsh-cua-atspi" "$out/bin/dsh-cua-ui" "$out/libexec/dsh-cua/"
    for program in dsh-cua-atspi dsh-cua-ui; do
      makeWrapper "$out/libexec/dsh-cua/$program" "$out/bin/$program" \
        --prefix PATH : "${binPath}" \
        --set DSH_CUA_ATSPI_DATA "${at-spi2-core}/share" \
        --set DSH_CUA_ATSPI_SERVICES "${at-spi2-core}/share/dbus-1/accessibility-services" \
        --set DSH_CUA_RSVG_CONVERT "${lib.getExe' librsvg "rsvg-convert"}" \
        --set DSH_CUA_XKBCLI "${lib.getExe' libxkbcommon "xkbcli"}" \
        --set XKB_CONFIG_ROOT "${xkeyboard-config}/share/X11/xkb" \
        --set GST_PLUGIN_PATH_1_0 "" \
        --set GST_PLUGIN_PATH "" \
        --set GST_PLUGIN_SYSTEM_PATH_1_0 "${lib.makeSearchPath "lib/gstreamer-1.0" (map lib.getLib plugins)}" \
        --set-default DSH_CUA_PREVIEW_FONT "${sarasa-gothic}/share/fonts/truetype/Sarasa-Regular.ttc"
    done
  '';

  doInstallCheck = stdenv.buildPlatform.canExecute stdenv.hostPlatform;
  installCheckPhase = ''
    runHook preInstallCheck
    ${lib.getExe nodejs_24} ${contract}/native-contract.mjs "$out/bin/dsh-cua-atspi" --pending
    runHook postInstallCheck
  '';

  meta = {
    description = "Rust driver for the DeepSeek Harness Linux CUA backend";
    mainProgram = "dsh-cua-atspi";
    platforms = [ "x86_64-linux" "aarch64-linux" ];
  };
}
