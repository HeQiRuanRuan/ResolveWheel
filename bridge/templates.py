"""Read the Resolve template catalogue without opening or executing any preset."""

from collections import Counter
import hashlib
import os
from pathlib import Path
import stat
import struct
import zipfile


MAX_PACK_BYTES = 256 * 1024 * 1024
MAX_SETTING_BYTES = 16 * 1024 * 1024
MAX_MEMBERS = 24000
MAX_FILES = 50000
MAX_ROWS = 8192
MAX_DEPTH = 16


def _valid(text, limit=255):
    return (isinstance(text, str) and 0 < len(text) <= limit and text.strip()
            and all(c.isprintable() or c == "\u3000" for c in text))


def _read(call):
    # Older versions and temporarily unavailable scripting methods are optional.
    try:
        result = call()
    except Exception:
        return ()
    if isinstance(result, dict):
        return result.values()
    return result if isinstance(result, (list, tuple)) else ()


def _id(*parts):
    return "t_" + hashlib.sha256("\0".join(parts).encode("utf-8")).hexdigest()


def _roots(app):
    roots = {}
    for key, source, env, relative in (
            ("user", "用户模板", "APPDATA", "Blackmagic Design/DaVinci Resolve/Support/Fusion/Templates"),
            ("shared", "公共模板", "PROGRAMDATA", "Blackmagic Design/DaVinci Resolve/Fusion/Templates"),
            ("app", "安装目录", "ProgramFiles", "Blackmagic Design/DaVinci Resolve/Fusion/Templates")):
        if os.getenv(env):
            root = Path(os.environ[env]) / relative
            roots[root] = (key, source)
    for path in _read(lambda: app.Fusion().MapPathSegments("Templates:")):
        if _valid(path, 1024) and not path.startswith(("\\\\", "//")):
            root = Path(os.path.normpath(path))
            if root.is_absolute() and root != root.parent:
                roots.setdefault(root, (_id(str(root).casefold()), "自定义模板"))
    return roots


def _safe_parts(path):
    if not _valid(path, 768):
        return ()
    parts = path.replace("\\", "/").split("/")
    if len(parts) > MAX_DEPTH or any(
            not p or ":" in p or p.startswith((".", "__MACOSX"))
            for p in parts):
        return ()
    return parts


def _in_pack(path):
    """Only inspect the central directory. Bound its size before ZipFile parses it."""
    with path.open("rb") as stream:
        size = os.fstat(stream.fileno()).st_size
        if not 22 <= size <= MAX_PACK_BYTES:
            return
        stream.seek(max(0, size - 65557))
        tail = stream.read(65557)
        end = tail.rfind(b"PK\x05\x06")
        if end < 0 or len(tail) - end < 22:
            return
        entries, length = struct.unpack_from("<HI", tail, end + 10)
        if (entries > MAX_MEMBERS or length > 8 * 1024 * 1024
                or (end >= 20 and tail[end - 20:end - 16] == b"PK\x06\x07")):
            return
        with zipfile.ZipFile(stream) as archive:
            members = archive.infolist()
            if len(members) > MAX_MEMBERS:
                return
            for entry in members:
                if (not entry.filename.lower().endswith(".setting") or entry.flag_bits & 1
                        or entry.file_size > MAX_SETTING_BYTES
                        or stat.S_ISLNK(entry.external_attr >> 16)):
                    continue
                parts = _safe_parts(entry.orig_filename)
                if parts:
                    yield parts


def _entries(root):
    remaining = MAX_FILES
    pending = [(root, 0)]
    while pending and remaining > 0:
        directory, depth = pending.pop()
        try:
            if not _regular(directory.lstat(), directory=True):
                continue
            with os.scandir(directory) as entries:
                for entry in entries:
                    remaining -= 1
                    if remaining < 0:
                        return
                    try:
                        info = entry.stat(follow_symlinks=False)
                        path = Path(entry.path)
                        if _regular(info, directory=True) and depth < MAX_DEPTH:
                            pending.append((path, depth + 1))
                            continue
                        if not _regular(info):
                            continue
                        relative = path.relative_to(root).as_posix()
                        parts = _safe_parts(relative)
                        if not parts:
                            continue
                        if path.suffix.lower() == ".setting" and info.st_size <= MAX_SETTING_BYTES:
                            yield "", parts
                        elif path.suffix.lower() in (".drfx", ".zip") and info.st_size <= MAX_PACK_BYTES:
                            for member in _in_pack(path):
                                yield relative, member
                    except (OSError, ValueError, zipfile.BadZipFile, NotImplementedError, struct.error):
                        continue
        except OSError:
            continue


