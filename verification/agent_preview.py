"""独立内存预演。运行 python -I -B -S verification/agent_preview.py

不导入轮盘，不提供传输层。协议版本、配置和指针事件都是测试数据。
"""
import json
import unittest
from unittest.mock import patch


SLOTS = ("key:controlPlayToggle",) + ("",) * 23
ACTIONS = ("key:markMarkerAdd", "effect:ofx:Resolve FX/Resolve FX 模糊/高斯模糊")
TOOL = {
    "name": "wheel_preview_assignment",
    "description": "预览模拟剪辑页单个格子的改动，不写入设置",
    "inputSchema": {
        "type": "object", "additionalProperties": False,
        "required": ["page", "slot", "actionId"],
        "properties": {
            "page": {"type": "string", "enum": ["edit"]},
            "slot": {"type": "integer", "minimum": 1, "maximum": 24},
            "actionId": {"type": "string", "enum": list(ACTIONS)},
        },
    },
}


class MockRPC:
    state = "new"

    def receive(self, message):
        data = json.loads(message)
        method, params = data.get("method"), data.get("params", {})
        reply = {"jsonrpc": "2.0", "id": data.get("id")}

        def reject(code):
            return {**reply, "error": {"code": code, "message": "预演拒绝该请求"}}

        if data.get("jsonrpc") != "2.0" or not isinstance(params, dict):
            return reject(-32600)
        if method == "initialize" and self.state == "new":
            self.state = "initializing"
            result = {"protocolVersion": "mock-1", "capabilities": {"tools": {}},
                      "serverInfo": {"name": "offline-preview", "version": "demo"}}
        elif (method == "notifications/initialized" and self.state == "initializing"
              and "id" not in data):
            self.state = "ready"
            return None
        elif self.state != "ready":
            return reject(-32002)
        elif method == "tools/list":
            result = {"tools": [TOOL]}
        elif method == "tools/call":
            args = params.get("arguments")
            if (set(params) != {"name", "arguments"} or params["name"] != TOOL["name"]
                    or not isinstance(args, dict) or set(args) != {"page", "slot", "actionId"}
                    or args["page"] != "edit" or type(args["slot"]) is not int
                    or not 1 <= args["slot"] <= 24 or args["actionId"] not in ACTIONS):
                return reject(-32602)
            change = {"previewOnly": True, "slot": args["slot"],
                      "before": SLOTS[args["slot"] - 1], "after": args["actionId"]}
            result = {"content": [{"type": "text", "text": json.dumps(change)}]}
        else:
            return reject(-32601)
        return {**reply, "result": result}


# 模拟前台程序、进程、主窗口、工作区类型和页面。未调用任何系统接口。
RESOLVE = ("Resolve.exe", 42, 101, "workspace", "edit")
OTHER = ("other.exe", 11, 102, "workspace", "edit")


class TopGate:
    def __init__(self, foreground=RESOLVE, mode="drag", radius=200):
        self.radius = radius
        self.armed = False
        self.active = foreground == RESOLVE and mode in ("drag", "hold")

    def event(self, kind, x=0, y=0, foreground=RESOLVE):
        if not self.active:
            return None
        if foreground != RESOLVE or kind not in ("move", "release"):
            self.active = self.armed = False
            return None
        # x、y 相对于轮盘实际显示中心。试验区与外圈 1.27R 留有间隔。
        r = self.radius
        inside = abs(x) <= .40 * r and 1.35 * r <= -y <= 1.60 * r
        if kind == "move":
            self.armed = inside
            return None
        accept = self.armed and inside
        self.active = self.armed = False
        return "agent_preview" if accept else None


class OfflineTests(unittest.TestCase):
    def setUp(self):
        self.rpc = MockRPC()
        self.args = dict(page="edit", slot=1, actionId=ACTIONS[0])

    def send(self, method, **params):
        packet = dict(jsonrpc="2.0", method=method, params=params)
        if not method.startswith("notifications/"):
            packet["id"] = 1
        return self.rpc.receive(json.dumps(packet))

    def ready(self):
        result = self.send("initialize", protocolVersion="mock-1")["result"]
        self.assertIn("tools", result["capabilities"])
        self.assertIsNone(self.send("notifications/initialized"))

    def test_initialize_and_list(self):
        self.assertIn("error", self.send("tools/list"))
        self.ready()
        self.assertEqual(self.send("tools/list")["result"]["tools"], [TOOL])

    def test_memory_only_preview(self):
        baseline = SLOTS
        with patch("builtins.open", side_effect=AssertionError), patch("io.open", side_effect=AssertionError):
            self.ready()
            for slot in (1, 8, 9, 24):
                response = self.send("tools/call", name=TOOL["name"], arguments=dict(self.args, slot=slot))
                preview = json.loads(response["result"]["content"][0]["text"])
                self.assertEqual(preview, dict(previewOnly=True, slot=slot,
                                               before=baseline[slot - 1], after=ACTIONS[0]))
        self.assertIs(SLOTS, baseline)

    def test_reject_unlisted_actions_and_writes(self):
        self.ready()
        self.assertIn("error", self.send("wheel/save"))
        self.assertIn("error", self.send("tools/call", name="run", arguments=self.args))
        for invalid in (dict(page="unknown"), dict(slot=0), dict(slot=25), dict(slot=True),
                        dict(actionId="script:unknown"), dict(actionId="api:save"),
                        dict(actionId="chord:F1"), dict(actionId="effect:ofx:unknown"), dict(write=True)):
            reply = self.send("tools/call", name=TOOL["name"], arguments={**self.args, **invalid})
            self.assertEqual(reply["error"]["code"], -32602)

    def test_top_hit_and_one_shot_release(self):
        for r in (160, 200, 300):
            for mode in ("drag", "hold"):
                gate = TopGate(mode=mode, radius=r)
                gate.event("move", 0, -1.27 * r)
                self.assertFalse(gate.armed)
                self.assertIsNone(gate.event("move", 0, -1.45 * r))
                self.assertTrue(gate.armed)
                self.assertEqual(gate.event("release", 0, -1.45 * r), "agent_preview")
                self.assertFalse(gate.active)
                self.assertIsNone(gate.event("release", 0, -1.45 * r))

    def test_abort_and_outside(self):
        for kind, x, y in (("escape", 0, -290), ("move", 0, 0), ("move", 90, -290),
                           ("move", 0, -330), ("move", 0, 290), ("release", 0, -250)):
            gate = TopGate()
            gate.event("move", 0, -290)
            self.assertIsNone(gate.event(kind, x, y))
            self.assertIsNone(gate.event("release", 0, -290))
        self.assertFalse(TopGate(mode="tap").active)

    def test_only_resolve_and_cancel_after_focus_change(self):
        for context in (None, OTHER, ("Resolve.exe", 42, 101, "dialog", "edit"),
                        ("Resolve.exe", 42, 999, "workspace", "edit"),
                        ("Resolve.exe", 42, 101, "workspace", "color")):
            self.assertFalse(TopGate(foreground=context).active)
            for event in ("move", "release"):
                gate = TopGate()
                gate.event("move", 0, -290)
                self.assertIsNone(gate.event(event, 0, -290, context))
                self.assertIsNone(gate.event("release", 0, -290))


if __name__ == "__main__":
    unittest.main(verbosity=2)
