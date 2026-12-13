{ lib, writeShellScriptBin, python3, glib, gst_all_1, pipewire, grim,
  libxkbcommon, xkeyboard-config, dbus, sway, at-spi2-core, librsvg }:
let
  python = python3.withPackages (p: [ p.dbus-python p.pygobject3 p.pillow p.pywayland ]);
  source = ./src/python;
  plugins = with gst_all_1; [ gstreamer gst-plugins-base gst-plugins-good pipewire ];
in
writeShellScriptBin "dsh-cua-atspi" ''
  # A virtual screen needs its own compositor, session bus and screenshot tool.
  export PATH=${lib.makeBinPath [ (lib.getBin gst_all_1.gstreamer) grim (lib.getBin libxkbcommon) dbus sway ]}:$PATH
  # The virtual screen's bus activates org.a11y.Bus from this directory.
  export DSH_CUA_ATSPI_DATA="${at-spi2-core}/share"
  export DSH_CUA_ATSPI_SERVICES="${at-spi2-core}/share/dbus-1/accessibility-services"
  export DSH_CUA_RSVG_CONVERT="${lib.getExe' librsvg "rsvg-convert"}"
  export GI_TYPELIB_PATH=${lib.getLib glib}/lib/girepository-1.0
  export GST_PLUGIN_PATH_1_0= GST_PLUGIN_PATH=
  export GST_PLUGIN_SYSTEM_PATH_1_0=${lib.makeSearchPath "lib/gstreamer-1.0" (map lib.getLib plugins)}
  # Virtual keyboard input needs a keymap the compositor can interpret.
  export XKB_CONFIG_ROOT="${xkeyboard-config}/share/X11/xkb"
  exec ${python}/bin/python3 -I -c 'import sys; sys.path.insert(0, "${source}"); from cua_linux.cli import main; main()' "$@"
''