def _regular(info, directory=False):
    if getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        return False
    return stat.S_ISDIR(info.st_mode) if directory else stat.S_ISREG(info.st_mode)


def _row(category, key, name, group, origin, method, value, detail, third_party=False):
    return dict(category=category, id=key, name=name, group=group, origin=origin,
                method=method, value=value, detail=detail, third_party=third_party)


# Resolve provides insertion functions but no list methods for these native items.
# Keep the labels and invocation names separate. Never retry using another locale.
BUILTINS = (
    ("title_text_plus", "Text+", "Text+", "fusion_title"),
    ("title_text", "文本", "文本", "title"),
    ("title_scroll", "滚动字卡", "Scroll", "search"),
    ("generator_solid", "纯色", "Solid Color", "generator"),
    ("generator_grey", "灰渐变", "Grey Scale", "generator"),
    ("generator_smpte", "SMPTE彩条", "SMPTE Color Bar", "generator"),
    ("generator_ebu", "EBU彩条", "EBU Color Bar", "generator"),
    ("generator_window", "窗口", "Window", "generator"),
    ("generator_four_color", "四色渐变", "Four Color Gradient", "generator"),
    ("generator_ten_step", "10级灰阶", "10 Step", "generator"),
    ("transition_cross_dissolve", "交叉叠化", "Cross Dissolve", "simple_transition"),
    ("transition_smooth_cut", "平滑剪接", "Smooth Cut", "simple_transition"),
    ("transition_dip_to_color", "浸入颜色叠化", "Dip To Color Dissolve", "simple_transition"),
    ("transition_additive", "加亮叠化", "Additive Dissolve", "simple_transition"),
    ("transition_non_additive", "非加亮叠化", "Non-Additive Dissolve", "simple_transition"),
    ("transition_blur", "模糊叠化", "Blur Dissolve", "simple_transition"),
    ("transition_push", "推移", "Push", "simple_transition"),
    ("transition_slide", "滑动", "Slide", "simple_transition"),
    ("transition_band_wipe", "栅条划像", "Band Wipe", "simple_transition"),
    ("transition_barn_door", "双侧平推门", "Barn Door", "simple_transition"),
    ("transition_wipe", "划像", "Wipe", "search"),
    ("transition_audio_crossfade", "交叉淡变 0dB", "Cross Fade 0 dB", "audio_transition"),
    ("transition_audio_crossfade_plus", "交叉淡变 +3dB", "Cross Fade +3 dB", "audio_transition"),
    ("transition_audio_crossfade_minus", "交叉淡变 -3dB", "Cross Fade -3 dB", "audio_transition"),
)

# Retain the old search terms alongside Resolve's localized display labels.
ALIASES = {
    "Smooth Cut": "平滑切换", "Dip To Color Dissolve": "叠化到指定色",
    "Additive Dissolve": "加法叠化", "Non-Additive Dissolve": "非加法叠化",
    "Band Wipe": "条带划像", "Barn Door": "开门划像",
}


def _builtin_rows():
    groups = {"title": "内置标题", "generator": "内置生成器", "transition": "内置转场"}
    for key, name, value, method in BUILTINS:
        category = key.split("_", 1)[0]
        group = "音频转场" if key.startswith("transition_audio_") else groups[category]
        detail = "Text · 中文界面" if key == "title_text" else value
        if value in ALIASES:
            detail += " · " + ALIASES[value]
        if method == "audio_transition":
            detail += " · " + value.replace("Cross Fade", "音频交叉淡化")
        yield _row(category, key, name, group, "达芬奇内置", method, value, detail)


