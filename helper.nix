{ writeShellScriptBin, python3 }:
let
  python = python3.withPackages (p: [ p.dbus-python ]);
in
writeShellScriptBin "dsh-cua-atspi" ''
  exec ${python}/bin/python3 -I ${./helper.py} "$@"
''
