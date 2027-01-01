"""Manual Windows integration test using the original releases and a trusted new ZIP.

python -B bridge/test_upgrade_matrix.py dist/测试版/ResolveWheel-0.4.9-Windows-x64.zip

Exercise each historical CMD and the current install.ps1 -PackagePath route.
No installer runs during unittest discovery. ResolveWheel.exe only receives --check.
"""

import argparse
import hashlib
import io
import json
import os
import re
import subprocess
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CURRENT = re.search(r'(?m)^version\s*=\s*"([0-9.]+)"', (ROOT / "Cargo.toml").read_text("utf-8"))[1]
TEXT, EFFECTS, TEMPLATES = (0, 2, 0), (0, 3, 0), (0, 4, 0)
INSTALLER, THEMES = (0, 4, 5), (0, 4, 8)
# Only run the specific historical archives reviewed for this matrix.
HISTORY = {
    "0.1.0": "ae29fccf8e3b72c2527210bcf501b6d132ff65e2f7807a9189be3c0e6624fcf5",
    "0.2.0": "3b5cade4ce647887a28bb6a069570eef088e481e964888b6513e0209137ee7da",
    "0.2.1": "bdf9d4184da596c3a3beaf17f8482b40ec4aca867d00693a4571c7302551209f",
    "0.3.0": "c2123950424d445373a3f79b97e21d54afd7e21b630450717af4aa4af3d10d29",
    "0.4.0": "234cc2a829e6f8255710ee2701ffe04f03128fb55f2fd1877fa34a4f549aac36",
    "0.4.1": "046f917fa1734c9a5ca6f98889659f5995256f5b5baf878f5f9e95f2acef51d0",
    "0.4.2": "d6367c9ae20167ba40404589e7bf85653832d5c74fd2cf8947dfddc0735e35d5",
    "0.4.3": "1fd16c36eb4a6639ec53369c54228b1c9eea77729760c2738d13a4b1aff1b13a",
    "0.4.4": "1e879e46e1289df87f62bffa63bb44cfe6b3cc086b54e36efd6c41fb9693bc01",
    "0.4.5": "ade33471a2254b622b26a222459f38d87eb1fa2548c8b9c7a39d93b5155dad63",
    "0.4.6": "58cbe12c1bd0ff28f38cb701bfd811a7819275d84f92fd3aa69fa6b02081c0d4",
    "0.4.7": "ebe8624156e4d03a98eb43e2bc8fe3b7e9aa9dc33662016eb8669a2ac321490f",
    "0.4.8": "44a237525ad24c19a25ff9363adef781c3eb05f79f796a3bb2daf633bd14ffc7",
}
SOURCES = {
    "wheel": "target/release/ResolveWheel.exe",
    "bridge": "bridge/resolve.py",
    "start": "bridge/Utility/ResolveWheel Start.py",
    "options": "bridge/Utility/ResolveWheel Settings.py",
    "startup": "bridge/ResolveWheel.scriptlib",
    "templates": "bridge/templates.py",
    "insert": "bridge/insert.py",
}


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def release(version):
    return tuple(map(int, version.split(".")))


def extract(archive, version, folder):
    data = archive.read_bytes()
    if version in HISTORY:
        require(hashlib.sha256(data).hexdigest() == HISTORY[version], f"Changed archive: {archive}")
        # Pass this verified copy, under a path containing spaces, to -PackagePath.
        (folder.parent / archive.name).write_bytes(data)
    hashes = {}
    with zipfile.ZipFile(io.BytesIO(data)) as package:
        support = ["install.ps1", "uninstall.ps1", "README.md", "安装轮盘.cmd", "卸载轮盘.cmd",
                   "打开轮盘设置.cmd", "启动达芬奇与轮盘.cmd"]
        if release(version) >= INSTALLER:
            support.append("installer/WheelInstaller.cs")
        # Earlier archives, including the original 0.4.9 ZIP, shipped only README.md.
        if "LICENSE" in package.namelist():
            support.extend(["LICENSE", "THIRD_PARTY_NOTICES.txt", "docs/guide.zh-CN.md",
                            "docs/guide.en.md", "docs/images/settings.png"])
            # Published packages predate the illustrated settings and effects walkthrough.
            readme = package.read("README.md").decode("utf-8")
            for image in ("docs/images/settings-entry.png", "docs/images/effects-library.png"):
                if image in readme:
                    support.append(image)
        for name in support:
            package.extract(name, folder)
        for key, name in SOURCES.items():
            if key in ("templates", "insert") and release(version) < TEMPLATES:
                continue
            path = Path(package.extract(name, folder))
            hashes[key] = hashlib.sha256(path.read_bytes()).hexdigest()
        require(len(package.namelist()) == len(support) + len(hashes), f"Unexpected files in {archive}")
    return hashes


