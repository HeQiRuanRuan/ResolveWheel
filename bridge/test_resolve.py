"""Run with the normal system interpreter: python -B -m unittest discover -s bridge."""
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch

import resolve


class ApiTests(unittest.TestCase):
    def setUp(self):
        foreground = patch.object(resolve, "foreground_matches", return_value=True)
        self.foreground = foreground.start()
        self.addCleanup(foreground.stop)
        self.app = MagicMock()
        self.app.IsStudio.return_value = True
        self.app.GetCurrentPage.return_value = "edit"
        self.app.GetCurrentKeyboardPreset.return_value = "剪辑 1"
        self.manager = self.app.GetProjectManager.return_value
        self.project = self.manager.GetCurrentProject.return_value
        self.project.GetUniqueId.return_value = "project"
        self.timeline = self.project.GetCurrentTimeline.return_value
        self.timeline.GetUniqueId.return_value = "timeline"
        self.timeline.GetMarkInOut.return_value = {"video": {}, "audio": {}}
        self.timeline.GetStartFrame.return_value = 90000
        self.timeline.GetEndFrame.return_value = 91000
        self.timeline.GetSettings.return_value = {"timelineFrameRate": 25}
        self.timeline.GetCurrentTimecode.return_value = "01:00:00:12"
        self.connector = MagicMock(return_value=self.app)
        self.bridge = resolve.Bridge(self.connector)

    def act(self, command, page="edit"):
        return self.bridge.handle({"op": "action", "page": page, "id": command, "pid": 43})

    def test_focus_change(self):
        self.foreground.return_value = False
        self.assertEqual(self.act("save")["error"], "focus_changed")
        self.foreground.assert_called_once_with(43, None)
        self.manager.SaveProject.assert_not_called()
        self.foreground.side_effect = [True, False]
        self.assertEqual(self.act("marker:Red")["error"], "focus_changed")
        self.timeline.AddMarker.assert_not_called()

    def test_action_with_window(self):
        self.foreground.side_effect = [True, False]
        request = {"op": "action", "id": "marker:Blue", "page": "edit", "pid": 43, "window": 937}
        self.assertEqual(self.bridge.handle(request)["error"], "focus_changed")
        self.assertEqual(self.foreground.call_count, 2)
        self.foreground.assert_called_with(43, 937)
        self.timeline.AddMarker.assert_not_called()

    def test_protocol(self):
        data = io.BytesIO(b'bad\n[]\n{"op":"status"}\n{"op":"status"}\n')
        output = io.BytesIO()
        resolve.serve(data, output, self.bridge)
        lines = list(map(json.loads, output.getvalue().splitlines()))
        self.assertEqual([r["ok"] for r in lines], [False, False, True, True])
        self.assertEqual(lines[2], {"ok": True, "project": True, "page": "edit",
                                    "preset": "剪辑 1", "studio": True})
        self.connector.assert_called_once_with()

    def test_unavailable_and_reconnect(self):
        self.connector.side_effect = [None, self.app]
        self.assertFalse(self.bridge.handle({"op": "status"})["ok"])
        self.assertTrue(self.bridge.handle({"op": "status"})["ok"])

    def test_no_project_or_unknown_page(self):
        self.app.GetCurrentPage.return_value = "new_page"
        self.manager.GetCurrentProject.return_value = None
        status = self.bridge.handle({"op": "status"})
        self.assertFalse(status["project"])
        self.assertEqual(status["page"], "")
        self.assertFalse(self.act("save")["ok"])

    def test_template_protocol_and_failures_do_not_disable_status(self):
        row = dict(id="title_text_plus", name="Text+", method="fusion_title", value="Text+")
        with patch("templates.template_catalog", return_value=[row]):
            self.assertEqual(self.bridge.handle({"op": "templates"}),
                             {"ok": True, "templates": [row], "linked": {}})
            self.timeline.GetSelectedClips.return_value = []
            request = dict(op="template", id="title_text_plus", pid=43, window=935, page="edit")
            for job in (request, dict(request, expected_method="generator")):
                self.assertEqual(self.bridge.handle(job), {"ok": False, "error": "native_search_required"})
            self.timeline.InsertFusionTitleIntoTimeline.assert_not_called()
            self.timeline.SetCurrentTimecode.assert_not_called()
        with patch("templates.template_catalog", side_effect=OSError):
            self.assertFalse(self.bridge.handle({"op": "templates"})["ok"])
            self.assertTrue(self.bridge.handle({"op": "status"})["ok"])
        self.manager.SaveProject.assert_not_called()

    def test_search_context_is_read_only_and_refreshes_live_values(self):
        self.foreground.return_value = False  # Foreground checks are owned by the Rust host.
        self.timeline.GetMarkInOut.return_value = {"audio": {"in": 0, "out": 42}}
        expected = dict(ok=True, page="edit", preset="剪辑 1", project=True,
                        project_id="project", timeline_id="timeline", timecode="01:00:00:12")
        self.assertEqual(self.bridge.handle({"op": "search_context"}), expected)
        self.app.GetCurrentKeyboardPreset.return_value = "剪辑 2"
        self.project.GetUniqueId.return_value = "other"
        self.timeline.GetUniqueId.return_value = "next"
        self.timeline.GetCurrentTimecode.return_value = "01:01:00;02"
        expected.update(preset="剪辑 2", project_id="other", timeline_id="next", timecode="01:01:00;02")
        self.assertEqual(self.bridge.handle({"op": "search_context"}), expected)
        self.foreground.assert_not_called()
        self.timeline.ClearMarkInOut.assert_not_called()
        self.timeline.SetCurrentTimecode.assert_not_called()
        self.manager.SaveProject.assert_not_called()

    def test_search_context_requires_edit_page_project_and_timeline(self):
        request = {"op": "search_context"}
        self.app.GetCurrentPage.return_value = "cut"
        self.assertEqual(self.bridge.handle(request), {"ok": False, "error": "page_changed"})
        self.app.GetCurrentPage.return_value = "edit"
        self.app.GetCurrentPage.side_effect = ["edit", "color"]
        self.assertEqual(self.bridge.handle(request), {"ok": False, "error": "page_changed"})
        self.app.GetCurrentPage.side_effect = None
        self.project.GetCurrentTimeline.return_value = None
        self.assertEqual(self.bridge.handle(request), {"ok": False, "error": "no_timeline"})
        self.manager.GetCurrentProject.return_value = None
        self.assertEqual(self.bridge.handle(request), {"ok": False, "error": "no_project"})

    def test_search_context_rejects_video_marks_without_clearing(self):
        for marks in ({"video": {"in": 0}}, {"video": {"out": 10}}, {"video": None}, None):
            with self.subTest(marks=marks):
                self.timeline.GetMarkInOut.return_value = marks
                self.assertEqual(self.bridge.handle({"op": "search_context"}),
                                 {"ok": False, "error": "video_marks"})
        self.timeline.ClearMarkInOut.assert_not_called()

    def test_search_context_requires_valid_ids_and_timecode(self):
        for getter, value, error in (
            (self.project.GetUniqueId, None, "target_changed"),
            (self.timeline.GetUniqueId, "  ", "target_changed"),
            (self.timeline.GetCurrentTimecode, None, "invalid_playhead"),
            (self.timeline.GetCurrentTimecode, "00:99:00:00", "invalid_playhead"),
        ):
            with self.subTest(value=value, error=error):
                getter.side_effect = [value]
                self.assertEqual(self.bridge.handle({"op": "search_context"}),
                                 {"ok": False, "error": error})
                getter.side_effect = None

    def test_old_api(self):
        self.app.GetCurrentKeyboardPreset = None
        self.app.IsStudio = None
        status = self.bridge.handle({"op": "status"})
        self.assertEqual(status["preset"], "")
        self.assertFalse(status["studio"])
        self.assertEqual(status["page"], "edit")

    def test_export(self):
        def export(name, path):
            Path(path).write_text(name, encoding="utf-8")
            return True

        self.app.ExportKeyboardPreset.side_effect = export
        with tempfile.TemporaryDirectory() as temp:
            target = Path(temp) / "测试 键位.txt"
            request = {"op": "export", "path": str(target)}
            self.assertEqual(self.bridge.handle(request), {"ok": True, "preset": "剪辑 1"})
            self.assertEqual(target.read_text(encoding="utf-8"), "剪辑 1")
            self.assertFalse(self.bridge.handle(request)["ok"])
            self.app.ExportKeyboardPreset.assert_called_once()
            self.app.GetCurrentKeyboardPreset.side_effect = ["原", "变"]
            request["path"] = str(target.with_name("new.txt"))
            self.assertEqual(self.bridge.handle(request)["error"], "preset_changed")

    def test_export_empty_is_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            req = {"op": "export", "path": str(Path(temp) / "empty.txt")}
            self.assertEqual(self.bridge.handle(req)["error"], "empty_export")

    def expand(self, records, expected_error=None):
        paths = set()

        def export(name, path):
            self.assertNotIn(path, paths)
            paths.add(path)
            data = records.get(name)
            if data is None:
                return False
            Path(path).write_bytes(data)
            return True

        self.app.ExportKeyboardPreset.side_effect = export
        self.app.GetCurrentKeyboardPreset.return_value = "User"
        with tempfile.TemporaryDirectory() as temp:
            target = Path(temp) / "测试.txt"
            result = self.bridge.handle({"op": "export", "path": str(target)})
            if expected_error:
                self.assertEqual(result, {"ok": False, "error": expected_error})
                self.assertEqual(list(Path(temp).iterdir()), [])
                return None
            self.assertEqual(result, {"ok": True, "preset": "User"})
            self.assertEqual(list(Path(temp).iterdir()), [target])
            return target.read_bytes()

    def test_nested_import(self):
        records = {"User": b'\xef\xbb\xbfimport "Edit"\r\r\n\r\r\nfoo := Ctrl+M',
                   "Edit": '# header\nimport "父预设"\nfoo :=\n'.encode("utf-8"),
                   "父预设": b'foo := M\r\nbar := Alt+1'}
        self.assertEqual(self.expand(records), (
            b"# ResolveWheel base begin\n# header\n# ResolveWheel base begin\n"
            b"foo := M\r\nbar := Alt+1\n# ResolveWheel overrides\nfoo :=\n"
            b"\n# ResolveWheel overrides\n\r\r\nfoo := Ctrl+M"))
        self.assertEqual(self.app.ExportKeyboardPreset.call_count, 3)

    def test_local_exports_if_available(self):
        target = Path(__file__).resolve().parents[1] / "target"
        paths = [target / name for name in ("keyboard-sample.txt", "keyboard-base.txt")]
        if not all(p.is_file() for p in paths):
            self.skipTest("Optional local Resolve export fixtures are not present")
        user, base = (p.read_bytes() for p in paths)
        result = self.expand({"User": user, "DaVinci Resolve": base})
        expected = (b"# ResolveWheel base begin\n" + base
                    + b"\n# ResolveWheel overrides\n" + user.partition(b"\n")[2])
        self.assertTrue(result == expected)
        self.assertGreater(len(result.splitlines()), 500)

    def test_import_errors_leave_no_temporary_files(self):
        for records, error in (
            ({"User": b'import "Other"', "Other": b'import "User"'}, "preset_cycle"),
            ({"User": b'import "Unknown"'}, "export_failed"),
            ({"User": b'import Unknown'}, "invalid_import"),
            ({"User": b'import "Other"', "Other": b''}, "empty_export"),
            ({"User": b'import "One"\nimport "Two"'}, "invalid_import"),
        ):
            with self.subTest(error=error):
                self.expand(records, error)
        chain = {"User": b'import "1"'}
        chain.update({str(i): ('import "%d"' % (i+1)).encode() for i in range(1, 15)})
        self.expand(chain, "preset_depth")

    def test_native_exception_cleans_exports(self):
        def export(name, path):
            Path(path).write_bytes(b'import "Parent"')
            if name == "Parent":
                raise RuntimeError("disconnected")
            return True

        self.app.ExportKeyboardPreset.side_effect = export
        with tempfile.TemporaryDirectory() as temp:
            request = {"op": "export", "path": str(Path(temp) / "merged.txt")}
            self.assertEqual(self.bridge.handle(request)["error"], "api_error")
            self.assertEqual(list(Path(temp).iterdir()), [])

    def test_supported_actions(self):
        self.assertTrue(self.act("save")["ok"])
        self.manager.SaveProject.assert_called_once()
        self.assertTrue(self.act("page:color")["ok"])
        self.app.OpenPage.assert_called_once_with("color")
        self.assertTrue(self.act("marker:Blue")["ok"])
        self.timeline.AddMarker.assert_called_once_with(12, "Blue", "", "", 1)

    def test_page_change_and_unknown_action(self):
        self.assertFalse(self.act("save", "fusion")["ok"])
        self.manager.SaveProject.assert_not_called()
        for arg in ("page:not_a_page", "marker:Gray", "Quit", ""):
            self.assertFalse(self.act(arg)["ok"])
        self.app.OpenPage.assert_not_called()
        self.app.GetCurrentPage.side_effect = ["edit", "color"]
        self.assertEqual(self.act("marker:Red")["error"], "page_changed")
        self.timeline.AddMarker.assert_not_called()

    def test_no_replay_on_timeout(self):
        self.manager.SaveProject.side_effect = TimeoutError
        self.assertFalse(self.act("save")["ok"])
        self.assertTrue(self.bridge.handle({"op": "status"})["ok"])
        self.manager.SaveProject.assert_called_once()

    def test_marker_out_of_bounds(self):
        self.timeline.GetCurrentTimecode.return_value = "02:01:02:00"
        self.assertFalse(self.act("marker:Blue")["ok"])
        self.timeline.AddMarker.assert_not_called()

    def test_timecodes(self):
        frames = resolve.timecode_frames
        self.assertEqual(frames("01:00:00:00", 23.976, False), 86400)
        self.assertEqual(frames("00:01:00;02", 29.97, True), 1800)
        self.assertEqual(frames("00:10:00;00", 29.97, True), 17982)
        self.assertEqual(frames("01:00:00;00", 59.94, True), 215784)
        for tc in ("00:01:00;01", "00:00:01;30", "99:99:00;00", "unknown"):
            with self.assertRaises(ValueError):
                frames(tc, 29.97, True)

    def test_inverse_timecode_round_trip_and_midnight(self):
        for rate in (1, 23.976, 25, 29.97, 59.94, 99, 100, 119.88, 120, 144, 200, 240):
            fps = round(rate)
            day = 86400 * fps
            for frame in (0, fps - 1, fps, 3600 * fps + 1, day - 1, day, 2 * day + 123):
                with self.subTest(rate=rate, frame=frame):
                    tc = resolve.inverse_timecode(frame, rate, False)
                    self.assertEqual(resolve.timecode_frames(tc, rate, False), frame % day)
                    self.assertEqual(len(tc.split(":")[-1]), 3 if fps >= 100 else 2)
        self.assertEqual(resolve.inverse_timecode(86400, 23.976, False), "01:00:00:00")
        self.assertEqual(resolve.inverse_timecode(240 * 86400 - 1, 240, False), "23:59:59:239")

    def test_inverse_timecode_drop_frame_boundaries(self):
        for rate, first, ten, day in (
                (29.97, "00:01:00;02", "00:10:00;00", 2589408),
                (59.94, "00:01:00;04", "00:10:00;00", 5178816),
                (119.88, "00:01:00;008", "00:10:00;000", 10357632)):
            fps = round(rate)
            self.assertEqual(resolve.inverse_timecode(fps * 60, rate, True), first)
            self.assertEqual(resolve.inverse_timecode(day // 144, rate, True), ten)
            for minute in range(1441):
                h, m = divmod(minute, 60)
                f = fps // 15 if m % 10 else 0
                tc = f"{h % 24:02}:{m:02}:00;{f:0{3 if fps >= 100 else 2}d}"
                edge = resolve.timecode_frames(tc, rate, True) if h < 24 else day
                self.assertEqual(resolve.inverse_timecode(edge, rate, True), tc)
                for frame in (max(edge - 1, 0), edge + 1):
                    actual = resolve.inverse_timecode(frame, rate, True)
                    self.assertEqual(resolve.timecode_frames(actual, rate, True), frame % day)

    def test_inverse_timecode_rejects_invalid_input(self):
        for frame in (-1, 0.5, True, None, "1"):
            with self.assertRaises(ValueError):
                resolve.inverse_timecode(frame, 25, False)
        for rate in (0, -1, 241, None, True, "25", float("nan"), float("inf")):
            with self.assertRaises(ValueError):
                resolve.inverse_timecode(0, rate, False)
        for rate in (23.976, 25, 30, 60, 120, 240):
            with self.assertRaises(ValueError):
                resolve.inverse_timecode(0, rate, True)
        with self.assertRaises(ValueError):
            resolve.inverse_timecode(0, 29.97, "DF")


class EffectTests(unittest.TestCase):
    def setUp(self):
        foreground = patch.object(resolve, "foreground_matches", return_value=True)
        self.foreground = foreground.start()
        self.addCleanup(foreground.stop)
        self.app = MagicMock()
        self.app.GetCurrentPage.return_value = "edit"
        self.project = self.app.GetProjectManager.return_value.GetCurrentProject.return_value
        self.timeline = self.project.GetCurrentTimeline.return_value
        self.album = self.project.GetCurrentPhotoAlbum.return_value
        self.photo = self.album.GetCurrentItem.return_value
        self.video, self.audio = MagicMock(), MagicMock()
        for name in ("project", "timeline", "album", "photo", "video", "audio"):
            getattr(self, name).GetUniqueId.return_value = name
        for name in ("video", "audio"):
            item = getattr(self, name)
            item.GetType.return_value = name
            item.GetTrackTypeAndIndex.return_value = [name, 2]
        self.timeline.GetIsTrackLocked.return_value = False
        self.timeline.GetSelectedClips.return_value = [self.audio, self.video]
        self.blur = {"category": "ofx", "id": "Resolve FX/模糊/高斯模糊", "name": "高斯模糊"}
        self.fusion = {"category": "fusion", "id": "Fusion/Fusion Effects/Repeat", "name": "Repeat"}
        self.reverb = {"category": "audio", "id": "Audio FX/Fairlight FX/Reverb", "name": "Reverb"}
        self.catalog = {"video": [self.blur, self.fusion], "audio": [self.reverb],
                        "photo": [self.blur]}
        self.app.GetEffectsList.side_effect = self.catalog.__getitem__
        self.bridge = resolve.Bridge(lambda: self.app)

    def apply(self, effect=None, **kwargs):
        effect = self.blur if effect is None else effect
        request = {"op": "effect", "id": effect["id"], "category": effect["category"],
                   "page": self.app.GetCurrentPage.return_value, "pid": 43, "window": 937}
        return self.bridge.handle({**request, **kwargs})

    def assert_no_effect(self):
        for item in (self.video, self.audio, self.photo):
            item.AddEffect.assert_not_called()

    def test_catalog_merges_media_and_ignores_bad_rows(self):
        self.catalog["video"].extend([self.blur, None, self.reverb, {},
                                      dict(self.blur, id="\n"), dict(self.blur, name=7)])
        # Display names are not unique identifiers.
        second = dict(self.blur, id="Other/高斯模糊")
        self.catalog["photo"].append(second)
        output = io.BytesIO()
        resolve.serve(io.BytesIO(b'{"op":"effects"}\n'), output, self.bridge)
        self.assertEqual(json.loads(output.getvalue()), {"ok": True, "effects": [
            dict(self.blur, media=["video", "photo"]), dict(self.fusion, media=["video"]),
            dict(self.reverb, media=["audio"]), dict(second, media=["photo"])]})
        self.foreground.assert_not_called()
        self.app.GetProjectManager.assert_not_called()
        self.assert_no_effect()

    def test_missing_effect_catalog_does_not_break_status(self):
        self.app.GetEffectsList = None
        for reply in (self.bridge.handle({"op": "effects"}), self.apply()):
            self.assertEqual(reply["error"], "effects_unavailable")
        self.assertTrue(self.bridge.handle({"op": "status"})["ok"])
        self.assert_no_effect()

    def test_linked_clip_targets_only_one_matching_item(self):
        self.assertTrue(self.apply()["ok"])
        self.video.AddEffect.assert_called_once_with("ofx", self.blur["id"])
        self.audio.AddEffect.assert_not_called()
        self.app.GetEffectsList.assert_called_once_with("video")
        self.timeline.GetIsTrackLocked.assert_called_with("video", 2)
        self.foreground.assert_called_with(43, 937)
        self.assertTrue(self.apply(self.reverb)["ok"])
        self.audio.AddEffect.assert_called_once_with("audio", self.reverb["id"])
        self.video.AddEffect.assert_called_once()

    def test_page_specific_effects(self):
        self.app.GetCurrentPage.return_value = "cut"
        self.assertTrue(self.apply(self.fusion)["ok"])
        self.video.AddEffect.assert_called_once_with("fusion", self.fusion["id"])
        self.app.GetCurrentPage.return_value = "fairlight"
        self.assertEqual(self.apply()["error"], "unsupported_page")
        self.assertTrue(self.apply(self.reverb)["ok"])
        self.audio.AddEffect.assert_called_once_with("audio", self.reverb["id"])
        self.app.GetCurrentPage.return_value = "photo"
        self.assertEqual(self.apply(self.reverb)["error"], "unsupported_page")
        self.assertEqual(self.apply(self.fusion)["error"], "effect_unavailable")
        self.assertTrue(self.apply()["ok"])
        self.photo.AddEffect.assert_called_once_with("ofx", self.blur["id"])

    def test_no_selection_wrong_type_and_multiple_candidates(self):
        for selection, reason in (([], "no_selection"), ([self.audio], "wrong_media"),
                                  ([self.video, self.audio, self.video], "multiple_selection")):
            self.timeline.GetSelectedClips.return_value = selection
            self.assertEqual(self.apply()["error"], reason)
        self.timeline.GetCurrentVideoItem.assert_not_called()
        self.project.GetCurrentTimeline.return_value = None
        self.assertEqual(self.apply()["error"], "no_timeline")
        self.app.GetCurrentPage.return_value = "photo"
        self.album.GetCurrentItem.return_value = None
        self.assertEqual(self.apply()["error"], "no_photo")
        self.app.GetProjectManager.return_value.GetCurrentProject.return_value = None
        self.assertEqual(self.apply()["error"], "no_project")
        self.assert_no_effect()

    def test_locked_track_and_late_lock(self):
        self.timeline.GetIsTrackLocked.side_effect = [True, False, True]
        for _ in range(2):
            self.assertEqual(self.apply()["error"], "track_locked")
        self.video.GetTrackTypeAndIndex.return_value = ["audio", 2]
        self.assertEqual(self.apply()["error"], "target_changed")
        self.assert_no_effect()

    def test_invalid_or_stale_effect_is_not_replaced(self):
        for args in ({"category": "bad"}, {"id": []}, {"id": ""}):
            self.assertEqual(self.apply(**args)["error"], "invalid_effect")
        for args in ({"category": "fusion"}, {"id": "高斯模糊"}, {"id": "Old/高斯模糊"}):
            self.assertEqual(self.apply(**args)["error"], "effect_unavailable")
        self.assert_no_effect()

    def test_context_changes_abort(self):
        for name in ("project", "timeline", "video", "album", "photo"):
            with self.subTest(name=name):
                self.app.GetCurrentPage.return_value = "photo" if name in ("album", "photo") else "edit"
                uid = getattr(self, name).GetUniqueId
                uid.side_effect = [name, "another"]
                self.assertEqual(self.apply()["error"], "target_changed")
                uid.side_effect = None
        self.assert_no_effect()

    def test_focus_and_page_checked_before_and_after_resolving(self):
        self.assertEqual(self.apply(window=None)["error"], "focus_changed")
        self.assertEqual(self.apply(page="fusion")["error"], "unsupported_page")
        self.assertEqual(self.apply(page="cut")["error"], "page_changed")
        self.app.GetCurrentPage.side_effect = ["edit", "color"]
        self.assertEqual(self.apply()["error"], "page_changed")
        self.app.GetCurrentPage.side_effect = None
        self.foreground.side_effect = [False, True, False]
        for _ in range(2):
            self.assertEqual(self.apply()["error"], "focus_changed")
        self.assert_no_effect()

    def test_rejected_or_interrupted_call_is_never_replayed(self):
        self.video.AddEffect.side_effect = [None, TimeoutError]
        self.assertEqual(self.apply()["error"], "effect_rejected")
        self.assertEqual(self.apply()["error"], "api_error")
        self.assertTrue(self.bridge.handle({"op": "status"})["ok"])
        self.assertEqual(self.video.AddEffect.call_count, 2)
        self.audio.AddEffect.assert_not_called()


@unittest.skipUnless(sys.platform == "win32", "ResolveWheel launchers target Windows")
class LaunchTests(unittest.TestCase):
    def test_window_match(self):
        import ctypes

        def lookup(handle, pid):
            pid._obj.value = 43
            return 100

        with patch.object(ctypes.windll, "user32") as user:
            user.GetForegroundWindow.return_value = 937
            user.GetWindowThreadProcessId.side_effect = lookup
            self.assertTrue(resolve.foreground_matches(43))
            self.assertTrue(resolve.foreground_matches(43, 937))
            self.assertFalse(resolve.foreground_matches(43, 938))
            self.assertFalse(resolve.foreground_matches(43, "937"))
            self.assertFalse(resolve.foreground_matches(44, 937))
            user.GetForegroundWindow.return_value = None
            self.assertFalse(resolve.foreground_matches(43))

    def test_menu_launchers(self):
        directory = Path(__file__).parent / "Utility"
        local = r"C:\Users\测试 用户\AppData\Local"
        wheel = str(Path(local) / "ResolveWheel" / "ResolveWheel.exe")
        for menu, args in (("Start", []), ("Settings", ["--settings"])):
            with patch.dict(os.environ, LOCALAPPDATA=local), patch("subprocess.Popen") as launch:
                runpy.run_path(str(directory / ("ResolveWheel " + menu + ".py")))
                launch.assert_called_once_with([wheel] + args, cwd=os.path.dirname(wheel),
                                               creationflags=subprocess.CREATE_NO_WINDOW)


if __name__ == "__main__":
    unittest.main()
