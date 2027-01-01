"""Verify that old overlay requests never edit a project through the Python bridge."""

import unittest
from unittest.mock import MagicMock, call

import insert


SEARCH_METHODS = ("title", "fusion_title", "generator", "fusion_generator", "ofx_generator")
SEARCH_REQUIRED = {"ok": False, "error": "native_search_required"}


class NativeSearchTests(unittest.TestCase):
    def setUp(self):
        self.app = MagicMock()
        self.app.GetCurrentPage.return_value = "edit"
        self.project = self.app.GetProjectManager.return_value.GetCurrentProject.return_value
        self.project.GetUniqueId.return_value = "project"
        self.timeline = self.project.GetCurrentTimeline.return_value
        self.timeline.GetUniqueId.return_value = "timeline"
        self.timeline.GetSelectedClips.return_value = []
        self.catalog = MagicMock()
        self.focus = MagicMock(return_value=True)

    def dispatch(self, **extra):
        request = dict(op="template", id="stable", page="edit", pid=89, window=42,
                       position="end", alignment="center", duration=0)
        request.update(extra)
        result = insert.apply_template(self.app, request, self.focus, self.catalog)
        self.assertEqual(result, SEARCH_REQUIRED)

    def test_explicit_search_jobs_never_contact_resolve(self):
        # A reused catalog ID must not turn an old overlay into a transition.
        self.catalog.return_value = [dict(id="stable", method="simple_transition", value="Dissolve")]
        for method in SEARCH_METHODS:
            with self.subTest(method=method):
                self.dispatch(expected_method=method)
        self.assertEqual(self.app.mock_calls, [])
        self.catalog.assert_not_called()

    def test_legacy_jobs_without_expected_method_are_read_only(self):
        for method in SEARCH_METHODS:
            with self.subTest(method=method):
                self.app.reset_mock()
                self.catalog.return_value = [dict(id="stable", method=method, value="Text+")]
                self.dispatch()
                self.assertEqual(self.project.method_calls, [call.GetCurrentTimeline(), call.GetUniqueId()])
                self.assertEqual(self.timeline.method_calls, [call.GetUniqueId(), call.GetSelectedClips()])

    def test_mislabeled_transition_cannot_insert_a_title(self):
        selected = MagicMock()
        selected.GetType.return_value = "video"
        self.timeline.GetSelectedClips.return_value = [selected]
        self.catalog.return_value = [dict(id="stable", method="fusion_title", value="Text+")]
        self.dispatch(expected_method="simple_transition")
        selected.AddTransition.assert_not_called()
        self.project.GetMediaPool.assert_not_called()
        self.assertEqual(self.timeline.method_calls, [call.GetUniqueId(), call.GetSelectedClips()])


if __name__ == "__main__":
    unittest.main()
