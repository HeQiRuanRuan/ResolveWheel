"""Offline scanner checks. Fixtures are private to each test."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import MagicMock, patch
import zipfile

import templates


class TemplateTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        env = {key: str(root / key) for key in ("APPDATA", "PROGRAMDATA", "ProgramFiles")}
        patched = patch.dict(os.environ, env)
        patched.start()
        self.addCleanup(patched.stop)
        resolve = "Blackmagic Design/DaVinci Resolve"
        self.app_root = root / "ProgramFiles" / resolve / "Fusion/Templates"
        self.user = root / "APPDATA" / resolve / "Support/Fusion/Templates"
        self.shared = root / "PROGRAMDATA" / resolve / "Fusion/Templates"
        self.custom = root / "custom"
        for path in (self.app_root, self.user, self.shared, self.custom):
            path.mkdir(parents=True)
        self.app = MagicMock()
        self.app.Fusion.return_value.MapPathSegments.return_value = {
            1: str(self.user), 2: str(self.shared), 3: str(self.app_root), 4: str(self.custom)}
        self.app.GetFairlightPresets.return_value = {}
        self.app.GetEffectsList.return_value = []

    @staticmethod
    def pack(path, members):
        with zipfile.ZipFile(path, "w") as archive:
            for member in members:
                archive.writestr(member, b"fixture")

    @staticmethod
    def setting(root, filename):
        path = root / filename
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"fixture")

    def scan(self):
        rows = templates.template_catalog(self.app)
        self.assertEqual(len(rows), len({r["id"] for r in rows}))
        for row in rows:
            self.assertRegex(row["id"], r"^[a-zA-Z0-9_-]{1,128}$")
            self.assertNotIn(str(self.user.parent), str(row))
        return rows

    def test_native_actions_without_optional_methods(self):
        rows = {r["id"]: r for r in templates.template_catalog(None)}
        self.assertEqual(rows["title_text_plus"]["value"], "Text+")
        self.assertEqual(rows["title_text_plus"]["method"], "fusion_title")
        self.assertEqual(rows["title_text"]["value"], "文本")
        self.assertEqual(rows["search_title_scroll"]["name"], "滚动字卡")
        self.assertEqual(rows["search_title_scroll"]["value"], "Scroll")
        self.assertEqual(rows["generator_solid"]["value"], "Solid Color")
        self.assertEqual(rows["generator_ebu"]["name"], "EBU彩条")
        self.assertEqual(rows["generator_smpte"]["name"], "SMPTE彩条")
        self.assertEqual(rows["generator_ten_step"]["name"], "10级灰阶")
        self.assertEqual(rows["transition_cross_dissolve"]["method"], "simple_transition")

    def test_builtins_use_confirmed_invocation_names(self):
        rows = self.scan()

        def values(method):
            return {r["value"] for r in rows if r["method"] == method}

        self.assertEqual(values("title"), {"文本"})
        self.assertEqual(values("fusion_title"), {"Text+"})
        self.assertEqual(values("generator"), {
            "Solid Color", "Grey Scale", "SMPTE Color Bar", "EBU Color Bar",
            "Window", "Four Color Gradient", "10 Step"})
        self.assertEqual(values("simple_transition"), {
            "Cross Dissolve", "Smooth Cut", "Dip To Color Dissolve", "Additive Dissolve",
            "Non-Additive Dissolve", "Blur Dissolve", "Push", "Slide", "Band Wipe", "Barn Door"})
        self.assertTrue({"Wipe", "Scroll"}.issubset(values("search")))
        audio = [r for r in rows if r["group"] == "音频转场"]
        self.assertEqual(len(audio), 3)
        self.assertTrue(all(r["method"] == "audio_transition" and not r["third_party"] for r in audio))
        self.assertEqual({r["name"]: r["value"] for r in audio}, {
            "交叉淡变 0dB": "Cross Fade 0 dB", "交叉淡变 +3dB": "Cross Fade +3 dB",
            "交叉淡变 -3dB": "Cross Fade -3 dB"})
        simple = [r for r in rows if r["method"] == "simple_transition"]
        self.assertEqual({r["name"] for r in simple}, {
            "交叉叠化", "平滑剪接", "浸入颜色叠化", "加亮叠化", "非加亮叠化",
            "模糊叠化", "推移", "滑动", "栅条划像", "双侧平推门"})
        self.assertTrue(all(r["value"] in r["detail"] for r in simple + audio))
        self.assertIn("平滑切换", next(r["detail"] for r in simple if r["name"] == "平滑剪接"))

    def test_edit_categories_and_overlapping_effects(self):
        self.pack(self.app_root / "Templates.drfx", (
            "Edit/Titles/Text Ripple.setting", "Edit/Titles/Subtitles/Animated/Word.setting",
            "Edit/Generators/Polka Dots.setting", "Edit/Generators/Stinger Transitions/Wipe.setting",
            "Edit/Transitions/Flip 3D.setting", "Edit/Transitions/Cross Dissolve.setting",
            "Edit/Effects/Comic Book.setting", "Edit/Effects/Custom FX.setting",
            "Fusion/Particles/Node.setting", "Edit/Titles/Foo.png"))
        self.app.GetEffectsList.return_value = [
            {"category": "fusion", "id": "Fusion/Fusion Effects/Comic Book"},
            {"category": "ofx", "id": "OFX/Custom FX"}]
        with patch.object(zipfile.ZipFile, "open", side_effect=AssertionError("read file contents")):
            rows = {r["name"]: r for r in self.scan()}
        self.app.GetEffectsList.assert_called_once_with("video")
        self.assertNotIn("Comic Book", rows)
        self.assertNotIn("Node", rows)
        self.assertNotIn("Foo", rows)
        for name, method in (("Text Ripple", "fusion_title"), ("Word", "search"),
                             ("Polka Dots", "fusion_generator"), ("Wipe", "fusion_generator"),
                             ("Flip 3D", "fusion_transition"), ("Cross Dissolve", "fusion_transition"),
                             ("Custom FX", "search"), ("交叉叠化", "simple_transition")):
            self.assertEqual(rows[name]["method"], method, name)
            self.assertFalse(rows[name]["third_party"])
        self.assertIn("Stinger", rows["Wipe"]["group"])

    def test_mapped_and_standard_paths_deduplication_and_stable_ids(self):
        self.setting(self.user, "Edit/Titles/包/标题.setting")
        self.setting(self.shared, "Edit/Transitions/Another.SETTING")
        self.pack(self.custom / "custom.drfx", ("Templates\\Edit\\Generators\\My Generator.setting",))
        self.pack(self.user / "draft.zip", ("Edit/Titles/Draft.setting",))
        self.pack(self.app_root / "Extra.drfx", ("Edit/Titles/Other.setting",))
        rows = [r for r in self.scan() if r["third_party"]]
        self.assertEqual(len(rows), 5)
        self.assertEqual({r["origin"] for r in rows}, {"用户模板", "公共模板", "安装目录", "自定义模板"})
        self.assertEqual({r["name"]: r["method"] for r in rows}, {
            "标题": "fusion_title", "Draft": "search", "Another": "fusion_transition",
            "My Generator": "fusion_generator", "Other": "fusion_title"})
        self.app.Fusion.return_value.MapPathSegments.return_value = [str(self.custom), str(self.custom)]
        self.assertEqual(rows, [r for r in self.scan() if r["third_party"]])

    def test_third_party_effects_and_unlisted_fusion_nodes(self):
        self.pack(self.user / "user.drfx", (
            "Edit/Effects/User/FX.setting", "Edit/Effects/User/Extra.setting",
            "Edit/Titles/Subtitles/Test.setting", "Fusion/Generators/Node.setting"))
        self.app.GetEffectsList.return_value = [{"category": "fusion", "id": "Fusion/Effects/User/FX"}]
        additional = [r for r in self.scan() if r["third_party"]]
        self.assertEqual({r["name"] for r in additional}, {"Extra", "Test"})
        self.assertTrue(all(r["method"] == "search" for r in additional))

    def test_matched_effects_preserve_the_exact_api_id_and_source(self):
        self.pack(self.app_root / "Templates.drfx", ("Edit/Effects/Stock.setting",))
        self.pack(self.user / "extra.drfx", ("Edit/Effects/Vendor/Blur.setting",))
        self.setting(self.shared, "Edit/Effects/公共/滤镜.setting")
        self.setting(self.custom, "Edit/Effects/My filter.setting")
        self.app.GetEffectsList.return_value = [
            {"category": "fusion", "id": "Fusion/Fusion Effects/Stock"},
            {"category": "fusion", "id": r"Fusion\Effects\vendor\BLUR"},
            {"category": "fusion", "id": "Fusion/Effects/公共/滤镜"},
            {"category": "fusion", "id": "Fusion/Effects/My Filter"},
            {"category": "ofx", "id": "OFX/My Filter"}]
        linked = {}
        rows = templates.template_catalog(self.app, linked=linked)
        self.assertEqual(linked, {r"Fusion\Effects\vendor\BLUR": "用户模板",
                                  "Fusion/Effects/公共/滤镜": "公共模板",
                                  "Fusion/Effects/My Filter": "自定义模板"})
        self.assertFalse(any(r["group"] == "剪辑特效" for r in rows))
        self.assertEqual(rows, self.scan())

    def test_no_source_claim_for_ambiguous_matches(self):
        self.setting(self.user, "Edit/Effects/Name.setting")
        self.setting(self.user, "Edit/Effects/Same.setting")
        self.setting(self.shared, "Edit/Effects/Same.setting")
        self.setting(self.shared, "Edit/Effects/Stock.setting")
        self.pack(self.app_root / "Templates.drfx", ("Edit/Effects/Stock.setting",))
        self.app.GetEffectsList.return_value = [
            {"category": "fusion", "id": "Fusion/Effects/" + suffix}
            for suffix in ("A/Name", "B/Name", "Same", "Stock")]
        linked = {}
        rows = templates.template_catalog(self.app, linked)
        self.assertEqual(linked, {})
        self.assertFalse(any(r["group"] == "剪辑特效" for r in rows))

    def test_same_name_is_never_silently_selected(self):
        self.setting(self.user, "Edit/Titles/Bundle/Statement.setting")
        first = next(r for r in self.scan() if r["name"] == "Statement")
        self.assertEqual(first["method"], "fusion_title")
        self.pack(self.app_root / "Templates.drfx", ("Edit/Titles/Subtitles/statement.setting",))
        rows = [r for r in self.scan() if r["name"].lower() == "statement"]
        self.assertEqual(len(rows), 2)
        self.assertIn("search_" + first["id"], {r["id"] for r in rows})
        self.assertTrue(all(r["method"] == "search" and "同名" in r["detail"] for r in rows))
        self.assertTrue(all(r["ambiguous"] for r in rows))
        (self.app_root / "Templates.drfx").unlink()
        recovered = next(r for r in self.scan() if r["name"] == "Statement")
        self.assertEqual(recovered["id"], first["id"])
        self.assertNotIn(recovered["id"], {r["id"] for r in rows})

    def test_fairlight_presets_are_reference_only(self):
        self.app.GetFairlightPresets.return_value = {1: "混音 A", 2: "", 3: None, 4: "混音 A"}
        presets = [r for r in self.scan() if r["category"] == "preset"]
        self.assertEqual(len(presets), 1)
        self.assertEqual(presets[0]["method"], "fairlight")
        self.assertIn("整条时间线", presets[0]["detail"])

    def test_reject_unsafe_members_and_bad_packs(self):
        self.pack(self.user / "test.drfx", (
            "../Edit/Titles/Moved.setting", "/Edit/Titles/Absolute.setting",
            "C:/Edit/Titles/Drive.setting", "Edit/../Edit/Titles/Up.setting",
            "Edit/Titles/Line\nbreak.setting", "Edit/Titles/Good.setting",
            "Edit/Titles/Bad.py", "Edit/Titles/Bad.lua", "Edit/Effects/Bad.exe"))
        (self.user / "invalid.zip").write_bytes(b"not a zip")
        rows = [r["name"] for r in self.scan() if r["third_party"]]
        self.assertEqual(rows, ["Good"])

    def test_bound_scan_depth_and_sizes(self):
        self.pack(self.shared / "Two.drfx", ("Edit/Titles/A.setting", "Edit/Titles/B.setting"))
        self.setting(self.shared, "Edit/Titles/C.setting")
        self.setting(self.shared, "Edit/Titles/" + "deep/" * 20 + "D.setting")
        with patch.object(templates, "MAX_MEMBERS", 1):
            self.assertEqual([r["name"] for r in self.scan() if r["third_party"]], ["C"])
        with patch.object(templates, "MAX_PACK_BYTES", 22):
            self.assertEqual([r["name"] for r in self.scan() if r["third_party"]], ["C"])
        with patch.object(templates, "MAX_SETTING_BYTES", 1):
            self.assertFalse(any(r["third_party"] for r in self.scan()))


if __name__ == "__main__":
    unittest.main()