def settings(version, radius):
    # The seven-step matrix starts with fields supported by both readers.
    slots = ["key:markMarkerAdd", "chord:Ctrl+M"] + [""] * 22
    config = dict(version=1, mouse=True, keyboard=True, hold=False, trigger="F2",
                  threshold=12, radius=radius, preview=True, disabled_mouse_pages=[],
                  layouts={"common": slots}, trusted_scripts=[])
    if release(version) >= TEXT:
        config["aliases"] = {"common": ["打点"] + [""] * 23}
        config["snippets"] = {"text:sample": {"name": "素材", "value": r" F:\测试 项目 "}}
        slots[2] = "text:sample"
    if release(version) >= TEMPLATES:
        slots[3] = "template:dissolve:start:right:24"
    if release(version) >= THEMES:
        config["theme"] = "violet"
    return json.dumps(config, ensure_ascii=False, indent=2).encode("utf-8")


def decode_output(data):
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        # Windows PowerShell and CMD may use the console's OEM code page.
        return data.decode("oem", errors="replace")


def run(command, cwd, env, answer=b"\r\n"):
    context = f"{subprocess.list2cmdline(command)}\nWorking directory: {cwd}"
    try:
        result = subprocess.run(command, cwd=cwd, env=env, input=answer, timeout=60,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"Timed out after {exc.timeout}s: {context}\n"
                           f"{decode_output(exc.stdout or b'')}") from exc
    except OSError as exc:
        raise RuntimeError(f"Could not start {context}\n{exc}") from exc
    output = decode_output(result.stdout)
    require(result.returncode == 0, f"Exit code {result.returncode}: {context}\n{output}")
    return output