def _classify(parts, covered, origins, origin):
    # Accommodate archives with a wrapper folder before Edit/.
    dirs = [part.casefold() for part in parts[:-1]]
    if "edit" not in dirs:
        # Fusion flow tools, examples and shaders cannot be inserted on Edit.
        return None
    dirs = dirs[dirs.index("edit") + 1:]
    kind = dirs[0] if dirs else ""
    if kind == "titles":
        if "subtitles" in dirs:
            return "title", "字幕模板", "search"
        return "title", "Fusion 标题", "fusion_title"
    if kind == "generators":
        group = "Stinger 转场" if "stinger transitions" in dirs else "Fusion 生成器"
        return "generator", group, "fusion_generator"
    if kind == "transitions":
        return "transition", "Fusion 转场", "fusion_transition"
    if kind == "effects":
        effect = "/".join(dirs[1:] + [parts[-1][:-8].casefold()])
        matches = [raw for raw, key in covered.items() if key == effect or key.endswith("/" + effect)]
        if matches:
            # De-duplicate even on ambiguity. Only attach a source when both
            # the file and the API ID are unique, including across packs.
            for raw in matches:
                origins[raw] = origin if len(matches) == 1 and raw not in origins else None
            return None
        return "template", "剪辑特效", "search"
    return "template", "剪辑模板", "search"


def _lookup(row):
    # Resolve disambiguates built-in vs Fusion transitions by category.
    # Within a single API that accepts a bare name the folder is lost.
    domain = row["method"]
    if domain == "search" and row["id"].startswith("t_"):
        domain = "fusion_" + row["category"]
    return row["category"], domain, row["value"].casefold()


def template_catalog(app, linked=None):
    """Build a catalogue, optionally recording unambiguous third-party Fusion IDs."""
    rows = {row["id"]: row for row in _builtin_rows()}
    origins = {}
    covered = {e["id"]: e["id"].replace("\\", "/").casefold()
               for e in _read(lambda: app.GetEffectsList("video"))
               if isinstance(e, dict) and e.get("category") == "fusion" and _valid(e.get("id"), 2048)}
    for name in _read(lambda: app.GetFairlightPresets()):
        if len(rows) >= MAX_ROWS:
            break
        if _valid(name):
            key = _id("fairlight", name)
            rows[key] = _row("preset", key, name, "Fairlight 时间线预设", "达芬奇预设",
                             "fairlight", name, "仅供检索，需在 Fairlight 手动应用到整条时间线")
    for root, (source, origin) in _roots(app).items():
        if len(rows) >= MAX_ROWS:
            break
        for pack, parts in _entries(root):
            name = parts[-1][:-8]
            if not _valid(name):
                continue
            builtin = source == "app" and pack.casefold() == "templates.drfx"
            kind = _classify(parts, covered, origins, None if builtin else origin)
            if not kind:
                continue
            category, group, method = kind
            relative = "/".join(parts)
            detail = pack + " / " + relative if pack else relative
            key = _id(source, pack, relative)
            repeated = key in rows
            if repeated:
                detail += " · 包内路径重复，请手动确认"
                method = "search"
            elif pack.lower().endswith(".zip"):
                method = "search"
            rows[key] = _row(category, key, name, group, "达芬奇内置" if builtin else origin,
                             method, name, detail, not builtin)
            if repeated:
                rows[key]["ambiguous"] = True
            if len(rows) >= MAX_ROWS:
                break

    if linked is not None:
        linked.update((key, origin) for key, origin in origins.items() if origin is not None)

    # Name-only insertion cannot select between two identically named presets.
    counts = Counter(map(_lookup, rows.values()))
    for row in rows.values():
        if counts[_lookup(row)] > 1:
            row["method"] = "search"
            row["ambiguous"] = True
            row["detail"] += " · 同名项目"
        # Keep legacy slot IDs. Runtime confirmation also checks the live
        # cross-category catalogue and the selected result in the popup.
        if row["method"] == "search":
            row["id"] = "search_" + row["id"]
    return sorted(rows.values(), key=lambda r: (r["category"], r["group"], r["name"].casefold(), r["id"]))
