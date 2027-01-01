"""Offline Windows stdio integration tests for a local ResolveWheel build.

python -I -B -S verification/test_mcp.py target/debug/ResolveWheel.exe

The only program launched is a disposable copy of the supplied build, with --mcp.
No current preview is ever submitted with a valid confirmation.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import queue
import shutil
import subprocess
import tempfile
import threading
import unittest


ROOT = Path(__file__).resolve().parents[1]
PROTOCOL = "2025-11-25"
PAGES = {"common", "media", "photo", "cut", "edit", "fusion", "color", "fairlight", "deliver"}
WRITES = {"wheel_apply_changes", "wheel_restore_backup"}
TOOLS = WRITES | {"wheel_list_actions", "wheel_get_layout", "wheel_get_summary",
                  "wheel_preview_assignment", "wheel_preview_changes",
                  "wheel_list_backups", "wheel_preview_restore"}
MARK = "key:markMarkerAdd"
PLAY = "key:controlPlayToggle"
BLUR = "Resolve FX/Resolve FX 模糊/高斯模糊"
EXE = None


def encode(value):
    return (json.dumps(value, ensure_ascii=False) + "\n").encode("utf-8")


def snapshot(root):
    # Include timestamps to catch a rewrite even when it preserves the bytes.
    return {p.relative_to(root): (p.stat().st_mtime_ns, hashlib.sha256(p.read_bytes()).hexdigest())
            if p.is_file() else None for p in root.rglob("*")}


class StdioTests(unittest.TestCase):
    def setUp(self):
        if EXE is None:
            self.skipTest("Run test_mcp.py with the path to a Windows build")
        target = ROOT / "target"
        target.mkdir(exist_ok=True)
        temporary = tempfile.TemporaryDirectory(prefix="本机 测试 RW_PRIVATE_ROOT-", dir=target)
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.env = os.environ.copy()
        for key in ("LOCALAPPDATA", "APPDATA", "PROGRAMDATA", "PROGRAMFILES", "USERPROFILE", "TEMP", "TMP"):
            folder = self.root / key
            folder.mkdir()
            self.env[key] = str(folder)
        self.exe = self.root / "ResolveWheel.exe"
        shutil.copyfile(EXE, self.exe)
        self.app = self.root / "LOCALAPPDATA/ResolveWheel"
        self.app.mkdir()
        (self.app / "keyboard.txt").write_bytes(
            b"markMarkerAdd := M\ncontrolPlayToggle := Space\nnodesAddSerial := Alt+S\n"
            b"editSearchInEffects := Shift+Space\neditUndo := Ctrl+Z\n")
        (self.app / "effects.json").write_bytes(encode([
            dict(category="ofx", id=BLUR, name="高斯模糊", media=["video", "photo"])
        ]))
        (self.app / "templates.json").write_bytes(encode([
            dict(category="title", id="title_text_plus", name="Text+", value="Text+", group="标题",
                 method="fusion_title", detail="RW_PRIVATE_DETAIL", origin="内置", third_party=False)
        ]))
        scripts = self.root / "APPDATA/Blackmagic Design/DaVinci Resolve/Support/Fusion/Scripts/Utility"
        scripts.mkdir(parents=True)
        file = scripts / "RW_PRIVATE_SCRIPT.py"
        file.write_bytes(b"# RW_PRIVATE_BODY\n")
        digest = hashlib.sha256(str(file).encode() + b"\0" + file.read_bytes()).hexdigest()
        self.script = f"script:{file.name}:{digest}"
        self.text = "text:RW_PRIVATE_ID"
        self.hidden = ("RW_PRIVATE_", digest)
        slots = [PLAY, self.script, self.text] + [""] * 21
        config = dict(version=1, mouse=True, keyboard=True, trigger="F2", hold=False, preview=False,
                      radius=200, threshold=12, disabled_mouse_pages=[], trusted_scripts=[self.script],
                      layouts={"common": slots, "color": [MARK] + [""] * 23},
                      aliases={"common": ["RW_PRIVATE_ALIAS", "RW_PRIVATE_CODE", "RW_PRIVATE_NAME"] + [""] * 21},
                      snippets={self.text: dict(name="RW_PRIVATE_LABEL", value=r"F:\RW_PRIVATE_VALUE\剪辑")})
        self.settings = self.app / "settings.json"
        self.settings.write_bytes(encode(config))
        self.counter = 0

    def start(self):
        self.before = snapshot(self.root)
        self.proc = subprocess.Popen([self.exe, "--mcp"], env=self.env, cwd=self.root,
                                     creationflags=subprocess.CREATE_NO_WINDOW,
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.lines = queue.Queue()
        self.errors = []

        def read_stdout():
            for line in self.proc.stdout:
                self.lines.put(line)
            self.lines.put(None)

        self.readers = [threading.Thread(target=read_stdout, daemon=True),
                        threading.Thread(target=lambda: self.errors.append(self.proc.stderr.read()), daemon=True)]
        self.addCleanup(self.stop)
        for reader in self.readers:
            reader.start()

    def stop(self):
        proc = self.proc
        if proc is None:
            return  # A cross-process test already closed this session.
        try:
            try:
                proc.stdin.close()
            except BrokenPipeError:
                pass  # Preserve the original early-exit failure and collect stderr below.
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5)
                self.fail("The test server did not exit after stdin EOF")
            for reader in self.readers:
                reader.join(timeout=2)
                self.assertFalse(reader.is_alive(), "A stdio stream remained open")
            diagnostic = b"".join(self.errors).decode("utf-8", errors="replace")
            self.assert_private(diagnostic)
            self.assertEqual(proc.returncode, 0, diagnostic)
            if not self.lines.empty():
                self.assertIsNone(self.lines.get_nowait(), "Unexpected extra stdout or notification reply")
            self.assertEqual(snapshot(self.root), self.before, "MCP modified a file or created a directory")
        finally:
            proc.stdout.close()
            proc.stderr.close()
            self.proc = None

    def assert_private(self, text):
        for marker in self.hidden:
            self.assertNotIn(marker, text)

    def send(self, packet):
        self.proc.stdin.write(encode({"jsonrpc": "2.0", **packet}))
        self.proc.stdin.flush()

    def rpc(self, method, params=None, *, request_id=None):
        self.counter += 1
        ident = self.counter if request_id is None else request_id
        packet = dict(id=ident, method=method)
        if params is not None:
            packet["params"] = params
        self.send(packet)
        try:
            line = self.lines.get(timeout=8)
        except queue.Empty:
            self.fail(f"No flushed response to {method} id={ident}")
        self.assertIsNotNone(line, f"Early EOF while waiting for {method}")
        self.assertTrue(line.endswith(b"\n"))
        reply = json.loads(line.decode("utf-8"))
        self.assert_private(json.dumps(reply, ensure_ascii=False))
        self.assertEqual(reply["jsonrpc"], "2.0")
        self.assertEqual(reply["id"], ident)
        self.assertNotEqual("error" in reply, "result" in reply)
        return reply

    def initialize(self, protocol=PROTOCOL):
        reply = self.rpc("initialize", dict(protocolVersion=protocol, capabilities={},
                                             clientInfo=dict(name="wheel-offline-test", version="1.0")),
                         request_id="握手")
        result = reply["result"]
        self.assertEqual(result["protocolVersion"], protocol)
        self.assertIn("tools", result["capabilities"])
        self.assertTrue(result["serverInfo"]["name"])
        self.assertTrue(result["serverInfo"]["version"])
        self.send({"method": "notifications/initialized"})

    def call(self, name, **arguments):
        reply = self.rpc("tools/call", dict(name=name, arguments=arguments))
        result = reply["result"]
        self.assertFalse(result.get("isError", False), result)
        item = result["content"][0]
        self.assertEqual(item["type"], "text")
        self.assertEqual(json.loads(item["text"]), result["structuredContent"])
        return result["structuredContent"]

    def assert_rejected(self, name, **arguments):
        reply = self.rpc("tools/call", dict(name=name, arguments=arguments))
        if "error" in reply:
            self.assertEqual(reply["error"]["code"], -32602)
        else:
            self.assertIs(reply["result"]["isError"], True)
            self.assertNotIn("structuredContent", reply["result"])

    def preview_id(self, result):
        ident = result["previewId"]
        self.assertRegex(ident, r"^[0-9a-f]{48}\Z")
        return ident

    def test_initialize_and_discover(self):
        self.start()
        self.assertIn("error", self.rpc("tools/list"))
        self.assertIn("error", self.rpc("tools/call", dict(name="wheel_get_summary", arguments={})))
        self.initialize()
        self.assertEqual(self.rpc("ping")["result"], {})
        tools = self.rpc("tools/list")["result"]["tools"]
        self.assertCountEqual([tool["name"] for tool in tools], TOOLS)
        for tool in tools:
            self.assertEqual(tool["inputSchema"]["type"], "object")
            self.assertIs(tool["inputSchema"]["additionalProperties"], False)
            self.assertIs(tool["annotations"]["readOnlyHint"], tool["name"] not in WRITES)

    def test_older_protocol_and_missing_settings(self):
        self.settings.unlink()
        self.start()
        self.initialize("2025-06-18")
        layout = self.call("wheel_get_layout", page="edit")
        self.assertFalse(layout["inherited"])
        self.assertEqual(len(layout["slots"]), 24)
        self.assertEqual(layout["slots"][0]["actionId"], PLAY)
        self.assertEqual(layout["slots"][1]["actionId"], MARK)
        self.assertFalse(self.settings.exists())

    def assert_bad_settings(self, data):
        self.settings.write_bytes(data)
        self.start()
        self.initialize()
        for name, args in [("wheel_get_summary", {}), ("wheel_get_layout", {"page": "edit"})]:
            failure = self.rpc("tools/call", dict(name=name, arguments=args))
            self.assertIs(failure["result"]["isError"], True)
            self.assertNotIn("structuredContent", failure["result"])
        self.assertEqual(self.rpc("ping")["result"], {})

    def test_invalid_settings_are_left_untouched(self):
        self.assert_bad_settings(encode({"RW_PRIVATE_UNRECOGNIZED": True}))

    def test_truncated_settings_are_left_untouched(self):
        self.assert_bad_settings(b'{"trigger":"RW_PRIVATE_BROKEN')

    def test_summary_and_private_slots(self):
        self.start()
        self.initialize()
        pages = self.call("wheel_get_summary")["pages"]
        self.assertCountEqual([p["page"] for p in pages], PAGES)
        for page in pages:
            self.assertEqual(page["inherited"], page["page"] not in ("common", "color"))
        layout = self.call("wheel_get_layout", page="edit")
        self.assertEqual(layout["page"], "edit")
        self.assertTrue(layout["inherited"])
        slots = layout["slots"]
        self.assertEqual([s["slot"] for s in slots], list(range(1, 25)))
        self.assertEqual(slots[0]["actionId"], PLAY)
        for slot in slots[1:3]:
            self.assertIsNone(slot["actionId"])
            self.assertIs(slot["redacted"], True)
        own = self.call("wheel_get_layout", page="color")
        self.assertFalse(own["inherited"])
        self.assertEqual(own["slots"][0]["actionId"], MARK)

    def test_action_pagination_and_offline_search(self):
        self.start()
        self.initialize()
        first = self.call("wheel_list_actions", page="edit", limit=2)
        second = self.call("wheel_list_actions", page="edit", limit=1, offset=1)
        self.assertGreaterEqual(first["total"], 2)
        self.assertEqual(first["total"], second["total"])
        self.assertEqual((first["offset"], second["offset"]), (0, 1))
        self.assertEqual(len(first["actions"]), 2)
        self.assertEqual(second["actions"], first["actions"][1:])
        for query, expected in [("markMarkerAdd", MARK), ("高斯", "effect:ofx:" + BLUR),
                                ("Text+", "template:title_text_plus")]:
            with self.subTest(query=query):
                matches = self.call("wheel_list_actions", page="edit", query=query)["actions"]
                item = next((a for a in matches if a["id"] == expected), None)
                self.assertIsNotNone(item, matches)
                self.assertTrue(item["label"] and item["source"])
                if expected == MARK:
                    self.assertIs(item["bound"], True)
        self.assertEqual(self.call("wheel_list_actions", query="RW_PRIVATE_")["total"], 0)

    def test_previews_are_independent(self):
        self.start()
        self.initialize()
        baseline = self.call("wheel_get_layout", page="edit")
        for slot in (1, 8, 9, 24, 1):
            change = self.call("wheel_preview_assignment", page="edit", slot=slot, actionId=MARK)
            self.preview_id(change)
            self.assertIs(change["previewOnly"], True)
            self.assertIs(change["wouldCreateLayout"], True)
            self.assertEqual(change["affectedPages"], ["edit"])
            self.assertEqual((change["page"], change["slot"]), ("edit", slot))
            self.assertEqual(change["before"]["actionId"], baseline["slots"][slot - 1]["actionId"])
            self.assertEqual(change["after"]["actionId"], MARK)
        clear = self.call("wheel_preview_assignment", page="edit", slot=1, actionId="")
        self.assertEqual(clear["before"]["actionId"], PLAY)
        self.assertIs(clear["before"]["hasAlias"], True)
        self.assertIs(clear["after"]["hasAlias"], False)
        self.assertIn(clear["after"]["actionId"], (None, ""))
        self.assertEqual(self.call("wheel_get_layout", page="edit")["slots"], baseline["slots"])

    def test_transition_preserves_options_and_uses_editor_defaults(self):
        transition = "template:dissolve"
        configured = transition + ":start:right:24"
        (self.app / "templates.json").write_bytes(encode([
            dict(category="transition", id="dissolve", name="叠化", value="Dissolve", group="转场",
                 method="simple_transition", detail="RW_PRIVATE_DETAIL", origin="内置", third_party=False)
        ]))
        cfg = json.loads(self.settings.read_bytes())
        cfg["layouts"]["common"][0] = configured
        self.settings.write_bytes(encode(cfg))
        self.start()
        self.initialize()
        same = self.call("wheel_preview_assignment", page="common", slot=1, actionId=transition)
        self.assertEqual(same["after"], same["before"])
        self.assertEqual(same["after"]["actionId"], configured)
        self.assertTrue(same["after"]["hasAlias"])
        self.assertEqual(same["affectedPages"], [])
        self.assertIsNone(same["previewId"])
        new = self.call("wheel_preview_assignment", page="edit", slot=8, actionId=transition)
        self.assertEqual(new["after"]["actionId"], transition + ":end:center:0")
        self.assertIsNone(new["after"]["bound"])
        self.assertTrue(new["wouldCreateLayout"])

    def test_legacy_template_and_missing_search_binding(self):
        template = "template:title_text_plus"
        cfg = json.loads(self.settings.read_bytes())
        cfg["layouts"]["common"][0] = template
        self.settings.write_bytes(encode(cfg))
        cache = self.app / "templates.json"
        items = json.loads(cache.read_bytes())
        items[0].update(id="search_title_text_plus", method="search")
        cache.write_bytes(encode(items))
        (self.app / "keyboard.txt").write_bytes(b"markMarkerAdd := M\n")
        self.start()
        self.initialize()
        stored = self.call("wheel_get_layout", page="edit")["slots"][0]
        self.assertFalse(stored["redacted"])
        self.assertEqual((stored["actionId"], stored["label"]), (template, "Text+"))
        self.assertIs(stored["bound"], False)
        item, = self.call("wheel_list_actions", page="edit", query="Text+")["actions"]
        self.assertEqual(item["id"], "template:search_title_text_plus")
        self.assertIs(item["bound"], False)
        change = self.call("wheel_preview_assignment", page="edit", slot=8, actionId=item["id"])
        self.assertIs(change["after"]["bound"], False)

    def test_batch_preview_keeps_aliases_private_and_uses_one_snapshot(self):
        self.start()
        self.initialize()
        original = {p: self.call("wheel_get_layout", page=p) for p in ("common", "edit", "color")}
        batch = self.call("wheel_preview_changes", changes=[
            dict(page="edit", slot=1, alias="RW_PRIVATE_新名称"),
            dict(page="edit", slot=24, actionId=MARK, alias="RW_PRIVATE_添加"),
            dict(page="color", slot=8, actionId=PLAY),
        ])
        self.preview_id(batch)
        self.assertEqual(len(batch["changes"]), 3)
        rows = {item["after"]["slot"]: item for item in batch["changes"]}
        self.assertEqual(set(rows), {1, 8, 24})
        renamed = rows[1]
        self.assertEqual(renamed["before"]["actionId"], PLAY)
        self.assertEqual(renamed["after"]["actionId"], PLAY)
        self.assertTrue(renamed["before"]["hasAlias"] and renamed["after"]["hasAlias"])
        self.assertIs(renamed["aliasChanged"], True)
        self.assertEqual(rows[24]["after"]["actionId"], MARK)
        self.assertIs(rows[24]["after"]["hasAlias"], True)
        self.assertIs(rows[24]["aliasChanged"], True)
        self.assertEqual(rows[8]["after"]["actionId"], PLAY)
        self.assertIs(rows[8]["after"]["hasAlias"], False)
        unchanged = self.call("wheel_preview_changes", changes=[dict(page="color", slot=1, actionId=MARK)])
        self.assertIsNone(unchanged["previewId"])
        for page, baseline in original.items():
            self.assertEqual(self.call("wheel_get_layout", page=page), baseline)

    def test_batch_limits_duplicates_and_malformed_edits(self):
        self.start()
        self.initialize()
        edits = [dict(page="color", slot=i, actionId=PLAY) for i in range(1, 25)]
        batch = self.call("wheel_preview_changes", changes=edits)
        self.preview_id(batch)
        self.assertEqual(len(batch["changes"]), 24)
        # Same slot number on two independent pages is allowed.
        other_page = dict(page="edit", slot=1, actionId=MARK)
        pair = self.call("wheel_preview_changes", changes=[edits[0], other_page])
        self.assertEqual(len(pair["changes"]), 2)
        invalid = [
            None, {}, [], [None], edits + [other_page], [edits[0], edits[0]],
            [edits[0], dict(page="color", slot=1, alias="RW_PRIVATE_DUPLICATE")],
            [dict(page="edit", slot=1)], [dict(page="edit", slot=8, alias="RW_PRIVATE_EMPTY")],
        ]
        for patch in (dict(page="unknown"), dict(slot=0), dict(slot=25), dict(slot=True),
                      dict(actionId=None), dict(actionId=self.text), dict(actionId=self.script),
                      dict(actionId="key:unknown"), dict(alias=True), dict(alias=None),
                      dict(alias="RW_PRIVATE_BAD\nNAME"), dict(alias="字" * 33), dict(write=True)):
            invalid.append([edits[0], {**edits[1], **patch}])
        for index, changes in enumerate(invalid):
            with self.subTest(case=index):
                self.assert_rejected("wheel_preview_changes", changes=changes)
        self.assert_rejected("wheel_preview_changes", changes=edits, confirm=True)
        self.assertEqual(self.call("wheel_get_layout", page="color")["slots"][0]["actionId"], MARK)

    def test_batch_inheritance_does_not_depend_on_input_order(self):
        self.start()
        self.initialize()
        edits = [dict(page="edit", slot=1, alias="RW_PRIVATE_EDIT"),
                 dict(page="common", slot=1, actionId=MARK)]
        for order in (edits, edits[::-1]):
            batch = self.call("wheel_preview_changes", changes=order)
            rows = {row["page"]: row for row in batch["changes"]}
            self.assertEqual(set(rows), {"common", "edit"})
            self.assertEqual(rows["edit"]["before"]["actionId"], PLAY)
            self.assertEqual(rows["edit"]["after"]["actionId"], MARK)
            self.assertTrue(rows["edit"]["wouldCreateLayout"] and rows["edit"]["after"]["hasAlias"])
            self.assertFalse(rows["common"]["after"]["hasAlias"])
            self.assertCountEqual(rows["common"]["affectedPages"], PAGES - {"color", "edit"})
        cleared = self.call("wheel_preview_changes", changes=[dict(page="common", slot=1, alias="")])
        item, = cleared["changes"]
        self.assertIs(item["aliasChanged"], True)
        self.assertIs(item["after"]["hasAlias"], False)
        self.assertEqual(item["after"]["actionId"], PLAY)
        self.assertTrue(self.call("wheel_get_layout", page="edit")["inherited"])

    def test_empty_backups_and_invalid_write_parameters(self):
        self.start()
        self.initialize()
        self.assertEqual(self.call("wheel_list_backups")["backups"], [])
        self.assert_rejected("wheel_list_backups", path="RW_PRIVATE_PATH")
        self.assert_rejected("wheel_preview_restore")
        for backup in (None, True, "RW_PRIVATE_PATH", "0" * 64):
            self.assert_rejected("wheel_preview_restore", backupId=backup)
        for name in WRITES:
            self.assert_rejected(name, confirm=True)
            self.assert_rejected(name, previewId="0" * 48)
            self.assert_rejected(name, previewId="0" * 48, confirm=False)
            self.assert_rejected(name, previewId="RW_PRIVATE_UNKNOWN", confirm=True)
            self.assert_rejected(name, previewId="0" * 48, confirm=True)
            self.assert_rejected(name, previewId="0" * 48, confirm=True, path="RW_PRIVATE_PATH")
        self.assertEqual(self.call("wheel_list_backups")["backups"], [])

    def test_unconfirmed_and_replaced_previews_are_rejected(self):
        self.start()
        self.initialize()
        for flags in ({}, {"confirm": False}, {"confirm": 1}, {"confirm": "true"}):
            preview = self.call("wheel_preview_assignment", page="color", slot=1, actionId=PLAY)
            self.assert_rejected("wheel_apply_changes", previewId=self.preview_id(preview), **flags)
        previous = self.preview_id(self.call("wheel_preview_assignment", page="color", slot=1, actionId=PLAY))
        latest = self.preview_id(self.call("wheel_preview_changes", changes=[
            dict(page="color", slot=8, actionId=MARK),
        ]))
        self.assertNotEqual(previous, latest)
        self.assert_rejected("wheel_apply_changes", previewId=previous, confirm=True)
        self.assertEqual(self.call("wheel_list_backups")["backups"], [])

    def test_preview_is_not_reusable_after_server_restart(self):
        self.start()
        self.initialize()
        old = self.preview_id(self.call("wheel_preview_assignment", page="color", slot=1, actionId=PLAY))
        self.stop()
        self.start()
        self.initialize()
        self.assert_rejected("wheel_apply_changes", previewId=old, confirm=True)
        self.assertEqual(self.call("wheel_get_layout", page="color")["slots"][0]["actionId"], MARK)

    def test_settings_change_invalidates_preview_before_confirmation_dialog(self):
        self.start()
        self.initialize()
        preview = self.preview_id(self.call("wheel_preview_changes", changes=[
            dict(page="color", slot=1, actionId=PLAY),
        ]))
        # Simulate a separate editor saving the same slot. Only this fixture's
        # expected state may change, never the snapshots of any other files.
        self.assertEqual(snapshot(self.root), self.before)
        config = json.loads(self.settings.read_bytes())
        config["layouts"]["color"][0] = "api:save"
        updated = encode(config)
        self.settings.write_bytes(updated)
        self.before[self.settings.relative_to(self.root)] = (
            self.settings.stat().st_mtime_ns, hashlib.sha256(updated).hexdigest())
        self.assertEqual(self.settings.read_bytes(), updated)
        self.assert_rejected("wheel_apply_changes", previewId=preview, confirm=True)
        self.assertEqual(self.call("wheel_get_layout", page="color")["slots"][0]["actionId"], "api:save")
        self.assertEqual(self.call("wheel_list_backups")["backups"], [])

    def test_errors_keep_the_session_usable(self):
        self.start()
        self.initialize()
        self.assertEqual(self.rpc("wheel/save")["error"]["code"], -32601)
        unknown = self.rpc("tools/call", dict(name="wheel_save", arguments={}))
        self.assertEqual(unknown["error"]["code"], -32602)
        valid = dict(page="edit", slot=1, actionId=MARK)
        invalid = [("wheel_get_layout", {}), ("wheel_get_layout", {"page": "unknown"}),
                   ("wheel_list_actions", {"limit": 0}), ("wheel_list_actions", {"limit": 101}),
                   ("wheel_list_actions", {"offset": -1})]
        for pair in (dict(slot=0), dict(slot=25), dict(slot=True), dict(write=True),
                     dict(actionId=self.text), dict(actionId=self.script), dict(actionId="key:unknown")):
            invalid.append(("wheel_preview_assignment", {**valid, **pair}))
        for name, arguments in invalid:
            with self.subTest(name=name, arguments=arguments):
                self.assert_rejected(name, **arguments)
        self.assertEqual(self.call("wheel_get_layout", page="edit")["slots"][0]["actionId"], PLAY)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path, help="Trusted ResolveWheel.exe build")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Windows is required")
    EXE = args.exe.resolve(strict=True)
    unittest.main(argv=[__file__], verbosity=2)
