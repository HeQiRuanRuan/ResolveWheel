"""Offline tests for the template dispatcher. No Resolve connection is made."""

import unittest
from unittest.mock import MagicMock

import insert


def clip(media="video", uid="selected", track=1, start=90000, end=90100):
    item = MagicMock()
    item.GetType.return_value = media
    item.GetUniqueId.return_value = uid
    item.GetTrackTypeAndIndex.return_value = [media, track]
    item.GetStart.return_value = start
    item.GetEnd.return_value = end
    return item


class TemplateTests(unittest.TestCase):
    def setUp(self):
        self.app = MagicMock()
        self.app.GetCurrentPage.return_value = "edit"
        self.manager = self.app.GetProjectManager.return_value
        self.project = self.manager.GetCurrentProject.return_value
        self.project.GetUniqueId.return_value = "project"
        self.timeline = t = self.project.GetCurrentTimeline.return_value
        t.GetUniqueId.return_value = "timeline"
        t.GetIsTrackLocked.return_value = False
        self.video = clip()
        self.audio = clip("audio", "linked")
        t.GetItemListInTrack.return_value = [self.video]
        t.GetSelectedClips.return_value = []
        self.focus = MagicMock(return_value=True)
        self.row = dict(id="stable", method="simple_transition", value="Cross Dissolve")
        self.catalog = MagicMock(return_value=[self.row])
        self.request = dict(op="template", id="stable", page="edit", pid=89, window=42,
                            position="end", alignment="center", duration=0)

    def dispatch(self, **changes):
        request = {**self.request, **changes}
        return insert.apply_template(self.app, request, self.focus, self.catalog)

    def denied(self, code, **changes):
        self.assertEqual(self.dispatch(**changes), {"ok": False, "error": code})
        self.video.AddTransition.assert_not_called()
        self.audio.AddTransition.assert_not_called()
        self.timeline.DeleteClips.assert_not_called()
        self.timeline.SetCurrentTimecode.assert_not_called()

    def test_transition_uses_only_the_resolved_catalog_entry(self):
        self.timeline.GetSelectedClips.return_value = [self.video]
        self.denied("template_unavailable", expected_method="audio_transition")
        self.assertEqual(self.dispatch(method="DeleteClips", value="fake"), {"ok": True})
        self.video.AddTransition.assert_called_once_with(dict(
            type="Cross Dissolve", category="simple", position="end", alignment="center",
        ))
        self.focus.assert_called_with(89, 42)
        self.catalog.assert_called_with(self.app)

    def test_bad_catalog_entries_do_not_dispatch(self):
        for rows in ([], [self.row, self.row], [dict(self.row, method="DeleteTrack")],
                     [dict(self.row, value="")], [dict(self.row, value="A\nB")]):
            self.catalog.return_value = rows
            self.denied("template_unavailable")
        self.denied("invalid_template", id=None)
        self.denied("invalid_template", op="other")
        self.denied("unsupported_page", page="fusion")
        self.denied("focus_changed", window=None)
        self.denied("focus_changed", pid=True)

    def test_invalid_project_or_timeline(self):
        self.project.GetCurrentTimeline.return_value = None
        self.denied("no_timeline")
        self.manager.GetCurrentProject.return_value = None
        self.denied("no_project")

    def test_ambiguous_track_state_stops_transition(self):
        self.timeline.GetSelectedClips.return_value = [self.video]
        self.timeline.GetIsTrackLocked.return_value = None
        self.denied("track_locked")
        self.timeline.GetIsTrackLocked.return_value = False
        self.timeline.GetItemListInTrack.return_value = None
        self.denied("target_changed")

    def test_change_during_lookup_aborts_transition(self):
        self.timeline.GetSelectedClips.return_value = [self.video]
        for getter, values, code in (
            (self.project.GetUniqueId, ["project", "other"], "target_changed"),
            (self.timeline.GetUniqueId, ["timeline", "other"], "target_changed"),
            (self.timeline.GetIsTrackLocked, [False, True], "track_locked"),
            (self.app.GetCurrentPage, ["edit", "color"], "page_changed"),
            (self.focus, [True, False], "focus_changed"),
        ):
            with self.subTest(code=code, values=values):
                getter.side_effect = values
                self.denied(code)
                getter.side_effect = None

    def test_transition_appearing_after_first_read_is_not_overwritten(self):
        self.timeline.GetSelectedClips.return_value = [self.video]
        existing = clip("transition", start=90088, end=90112)
        self.timeline.GetItemListInTrack.side_effect = [[self.video], [self.video, existing]]
        self.denied("transition_exists")

    def test_all_transition_categories_match_selection_by_type(self):
        self.timeline.GetSelectedClips.return_value = [self.audio, self.video]
        for method, category in insert.TRANSITIONS.items():
            with self.subTest(method=method):
                self.row.update(method=method, value="Cross Dissolve")
                self.assertEqual(self.dispatch(position="start", alignment="right", duration=15),
                                 {"ok": True})
                target = self.audio if category == "audio" else self.video
                target.AddTransition.assert_called_once_with(dict(
                    type="Cross Dissolve", category=category, position="start",
                    alignment="right", duration=15,
                ))
                target.AddTransition.reset_mock()

    def test_zero_duration_uses_resolve_default(self):
        self.timeline.GetSelectedClips.return_value = [self.audio]
        self.row.update(method="audio_transition", value="Cross Fade 0 dB")
        self.assertEqual(self.dispatch(), {"ok": True})
        self.audio.AddTransition.assert_called_once_with(dict(
            category="audio", type="Cross Fade 0 dB", position="end", alignment="center",
        ))

    def test_native_title_or_generator_is_a_video_transition_target(self):
        self.row.update(method="simple_transition", value="Cross Dissolve")
        title = clip("generator", "native title")
        title.GetTrackTypeAndIndex.return_value = ["video", 1]
        self.timeline.GetSelectedClips.return_value = [title, self.audio]
        self.assertEqual(self.dispatch(alignment="left"), {"ok": True})
        title.AddTransition.assert_called_once_with(dict(
            category="simple", type="Cross Dissolve", position="end", alignment="left",
        ))
        self.timeline.GetSelectedClips.return_value = [title, self.video]
        self.denied("multiple_selection")
        title.AddTransition.assert_called_once()

    def test_no_implicit_transition_target(self):
        self.row.update(method="fusion_transition")
        self.denied("no_selection")
        self.timeline.GetSelectedClips.return_value = [self.audio]
        self.denied("wrong_media")
        self.timeline.GetSelectedClips.return_value = [self.video, clip(uid="another")]
        self.denied("multiple_selection")
        self.timeline.GetSelectedClips.return_value = [self.video]
        self.timeline.GetIsTrackLocked.return_value = True
        self.denied("track_locked")
        self.timeline.GetCurrentVideoItem.assert_not_called()

    def test_transition_options_are_strict(self):
        self.row.update(method="ofx_transition")
        self.timeline.GetSelectedClips.return_value = [self.video]
        for change in ({"position": "other"}, {"alignment": "middle"}, {"duration": True},
                       {"duration": -1}, {"duration": 1001}, {"duration": 0.5}):
            self.denied("invalid_template", **change)

    def test_transition_edge_is_still_the_same_and_clear(self):
        self.row.update(method="simple_transition")
        t = self.timeline
        t.GetSelectedClips.return_value = [self.video]
        t.GetItemListInTrack.return_value = [self.video, clip("transition", start=90088, end=90112)]
        self.denied("transition_exists")
        t.GetItemListInTrack.return_value = [self.video]
        for replacement in (clip(uid="other"), clip(track=2), clip(end=90102)):
            t.GetSelectedClips.side_effect = [[self.video], [replacement]]
            self.denied("target_changed")
            replacement.AddTransition.assert_not_called()
        t.GetSelectedClips.side_effect = None
        self.focus.side_effect = [True, False]
        self.denied("focus_changed")

    def test_transition_failures_never_retry(self):
        self.timeline.GetSelectedClips.return_value = [self.video]
        self.row.update(method="simple_transition")
        self.video.AddTransition.return_value = None
        self.assertEqual(self.dispatch()["error"], "transition_rejected")
        self.video.AddTransition.assert_called_once()
        self.video.AddTransition.reset_mock()
        self.video.AddTransition.side_effect = RuntimeError("disconnected")
        self.assertEqual(self.dispatch()["error"], "api_error")
        self.video.AddTransition.assert_called_once()


if __name__ == "__main__":
    unittest.main()
