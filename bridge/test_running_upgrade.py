"""Windows integration test for a trusted extracted release or source build.

    python -B bridge/test_running_upgrade.py .

Requires target/release/ResolveWheel.exe and .NET Framework 4.x csc.
Runs only on explicit invocation. Main windows always belong to the fixture.
Temporary copies of the real wheel use only --settings-test and --mcp.
No settings data is requested and the MCP client sends only pings.
"""

import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
from contextlib import contextmanager
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[1]


def require(ok, message):
    if not ok:
        raise AssertionError(message)


def wait_for(predicate, message):
    limit = time.monotonic() + 8
    while not predicate():
        if time.monotonic() > limit:
            raise AssertionError(message)
        time.sleep(0.04)


def fixture_package(source, folder):
    # This package can never install or restart the real wheel.
    for name in ("install.ps1", "uninstall.ps1", "installer/WheelInstaller.cs"):
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / name, folder / name)
    for name in ("resolve.py", "templates.py", "insert.py", "ResolveWheel.scriptlib",
                 "Utility/ResolveWheel Start.py", "Utility/ResolveWheel Settings.py"):
        path = folder / "bridge" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"fixture v1")
    image = folder / "target/release/ResolveWheel.exe"
    image.parent.mkdir(parents=True)
    csc = Path(os.environ["SYSTEMROOT"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
    subprocess.run([csc, "/nologo", "/target:winexe", "/platform:x64", "/out:" + str(image),
                    ROOT / "tests/fixtures/RunningWheel.cs"], cwd=folder, check=True, timeout=30)


class Sandbox:
    def __init__(self, package, root):
        self.package = package
        self.root = root
        self.env = {k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}
        for name in ("APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "PROGRAMFILES", "TEMP", "TMP"):
            # Keep csc's TEMP path compatible with Windows PowerShell's code page.
            path = root / ("LOCALAPPDATA Ä" if name == "LOCALAPPDATA" else name)
            path.mkdir(parents=True)
            self.env[name] = str(path)
        self.app = Path(self.env["LOCALAPPDATA"]) / "ResolveWheel"
        self.exe = self.app / "ResolveWheel.exe"
        self.manifest = self.app / "install.manifest.json"
        self.setup()
        require(self.exe.read_bytes() == (package / "target/release/ResolveWheel.exe").read_bytes(),
                "Setup did not install the test package")

    def setup(self, uninstall=False, expect_failure=False, archive=None):
        ps = Path(self.env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        script = self.package / ("uninstall.ps1" if uninstall else "install.ps1")
        args = ["-PackagePath", archive] if archive is not None else []
        # Restarted processes may inherit standard handles. A pipe would wait
        # for their exit before the test could proceed to the next upgrade.
        with tempfile.NamedTemporaryFile(dir=self.root, delete=False) as output:
            result = subprocess.run([ps, "-NoProfile", "-NonInteractive", "-ExecutionPolicy",
                                     "RemoteSigned", "-File", script, *args],
                                    env=self.env, cwd=self.root, timeout=45, stdin=subprocess.DEVNULL,
                                    stdout=output, stderr=subprocess.STDOUT)
        if (result.returncode != 0) != expect_failure:
            detail = Path(output.name).read_bytes().decode(errors="replace")
            raise AssertionError(f"{script} returned {result.returncode}: {detail}")

    def start_fixture(self, legacy):
        # Match the directory signal independently of the C# installer.
        path = str(self.app).translate(str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ",
                                                      "abcdefghijklmnopqrstuvwxyz"))
        key = hashlib.sha256(path.encode("utf-8")).hexdigest()
        self.env.update(RW_FIXTURE_DIR=str(self.app), RW_FIXTURE_MODE="current",
                        RW_FIXTURE_SIGNAL="Local\\ResolveWheel.Install." + key)
        env = self.env.copy()
        if legacy:
            env["RW_FIXTURE_MODE"] = "legacy"
            record = json.loads(self.manifest.read_text(encoding="utf-8-sig"))
            record.pop("version")
            self.manifest.write_text(json.dumps(record), encoding="utf-8")
        child = subprocess.Popen([self.exe], cwd=self.app, env=env)
        try:
            wait_for(lambda: child.poll() is not None or (self.app / f"ready.{child.pid}").exists(),
                     "Fixture did not create the hidden window")
            require(child.poll() is None, f"Fixture exited early: {child.returncode}")
            return child
        except Exception:
            self.cleanup(child)
            raise

    def pids(self):
        return {int(path.suffix[1:]) for path in self.app.glob("ready.*")}

    def exited(self, pid, reason):
        path = self.app / f"exit.{pid}"
        require(path.is_file() and path.read_text(encoding="utf-8") == reason,
                f"Fixture {pid} did not exit via {reason}")

    def restarted(self, previous):
        wait_for(lambda: self.pids() - previous, "Setup did not restart the fixture")
        pid, = self.pids() - previous
        require(not (self.app / f"exit.{pid}").exists(), "Restarted fixture exited early")
        return pid

    def cleanup(self, child):
        # Reach only our own original and restarted instances, never kill by name.
        (self.app / "fixture.stop").touch()
        child.wait(timeout=5)
        wait_for(lambda: all((self.app / f"exit.{pid}").exists() for pid in self.pids()),
                 "A temporary fixture did not stop")


def exercise_windows(package, root):
    wheel = Sandbox(package, root / "旧版")
    other = Sandbox(package, root / "同名副本")
    child = wheel.start_fixture(legacy=True)
    try:
        bystander = other.start_fixture(legacy=False)
        try:
            bridge = wheel.app / "bridge/resolve.py"
            # A managed bridge update keeps the same harmless fixture image.
            (package / "bridge/resolve.py").write_bytes(b"fixture v2")
            wheel.setup()
            require(child.wait(timeout=5) == 0, "Legacy window did not exit normally")
            wheel.exited(child.pid, "quit")
            current = wheel.restarted({child.pid})
            require(bridge.read_bytes() == b"fixture v2", "Bridge was not upgraded")
            require(json.loads(wheel.manifest.read_text(encoding="utf-8-sig"))["version"],
                    "Versioned receipt missing")
            require(bystander.poll() is None, "Upgrade affected another directory")
            print("PASS legacy WM_QUIT, upgrade, restart and path isolation", flush=True)

            # Windows permits the installer to verify this open file but not move it.
            # A failed uninstall must restore the managed files and relaunch our image.
            previous = wheel.pids()
            before = wheel.manifest.read_bytes()
            with bridge.open("rb"):
                wheel.setup(uninstall=True, expect_failure=True)
            wheel.exited(current, "event")
            restored = wheel.restarted(previous)
            require(wheel.manifest.read_bytes() == before and bridge.read_bytes() == b"fixture v2",
                    "Failed uninstall changed managed files")
            require(wheel.exe.read_bytes() == (package / "target/release/ResolveWheel.exe").read_bytes(),
                    "Failed uninstall did not restore the fixture")
            print("PASS install event, locked-file rollback and restart", flush=True)

            previous = wheel.pids()
            wheel.setup(uninstall=True)
            wheel.exited(restored, "event")
            require(wheel.pids() == previous and not wheel.exe.exists() and not wheel.manifest.exists(),
                    "Uninstall left a wheel or restarted it")
            require(bystander.poll() is None and other.pids() == {bystander.pid},
                    "Maintenance affected another installation")
            other.setup(uninstall=True)
            require(bystander.wait(timeout=5) == 0, "Second copy did not exit normally")
            other.exited(bystander.pid, "event")
            print("PASS independent uninstall without restart", flush=True)
        finally:
            other.cleanup(bystander)
    finally:
        wheel.cleanup(child)


@contextmanager
def settings_service(wheel):
    with tempfile.NamedTemporaryFile(dir=wheel.root, delete=False) as output:
        report = Path(output.name)
        child = subprocess.Popen([wheel.exe, "--settings-test"], cwd=wheel.app, env=wheel.env,
                                 stdout=output, stdin=subprocess.DEVNULL)
    try:
        wait_for(lambda: child.poll() is not None or b"\n" in report.read_bytes(),
                 "Settings service did not publish its address")
        url = urlsplit(report.read_text(encoding="utf-8").strip())
        require(url.hostname == "127.0.0.1" and url.port, "Expected a loopback URL")
        client = http.client.HTTPConnection(url.hostname, url.port, timeout=5)
        try:
            client.request("GET", url.path)
            response = client.getresponse()
            require(response.status == 200 and b"<html" in response.read(), "Settings page failed")
        finally:
            client.close()
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=5)


def exercise_settings(source, root):
    wheel = Sandbox(source, root / "设置服务")
    module = wheel.app / "bridge/templates.py"
    original = module.read_bytes()
    for uninstall in (False, True):
        with settings_service(wheel) as child:
            if not uninstall:
                wheel.setup()
                require(child.poll() is None, "No-op install closed the settings service")
                module.rename(wheel.root / "saved-template.py")
            wheel.setup(uninstall=uninstall)
            require(child.wait(timeout=5) == 0, "Settings service did not exit normally")
            if uninstall:
                require(not wheel.exe.exists() and not wheel.manifest.exists(), "Uninstall failed")
            else:
                require(module.read_bytes() == original, "Missing module was not repaired")
    print("PASS real --settings-test no-op, repair and uninstall", flush=True)


def exercise_retained_settings(source, root):
    # Use the installer's allowlisted ZIP route. No historical installer is launched.
    legacy = ROOT / "dist/ResolveWheel-0.4.4-Windows-x64.zip"
    modern = ROOT / "dist/测试版/ResolveWheel-0.4.6-Windows-x64.zip"
    if not legacy.exists() or not modern.exists():
        print("SKIP retained settings service (requires 0.4.4 and 0.4.6 ZIPs)", flush=True)
        return
    wheel = Sandbox(source, root / "旧设置服务")
    wheel.setup(archive=legacy)
    old_image = wheel.exe.read_bytes()
    with settings_service(wheel) as retained:
        wheel.setup(archive=modern)
        backup, = wheel.app.glob(".rw-*.bak")
        require(backup.read_bytes() == old_image, "Legacy settings image was not retained")
        module = wheel.app / "bridge/templates.py"
        original = module.read_bytes()
        with settings_service(wheel) as current:
            module.rename(wheel.root / "saved-template.py")
            wheel.setup(archive=modern)
            require(current.wait(timeout=5) == 0, "Active modern service did not exit normally")
            require(module.read_bytes() == original, "Repair failed with a retained legacy service")
        require(retained.poll() is None and backup.read_bytes() == old_image,
                "Repair changed the retained settings service or its image")
    print("PASS 0.4.4 settings service retained across 0.4.6 upgrade and repair", flush=True)


def exercise_mcp(source, root):
    wheel = Sandbox(source, root / "MCP 服务")
    module = wheel.app / "bridge/templates.py"
    original = module.read_bytes()
    for uninstall in (False, True):
        report = wheel.root / f"mcp-{uninstall}.jsonl"
        with report.open("wb") as output:
            child = subprocess.Popen([wheel.exe, "--mcp"], cwd=wheel.app, env=wheel.env,
                                     stdout=output, stdin=subprocess.PIPE)

        def ping(seq):
            packet = {"jsonrpc": "2.0", "method": "ping", "id": seq}
            child.stdin.write((json.dumps(packet) + "\n").encode("utf-8"))
            child.stdin.flush()
            wait_for(lambda: child.poll() is not None or report.read_bytes().count(b"\n") >= seq,
                     f"MCP did not answer ping {seq}")
            require(child.poll() is None, f"MCP exited during ping {seq}")
            reply = json.loads(report.read_bytes().splitlines()[seq - 1])
            require(reply == {"jsonrpc": "2.0", "id": seq, "result": {}}, f"Unexpected reply: {reply}")

        try:
            ping(1)
            if not uninstall:
                wheel.setup()
                require(child.poll() is None, "No-op install closed the MCP connection")
                ping(2)
                module.rename(wheel.root / "saved-template.py")
            # Keep stdin open so only the installer can request an idle shutdown.
            wheel.setup(uninstall=uninstall)
            require(child.wait(timeout=5) == 0, "MCP did not exit normally")
            if uninstall:
                require(not wheel.exe.exists() and not wheel.manifest.exists(), "MCP uninstall failed")
            else:
                require(module.read_bytes() == original, "Missing module was not repaired with MCP active")
        finally:
            child.stdin.close()
            if child.poll() is None:
                child.terminate()
                child.wait(timeout=5)
    print("PASS real --mcp connection across no-op, idle exit on repair and uninstall", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="Trusted extracted release or source build")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Windows is required")
    source = args.source.resolve(strict=True)
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="运行更新 ", dir=target) as folder:
        root = Path(folder)
        package = root / "fixture package"
        fixture_package(source, package)
        exercise_windows(package, root)
        exercise_settings(source, root)
        exercise_retained_settings(source, root)
        exercise_mcp(source, root)


if __name__ == "__main__":
    main()