def isolated_environment(user):
    env = {k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}
    for name in ("APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "TEMP", "TMP"):
        directory = user / name
        directory.mkdir(parents=True)
        env[name] = str(directory)
    return env


def install(root, env, version, route):
    cmd = Path(env["SYSTEMROOT"]) / "System32/cmd.exe"
    if route == "PackagePath":
        powershell = cmd.parent / "WindowsPowerShell/v1.0/powershell.exe"
        return run([powershell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "RemoteSigned",
                    "-File", root / CURRENT / "install.ps1",
                    "-PackagePath", root / f"ResolveWheel-{version}-Windows-x64.zip"], root, env)
    # Historical wrappers need a clean Windows PowerShell environment. New
    # wrappers must work even with an unrelated inherited module path.
    if version == CURRENT:
        env = dict(env, PSMODULEPATH=str(Path(env["TEMP"]) / "PowerShell 7/Modules"))
    return run([cmd, "/d", "/c", "安装轮盘.cmd"], root / version, env)


def check_reader(app, env, step):
    # main() also returns 0 on a configuration error, so check the report.
    report = run([app / "ResolveWheel.exe", "--check"], app, env)
    if " commands | " not in report or not report.strip().endswith("| 1 layouts"):
        path = app / "wheel.log"
        log = path.read_text(encoding="utf-8", errors="replace") if path.exists() else "(no log)"
        raise AssertionError(f"{step} failed --check\nReport: {report!r}\nLog: {log}")


def exercise(root, old, hashes):
    user = root / ("测试用户 " + old)
    env = isolated_environment(user)
    app = Path(env["LOCALAPPDATA"]) / "ResolveWheel"
    scripts = Path(env["APPDATA"]) / "Blackmagic Design/DaVinci Resolve/Support/Fusion/Scripts"
    destinations = {
        "wheel": app / "ResolveWheel.exe",
        "bridge": app / "bridge/resolve.py",
        "start": scripts / "Utility/ResolveWheel Start.py",
        "options": scripts / "Utility/ResolveWheel Settings.py",
        "startup": scripts / "ResolveWheel.scriptlib",
        "templates": app / "bridge/templates.py",
        "insert": app / "bridge/insert.py",
    }
    receipt = app / "install.manifest.json"
    config = app / "settings.json"
    files = {
        config: settings(old, 231),
        app / "keyboard.txt": b"markMarkerAdd := M\ncontrolPlayToggle := Space\n",
        app / "wheel.log": b"previous log\n",
        app / "effects.json": b"[]",
        scripts / "Utility/用户文件.txt": b"user data",
    }
    for path, content in files.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)

    backups = {}

    def check_user_files():
        for path, content in files.items():
            require(path.read_bytes() == content, f"User file changed: {path}")
        for name in ("settings.json", "keyboard.txt"):
            found = {p.parent: p.read_bytes() for p in (app / "backups").glob("*/" + name)}
            expected = {p: snapshot[name] for p, snapshot in backups.items()}
            require(found == expected, f"Unexpected or changed {name} backups: {list(found)}")

    steps = [(old, "cmd"), (CURRENT, "cmd"), (CURRENT, "cmd"),
             (old, "cmd"), (CURRENT, "cmd"),
             (old, "PackagePath"), (CURRENT, "cmd")]
    previous = None
    for index, (version, route) in enumerate(steps, 1):
        modern = route == "PackagePath" or release(version) >= INSTALLER
        backup = modern and version != previous
        if backup:
            # Keep snapshots distinguishable even if all transfers happen quickly.
            files[config] = settings(old, 231 + len(backups))
            config.write_bytes(files[config])
        step = f"{old} / step {index}: install {version} ({route})"
        print(f"  {step}", flush=True)
        output = install(root, env, version, route)
        require(receipt.is_file(), f"{step} did not write {receipt}\n{output}")
        record = json.loads(receipt.read_text(encoding="utf-8-sig"))
        require(record["product"] == "ResolveWheel/windows-v1", "Unexpected product")
        if modern:
            require(record.get("version") == version, f"Expected {version}, got {record.get('version')}")
        expected = hashes[version]
        actual = {k: v.lower() for k, v in record["hashes"].items()}
        require(actual == expected, f"{step} receipt mismatch\nExpected {expected}\nFound {actual}\n{output}")
        for key, digest in expected.items():
            path = destinations[key]
            require(hashlib.sha256(path.read_bytes()).hexdigest() == digest, f"Wrong file: {path}")
        if modern:
            for key in destinations.keys() - expected.keys():
                require(not destinations[key].exists(), f"{step} left a newer file: {destinations[key]}")
        if backup:
            added = {p.parent for p in (app / "backups").glob("*/settings.json")} - backups.keys()
            require(len(added) == 1, f"{step} expected one new settings backup, found {added}\n{output}")
            backups[added.pop()] = {name: files[app / name] for name in ("settings.json", "keyboard.txt")}
        check_user_files()
        check_reader(app, env, step)
        check_user_files()
        previous = version

    cmd = Path(env["SYSTEMROOT"]) / "System32/cmd.exe"
    polluted = dict(env, PSMODULEPATH=str(user / "PowerShell 7/Modules"))
    run([cmd, "/d", "/c", "卸载轮盘.cmd"], root / CURRENT, polluted, b"Y\r\n")
    for path in (receipt, app / "install.modules.sha256", *destinations.values()):
        require(not path.exists(), f"Uninstall left {path}")
    check_user_files()
    print(f"PASS {old}: {len(steps)} installs, {len(backups)} backups, uninstall", flush=True)


