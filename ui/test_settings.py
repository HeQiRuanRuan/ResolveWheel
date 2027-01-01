"""Offline smoke test. All HTTP responses and command IDs are local fixtures."""

import hashlib
import json
import math
import os
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

ROOT = Path(__file__).resolve().parent
EXE = Path(sys.argv[1]).resolve() if __name__ == "__main__" and len(sys.argv) >= 2 else None
OUT = ROOT / "test-output"
URL = "http://127.0.0.1:43210/test/"
IDS = """
controlPlayToggle markMarkerAdd controlClipNext markOut fileSaveProject markIn controlClipPrev editUndo
controlLoop controlPlayAroundToPlayAroundCurrentSelection markMarkerModify controlMarkersNext controlStepForward
editMatchFrame controlGotoOut markClip editBladeRazor editPasteAttributes controlGotoIn markResetInOut
controlStepReverse controlMarkersPrev editSnapping editRedo
viewStillsStillGrab viewStillsStillPlay viewHighlightHighlight viewSplitScreenModeOnOffToggle nodesNext nodesAddSerial nodesAddParallel
nodesAddLayer nodesToggleCurrent nodesToggleAll nodesAddOutside nodesLabelCurrent nodesPrevious nodesAddBefore workspaceVideoScopesToggle
""".split()
LABELS = """
播放或暂停 添加标记 下一剪辑点 标记出点 保存项目 标记入点 上一剪辑点 撤销
循环播放 播放所选区域 修改标记 下一标记 前进一帧 匹配帧 跳到出点 标记片段 切开片段 粘贴属性 跳到入点 清除入出点 后退一帧 上一标记 吸附 重做
抓取静帧 播放静帧 高亮 分屏 下一节点 串行节点 并行节点 图层节点 节点开关 全部节点开关 外部节点 节点命名 上一节点 前置节点 示波器
""".split()
KEYS = """
Space M Down O Ctrl+S I Up Ctrl+Z Ctrl+/ / Shift+M Shift+Down Right F Shift+O X Ctrl+B Alt+V Shift+I Alt+X Left Shift+Up N Ctrl+Shift+Z
Ctrl+Alt+G Ctrl+Alt+F Shift+H Ctrl+Alt+W Alt+Shift+' Alt+S Alt+P Alt+L Ctrl+D Alt+D Alt+O Ctrl+O Alt+Shift+; Shift+S Ctrl+Shift+W
""".split()
SLOTS = ["key:" + s for s in IDS]
# Simulate an older v1 response. The editor must supply the default theme
# without marking the file as modified or forgetting layout customizations.
DEFAULTS = dict(
    version=1, mouse=True, keyboard=True, hold=False, trigger="F2", threshold=12,
    radius=200, preview=False, disabled_mouse_pages=[], trusted_scripts=[], aliases={}, snippets={},
    layouts=dict(common=SLOTS[:24], edit=SLOTS[:24], color=SLOTS[:8] + SLOTS[24:] + SLOTS[23:24]),
)
EFFECTS = [
    dict(category="ofx", name="高斯模糊", id="Resolve FX/Resolve FX 模糊/高斯模糊", media=["video", "photo"]),
    dict(category="fusion", name="Watermark", id="Fusion/Fusion Effects/Watermark", media=["video"]),
    dict(category="audio", name="Reverb", id="Audio FX/Fairlight FX/Reverb", media=["audio"]),
    dict(category="ofx", name="面部修饰", id="Resolve FX/Resolve FX 美化/面部修饰", media=["photo"]),
]
EFFECT_ACTIONS = [
    dict(id=f"effect:{e['category']}:{e['id']}", label=e["name"], source="效果", scope="all", detail=e["id"],
         media=e["media"], key=dict(ofx="OFX", fusion="Fusion", audio="音频")[e["category"]]) for e in EFFECTS
]
TEMPLATES = [
    dict(category=category, id=key, name=name, group=group, origin="示例工作室" if third_party else "内置",
         method=method, value=name, detail=group, third_party=third_party)
    for category, key, name, group, method, third_party in [
        ("title", "title_text_plus", "Text+", "Fusion 标题", "fusion_title", False),
        ("transition", "dissolve", "Cross Dissolve", "叠化", "simple_transition", False),
        ("transition", "sound", "Cross Fade", "音频转场", "audio_transition", False),
        ("transition", "fx_custom", "自定义转场", "转场包", "fusion_transition", True),
        ("generator", "solid", "纯色", "颜色", "generator", False),
        ("template", "custom", "自定义特效", "示例合集", "search", True),
        ("preset", "limiter", "限制器", "音频预设", "fairlight", False),
        ("title", "title_3d", "立体字幕", "立体标题", "search", True),
        ("title", "search_title_scroll", "滚动字卡", "内置标题", "search", False),
        ("transition", "search_transition_wipe", "划像", "内置转场", "search", False),
        ("template", "search_t_soft", "柔光滤镜", "剪辑特效", "search", False),
        ("generator", "search_t_grad", "渐变卡", "渐变", "search", False),
        ("template", "search_t_ambiguous", "同名特效", "剪辑特效", "search", False),
    ]
]
TEMPLATES[-1]["ambiguous"] = True
TEMPLATE_ACTIONS = [
    dict(t, id="template:" + t["id"], label=t["name"], source="模板", scope="edit",
         key="搜索" if t["method"] == "search" else
         dict(title="标题", generator="生成器", transition="转场", preset="仅查看", template="特效")[t["category"]])
    for t in TEMPLATES
]
STATE = dict(
    revision="missing",
    config=DEFAULTS, defaults=DEFAULTS, source="当前键盘预设 · 598 个命令", page="edit",
    effects_live=True,
    actions=[
        dict(id=i, label=l, key=k, source="快捷键", scope="all", detail=i[4:])
        for i, l, k in zip(SLOTS, LABELS, KEYS, strict=True)
    ] + [
        dict(id="key:fixture" + str(i), label="动作 " + str(i), key="Ctrl+L", source="快捷键",
             scope="all", detail="示例")
        for i in range(558)
    ] + [
        dict(id="key:editSearchInEffects", label="搜索效果", key="Shift+Space", source="快捷键",
             scope="edit", detail="editSearchInEffects"),
        dict(id="api:page:color", label="切换到调色", key="API", source="API", scope="all", detail="本地 Resolve 接口"),
        dict(id="script:sample.py:012345", label="示例脚本", key="PY", source="脚本", scope="all",
             detail="用户 · Utility/sample.py · 需兼容外部调用"),
    ] + EFFECT_ACTIONS
)


def check_effects_layout(page):
    """The effects list fills the space up to the refresh/status footer."""
    effects = page.locator("#effects")
    expect(effects).to_be_visible()
    expect(effects.locator('#native-search, [data-id^="key:editSearchInEffects"]')).to_have_count(0)
    expect(effects).not_to_contain_text("分配达芬奇原生搜索")
    items = effects.locator("#effect-list").bounding_box()
    footer = effects.locator(".library-foot").bounding_box()
    panel = effects.bounding_box()
    assert abs(items["y"] + items["height"] - footer["y"]) <= 1, (items, footer)
    assert abs(footer["y"] + footer["height"] - panel["y"] - panel["height"]) <= 1, (footer, panel)


def check_wheel_labels(page, labels):
    """Check the visible lines, including the corners near the sector cuts."""
    words = page.locator(".wedge .word")
    expect(words).to_have_text(labels)
    clipped = words.evaluate_all("""words => words.flatMap(word => {
        const wedge = word.closest('.wedge'), nodes = document.createTreeWalker(word, NodeFilter.SHOW_TEXT);
        const range = document.createRange();
        while (nodes.nextNode()) {
            range.selectNodeContents(nodes.currentNode);
            for (const line of range.getClientRects()) {
                for (const x of [line.left + 2, line.right - 2]) {
                    for (const y of [line.top + 3, line.bottom - 3]) {
                        if (!wedge.contains(document.elementFromPoint(x, y))) return [word.textContent];
                    }
                }
            }
        }
        return [];
    })""")
    assert not clipped, clipped


