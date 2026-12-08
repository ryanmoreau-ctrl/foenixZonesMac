"""Make the Python copied into foenixZones.app self-contained.

Rewrites every Mach-O file in the bundle that refers to the build machine's
Python.framework (e.g. /Library/Frameworks/Python.framework/Versions/3.13/lib/libssl.3.dylib)
to load the bundled copy through @executable_path instead, then fails if any reference
to a library outside the bundle and the OS remains, or if any binary is missing an arch.

    python3 relocate.py APP ORIG_PREFIX VERSION ARCHS...
"""

import os
import subprocess
import sys

MACHO_MAGIC = {b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca", b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
               b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce", b"\xca\xfe\xba\xbf"}
SYSTEM = ("/usr/lib/", "/System/Library/")


def is_macho(path):
    if os.path.islink(path) or not os.path.isfile(path):
        return False
    with open(path, "rb") as f:
        return f.read(4) in MACHO_MAGIC


def deps(path):
    out = subprocess.run(["otool", "-L", path], capture_output=True, text=True, check=True).stdout
    found = []
    for line in out.splitlines()[1:]:
        line = line.strip()
        if line and not line.endswith(":"):
            found.append(line.split(" (compatibility")[0].strip())
    return sorted(set(found))


def dylib_id(path):
    out = subprocess.run(["otool", "-D", path], capture_output=True, text=True).stdout.splitlines()
    return out[1].strip() if len(out) > 1 else None


def main():
    app, orig, version, archs = sys.argv[1], sys.argv[2].rstrip("/") + "/", sys.argv[3], set(sys.argv[4:])
    new = "@executable_path/../Frameworks/Python.framework/Versions/%s/" % version
    bad = []
    for root, _, files in os.walk(app):
        for name in files:
            p = os.path.join(root, name)
            if not is_macho(p):
                continue
            args = []
            ident = dylib_id(p)
            if ident and ident.startswith(orig):
                args += ["-id", new + ident[len(orig):]]
            for d in deps(p):
                if d.startswith(orig):
                    args += ["-change", d, new + d[len(orig):]]
            if args:
                subprocess.run(["install_name_tool"] + args + [p], check=True, stderr=subprocess.DEVNULL)
            for d in deps(p):
                if not (d.startswith(SYSTEM) or d.startswith("@")):
                    bad.append("%s -> %s" % (os.path.relpath(p, app), d))
            have = set(subprocess.run(["lipo", "-archs", p], capture_output=True, text=True).stdout.split())
            if not archs <= have:
                bad.append("%s is only %s" % (os.path.relpath(p, app), " ".join(sorted(have)) or "?"))
    if bad:
        sys.exit("Bundle is not self-contained / universal:\n  " + "\n  ".join(bad))


if __name__ == "__main__":
    main()