def exercise_conversion(root, old, hashes, edited):
    case = old + (" edited" if edited else " unchanged")
    env = isolated_environment(root / ("新版配置 " + case))
    app = Path(env["LOCALAPPDATA"]) / "ResolveWheel"
    path = app / "settings.json"
    keyboard = app / "keyboard.txt"
    keys = b"markMarkerAdd := Ctrl+M\ncontrolPlayToggle := Space\n"

    def switch(version):
        print(f"  {case} / install {version}", flush=True)
        output = install(root, env, version, "cmd" if version == CURRENT else "PackagePath")
        record = json.loads((app / "install.manifest.json").read_text(encoding="utf-8-sig"))
        image = hashlib.sha256((app / "ResolveWheel.exe").read_bytes()).hexdigest()
        require(record.get("version") == version and image == hashes[version]["wheel"],
                f"{case} failed to switch to {version}\n{output}")

    switch(CURRENT)
    config = json.loads(settings(CURRENT, 237))
    script = "script:example.py:" + "a" * 64
    config.update(trusted_scripts=[script], disabled_mouse_pages=["color"], trigger="Ctrl+F6")
    config["layouts"]["common"][3:6] = [
        "effect:ofx:Resolve FX/Resolve FX 模糊/高斯模糊", "template:dissolve:start:right:24", script,
    ]
    config["aliases"]["common"][2:6] = ["素材路径", "柔焦", "片头叠化", "自定义脚本"]
    original = (json.dumps(config, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
    path.write_bytes(original)
    keyboard.write_bytes(keys)
    check_reader(app, env, case + " original")

    switch(old)
    check_reader(app, env, case + " downgraded")
    expected = json.loads(original)
    if release(old) >= THEMES:
        require(path.read_bytes() == original, f"{case} rewrote compatible settings")
    else:
        del expected["theme"]
    if release(old) < TEXT:
        del expected["aliases"], expected["snippets"]
    for slot, since in enumerate((TEXT, EFFECTS, TEMPLATES), start=2):
        if release(old) >= since:
            continue
        expected["layouts"]["common"][slot] = ""
        if "aliases" in expected:
            expected["aliases"]["common"][slot] = ""
    actual = json.loads(path.read_bytes())
    require(actual == expected, f"{case} converted settings\nExpected {expected}\nFound {actual}")
    backups = list((app / "backups").glob("*/settings.json"))
    require(len(backups) == 1, f"{case} expected one original backup, got {backups}")
    saved = backups[0]

    def check_original():
        require(saved.read_bytes() == original, f"{case} changed original backup {saved}")
        require(keyboard.read_bytes() == keys and saved.with_name("keyboard.txt").read_bytes() == keys,
                f"{case} changed keyboard bindings or backup")

    check_original()
    if edited:
        expected["radius"] = 265
        path.write_bytes(json.dumps(expected, ensure_ascii=False, indent=2).encode("utf-8"))
        check_reader(app, env, case + " after edit")
    switch(CURRENT)
    check_reader(app, env, case + " upgraded")
    check_original()
    if edited:
        actual = json.loads(path.read_bytes())
        require(actual == expected, f"{case} lost user edits\nExpected {expected}\nFound {actual}")
    else:
        require(path.read_bytes() == original, f"{case} did not restore byte-identical settings")
    print(f"PASS {case}: {CURRENT} -> {old} -> {CURRENT}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path, help=f"Trusted {CURRENT} release ZIP")
    parser.add_argument("--only", choices=HISTORY, help="Run one historical version")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Windows is required")
    require(CURRENT not in HISTORY, "A new Cargo release version is required")
    versions = [args.only] if args.only else list(HISTORY)
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="覆盖 测试-", dir=target) as folder:
        root = Path(folder)
        hashes = {CURRENT: extract(args.package, CURRENT, root / CURRENT)}
        for version in versions:
            package = ROOT / "dist" / f"ResolveWheel-{version}-Windows-x64.zip"
            if not package.exists():
                package = package.parent / "测试版" / package.name
            hashes[version] = extract(package, version, root / version)
        conversions = versions if args.only else ["0.1.0", "0.2.1", "0.3.0", "0.4.0", "0.4.7", "0.4.8"]
        with ThreadPoolExecutor(max_workers=3) as pool:
            jobs = [pool.submit(exercise, root, v, hashes) for v in versions]
            jobs.extend(pool.submit(exercise_conversion, root, v, hashes, False) for v in conversions)
            # Keep both last-legacy and first-theme edits covered.
            for v in conversions:
                if args.only or v in ("0.4.7", "0.4.8"):
                    jobs.append(pool.submit(exercise_conversion, root, v, hashes, True))
            for job in as_completed(jobs):
                job.result()
    print(f"Passed {len(versions)} historical release(s), {len(jobs) - len(versions)} conversion test(s).")


if __name__ == "__main__":
    main()
