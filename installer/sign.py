"""Signs a release, so that installed apps can update themselves to it.

    python3 installer/sign.py <folder> <version> <key.pem>

The folder holds Jambatan-Setup.exe and Jambatan.apk. What both must look
like is written behind the end of Jambatan-Setup.exe, where Windows ignores
it and `crates/node/src/update.rs` reads it. The key is the one that signs
the Android app. Needs openssl.
"""

import base64
import hashlib
import json
import subprocess
import sys
from pathlib import Path

MARK = b"\nJAMBATAN-RELEASE "

folder, version, key = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
setup = folder / "Jambatan-Setup.exe"
program = setup.read_bytes()
if (old := program.rfind(MARK)) >= 0:
    program = program[:old]


def about(b):
    return {"size": len(b), "sha256": hashlib.sha256(b).hexdigest()}


text = json.dumps({"version": version, "windows": about(program), "android": about((folder / "Jambatan.apk").read_bytes())}).encode()
signature = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key], input=text, capture_output=True, check=True).stdout
setup.write_bytes(program + MARK + text + b"\n" + base64.b64encode(signature) + b"\n")
print(f"signed {version}")