def check_appearance(page):
    page.set_viewport_size(dict(width=1520, height=1040))
    page.locator("#tab-appearance").click()
    panel = page.locator("#appearance")
    expect(panel).to_be_visible()
    radius = panel.locator("#radius")
    expect(radius).to_have_value("200")
    expect(panel.locator("button[data-theme]")).to_have_count(4)
    selected = panel.locator('button[data-theme][aria-pressed="true"]')
    expect(selected).to_have_attribute("data-theme", "amber")
    expect(page.locator("#save")).to_be_disabled()

    # While the thumb is down the preview follows the mouse. The whole drag
    # should then take just one undo to restore the original size.
    box = radius.bounding_box()
    y = box["y"] + box["height"] / 2
    page.mouse.move(box["x"] + box["width"] * .3, y)
    page.mouse.down()
    page.mouse.move(box["x"] + box["width"] * .8, y, steps=6)
    dragged = int(radius.input_value())
    assert 250 < dragged < 300
    expect(page.locator("#wheel")).to_have_css("width", f"{2 * dragged}px")
    page.mouse.up()
    page.locator("#undo").click()
    expect(radius).to_have_value("200")
    expect(page.locator("#save")).to_be_disabled()

    # Test the preview at 1:1 with enough space, then constrain its viewport.
    for r in (160, 200, 260, 300):
        panel.locator(f'button[data-radius="{r}"]').click()
        expect(radius).to_have_value(str(r))
        expect(panel.locator("#radius-value")).to_contain_text(str(r))
        expect(page.locator("#wheel")).to_have_css("width", f"{2 * r}px")
        if r >= 200:
            check_wheel_labels(page, LABELS[:24])
    page.locator('[data-page="color"]').click()
    check_wheel_labels(page, LABELS[:8] + LABELS[24:] + LABELS[23:24])
    page.locator('[data-page="edit"]').click()
    page.screenshot(path=OUT / "appearance.png")
    for w in (900, 375, 320):
        page.set_viewport_size(dict(width=w, height=720))
        width = page.locator("#wheel").bounding_box()["width"]
        expect(panel.locator("#size-preview")).to_contain_text(f"{round(width / 6)}%")
        actual = page.locator("body").evaluate("e => e.scrollWidth")
        assert actual <= w, (w, actual, page.locator("#bearing").bounding_box())
        assert panel.evaluate("e => e.scrollWidth <= e.clientWidth")
        expect(radius).to_have_value("300")
        assert width < 600
    page.set_viewport_size(dict(width=1366, height=820))
    panel.locator('button[data-radius="200"]').click()
    expect(page.locator("#save")).to_be_disabled()

    active_wedge = page.locator('.wedge[aria-pressed="true"]')
    accents = set()
    for theme in ("amber", "mint", "blue", "violet"):
        panel.locator(f'button[data-theme="{theme}"]').click()
        expect(selected).to_have_attribute("data-theme", theme)
        accents.add(active_wedge.evaluate("e => getComputedStyle(e).backgroundColor"))
    assert len(accents) == 4, accents
    page.locator("#undo").click()
    expect(selected).to_have_attribute("data-theme", "blue")
    page.locator("#redo").click()
    expect(selected).to_have_attribute("data-theme", "violet")
    radius.press("ArrowRight")
    expect(radius).to_have_value("201")
    page.locator("#undo").click()
    expect(radius).to_have_value("200")
    page.locator("#redo").click()
    expect(radius).to_have_value("201")
    panel.locator("#appearance-reset").click()
    expect(selected).to_have_attribute("data-theme", "amber")
    expect(radius).to_have_value("200")
    expect(page.locator("#save")).to_be_disabled()
    page.locator("#undo").click()
    expect(selected).to_have_attribute("data-theme", "violet")
    expect(radius).to_have_value("201")
    page.locator("#tab-library").click()


