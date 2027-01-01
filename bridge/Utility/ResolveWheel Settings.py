"""Open the ResolveWheel settings from Workspace > Scripts."""
import os
import subprocess


def configure_wheel():
    exe = os.path.join(os.environ["LOCALAPPDATA"], "ResolveWheel", "ResolveWheel.exe")
    subprocess.Popen([exe, "--settings"], cwd=os.path.dirname(exe),
                     creationflags=subprocess.CREATE_NO_WINDOW)


configure_wheel()
