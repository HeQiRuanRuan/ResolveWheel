"""Exercise a trusted ResolveWheel build with the Python MCP SDK on Windows.

    python -I -B -X utf8 verification/mcp_client_smoke.py <EXE>

Tested with mcp 1.26.0. Only a temporary copy receives --mcp and the install
event. No client registration, real wheel settings or running Resolve required.
Both write tools are called only with nonexistent preview IDs.
"""
import argparse
import asyncio
import ctypes
from ctypes import wintypes
from datetime import timedelta
import hashlib
from importlib.metadata import version
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from jsonschema import Draft202012Validator
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client
from mcp.shared.exceptions import McpError
from referencing import Registry


PLAY = "key:controlPlayToggle"
MARK = "key:markMarkerAdd"
WRITES = {"wheel_apply_changes", "wheel_restore_backup"}
TOOLS = WRITES | {"wheel_get_summary", "wheel_list_actions", "wheel_get_layout",
                  "wheel_preview_assignment", "wheel_preview_changes",
                  "wheel_list_backups", "wheel_preview_restore"}
PRIVATE = "fixture_private"


def fixtures(root):
    # The SDK merges env into its default Windows environment. Override every
    # location used by ResolveWheel, including the optional scripting paths.
    env = {"SYSTEMROOT": os.environ["SYSTEMROOT"], "PATH": str(Path(os.environ["SYSTEMROOT"]) / "System32")}
    for key in ("LOCALAPPDATA", "APPDATA", "PROGRAMDATA", "PROGRAMFILES", "USERPROFILE", "TEMP", "TMP"):
        path = root / key
        path.mkdir()
        env[key] = str(path)
    app = root / "LOCALAPPDATA" / "ResolveWheel"
    app.mkdir()
    (app / "keyboard.txt").write_text("controlPlayToggle := Space\nmarkMarkerAdd := M\n", encoding="utf-8")
    # Synthetic private slots only. No script file, trust grant or action dispatch.
    text, script = f"text:{PRIVATE}", f"script:{PRIVATE}.py"
    settings = {
        "version": 1, "preview": True, "trusted_scripts": [],
        "snippets": {text: {"name": PRIVATE, "value": PRIVATE + "_content"}},
        "aliases": {"edit": [PRIVATE + "_alias"] + [""] * 23},
        "layouts": {"common": [""] * 24, "edit": [PLAY, text, script] + [""] * 21},
    }
    (app / "settings.json").write_text(json.dumps(settings), encoding="utf-8")
    return env, app


async def exercise(client):
    hello = await client.initialize()
    assert hello.capabilities.tools is not None
    await client.send_ping()
    tools = (await client.list_tools()).tools
    assert len(tools) == len(TOOLS) and {tool.name for tool in tools} == TOOLS
    validators = {}
    for tool in tools:
        assert tool.inputSchema["type"] == "object"
        assert tool.annotations.readOnlyHint is (tool.name not in WRITES), tool.name
        Draft202012Validator.check_schema(tool.inputSchema)
        validators[tool.name] = Draft202012Validator(tool.inputSchema, registry=Registry())

    async def call(name, **args):
        validators[name].validate(args)
        result = await client.call_tool(name, args)
        assert not result.isError and isinstance(result.structuredContent, dict), name
        assert any(block.type == "text" and json.loads(block.text) == result.structuredContent
                   for block in result.content), name
        assert PRIVATE not in result.model_dump_json(), name
        return result.structuredContent

    async def missing_id(name, **args):
        validators[name].validate(args)
        try:
            result = await client.call_tool(name, args)
        except McpError as exc:
            assert exc.error.code == -32602 and PRIVATE not in str(exc), name
        else:
            assert result.isError and result.structuredContent is None, name
            assert PRIVATE not in result.model_dump_json(), name

    summary = await call("wheel_get_summary")
    pages = {item["page"]: item["inherited"] for item in summary["pages"]}
    assert pages["edit"] is False and pages["cut"] is True
    actions = await call("wheel_list_actions", page="edit", query="markMarkerAdd", offset=0, limit=10)
    assert actions["offset"] == 0 and 0 < len(actions["actions"]) <= min(10, actions["total"])
    assert any(a["id"] == MARK and a["label"] and a["source"] and a["bound"] for a in actions["actions"])
    before = await call("wheel_get_layout", page="edit")
    assert before["page"] == "edit" and before["inherited"] is False
    assert [item["slot"] for item in before["slots"]] == list(range(1, 25))
    assert before["slots"][0]["actionId"] == PLAY and before["slots"][0]["hasAlias"]
    assert all(item["actionId"] is None and item["redacted"] for item in before["slots"][1:3])
    args = {"page": "edit", "slot": 1, "actionId": MARK}
    for invalid in (0, 25, True):
        assert not validators["wheel_preview_assignment"].is_valid(dict(args, slot=invalid))
    preview = await call("wheel_preview_assignment", **args)
    assert re.fullmatch("[0-9a-f]{48}", preview["previewId"])
    assert preview["previewOnly"] is True and preview["page"] == "edit" and preview["slot"] == 1
    assert preview["before"]["slot"] == preview["after"]["slot"] == 1
    assert preview["before"]["actionId"] == PLAY and preview["after"]["actionId"] == MARK
    assert preview["before"]["hasAlias"] and not preview["after"]["hasAlias"]

    changes = [dict(page="edit", slot=1, alias=PRIVATE + "_renamed"),
               dict(page="edit", slot=24, actionId=MARK, alias=PRIVATE + "_assigned")]
    validator = validators["wheel_preview_changes"]
    for invalid in ([], changes * 13, [dict(args, slot=0)], [dict(args, write=True)]):
        assert not validator.is_valid({"changes": invalid})
    batch = await call("wheel_preview_changes", changes=changes)
    assert re.fullmatch("[0-9a-f]{48}", batch["previewId"])
    assert batch["previewId"] != preview["previewId"]
    assert len(batch["changes"]) == 2
    rows = {row["after"]["slot"]: row for row in batch["changes"]}
    assert rows[1]["aliasChanged"] and rows[1]["after"]["actionId"] == PLAY
    assert rows[24]["after"]["hasAlias"] and rows[24]["after"]["actionId"] == MARK
    noop = await call("wheel_preview_changes", changes=[dict(args, actionId=PLAY)])
    assert noop["previewId"] is None
    assert await call("wheel_get_layout", page="edit") == before
    assert (await call("wheel_list_backups"))["backups"] == []
    await missing_id("wheel_preview_restore", backupId="0" * 64)
    for name in WRITES:
        assert not validators[name].is_valid({"previewId": "0" * 48})
        await missing_id(name, previewId="0" * 48, confirm=True)
    assert await call("wheel_get_layout", page="edit") == before
    assert (await call("wheel_list_backups"))["backups"] == []
    print(f"PASS Python MCP {version('mcp')} / {hello.protocolVersion}, nine tools, previews and rejected writes")
    return hello.protocolVersion