def smoke(p):
    saves, errors, unexpected = [], [], []
    state = dict(STATE)
    p.set_default_timeout(3500)
    p.on("pageerror", lambda error: errors.append(str(error)))

    def route(r):
        if r.request.url == URL:
            nonce = secrets.token_hex(24)
            html = (ROOT / "settings.html").read_text(encoding="utf-8").replace("__WHEEL_NONCE__", nonce)
            r.fulfill(body=html, content_type="text/html;charset=utf-8", headers={
                "Content-Security-Policy": f"default-src 'none'; script-src 'nonce-{nonce}'; style-src 'nonce-{nonce}'; "
                                           "img-src data:; connect-src 'self'; base-uri 'none'; "
                                           "frame-ancestors 'none'; form-action 'none'"
            })
        elif r.request.url == URL + "state":
            r.fulfill(json=state)
        elif r.request.url == URL + "save":
            assert r.request.method == "POST"
            assert r.request.headers["content-type"] == "application/json"
            assert r.request.headers["if-match"] == f'"{state["revision"]}"'
            saves.append(r.request.post_data_json)
            state["revision"] = hashlib.sha256(r.request.post_data_buffer).hexdigest()
            r.fulfill(json={"ok": True, "revision": state["revision"]})
        else:
            unexpected.append(r.request.url)
            r.abort()

    p.route("**/*", route)
    p.goto(URL)
    p.locator("#app").wait_for(state="visible")
    assert not errors, errors
    print(p.locator("header").aria_snapshot(), flush=True)
    assert p.locator("#actions button").count() == 600
    assert p.locator(".wedge").count() == 24
    assert p.locator(".wedge.inner").count() == 8
    assert p.locator("#save").is_disabled()

    def point(i):
        b = p.locator("#wheel").bounding_box()
        a = 2 * math.pi * (i / 8 if i < 8 else (i - 8) / 16)
        radius = 0.207 if i < 8 else 0.381
        return (b["x"] + b["width"] * (0.5 + radius * math.sin(a)),
                b["y"] + b["height"] * (0.5 - radius * math.cos(a)))

    def drag(start, end):
        p.mouse.move(*start)
        p.mouse.down()
        p.mouse.move(*end, steps=9)
        p.mouse.move(*end)
        p.mouse.up()

    def screenshot(file):
        p.mouse.move(1, 1)
        p.screenshot(path=OUT / file, full_page=True)

    screenshot("layout.png")
    wheel = p.locator("#wheel").bounding_box()
    guide = p.locator("#guide")
    expect(guide).to_be_hidden()
    for i in (2, 13):
        x, y = point(i)
        p.mouse.move(x, y)
        expect(guide).to_be_visible()
        assert abs(float(p.locator("#tip-ring").get_attribute("cx")) - x + wheel["x"]) < 1
        assert abs(float(p.locator("#tip-ring").get_attribute("cy")) - y + wheel["y"]) < 1
    p.screenshot(path=OUT / "guide.png")
    p.mouse.move(wheel["x"] + wheel["width"] / 2, wheel["y"] + wheel["height"] / 2)
    expect(guide).to_be_hidden()
    p.mouse.move(*point(7))
    expect(guide).to_be_visible()
    p.mouse.move(1, 1)
    expect(guide).to_be_hidden()
    for i in range(24):
        p.mouse.click(*point(i))
        assert p.locator(".wedge").nth(i).get_attribute("aria-pressed") == "true"
    check_appearance(p)
    drag(point(1), point(4))
    assert p.locator("#assigned").inner_text() == "添加标记"
    p.locator("#undo").click()
    assert p.locator("#assigned").inner_text() == "保存项目"
    p.locator("#query").fill("Shift+Down")
    assert p.locator("#actions .command").count() == 1
    item = p.locator("#actions .command").bounding_box()
    drag((item["x"] + 68, item["y"] + 22), point(2))
    assert p.locator("#assigned").inner_text() == "下一标记"
    expect(p.locator('#actions [aria-pressed="true"] .check')).to_have_count(1)
    # Change selection while the old row is filtered out, then show it again.
    p.locator("#query").fill("markMarkerAdd")
    p.mouse.click(*point(1))
    p.locator("#query").fill("")
    expect(p.locator('#actions [aria-pressed="true"]')).to_have_attribute("data-id", "key:markMarkerAdd")
    expect(p.locator("#actions .check")).to_have_count(1)
    p.locator('[data-page="color"]').click()
    p.mouse.click(*point(13))
    assert p.locator("#assigned").inner_text() == "串行节点"
    p.locator("#tab-preferences").click()
    p.set_viewport_size(dict(width=1024, height=680))
    screenshot("preferences.png")
    p.locator("#change-key").click()
    p.keyboard.press("Control+Shift+K")
    p.locator("#accept").click()
    p.locator("#hold").click()
    expect(p.locator("#radius")).to_be_hidden()
    p.locator("#threshold").press("ArrowLeft")
    p.locator("#preview").check()
    p.locator('#mouse-pages input[value="fusion"]').check()
    p.locator("#record-slot").click()
    p.keyboard.press("Alt+F2")
    p.locator("#accept").click()
    p.locator("#tab-library").click()
    p.locator('[data-page="media"]').click()
    p.locator('[data-kind="脚本"]').click()
    p.locator("#actions .command").click()
    p.locator("#trust").click()
    p.locator("#dismiss").click()
    expect(p.locator("#trust")).to_have_text("信任脚本")
    p.locator("#trust").click()
    p.locator("#accept").click()
    expect(p.locator("#trust")).to_have_text("取消信任")
    p.locator("#save").click()
    p.locator("#message").get_by_text("已同步").wait_for()
    assert len(saves) == 1
    data = saves[0]
    assert data["layouts"]["edit"][2] == "key:controlMarkersNext"
    assert data["layouts"]["color"][13] == "chord:Alt+F2"
    assert data["layouts"]["media"][13] == "script:sample.py:012345"
    assert data["layouts"]["common"][13] == "key:editMatchFrame"
    assert data["trusted_scripts"] == ["script:sample.py:012345"]
    assert data["threshold"] == 11 and data["radius"] == 201
    assert data["theme"] == "violet"
    assert data["trigger"] == "Ctrl+Shift+K" and data["hold"] and data["preview"]
    assert data["disabled_mouse_pages"] == ["fusion"]
    p.locator("#backup").click()
    with p.expect_download() as download:
        p.locator("#accept").click()
    exported = json.loads(download.value.path().read_text(encoding="utf-8"))
    assert exported["trusted_scripts"] == []
    assert exported["theme"] == "violet" and exported["radius"] == 201
    p.locator("#backup").click()
    with p.expect_file_chooser() as file:
        p.locator("#secondary").click()
    file.value.set_files(dict(name="backup.json", mimeType="application/json", buffer=json.dumps(data).encode()))
    p.locator("#accept").click()
    expect(p.locator("#trust")).to_have_text("信任脚本")
    p.locator("#save").click()
    p.locator("#message").get_by_text("已同步").wait_for()
    assert saves[-1]["trusted_scripts"] == []
    p.locator('[data-kind=""]').click()
    p.locator('[data-page="edit"]').click()

    def rename(new_name):
        p.locator("#rename").click()
        p.locator("#entry-name").fill(new_name)
        p.locator("#entry-submit").click()

    def import_data(backup):
        p.locator("#backup").click()
        with p.expect_file_chooser() as choose:
            p.locator("#secondary").click()
        choose.value.set_files(dict(name="backup.json", mimeType="application/json", buffer=json.dumps(backup).encode()))

    p.set_viewport_size(dict(width=1366, height=820))
    p.mouse.click(*point(0))
    rename("自定义的长名称")
    word = p.locator(".wedge .word").first
    expect(word).to_have_text("自定义的长名称")
    assert word.evaluate("e => e.getBoundingClientRect().height > parseFloat(getComputedStyle(e).fontSize) * 1.8")
    expect(p.locator("#assigned")).to_have_text("自定义的长名称")
    rename("123456789")
    expect(word).to_have_text("123456789")
    long_name = "电影感外观创建器" * 4
    rename(long_name)
    expect(p.locator("#assigned")).to_have_text(long_name)
    assert long_name in p.locator(".wedge").first.get_attribute("title")
    rename("")
    expect(word).to_have_text("播放或暂停")
    rename("我的播放")
    expect(p.locator("#assigned")).to_have_text("我的播放")
    expect(p.locator("#detail")).to_contain_text("播放或暂停")
    expect(p.locator("#hub-key")).to_have_text("Space")
    expect(p.locator(".wedge .word").nth(0)).to_have_text("我的播放")
    drag(point(0), point(2))
    expect(p.locator(".wedge .word").nth(2)).to_have_text("我的播放")
    p.locator("#rename").click()
    p.locator("#entry-reset").click()
    expect(p.locator("#assigned")).to_have_text("播放或暂停")
    p.locator("#undo").click()
    expect(p.locator("#assigned")).to_have_text("我的播放")
    p.locator("#query").fill("markMarkerAdd")
    p.locator("#actions .command").click()
    expect(p.locator("#assigned")).to_have_text("添加标记")
    p.locator("#undo").click()
    p.locator('[data-page="common"]').click()
    rename("跨页")
    p.locator('[data-page="cut"]').click()
    expect(p.locator("#assigned")).to_have_text("跨页")
    p.mouse.click(*point(1))
    rename("快编标记")
    expect(p.locator(".wedge .word").nth(2)).to_have_text("跨页")
    p.locator("#inherit").click()
    p.locator("#accept").click()
    expect(p.locator("#assigned")).to_have_text("添加标记")
    p.locator('[data-page="edit"]').click()
    p.locator("#tab-snippets").click()
    p.locator("#snippet-add").click()
    expect(p.locator("#entry-assign")).to_be_disabled()
    p.locator("#entry-name").fill("长" * 33)
    p.locator("#entry-value").fill("文本")
    expect(p.locator("#entry-error")).to_be_visible()
    expect(p.locator("#entry-assign")).to_be_disabled()
    p.locator("#entry-name").fill("素材路径")
    for invalid in ("  ", "换\n行", "含\t制表符", "A" * 1025, "🌲" * 513):
        p.locator("#entry-value").fill(invalid)
        expect(p.locator("#entry-submit")).to_be_disabled()
        expect(p.locator("#entry-assign")).to_be_disabled()
    folder = "  F:\\视频素材\\ABC - 剪辑 🎞  "
    p.locator("#entry-value").fill(folder)
    screenshot("snippet-edit.png")
    p.locator("#entry-assign").click()
    expect(p.locator("#assigned")).to_have_text("素材路径")
    expect(p.locator("#hub-key")).to_have_text("填入")
    rename("素材库")
    p.locator("#snippet-add").click()
    p.locator("#entry-name").fill("工作室")
    p.locator("#entry-value").fill("演示 & <文字> ©")
    p.locator("#entry-submit").click()
    expect(p.locator("#assigned")).to_have_text("素材库")
    expect(p.locator("#snippet-list .command")).to_have_count(2)
    p.locator("#snippet-query").fill("ABC")
    expect(p.locator("#snippet-list .command")).to_have_count(1)
    card = p.locator("#snippet-list .command").bounding_box()
    drag((card["x"] + 68, card["y"] + 20), point(6))
    expect(p.locator("#assigned")).to_have_text("素材路径")
    p.locator(".snippet-edit").click()
    expect(p.locator("#entry-value")).to_have_value(folder)
    p.locator("#entry-name").fill("新版路径")
    p.locator("#entry-submit").click()
    expect(p.locator("#assigned")).to_have_text("新版路径")
    expect(p.locator(".wedge .word").nth(1)).to_have_text("素材库")
    p.locator("#snippet-query").fill("工作室")
    p.mouse.click(*point(4))
    p.locator("#snippet-list .command").click()
    expect(p.locator("#assigned")).to_have_text("工作室")
    p.locator("#snippet-query").fill("")
    p.locator(".snippet-delete").first.click()
    expect(p.locator("#dialog-text")).to_contain_text("2 个格子")
    p.locator("#dismiss").click()
    expect(p.locator("#snippet-list .command")).to_have_count(2)
    p.locator(".snippet-delete").first.click()
    p.locator("#accept").click()
    for idx in (1, 6):
        expect(p.locator(".wedge .word").nth(idx)).to_have_text("空")
    p.locator("#undo").click()
    expect(p.locator("#snippet-list .command")).to_have_count(2)
    p.locator("#redo").click()
    expect(p.locator("#snippet-list .command")).to_have_count(1)
    p.locator("#undo").click()
    p.mouse.click(*point(1))
    expect(p.locator("#assigned")).to_have_text("素材库")
    p.locator("#save").click()
    expect(p.locator("#message")).to_have_text("已同步")
    content = saves[-1]
    snippet_id = content["layouts"]["edit"][1]
    assert snippet_id.startswith("text:") and content["layouts"]["edit"][6] == snippet_id
    assert content["snippets"][snippet_id] == {"name": "新版路径", "value": folder}
    assert content["aliases"]["edit"][1:3] == ["素材库", "我的播放"]
    assert content["aliases"]["common"][2] == "跨页" and "cut" not in content["aliases"]
    assert content["layouts"]["edit"][2] == SLOTS[0]
    p.locator("#backup").click()
    expect(p.locator("#dialog-text")).to_contain_text("明文")
    with p.expect_download() as dl:
        p.locator("#accept").click()
    assert json.loads(dl.value.path().read_text(encoding="utf-8")) == content
    import_data(dict(content, theme="unknown"))
    expect(p.locator("#toast")).to_contain_text("备份格式")
    expect(p.locator("#message")).to_have_text("已同步")
    import_data(dict(content, snippets={}))
    expect(p.locator("#toast")).to_contain_text("备份格式")
    expect(p.locator("#assigned")).to_have_text("素材库")
    import_data({k: v for k, v in DEFAULTS.items() if k not in ("aliases", "snippets")})
    p.locator("#accept").click()
    expect(p.locator("#snippet-list .command")).to_have_count(0)
    expect(p.locator("#assigned")).to_have_text("添加标记")
    active_theme = p.locator('#appearance button[data-theme][aria-pressed="true"]')
    expect(active_theme).to_have_attribute("data-theme", "amber")
    expect(p.locator("#radius")).to_have_value("200")
    import_data(content)
    p.locator("#accept").click()
    expect(active_theme).to_have_attribute("data-theme", "violet")
    expect(p.locator("#radius")).to_have_value("201")
    expect(p.locator("#assigned")).to_have_text("素材库")
    expect(p.locator("#snippet-list .command")).to_have_count(2)
    p.locator('[data-page="common"]').click()
    p.locator("#snippet-list .command").first.click()
    rename("共用路径")
    p.locator('[data-page="cut"]').click()
    expect(p.locator("#assigned")).to_have_text("共用路径")
    p.locator(".snippet-delete").first.click()
    expect(p.locator("#dialog-text")).to_contain_text("3 个格子")
    expect(p.locator("#dialog-text")).to_contain_text("跟随通用布局")
    p.locator("#accept").click()
    expect(p.locator("#assigned")).to_have_text("空格子")
    expect(p.locator("#rename")).to_be_hidden()
    p.locator('[data-page="edit"]').click()
    expect(p.locator("#assigned")).to_have_text("空格子")
    p.locator("#undo").click()
    expect(p.locator("#assigned")).to_have_text("素材库")
    p.locator("#undo").click()
    p.locator("#undo").click()
    expect(p.locator("#message")).to_have_text("已同步")
    p.locator("#toast").wait_for(state="hidden", timeout=5000)
    screenshot("snippets.png")
    for w in [900, 540, 375, 320]:
        p.set_viewport_size(dict(width=w, height=760))
        assert p.locator("body").bounding_box()["width"] <= w
        assert p.locator(".topbar").bounding_box()["width"] <= w
        assert p.locator("body").evaluate("(e) => e.scrollWidth") <= w
        if w <= 820:
            box, aside = p.locator(".workspace").bounding_box(), p.locator("aside").bounding_box()
            assert box["y"] + box["height"] <= aside["y"] + 1
            assert p.locator("#wheel").bounding_box()["width"] > w * 0.84
        if w in [375, 900]:
            screenshot("narrow-" + str(w) + ".png")
    p.set_viewport_size(dict(width=1366, height=820))
    p.locator("#tab-library").click()
    p.locator('[data-kind="快捷键"]').click()
    p.locator("#query").fill("搜索效果")
    blank_action = p.locator('#actions [data-id="key:editSearchInEffects"]')
    expect(blank_action).to_be_enabled()
    expect(blank_action).to_have_js_property("draggable", True)
    expect(blank_action.locator("small")).to_contain_text("只打开搜索框")
    expect(blank_action.locator("kbd")).to_have_text(["Shift", "Space"])
    p.mouse.click(*point(12))
    blank_action.click()
    expect(p.locator("#assigned")).to_have_text("搜索效果")
    expect(p.locator("#hub-key")).to_have_text("Shift+Space")
    expect(p.locator("#detail")).to_contain_text("只打开搜索框")
    p.locator("#undo").click()
    expect(p.locator("#message")).to_have_text("已同步")
    blank_action.click()
    p.locator("#query").fill("")
    p.locator('[data-kind=""]').click()
    p.locator("#tab-effects").click()
    expect(p.locator("#effect-source")).to_have_text("已从达芬奇读取 · 4 项")
    expect(p.locator("#effect-list .command")).to_have_count(4)
    expect(p.locator("#effect-list .command:enabled")).to_have_count(3)
    check_effects_layout(p)
    p.keyboard.press("Control+f")
    expect(p.locator("#effect-query")).to_be_focused()
    p.locator("#effect-query").fill("高斯 照片")
    expect(p.locator("#effect-list .command")).to_have_count(1)
    item = p.locator("#effect-list .command").bounding_box()
    drag((item["x"] + 68, item["y"] + 22), point(9))
    expect(p.locator("#assigned")).to_have_text("高斯模糊")
    expect(p.locator("#hub-key")).to_have_text("OFX")
    rename("柔焦")
    p.locator("#effect-query").fill("")
    p.locator('[data-category="fusion"]').click()
    expect(p.locator("#effect-list .command")).to_have_count(1)
    p.mouse.click(*point(10))
    p.locator("#effect-list .command").click()
    expect(p.locator("#assigned")).to_have_text("Watermark")
    p.locator('[data-category="audio"]').click()
    expect(p.locator("#effect-list .command")).to_have_count(1)
    p.mouse.click(*point(11))
    p.locator("#effect-list .command").click()
    expect(p.locator("#assigned")).to_have_text("Reverb")
    p.locator('[data-category=""]').click()
    p.mouse.click(*point(12))
    expect(p.locator("#assigned")).to_have_text("搜索效果")
    p.mouse.click(*point(9))
    expect(p.locator("#assigned")).to_have_text("柔焦")
    screenshot("effects.png")
    for layout, enabled in [("common", 4), ("photo", 2), ("cut", 3), ("fairlight", 1), ("color", 0)]:
        p.locator(f'[data-page="{layout}"]').click()
        expect(p.locator("#effect-list .command:enabled")).to_have_count(enabled)
        expect(blank_action).to_be_disabled()
        expect(blank_action).to_have_js_property("draggable", False)
        expect(blank_action.locator("small")).to_contain_text("切换到剪辑布局")
        expect(p.locator('#actions [data-id="key:markMarkerAdd"]')).to_be_enabled()
    p.locator('[data-page="edit"]').click()
    # Live refresh, missing effect and recovery must not alter unsaved assignments.
    state["actions"] = [a for a in STATE["actions"] if a["source"] != "效果" and a["id"] != "key:editSearchInEffects"]
    state["effects_live"] = False
    p.locator("#effect-refresh").click()
    expect(blank_action).to_have_count(0)
    expect(p.locator("#effect-list")).to_contain_text("刷新效果")
    check_effects_layout(p)
    expect(p.locator("#assigned")).to_have_text("柔焦")
    expect(p.locator("#hub-key")).to_have_text("效果不可用")
    state["actions"] = STATE["actions"]
    p.locator("#effect-refresh").click()
    expect(p.locator("#effect-source")).to_contain_text("离线缓存")
    expect(blank_action).to_be_enabled()
    expect(p.locator("#assigned")).to_have_text("柔焦")
    expect(p.locator("#hub-key")).to_have_text("OFX")
    p.locator("#save").click()
    expect(p.locator("#message")).to_have_text("已同步")
    fx_backup = saves[-1]
    assert fx_backup["layouts"]["edit"][9:12] == [a["id"] for a in EFFECT_ACTIONS[:3]]
    assert fx_backup["layouts"]["edit"][12] == "key:editSearchInEffects"
    assert fx_backup["aliases"]["edit"][9] == "柔焦"
    p.locator("#backup").click()
    with p.expect_download() as dl:
        p.locator("#accept").click()
    assert json.loads(dl.value.path().read_text(encoding="utf-8")) == fx_backup
    p.locator("#clear").click()
    import_data(fx_backup)
    p.locator("#accept").click()
    expect(p.locator("#assigned")).to_have_text("柔焦")
    expect(p.locator("#message")).to_have_text("已同步")
    p.mouse.click(*point(12))
    expect(p.locator("#assigned")).to_have_text("搜索效果")
    expect(p.locator("#hub-key")).to_have_text("Shift+Space")
    expect(p.locator("#detail")).to_contain_text("只打开搜索框")
    for w in [900, 540, 375, 320]:
        p.set_viewport_size(dict(width=w, height=760))
        assert p.locator("body").evaluate("(e) => e.scrollWidth") <= w
        assert p.locator(".tabs").evaluate("e => e.scrollWidth <= e.clientWidth")
        assert p.locator("#effect-list").evaluate("e => e.scrollWidth <= e.clientWidth")
        check_effects_layout(p)
    # Mix API and template sources after the first refresh, including one
    # third-party OFX entry and one configured transition on a second slot.
    state["actions"] = [dict(a, third_party=True) if a == EFFECT_ACTIONS[0] else a for a in STATE["actions"]] + TEMPLATE_ACTIONS
    state["templates_live"] = True
    state["effects_live"] = True
    p.set_viewport_size(dict(width=1366, height=820))
    p.locator("#effect-refresh").click()
    expect(p.locator("#effect-source")).to_have_text("已从达芬奇读取 · 17 项")
    expect(p.locator("#actions .command[data-id^='template:']")).to_have_count(0)
    def category(name):
        return p.locator(f'[data-category="{name}"]')
    for name, count in {"": 17, "transition": 3, "audio_transition": 1, "title": 3, "generator": 2,
                        "fusion": 4, "ofx": 2, "audio": 2, "third_party": 4}.items():
        expect(category(name).locator("small")).to_have_text(str(count))
    category("audio").click()
    p.locator("#effect-query").fill("限制器")
    reference = p.locator('#effect-list [data-id="template:limiter"]')
    for layout in ["common", "fairlight", "edit"]:
        p.locator(f'[data-page="{layout}"]').click()
        expect(reference).to_be_disabled()
        assert not reference.evaluate("e=>e.draggable")
        expect(reference.locator(".kind")).to_have_text("仅查看")
        expect(reference).to_contain_text("Fairlight 中手动应用")
        expect(p.locator("#effect-hint")).to_contain_text("整条时间线")
        expect(p.locator("#effect-hint")).not_to_contain_text("搜索")
        check_effects_layout(p)
    card = reference.bounding_box()
    drag((card["x"] + 68, card["y"] + 20), point(10))
    expect(p.locator("#message")).to_have_text("已同步")
    p.locator("#effect-query").fill("")
    category("third_party").click()
    expect(p.locator("#effect-hint")).to_contain_text("可信来源")
    expect(p.locator("#effect-list .command")).to_have_count(4)
    expect(p.locator("#effect-list .command").first).to_contain_text("第三方")
    p.locator("#effect-query").fill("工作室 转场")
    expect(p.locator("#effect-list .command")).to_have_count(1)
    p.locator("#effect-query").fill("")
    category("title").click()
    auto_rule = "核对结果和选中状态后，轮盘自动确认一次，无需按回车"
    for phrase in ["达芬奇原生搜索", auto_rule, "无法核实时不会自动确认",
                   "轨道和时长由达芬奇决定", "标有「搜索」的项目需手动确认"]:
        expect(p.locator("#effect-hint")).to_contain_text(phrase)
    p.locator("#effect-group").select_option(value="立体标题")
    expect(p.locator("#effect-hint")).to_contain_text("手动确认")
    expect(p.locator("#effect-hint")).not_to_contain_text("自动确认")
    expect(p.locator("#effect-list .kind")).to_have_text("搜索")
    p.locator("#effect-group").select_option(value="Fusion 标题")
    expect(p.locator("#effect-list .command")).to_have_count(1)
    p.mouse.click(*point(13))
    p.locator("#effect-list .command").click()
    expect(p.locator("#assigned")).to_have_text("Text+")
    expect(p.locator("#hub-key")).to_have_text("标题")
    expect(p.locator("#detail")).to_contain_text("原生搜索，" + auto_rule)
    expect(p.locator("#toast")).not_to_contain_text("手动确认")
    expect(p.locator("#transition-edit")).to_be_hidden()
    category("generator").click()
    expect(p.locator("#effect-hint")).to_contain_text("轨道和时长由达芬奇决定")
    p.mouse.click(*point(14))
    p.locator('#effect-list [data-id="template:solid"]').click()
    expect(p.locator("#assigned")).to_have_text("纯色")
    expect(p.locator("#hub-key")).to_have_text("生成器")
    expect(p.locator("#toast")).to_contain_text("自动确认一次")
    expect(p.locator("#toast")).to_contain_text("无法核实时不会自动确认")
    category("transition").click()
    expect(p.locator("#effect-hint")).to_contain_text("转场设置")
    expect(p.locator("#effect-hint")).to_contain_text("标有「搜索」的项目需手动确认")
    item = p.locator('#effect-list [data-id="template:dissolve"]').bounding_box()
    drag((item["x"] + 68, item["y"] + 22), point(15))
    expect(p.locator("#assigned")).to_have_text("Cross Dissolve")
    expect(p.locator("#detail")).to_contain_text("片尾 · 居中 · 默认时长")
    rename("叠化")
    p.locator("#transition-edit").click()
    p.locator("#transition-edge").select_option("start")
    p.locator("#transition-align").select_option("right")
    for bad in ["", "1001", "-1", "2.3"]:
        p.locator("#transition-frames").fill(bad)
        p.locator("#transition-apply").click()
        expect(p.locator("#transition-dialog")).to_be_visible()
    p.locator("#transition-frames").fill("24")
    screenshot("transition.png")
    p.locator("#transition-apply").click()
    expect(p.locator("#assigned")).to_have_text("叠化")
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    p.locator("#undo").click()
    expect(p.locator("#detail")).to_contain_text("片尾 · 居中 · 默认时长")
    p.locator("#redo").click()
    p.locator('#effect-list [data-id="template:dissolve"]').click()
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    p.mouse.click(*point(16))
    p.locator('#effect-list [data-id="template:dissolve"]').click()
    expect(p.locator("#detail")).to_contain_text("片尾 · 居中 · 默认时长")
    p.mouse.click(*point(15))
    p.locator("#transition-edit").click()
    expect(p.locator("#transition-frames")).to_have_value("24")
    p.locator("#transition-reset").click()
    expect(p.locator("#transition-frames")).to_have_value("0")
    p.locator("#transition-cancel").click()
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    category("audio_transition").click()
    p.mouse.click(*point(17))
    p.locator("#effect-list .command").click()
    p.locator("#transition-edit").click()
    p.locator("#transition-align").select_option("left")
    p.locator("#transition-frames").fill("1000")
    p.locator("#transition-apply").click()
    category("fusion").click()
    p.locator("#effect-query").fill("自定义")
    expect(p.locator("#effect-hint")).to_contain_text("手动确认")
    p.mouse.click(*point(18))
    p.locator("#effect-list .command").click()
    expect(p.locator("#detail")).to_contain_text("原生搜索，需手动确认")
    expect(p.locator("#hub-key")).to_have_text("搜索")
    manual = [
        ("title", "滚动字卡", "template:search_title_scroll"),
        ("transition", "划像", "template:search_transition_wipe"),
        ("fusion", "柔光滤镜", "template:search_t_soft"),
        ("generator", "渐变卡", "template:search_t_grad"),
    ]
    for slot, (kind, label, identifier) in enumerate(manual, 19):
        category(kind).click()
        p.locator("#effect-query").fill(label)
        expect(p.locator("#effect-hint")).to_contain_text("手动确认")
        expect(p.locator("#effect-hint")).not_to_contain_text("自动确认")
        expect(p.locator("#effect-hint")).not_to_contain_text("转场设置")
        expect(p.locator("#effect-list .kind")).to_have_text("搜索")
        row = p.locator("#effect-list .command")
        expect(row).to_have_attribute("data-id", identifier)
        expect(row.locator("small")).to_contain_text("需手动确认")
        assert "手动确认" in row.get_attribute("title")
        p.mouse.click(*point(slot))
        row.click()
        expect(p.locator("#assigned")).to_have_text(label)
        expect(p.locator("#hub-key")).to_have_text("搜索")
        expect(p.locator("#detail")).to_contain_text("原生搜索，需手动确认")
        expect(p.locator("#transition-edit")).to_be_hidden()
        expect(p.locator("#toast")).to_contain_text("手动确认")
        expect(p.locator("#toast")).not_to_contain_text("自动确认")
    category("").click()
    p.locator("#effect-query").fill("搜索 手动确认")
    expect(p.locator("#effect-list .command")).to_have_count(7)
    expect(p.locator("#effect-hint")).to_contain_text("手动确认")
    p.locator("#effect-query").fill("同名特效")
    expect(p.locator("#effect-list .kind")).to_have_text("搜索")
    expect(p.locator("#effect-hint")).not_to_contain_text("自动确认")
    p.locator("#effect-query").fill("原生搜索")
    expect(p.locator("#effect-list .command")).to_have_count(2)
    check_effects_layout(p)
    p.locator("#effect-query").fill("")
    category("title").click()
    for layout, available in [("common", 3), ("cut", 0), ("fairlight", 0), ("photo", 0), ("edit", 3)]:
        p.locator(f'[data-page="{layout}"]').click()
        expect(p.locator("#effect-list .command:enabled")).to_have_count(available)
    category("").click()
    p.mouse.click(*point(15))
    p.locator("#effect-refresh").click()
    expect(p.locator("#assigned")).to_have_text("叠化")
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    p.locator("#save").click()
    expect(p.locator("#message")).to_have_text("已同步")
    saved = saves[-1]
    assert saved["layouts"]["edit"][13:19] == [
        "template:title_text_plus", "template:solid", "template:dissolve:start:right:24",
        "template:dissolve:end:center:0", "template:sound:end:left:1000", "template:custom"
    ]
    assert saved["layouts"]["edit"][19:23] == [row[2] for row in manual]
    assert saved["aliases"]["edit"][15] == "叠化"
    p.locator("#backup").click()
    with p.expect_download() as dl:
        p.locator("#accept").click()
    assert json.loads(dl.value.path().read_text(encoding="utf-8")) == saved
    invalid = json.loads(json.dumps(saved))
    invalid["layouts"]["edit"][15] = "template:dissolve:start:right:1001"
    import_data(invalid)
    expect(p.locator("#toast")).to_contain_text("备份格式")
    invalid["layouts"]["edit"][15] = "template:dissolve"
    import_data(invalid)
    p.locator("#accept").click()
    expect(p.locator("#detail")).to_contain_text("片尾 · 居中 · 默认时长")
    import_data(saved)
    p.locator("#accept").click()
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    for slot, (_, label, _) in enumerate(manual, 19):
        p.mouse.click(*point(slot))
        expect(p.locator("#assigned")).to_have_text(label)
        expect(p.locator("#hub-key")).to_have_text("搜索")
        expect(p.locator("#detail")).to_contain_text("原生搜索，需手动确认")
        expect(p.locator("#transition-edit")).to_be_hidden()
    # A duplicate being added or removed can change a scanned file's search_
    # prefix. Recover just the original slot without duplicating library rows.
    original_actions = state["actions"]
    title_id, transition_id = "t_" + "a" * 64, "t_" + "b" * 64
    by_id = {a["id"]: a for a in TEMPLATE_ACTIONS}
    state["actions"] = original_actions + [
        dict(by_id["template:title_text_plus"], id="template:" + title_id, label="旧版标题"),
        dict(by_id["template:search_transition_wipe"], id="template:search_" + transition_id,
             label="同名转场"),
    ]
    p.locator("#effect-refresh").click()
    expect(p.locator("#effect-list .command")).to_have_count(19)
    legacy = json.loads(json.dumps(saved))
    legacy["layouts"]["edit"][:9] = [
        "template:search_title_text_plus", "template:search_" + title_id,
        "template:" + transition_id + ":start:right:24", "template:" + title_id,
        "template:search_" + title_id + ":start:right:24",
        "template:search_transition_wipe:start:right:24", "template:search_dissolve",
        "template:search_search_" + transition_id, "template:title_text_plus:end:left:1",
    ]
    legacy["aliases"]["edit"][:9] = ["旧格别名"] + [""] * 8
    import_data(legacy)
    p.locator("#accept").click()
    for slot, label in enumerate(["旧格别名", "旧版标题", "同名转场"]):
        p.mouse.click(*point(slot))
        expect(p.locator("#assigned")).to_have_text(label)
        expect(p.locator("#hub-key")).to_have_text("搜索")
        expect(p.locator("#detail")).to_contain_text("需手动确认")
        expect(p.locator("#detail")).not_to_contain_text("自动确认")
        expect(p.locator("#transition-edit")).to_be_hidden()
        if slot == 0:
            expect(p.locator("#detail")).to_contain_text("Text+")
    expect(p.locator("#detail")).to_contain_text("原转场参数已保留，手动选择时不自动应用")
    expect(p.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
    p.mouse.click(*point(3))
    expect(p.locator("#hub-key")).to_have_text("标题")
    expect(p.locator("#detail")).to_contain_text(auto_rule)
    for slot in range(4, 9):
        p.mouse.click(*point(slot))
        expect(p.locator("#assigned")).to_have_text("模板不可用")
        expect(p.locator("#transition-edit")).to_be_hidden()
    expect(p.locator("#effect-list .command")).to_have_count(19)
    p.locator("#backup").click()
    with p.expect_download() as dl:
        p.locator("#accept").click()
    assert json.loads(dl.value.path().read_text(encoding="utf-8")) == legacy
    p.locator("#undo").click()
    state["actions"] = original_actions
    p.locator("#effect-refresh").click()
    expect(p.locator("#effect-list .command")).to_have_count(17)
    p.mouse.click(*point(15))
    expect(p.locator("#message")).to_have_text("已同步")
    p.locator("#toast").wait_for(state="hidden", timeout=5000)
    screenshot("template-library.png")
    for w in [900, 540, 375, 320]:
        p.set_viewport_size(dict(width=w, height=640))
        assert p.locator("body").evaluate("(e) => e.scrollWidth") <= w
        assert p.locator("#effect-list").bounding_box()["height"] >= 94
        check_effects_layout(p)
        assert p.locator("#effect-filters").evaluate("e=>[...e.children].every(b=>b.scrollWidth<=b.clientWidth)")
    # A removed native binding must not masquerade as a working search route.
    p.set_viewport_size(dict(width=1366, height=820))
    state["actions"] = [dict(a, key="") if a["id"] == "key:editSearchInEffects" else a for a in state["actions"]]
    p.locator("#effect-refresh").click()
    expect(blank_action).to_be_disabled()
    expect(blank_action).to_have_js_property("draggable", False)
    expect(blank_action.locator(".kind")).to_have_text("未绑定")
    expect(blank_action.locator("small")).to_contain_text("绑定快捷键")
    p.mouse.click(*point(12))
    expect(p.locator("#assigned")).to_have_text("搜索效果")
    expect(p.locator("#hub-key")).to_have_text("未绑定")
    expect(p.locator("#detail")).to_contain_text("绑定快捷键")
    check_effects_layout(p)
    p.locator("#effect-query").fill("自定义特效")
    expect(p.locator("#effect-hint")).to_contain_text("绑定快捷键")
    expect(p.locator("#effect-list .kind")).to_have_text("未绑定")
    p.mouse.click(*point(18))
    expect(p.locator("#hub-key")).to_have_text("未绑定")
    expect(p.locator(".wedge.missing").filter(has_text="自定义")).to_have_count(1)
    for slot, term in [(13, "Text+"), (14, "纯色"), *enumerate((a[1] for a in manual), 19)]:
        p.locator("#effect-query").fill(term)
        expect(p.locator("#effect-hint")).to_contain_text("绑定快捷键，否则无法调用")
        expect(p.locator("#effect-list .kind")).to_have_text("未绑定")
        p.mouse.click(*point(slot))
        expect(p.locator("#hub-key")).to_have_text("未绑定")
        expect(p.locator("#detail")).to_contain_text("为效果搜索绑定快捷键")
    p.mouse.click(*point(15))
    expect(p.locator("#hub-key")).to_have_text("转场")
    expect(p.locator("#message")).to_have_text("已同步")
    assert not errors, errors
    assert not unexpected, unexpected
    print("Offline UI smoke test passed")


def page_nonce(page, response):
    policy = response.headers["content-security-policy"]
    nonce = page.locator("script").evaluate("el => el.nonce")
    assert nonce and nonce != "__WHEEL_NONCE__" and nonce not in response.url
    assert page.locator("style").evaluate("el => el.nonce") == nonce
    assert "'unsafe-inline'" not in policy and "'unsafe-eval'" not in policy
    assert all(f"{kind}-src 'nonce-{nonce}'" in policy for kind in ("script", "style"))
    assert "frame-ancestors 'none'" in policy and response.headers["cache-control"] == "no-store"
    return nonce


def integration(browser, exe):
    """Optional local round trip with the real Rust endpoint and disposable settings."""
    with tempfile.TemporaryDirectory(dir=OUT) as folder:
        target = Path(folder) / "ResolveWheel"
        target.mkdir()
        (target / "keyboard.txt").write_text("markMarkerAdd := M\ncontrolPlayToggle := Space\n", encoding="utf-8")
        (target / "page.txt").write_text("color", encoding="utf-8")
        # Start with a real v1 file lacking the new fields. Its previous edits
        # must survive both the server's migration and the browser save.
        legacy = {k: v for k, v in DEFAULTS.items() if k not in ("aliases", "snippets")}
        legacy["radius"] = 241
        legacy["layouts"] = dict(legacy["layouts"], cut=["chord:F6"] * 24)
        (target / "settings.json").write_text(json.dumps(legacy), encoding="utf-8")
        (target / "effects.json").write_text(json.dumps(EFFECTS), encoding="utf-8")
        (target / "templates.json").write_text(json.dumps(TEMPLATES[:2]), encoding="utf-8")
        # Windows may reset ProgramFiles when spawning a process. Give this copy
        # of the app its own offline bridge so no running Resolve instance is used.
        (target / "bridge").mkdir()
        (target / "bridge" / "resolve.py").write_text(
            "import sys\nsys.stdin.buffer.readline()\nprint('{\"ok\":false,\"error\":\"unavailable\"}',flush=True)\n",
            encoding="utf-8"
        )
        test_exe = shutil.copy2(exe, target / "ResolveWheel.exe")
        env = dict(os.environ, LOCALAPPDATA=folder, APPDATA=folder, PROGRAMDATA=folder)
        child = subprocess.Popen([test_exe, "--settings-test"], env=env, cwd=folder, stdout=subprocess.PIPE)
        try:
            url = child.stdout.readline().decode().strip()
            assert url.startswith("http://127.0.0.1:")
            page = browser.new_page(viewport={"width": 1230, "height": 760})
            page.set_default_timeout(5500)
            errors = []
            page.on("pageerror", lambda error: errors.append(str(error)))
            initial_nonce = page_nonce(page, page.goto(url))
            page.locator("#app").wait_for(state="visible")
            expect(page.locator('.page[aria-pressed="true"]')).to_have_text("调色")
            page.locator("#query").fill("markMarkerAdd")
            page.locator("#actions .command").click()
            page.locator("#rename").click()
            page.locator("#entry-name").fill("打点")
            page.locator("#entry-submit").click()
            page.locator("#tab-snippets").click()
            page.locator("#snippet-add").click()
            page.locator("#entry-name").fill("项目路径")
            page.locator("#entry-value").fill(" F:\\项目\\片名 🌲 ")
            page.locator("#entry-assign").click()
            expect(page.locator("#assigned")).to_have_text("项目路径")
            page.locator("#undo").click()
            # Undoing 'add and assign' restores the prior action and its name.
            expect(page.locator("#assigned")).to_have_text("打点")
            page.locator(".wedge").nth(1).focus()
            page.keyboard.press("Enter")
            page.locator("#snippet-add").click()
            page.locator("#entry-name").fill("项目路径")
            page.locator("#entry-value").fill(" F:\\项目\\片名 🌲 ")
            page.locator("#entry-assign").click()
            page.locator("#tab-appearance").click()
            active_theme = page.locator('#appearance button[data-theme][aria-pressed="true"]')
            expect(active_theme).to_have_attribute("data-theme", "amber")
            expect(page.locator("#radius")).to_have_value("241")
            page.locator('#appearance button[data-theme="mint"]').click()
            page.locator("#tab-preferences").click()
            page.locator("#change-key").click()
            page.keyboard.press("Alt+F2")
            page.locator("#accept").click()
            expect(page.locator("#change-key")).to_contain_text("Alt")
            with page.expect_response(url + "save") as response:
                page.locator("#save").click()
            assert response.value.ok, response.value.status
            expect(page.locator("#message")).to_have_text("已同步")
            cfg = json.loads((target / "settings.json").read_text(encoding="utf-8"))
            assert cfg["layouts"]["color"][0] == "key:markMarkerAdd" and cfg["trigger"] == "Alt+F2"
            assert cfg["layouts"]["cut"] == ["chord:F6"] * 24 and cfg["radius"] == 241
            assert cfg["theme"] == "mint"
            assert cfg["aliases"]["color"][0] == "打点"
            assert cfg["layouts"]["color"][1] in cfg["snippets"]
            assert list(cfg["snippets"].values()) == [{"name": "项目路径", "value": " F:\\项目\\片名 🌲 "}]
            reloaded_nonce = page_nonce(page, page.reload())
            assert reloaded_nonce != initial_nonce
            expect(active_theme).to_have_attribute("data-theme", "mint")
            expect(page.locator("#hub-key")).to_have_text("M")
            expect(page.locator("#assigned")).to_have_text("打点")
            # A settings refresh reads new key assignments without touching
            # the selected action, its alias or unsaved layout changes.
            for key in ("Ctrl+M", "", "F6"):
                (target / "keyboard.txt").write_text(
                    f"markMarkerAdd := {key}\ncontrolPlayToggle := Space\n"
                    "editSearchInEffects := Shift+Space\n", encoding="utf-8"
                )
                page.locator("#refresh").click()
                expect(page.locator("#hub-key")).to_have_text(key or "未绑定")
                expect(page.locator("#assigned")).to_have_text("打点")
            page.locator("#tab-snippets").click()
            expect(page.locator("#snippet-list .command b")).to_have_text("项目路径")
            page.locator(".wedge").nth(1).focus()
            page.keyboard.press("Enter")
            expect(page.locator("#assigned")).to_have_text("项目路径")
            page.locator("#backup").click()
            with page.expect_download() as download:
                page.locator("#accept").click()
            assert json.loads(download.value.path().read_text(encoding="utf-8")) == cfg
            page.locator(".snippet-delete").click()
            page.locator("#accept").click()
            with page.expect_response(url + "save") as response:
                page.locator("#save").click()
            assert response.value.ok
            page.reload()
            expect(page.locator("#assigned")).to_have_text("打点")
            cleared = json.loads((target / "settings.json").read_text(encoding="utf-8"))
            assert cleared["layouts"]["color"][1] == "" and cleared["snippets"] == {}
            assert cleared["aliases"]["color"][0] == "打点"
            page.goto(url + "#effects")
            page.reload()
            expect(page.locator("#effects")).to_be_visible()
            expect(page.locator("#effect-source")).to_contain_text("离线缓存")
            expect(page.locator("#effect-list .command")).to_have_count(6)
            check_effects_layout(page)
            page.locator('[data-page="edit"]').click()
            page.locator("#effect-query").fill("高斯")
            page.locator("#effect-list .command").click()
            page.locator("#rename").click()
            page.locator("#entry-name").fill("柔焦")
            page.locator("#entry-submit").click()
            page.locator(".wedge").nth(1).focus()
            page.keyboard.press("Enter")
            page.locator("#effect-query").fill("Text+")
            page.locator("#effect-list .command").click()
            page.locator(".wedge").nth(2).focus()
            page.keyboard.press("Enter")
            page.locator("#effect-query").fill("Dissolve")
            page.locator("#effect-list .command").click()
            page.locator("#transition-edit").click()
            page.locator("#transition-edge").select_option("start")
            page.locator("#transition-align").select_option("right")
            page.locator("#transition-frames").fill("48")
            page.locator("#transition-apply").click()
            page.locator(".wedge").nth(3).focus()
            page.keyboard.press("Enter")
            page.locator("#tab-library").click()
            page.locator('[data-kind="快捷键"]').click()
            page.locator("#query").fill("搜索效果")
            page.locator('#actions [data-id="key:editSearchInEffects"]').click()
            expect(page.locator("#hub-key")).to_have_text("Shift+Space")
            with page.expect_response(url + "save") as response:
                page.locator("#save").click()
            assert response.value.ok
            expect(page.locator("#message")).to_have_text("已同步")
            saved = json.loads((target / "settings.json").read_text(encoding="utf-8"))
            assert saved["layouts"]["edit"][0] == EFFECT_ACTIONS[0]["id"]
            assert saved["aliases"]["edit"][0] == "柔焦"
            assert saved["layouts"]["edit"][1:3] == ["template:title_text_plus", "template:dissolve:start:right:48"]
            assert saved["layouts"]["edit"][3] == "key:editSearchInEffects"
            assert saved["layouts"]["color"] == cleared["layouts"]["color"]
            page.reload()
            page.locator('[data-page="edit"]').click()
            check_effects_layout(page)
            expect(page.locator("#assigned")).to_have_text("柔焦")
            expect(page.locator("#hub-key")).to_have_text("OFX")
            page.locator(".wedge").nth(2).focus()
            page.keyboard.press("Enter")
            expect(page.locator("#detail")).to_contain_text("片头 · 靠右 · 48 帧")
            page.locator(".wedge").nth(3).focus()
            page.keyboard.press("Enter")
            expect(page.locator("#assigned")).to_have_text("搜索效果")
            expect(page.locator("#hub-key")).to_have_text("Shift+Space")
            expect(page.locator("#detail")).to_contain_text("只打开搜索框")

            # A second editor saves first. A library refresh in the stale
            # editor must not authorize its unsaved layout to replace that save.
            page.locator("#rename").click()
            page.locator("#entry-name").fill("未保存别名")
            page.locator("#entry-submit").click()
            other = browser.new_page(viewport={"width": 1230, "height": 760})
            other.set_default_timeout(5500)
            other.goto(url)
            other.locator("#tab-preferences").click()
            other.locator("#preview").click()
            with other.expect_response(url + "save") as updated:
                other.locator("#save").click()
            assert updated.value.ok
            latest = (target / "settings.json").read_bytes()
            assert updated.value.json()["revision"] == hashlib.sha256(latest).hexdigest()
            assert json.loads(latest)["preview"] != saved["preview"]
            other.close()
            page.locator("#tab-library").click()
            with page.expect_response(url + "state") as refreshed:
                page.locator("#refresh").click()
            assert refreshed.value.ok
            expect(page.locator("#refresh")).to_be_enabled()
            with page.expect_response(url + "save") as stale:
                page.locator("#save").click()
            assert stale.value.status == 412
            expect(page.locator("#toast")).to_contain_text("本页修改已保留")
            expect(page.locator("#assigned")).to_have_text("未保存别名")
            expect(page.locator("#message")).to_have_text("未保存")
            assert (target / "settings.json").read_bytes() == latest
            page.locator("#backup").click()
            with page.expect_download() as backup:
                page.locator("#accept").click()
            draft = json.loads(backup.value.path().read_bytes())
            assert draft["aliases"]["edit"][3] == "未保存别名"
            assert draft["preview"] == saved["preview"]
            assert not errors, errors
            page.close()
            print("Rust settings service round trip passed")
        finally:
            child.terminate()
            child.wait(timeout=5)


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    os.chdir(OUT)
    with sync_playwright() as pw:
        local = Path(os.environ.get("LOCALAPPDATA", ".")) / "ms-playwright"
        installed = sorted(local.glob("chromium_headless_shell-*/**/chrome-headless-shell.exe"))
        browser = pw.chromium.launch(headless=True, executable_path=installed[-1] if installed else None)
        smoke(browser.new_page(viewport={"width": 1366, "height": 820}))
        if EXE:
            integration(browser, EXE)
        browser.close()
