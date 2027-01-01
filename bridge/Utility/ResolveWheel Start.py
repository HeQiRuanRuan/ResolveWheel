"""Manual Workspace > Scripts launcher if the Lua library did not run."""
import os
import subprocess


def launch_wheel():
    exe = os.path.join(os.environ["LOCALAPPDATA"], "ResolveWheel", "ResolveWheel.exe")
    subprocess.Popen([exe], cwd=os.path.dirname(exe), creationflags=subprocess.CREATE_NO_WINDOW)


launch_wheel()
