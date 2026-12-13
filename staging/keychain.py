"""Launch Wrangler with only the local OAuth client fields in an anonymous RAM file."""
import json
import os
import shutil
import subprocess
import sys

args = ["wrangler", "dev", "--config", "staging/wrangler.toml", *sys.argv[1:]]
if shutil.which("secret-tool") and hasattr(os, "memfd_create"):
    result = subprocess.run(
        ["secret-tool", "lookup", "application", "kayber", "environment", "staging", "purpose", "oauth"],
        stdout=subprocess.PIPE,
    )
    if result.returncode == 0 and result.stdout:
        apps = json.loads(result.stdout)
        google, github = apps["google"]["web"], apps["github"]
        if google["redirect_uris"] != ["http://localhost:18793/kayber/api/callback/google"] or github["name"] != "Kayber Staging Sign In":
            sys.exit("Wrong staging OAuth registration")
        fd = os.memfd_create("kayber-staging")
        os.fchmod(fd, 0o600)
        for provider, client in [("GOOGLE", google), ("GITHUB", github)]:
            for field in ["ID", "SECRET"]:
                value = client["client_" + field.lower()]
                os.write(fd, f"STAGING_{provider}_{field}={json.dumps(value)}\n".encode())
        os.lseek(fd, 0, 0)
        os.set_inheritable(fd, True)
        args.extend(["--env-file", f"/proc/{os.getpid()}/fd/{fd}"])
if "--env-file" not in args:
    print("No staging keychain entry. Only local passkeys are available.", flush=True)
os.execvp(args[0], args)