def signal_fixture(root):
    # Derive the event only from the fresh directory created by this test,
    # never from the path passed on the command line. Never set an existing event.
    folder = (root / "轮盘 副本").resolve(strict=True)
    if folder.parent != root or folder.name != "轮盘 副本":
        raise AssertionError("Expected a private copy under the temporary directory")
    normalized = str(folder).translate(str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz"))
    name = "Local\\ResolveWheel.Install." + hashlib.sha256(normalized.encode("utf-8")).hexdigest()
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateEventW.argtypes = (ctypes.c_void_p, wintypes.BOOL, wintypes.BOOL, wintypes.LPCWSTR)
    kernel.CreateEventW.restype = wintypes.HANDLE
    kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
    # Initial state applies only to a new event. Keep the handle open until exit.
    ctypes.set_last_error(0)
    handle = kernel.CreateEventW(None, True, True, name)
    error = ctypes.get_last_error()
    if not handle:
        raise ctypes.WinError(error)
    if error == 183:  # ERROR_ALREADY_EXISTS
        kernel.CloseHandle(handle)
        raise AssertionError("Unexpected existing installer event")
    return kernel, handle


async def check_idle_shutdown(root, exe, env, protocol):
    # Keep stdin open. SDK cleanup would otherwise close the pipe and could
    # terminate a stalled process, obscuring whether the event worked.
    child = await asyncio.create_subprocess_exec(
        exe, "--mcp", cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        async def request(method, **fields):
            message = {"jsonrpc": "2.0", "method": method, **fields}
            child.stdin.write((json.dumps(message) + "\n").encode("utf-8"))
            await child.stdin.drain()
            if "id" in fields:
                reply = json.loads(await asyncio.wait_for(child.stdout.readline(), 8))
                assert reply["id"] == fields["id"] and "result" in reply

        await request("initialize", id=1, params={
            "protocolVersion": protocol, "capabilities": {}, "clientInfo": {"name": "idle-test", "version": "1"}})
        await request("notifications/initialized")
        await request("ping", id=2)
        await asyncio.sleep(0.35)
        assert child.returncode is None
        kernel, handle = signal_fixture(root)
        try:
            status = await asyncio.wait_for(child.wait(), 5)
            assert status == 0, status
        finally:
            kernel.CloseHandle(handle)
    finally:
        child.stdin.close()
        if child.returncode is None:
            child.kill()
            await child.wait()
    print("PASS idle MCP process exited on its private install event with stdin open")


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    original = parser.parse_args().exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="ResolveWheel MCP ") as tmp:
        root = Path(tmp).resolve(strict=True)
        exe = root / "轮盘 副本" / "ResolveWheel.exe"
        exe.parent.mkdir()
        shutil.copyfile(original, exe)
        env, app = fixtures(root)
        before = {p.name: p.read_bytes() for p in app.iterdir()}
        params = StdioServerParameters(command=str(exe), args=["--mcp"], env=env, cwd=root)
        async with stdio_client(params) as (reader, writer):
            async with ClientSession(reader, writer, read_timeout_seconds=timedelta(seconds=8)) as client:
                protocol = await exercise(client)
        await check_idle_shutdown(root, exe, env, protocol)
        assert {p.name: p.read_bytes() for p in app.iterdir()} == before
        print("PASS configuration and keyboard fixtures unchanged")


if __name__ == "__main__":
    asyncio.run(main())
