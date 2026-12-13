{ lib, writeShellScriptBin, linkFarm, python3, glib, gst_all_1, pipewire, grim,
  libxkbcommon, xkeyboard-config, dbus, sway, at-spi2-core }:
let
  python = python3.withPackages (p: [ p.dbus-python p.pygobject3 p.pillow p.pywayland ]);
  scripts = linkFarm "cua-linux-python" {
    "helper.py" = ./helper.py;
    "icons.py" = ./icons.py;
    "input_uinput.py" = ./input_uinput.py;
    "naming.py" = ./naming.py;
    "input_wlr.py" = ./input_wlr.py;
    "portal.py" = ./portal.py;
    "virtualscreen.py" = ./virtualscreen.py;
    "toplevel.py" = ./toplevel.py;
    "virtual_keyboard_unstable_v1.py" = ./virtual_keyboard_unstable_v1.py;
    "wlr_virtual_pointer_unstable_v1.py" = ./wlr_virtual_pointer_unstable_v1.py;
    "wlr_layer_shell_unstable_v1.py" = ./wlr_layer_shell_unstable_v1.py;
    "xdg_output_unstable_v1.py" = ./xdg_output_unstable_v1.py;
    "annotate.py" = ./annotate.py;
    "indicator.py" = ./indicator.py;
    "overlay.py" = ./overlay.py;
    "preview.py" = ./preview.py;
  };
  plugins = with gst_all_1; [ gstreamer gst-plugins-base gst-plugins-good pipewire ];
in
writeShellScriptBin "dsh-cua-atspi" ''
  # A virtual screen needs its own compositor, session bus and screenshot tool.
  export PATH=${lib.makeBinPath [ (lib.getBin gst_all_1.gstreamer) grim (lib.getBin libxkbcommon) dbus sway ]}:$PATH
  # The virtual screen's bus activates org.a11y.Bus from this directory.
  export DSH_CUA_ATSPI_DATA="${at-spi2-core}/share"
  export DSH_CUA_ATSPI_SERVICES="${at-spi2-core}/share/dbus-1/accessibility-services"
  export GI_TYPELIB_PATH=${lib.getLib glib}/lib/girepository-1.0
  export GST_PLUGIN_PATH_1_0= GST_PLUGIN_PATH=
  export GST_PLUGIN_SYSTEM_PATH_1_0=${lib.makeSearchPath "lib/gstreamer-1.0" (map lib.getLib plugins)}
  # Virtual keyboard input needs a keymap the compositor can interpret.
  export XKB_CONFIG_ROOT="${xkeyboard-config}/share/X11/xkb"
  exec ${python}/bin/python3 -I -c 'import sys; sys.path.insert(0, "${scripts}"); import helper; helper.main()' "$@"
''
