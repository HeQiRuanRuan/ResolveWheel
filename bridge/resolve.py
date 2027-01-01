"""Private UTF-8 JSON-lines bridge for the ResolveWheel host. No network listener."""

import json
import os
from pathlib import Path
import re
import sys
import tempfile

# Resolve's embedded interpreter can omit the script directory from sys.path.
if __name__ == "__main__":
    sys.path.insert(0, str(Path(__file__).resolve().parent))


PAGES = frozenset("media photo cut edit fusion color fairlight deliver".split())
TIMECODE = re.compile(r"(\d{2}):([0-5]\d):([0-5]\d)[:;](\d{2,3})")
COLORS = frozenset(
    "Blue Cyan Green Yellow Red Pink Purple Fuchsia Rose Lavender Sky Mint Lemon Sand Cocoa Cream".split()
)


def fail(reason):
    return {"ok": False, "error": reason}


def connect():
    import DaVinciResolveScript
    return DaVinciResolveScript.scriptapp("Resolve")


def timecode_frames(tc, rate, drop):
    """Convert timecode labels to absolute timeline frames, including NTSC drop-frame."""
    match = TIMECODE.fullmatch(tc)
    fps = round(rate)
    if match is None or not 1 <= fps <= 240:
        raise ValueError("unsupported timecode")
    h, m, s, f = map(int, match.groups())
    if f >= fps:
        raise ValueError("bad frame")
    minutes = h * 60 + m
    frame = (minutes * 60 + s) * fps + f
    if drop:
        if fps not in (30, 60, 120) or abs(rate - fps * 1000 / 1001) > 0.005:
            raise ValueError("unsupported drop-frame rate")
        skipped = fps // 15
        if m % 10 and not s and f < skipped:
            raise ValueError("skipped frame")
        frame -= skipped * (minutes - minutes // 10)
    return frame


def inverse_timecode(frame, rate, drop):
    """Format a non-negative timeline frame as a timecode, wrapping at midnight."""
    if (type(frame) is not int or frame < 0 or type(drop) is not bool
            or type(rate) not in (int, float) or not 1 <= rate <= 240):
        raise ValueError("invalid frame or rate")
    fps = round(rate)
    frame %= timecode_frames("24:00:00:00", rate, drop)
    if drop:
        # Each ten-minute block starts with one full minute. The next nine
        # minutes each omit the first 2, 4 or 8 timecode labels.
        skipped = fps // 15
        minute = fps * 60
        blocks, offset = divmod(frame, 10 * minute - 9 * skipped)
        shortened = 0 if offset < minute else 1 + (offset - minute) // (minute - skipped)
        frame += (blocks * 9 + shortened) * skipped
    seconds, f = divmod(frame, fps)
    minutes, s = divmod(seconds, 60)
    h, m = divmod(minutes, 60)
    sep = ";" if drop else ":"
    width = 3 if fps >= 100 else 2
    return f"{h:02}:{m:02}:{s:02}{sep}{f:0{width}d}"


def marker_frame(timeline):
    getter = getattr(timeline, "GetSettings", None)
    settings = getter() if callable(getter) else timeline.GetSetting()
    raw_rate = str(settings["timelineFrameRate"])
    rate = float(raw_rate.split()[0])
    tc = timeline.GetCurrentTimecode()
    drop = (";" in tc or raw_rate.endswith(" DF")
            or str(settings.get("timelineDropFrameTimecode", "0")) == "1")
    # GetStartFrame uses the timeline's absolute timecode origin. AddMarker uses
    # the relative offset. Reject offsets we cannot confidently identify.
    start = timeline.GetStartFrame()
    offset = timecode_frames(tc, rate, drop) - start
    if offset < 0:
        offset += timecode_frames("24:00:00:00", rate, drop)
    if not 0 <= offset < timeline.GetEndFrame() - start:
        raise ValueError("outside the timeline")
    return offset


def foreground_matches(pid, window=None):
    """Check again after any blocking Resolve calls, just before an action."""
    if type(pid) is not int or not 0 < pid <= 0xffffffff:
        return False
    if window is not None and (type(window) is not int or window <= 0):
        return False
    import ctypes
    from ctypes import wintypes
    user = ctypes.windll.user32
    user.GetForegroundWindow.restype = wintypes.HWND
    user.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
    foreground = user.GetForegroundWindow()
    actual = wintypes.DWORD()
    return bool(foreground and (window is None or foreground == window)
                and user.GetWindowThreadProcessId(foreground, ctypes.byref(actual))
                and actual.value == pid)


def action(app, request):
    page = request.get("page")
    command = request.get("id")
    if page not in PAGES or not isinstance(command, str):
        return fail("invalid_action")
    manager = app.GetProjectManager()
    project = manager.GetCurrentProject()
    if project is None:
        return fail("no_project")
    if app.GetCurrentPage() != page:
        return fail("page_changed")
    if not foreground_matches(request.get("pid"), request.get("window")):
        return fail("focus_changed")

    kind, _, arg = command.partition(":")
    if kind == "page" and arg in PAGES:
        ok = app.OpenPage(arg)
    elif command == "save":
        ok = manager.SaveProject()
    elif kind == "marker" and arg in COLORS:
        timeline = project.GetCurrentTimeline()
        if timeline is None:
            return fail("no_timeline")
        try:
            offset = marker_frame(timeline)
        except (TypeError, KeyError, ValueError, OverflowError):
            return fail("invalid_playhead")
        if app.GetCurrentPage() != page:
            return fail("page_changed")
        if not foreground_matches(request.get("pid"), request.get("window")):
            return fail("focus_changed")
        ok = timeline.AddMarker(offset, arg, "", "", 1)
    else:
        return fail("invalid_action")
    return {"ok": True} if ok else fail("action_rejected")


class EffectError(Exception):
    """A failed precondition. No AddEffect call has been made."""


def effect_text(value):
    return isinstance(value, str) and bool(value.strip()) and not any(
        ord(c) < 32 or c in "\x7f\u2028\u2029" for c in value
    )


def media_effects(app, media):
    getter = getattr(app, "GetEffectsList", None)
    rows = getter(media) if callable(getter) else None
    if not isinstance(rows, list):
        raise EffectError("effects_unavailable")
    allowed = ("audio",) if media == "audio" else ("ofx", "fusion")
    for row in rows:
        if (isinstance(row, dict) and row.get("category") in allowed
                and effect_text(row.get("id")) and effect_text(row.get("name"))):
            yield row["category"], row["id"], row["name"]


def effect_catalog(app):
    effects = {}
    for media in ("video", "audio", "photo"):
        for category, effect_id, name in media_effects(app, media):
            key = (category, effect_id)
            if key not in effects:
                effects[key] = {"category": category, "id": effect_id, "name": name, "media": []}
            if media not in effects[key]["media"]:
                effects[key]["media"].append(media)
    if not effects:
        raise EffectError("effects_unavailable")
    return {"ok": True, "effects": list(effects.values())}


def effect_target(app, media):
    """Read one explicit target. Never substitute the clip under the playhead."""
    project = app.GetProjectManager().GetCurrentProject()
    if project is None:
        raise EffectError("no_project")
    if media == "photo":
        container = project.GetCurrentPhotoAlbum()
        item = container.GetCurrentItem() if container is not None else None
        if item is None:
            raise EffectError("no_photo")
    else:
        container = project.GetCurrentTimeline()
        if container is None:
            raise EffectError("no_timeline")
        selected = container.GetSelectedClips()
        if not selected:
            raise EffectError("no_selection")
        # Linked video and audio can both be selected. Only one matching
        # timeline item is unambiguous, independent of the selection order.
        item = None
        for clip in selected:
            if clip.GetType() == media:
                if item is not None:
                    raise EffectError("multiple_selection")
                item = clip
        if item is None:
            raise EffectError("wrong_media")
        track = item.GetTrackTypeAndIndex()
        if (not isinstance(track, list) or len(track) != 2 or track[0] != media
                or type(track[1]) is not int or track[1] < 1):
            raise EffectError("target_changed")
        if container.GetIsTrackLocked(*track) is not False:
            raise EffectError("track_locked")
    identity = (project.GetUniqueId(), container.GetUniqueId(), item.GetUniqueId())
    if not all(isinstance(uid, str) and uid for uid in identity):
        raise EffectError("target_changed")
    return identity, item


def apply_effect(app, request):
    page, category, effect_id = request.get("page"), request.get("category"), request.get("id")
    if category not in ("audio", "ofx", "fusion") or not effect_text(effect_id):
        return fail("invalid_effect")
    if page == "photo" and category != "audio":
        media = "photo"
    elif page in ("edit", "cut") or (page == "fairlight" and category == "audio"):
        media = "audio" if category == "audio" else "video"
    else:
        return fail("unsupported_page")

    pid, window = request.get("pid"), request.get("window")
    if window is None or not foreground_matches(pid, window):
        return fail("focus_changed")
    if app.GetCurrentPage() != page:
        return fail("page_changed")
    before, _ = effect_target(app, media)
    if not any((cat, key) == (category, effect_id) for cat, key, _ in media_effects(app, media)):
        return fail("effect_unavailable")
    # Native calls can block. Re-read the live project, container and item
    # rather than applying to an object retained across a selection change.
    after, item = effect_target(app, media)
    if before != after:
        return fail("target_changed")
    if app.GetCurrentPage() != page:
        return fail("page_changed")
    if not foreground_matches(pid, window):
        return fail("focus_changed")
    result = item.AddEffect(category, effect_id)
    return {"ok": True} if result else fail("effect_rejected")


class PresetError(Exception):
    pass


# Resolve 21 exports custom mappings as a short import + differences file.
# The current preset uses CR CR LF, while the factory preset uses CR LF.
# Keep all non-directive bytes intact, including blank lines and unbindings.
IMPORT = re.compile(rb'^[ \t]*import\b([^\r\n]*)(?:\r*\n|\Z)', re.MULTILINE)


def expanded_preset(app, name, directory, chain=()):
    key = name.casefold()
    if key in chain:
        raise PresetError("preset_cycle")
    if len(chain) >= 8:
        raise PresetError("preset_depth")
    path = directory / (os.urandom(10).hex() + ".txt")
    if not app.ExportKeyboardPreset(name, str(path)):
        raise PresetError("export_failed")
    if not path.is_file() or not path.stat().st_size:
        raise PresetError("empty_export")
    data = path.read_bytes()
    if data.startswith(b"\xef\xbb\xbf"):
        data = data[3:]
    directive = IMPORT.search(data)
    if not directive:
        return data
    match = re.fullmatch(rb'[ \t]+"([^"\r\n]+)"[ \t]*', directive.group(1))
    if not match or IMPORT.search(data, directive.end()):
        raise PresetError("invalid_import")
    try:
        parent = match.group(1).decode("utf-8")
    except UnicodeDecodeError:
        raise PresetError("invalid_import") from None
    base = expanded_preset(app, parent, directory, chain + (key,))
    return (data[:directive.start()] + b"# ResolveWheel base begin\n" + base
            + b"\n# ResolveWheel overrides\n" + data[directive.end():])


def export_preset(app, path):
    if not isinstance(path, str) or not path:
        return fail("invalid_destination")
    target = Path(path)
    if (not target.is_absolute() or target.suffix.lower() != ".txt"
            or not target.parent.is_dir() or target.exists() or target.is_symlink()):
        return fail("invalid_destination")
    preset = app.GetCurrentKeyboardPreset()
    if not preset:
        return fail("export_failed")
    try:
        with tempfile.TemporaryDirectory(prefix="rw-", dir=target.parent) as temporary:
            merged = expanded_preset(app, preset, Path(temporary))
    except PresetError as err:
        return fail(str(err))
    if preset != app.GetCurrentKeyboardPreset():
        return fail("preset_changed")
    with target.open("xb") as output:
        output.write(merged)
    return {"ok": True, "preset": preset}


def optional(app, method, default):
    try:
        return getattr(app, method)() or default
    except Exception:
        # Older Resolve releases can report a missing API as an exception.
        return default


def search_context(app):
    """Return a read-only snapshot for the host's native search action."""
    if app.GetCurrentPage() != "edit":
        return fail("page_changed")
    project = app.GetProjectManager().GetCurrentProject()
    if project is None:
        return fail("no_project")
    timeline = project.GetCurrentTimeline()
    if timeline is None:
        return fail("no_timeline")
    project_id, timeline_id = project.GetUniqueId(), timeline.GetUniqueId()
    if not effect_text(project_id) or not effect_text(timeline_id):
        return fail("target_changed")
    preset = optional(app, "GetCurrentKeyboardPreset", "")
    marks = timeline.GetMarkInOut()
    if not isinstance(marks, dict) or marks.get("video", {}) != {}:
        return fail("video_marks")
    tc = timeline.GetCurrentTimecode()
    if not isinstance(tc, str) or TIMECODE.fullmatch(tc) is None:
        return fail("invalid_playhead")
    if app.GetCurrentPage() != "edit":
        return fail("page_changed")
    return {"ok": True, "page": "edit", "preset": preset, "project": True,
            "project_id": project_id, "timeline_id": timeline_id, "timecode": tc}


class Bridge:
    def __init__(self, connector=connect):
        self.connector = connector
        self.app = None
        self.studio = False

    def handle(self, request):
        if not isinstance(request, dict) or request.get("op") not in (
                "status", "action", "export", "effects", "effect", "templates", "template",
                "search_context"):
            return fail("invalid_request")
        try:
            if self.app is None:
                self.app = self.connector()
                if self.app is None:
                    return fail("unavailable")
                self.studio = bool(optional(self.app, "IsStudio", False))
            app = self.app
            if request["op"] == "search_context":
                return search_context(app)
            if request["op"] == "action":
                return action(app, request)
            if request["op"] == "export":
                return export_preset(app, request.get("path"))
            if request["op"] == "effects":
                return effect_catalog(app)
            if request["op"] == "effect":
                return apply_effect(app, request)
            if request["op"] in ("templates", "template"):
                # Load these only on demand so a missing optional module does
                # not prevent shortcut, status or clip-effect requests.
                from templates import template_catalog
                if request["op"] == "templates":
                    linked = {}
                    rows = template_catalog(app, linked)
                    return {"ok": True, "templates": rows, "linked": linked}
                from insert import apply_template
                return apply_template(app, request, foreground_matches, template_catalog)
            page = app.GetCurrentPage()
            project = app.GetProjectManager().GetCurrentProject()
            return {
                "ok": True,
                "page": page if page in PAGES else "",
                "project": project is not None,
                "studio": self.studio,
                "preset": optional(app, "GetCurrentKeyboardPreset", ""),
            }
        except EffectError as err:
            return fail(str(err))
        except Exception:
            # Never replay a failed action. The next request gets a new connection.
            self.app = None
            return fail("api_error")


def serve(reader, writer, bridge):
    for line in reader:
        try:
            request = json.loads(line.decode("utf-8"))
            response = bridge.handle(request)
            data = json.dumps(response, ensure_ascii=True, separators=(",", ":"))
        except (ValueError, TypeError, RecursionError):
            data = '{"ok":false,"error":"invalid_request"}'
        writer.write(data.encode("ascii") + b"\n")
        writer.flush()


if __name__ == "__main__":
    # Keep stdout exclusively for protocol frames, including when the native
    # scripting module prints messages before or during scriptapp().
    out = sys.stdout.fileno()
    with os.fdopen(os.dup(out), "wb") as pipe, open(os.devnull, "wb") as sink:
        os.dup2(sink.fileno(), out)
        serve(sys.stdin.buffer, pipe, Bridge())
