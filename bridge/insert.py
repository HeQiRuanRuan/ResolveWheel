"""One-shot transitions. Titles and generators are handled by Resolve's native search."""

from math import isfinite


NATIVE_SEARCH_METHODS = frozenset((
    "title", "fusion_title", "generator", "fusion_generator", "ofx_generator",
))
TRANSITIONS = {
    "simple_transition": "simple",
    "fusion_transition": "fusion",
    "ofx_transition": "ofx",
    "audio_transition": "audio",
}


class Rejected(Exception):
    """The preflight check failed before any change was requested."""


def _text(value):
    return isinstance(value, str) and bool(value.strip()) and not any(
        c in "\x7f\u2028\u2029" or ord(c) < 32 for c in value
    )


def _template(rows, key):
    matches = [row for row in rows if isinstance(row, dict) and row.get("id") == key]
    if len(matches) != 1:
        raise Rejected("template_unavailable")
    method, value = matches[0].get("method"), matches[0].get("value")
    if not _text(method) or not _text(value):
        raise Rejected("template_unavailable")
    if method in NATIVE_SEARCH_METHODS:
        raise Rejected("native_search_required")
    if method not in TRANSITIONS:
        raise Rejected("template_unavailable")
    return method, value


def _context(app):
    project = app.GetProjectManager().GetCurrentProject()
    if project is None:
        raise Rejected("no_project")
    timeline = project.GetCurrentTimeline()
    if timeline is None:
        raise Rejected("no_timeline")
    identity = project.GetUniqueId(), timeline.GetUniqueId()
    if not all(map(_text, identity)):
        raise Rejected("target_changed")
    return identity, timeline


def _number(value):
    return type(value) in (float, int) and isfinite(value)


def _selection(timeline, position):
    # Capture the selected edge before looking up the catalog. The same clip
    # can be moved, trimmed, or put on another track while the lookup runs.
    selected = timeline.GetSelectedClips()
    found = {"video": [], "audio": []}
    for item in selected or []:
        media = item.GetType()
        if media == "generator":  # Native titles and generators live on video tracks.
            media = "video"
        if media in found and len(found[media]) < 2:
            edge = item.GetStart() if position == "start" else item.GetEnd()
            found[media].append((item.GetUniqueId(), item.GetTrackTypeAndIndex(), edge, item))
    return found if selected else None


def _clip(timeline, selection, media):
    if selection is None:
        raise Rejected("no_selection")
    matches = selection[media]
    if not matches:
        raise Rejected("wrong_media")
    if len(matches) > 1:
        raise Rejected("multiple_selection")
    uid, track, edge, item = matches[0]
    if (not _text(uid) or not _number(edge) or not isinstance(track, list)
            or len(track) != 2 or track[0] != media or type(track[1]) is not int or track[1] < 1):
        raise Rejected("target_changed")
    if timeline.GetIsTrackLocked(*track) is not False:
        raise Rejected("track_locked")
    return (uid, track, edge), item


def _check_edge(timeline, track, edge):
    # Some Resolve releases expose existing transitions as timeline items.
    # Do not replace one that already occupies this edge.
    items = timeline.GetItemListInTrack(*track)
    if not isinstance(items, list):
        raise Rejected("target_changed")
    for item in items:
        if item.GetType() == "transition" and item.GetStart() <= edge <= item.GetEnd():
            raise Rejected("transition_exists")


def apply_template(app, request, foreground_matches, catalog_fn):
    """Validate the selected edge twice. Never retry an uncertain native call."""
    try:
        if (not isinstance(request, dict) or request.get("op") != "template"
                or not _text(request.get("id"))):
            raise Rejected("invalid_template")
        if request.get("page") != "edit":
            raise Rejected("unsupported_page")
        pid, window = request.get("pid"), request.get("window")
        if type(pid) is not int or pid <= 0 or type(window) is not int or window <= 0:
            raise Rejected("focus_changed")
        # Older clients can still submit title/generator jobs. Do not run any
        # Resolve action for them, even if a catalog entry changed in the meantime.
        expected = request.get("expected_method")
        if isinstance(expected, str) and expected in NATIVE_SEARCH_METHODS:
            raise Rejected("native_search_required")
        if not foreground_matches(pid, window):
            raise Rejected("focus_changed")
        if app.GetCurrentPage() != "edit":
            raise Rejected("page_changed")
        before, timeline = _context(app)
        position = request.get("position")
        selected = _selection(timeline, position)
        method, value = _template(catalog_fn(app), request["id"])
        if request.get("expected_method", method) != method:
            raise Rejected("template_unavailable")
        alignment, duration = request.get("alignment"), request.get("duration")
        if (position not in ("start", "end") or alignment not in ("left", "center", "right")
                or type(duration) is not int or not 0 <= duration <= 1000):
            raise Rejected("invalid_template")
        category = TRANSITIONS[method]
        media = "audio" if category == "audio" else "video"
        target, _ = _clip(timeline, selected, media)
        _check_edge(timeline, target[1], target[2])
        argument = dict(type=value, category=category, position=position, alignment=alignment)
        if duration:
            argument["duration"] = duration

        after, timeline = _context(app)
        if before != after:
            raise Rejected("target_changed")
        current, item = _clip(timeline, _selection(timeline, position), media)
        if target != current:
            raise Rejected("target_changed")
        _check_edge(timeline, current[1], current[2])
        call = getattr(item, "AddTransition", None)
        if not callable(call):
            raise Rejected("template_unavailable")
        if app.GetCurrentPage() != "edit":
            raise Rejected("page_changed")
        if not foreground_matches(pid, window):
            raise Rejected("focus_changed")
        if not call(argument):
            raise Rejected("transition_rejected")
        return {"ok": True}
    except Rejected as exc:
        return {"ok": False, "error": str(exc)}
    except Exception:
        return {"ok": False, "error": "api_error"}
