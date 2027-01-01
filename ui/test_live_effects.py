"""Read live Resolve effect and template catalogs using a disposable layout.

No real settings file, keyboard shortcuts or active project are modified.
This test never starts the wheel input listener.
"""
from collections import Counter
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from playwright.sync_api import expect, sync_playwright


def verify(exe, screenshot=None):
    local = Path(os.environ["LOCALAPPDATA"])
    installed = sorted((local / "ms-playwright").glob(
        "chromium_headless_shell-*/**/chrome-headless-shell.exe"))
    with tempfile.TemporaryDirectory(prefix="rw-effects-") as tmp, sync_playwright() as pw:
        directory = Path(tmp) / "ResolveWheel"
        directory.mkdir()
        keyboard = local / "ResolveWheel" / "active-preset.txt"
        if keyboard.is_file():
            shutil.copyfile(keyboard, directory / keyboard.name)
        child = subprocess.Popen([exe, "--settings-test"], stdout=subprocess.PIPE,
                                 env=dict(os.environ, LOCALAPPDATA=tmp),
                                 creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            address = child.stdout.readline().decode().strip()
            assert address.startswith("http://127.0.0.1:")
            browser = pw.chromium.launch(headless=True, executable_path=installed[-1] if installed else None)
            page = browser.new_page(viewport={"width": 1440, "height": 900})
            errors = []
            page.on("pageerror", lambda error: errors.append(str(error)))
            with page.expect_response(address + "state") as state:
                page.goto(address + "#effects")
            data = state.value.json()
            assert data["config"] == data["defaults"] and data["effects_live"] and data["templates_live"]
            effects = [a for a in data["actions"] if a["source"] == "效果"]
            templates = [a for a in data["actions"] if a["source"] == "模板"]
            search_bound = any(a["id"] == "key:editSearchInEffects" and a["key"] for a in data["actions"])
            assert effects and len(effects) == len(set(a["id"] for a in effects))
            assert templates and len(templates) == len(set(a["id"] for a in templates))
            cache = json.loads((directory / "effects.json").read_text(encoding="utf-8"))
            assert {a["id"] for a in effects} == {
                "effect:" + e["category"] + ":" + e["id"] for e in cache
            }
            template_cache = json.loads((directory / "templates.json").read_text(encoding="utf-8"))
            by_id = {"template:" + t["id"]: t for t in template_cache}
            assert {a["id"] for a in templates} == set(by_id)
            assert by_id["template:search_title_scroll"]["name"] == "滚动字卡"
            native_labels = {"title": "标题", "generator": "生成器", "transition": "转场", "template": "特效"}
            # Native search spans the entire effects library. A duplicate in
            # another category downgrades the slot to manual confirmation.
            names = Counter(a["label"].lower() for a in effects)
            for t in template_cache:
                names.update({t["name"].lower(), t["value"].lower()})
            for action in templates:
                record = by_id[action["id"]]
                assert action["label"] == record["name"]
                ambiguous = record.get("ambiguous", False) or any(
                    names[record[k].lower()] > 1 for k in ("name", "value"))
                method = record["method"]
                if record["category"] in ("title", "generator") and ambiguous:
                    method = "search"
                assert action["method"] == method, (action["id"], action["method"], method)
                if method == "search" or record["category"] in ("title", "generator"):
                    key = "搜索" if method == "search" else native_labels[record["category"]]
                    assert action["key"] == key, (action["id"], key)
                for field in ("category", "group", "origin", "third_party"):
                    assert action.get(field, False) == record[field], (action["id"], field)
            print("Live effects", len(effects), Counter(a["key"] for a in effects),
                  Counter(m for a in effects for m in a["media"]))
            print("Live templates", len(templates), Counter(a["category"] for a in templates),
                  Counter(a["method"] for a in templates))
            expect(page.locator("#effects")).to_be_visible()
            expect(page.locator('#effects [data-id^="key:editSearchInEffects"]')).to_have_count(0)
            expect(page.locator("#effect-list + .library-foot #effect-refresh")).to_be_visible()
            if search_bound:
                expect(page.locator('#actions [data-id="key:editSearchInEffects"]')).to_have_count(1)
            expect(page.locator("#effect-list .command")).to_have_count(len(effects) + len(templates))
            counts = {b.get_attribute("data-category"): int(b.locator("small").inner_text())
                      for b in page.locator("#effect-filters button").all()}
            assert counts[""] == sum(n for k, n in counts.items() if k not in ("", "third_party"))
            assert counts["third_party"] == sum(bool(a.get("third_party")) for a in effects + templates)
            print("Category counts", counts)
            page.locator('[data-page="edit"]').click()
            references = {a["id"] for a in templates if a["category"] == "preset" or a["method"] == "fairlight"}
            for reference in references:
                row = page.locator(f'#effect-list [data-id="{reference}"]')
                expect(row).to_be_disabled()
                assert not row.evaluate("e=>e.draggable")
                expect(row.locator(".kind")).to_have_text("仅查看")
                expect(row).to_contain_text("Fairlight")
            blur = next(a for a in effects if a["key"] == "OFX"
                        and a["label"] in ("高斯模糊", "Gaussian Blur") and "video" in a["media"])
            page.locator('[data-category="ofx"]').click()
            page.locator("#effect-query").fill(blur["label"])
            # A matching display name can appear more than once. Select the
            # exact Resolve item, keeping opaque identifiers out of selectors.
            hits = page.locator("#effect-list .command").all()
            next(b for b in hits if b.get_attribute("data-id") == blur["id"]).click()
            expect(page.locator("#assigned")).to_have_text(blur["label"])
            expected = data["defaults"]
            expected["layouts"]["edit"][0] = blur["id"]
            page.locator('[data-category=""]').click()
            page.locator("#effect-query").fill("")

            def select_slot(index):
                page.locator(".wedge").nth(index).focus()
                page.keyboard.press("Enter")

            # Check one item of each available insertion kind. Slot selection
            # and saving are confined to the browser's temporary profile.
            samples = {}
            for action in templates:
                if action["id"] in references:
                    continue
                key = action["method"]
                if key == "search":
                    key += "/" + action["category"]
                samples.setdefault(key, action)
                if action["id"] == "template:search_title_scroll":
                    samples["scroll"] = action
                if action.get("third_party"):
                    samples.setdefault("third_party", action)
            for method in ("simple_transition", "generator", "fusion_title"):
                assert method in samples, method
            chosen = {action["id"]: action for action in samples.values()}
            assert len(chosen) < 24
            for index, (identifier, action) in enumerate(chosen.items(), 1):
                select_slot(index)
                page.locator("#effect-query").fill(action["label"][:64])
                page.locator(f'#effect-list [data-id="{identifier}"]').click()
                expect(page.locator("#assigned")).to_have_text(action["label"])
                if action["method"].endswith("_transition"):
                    page.locator("#transition-edit").click()
                    page.locator("#transition-edge").select_option("start")
                    page.locator("#transition-align").select_option("right")
                    page.locator("#transition-frames").fill("24")
                    page.locator("#transition-apply").click()
                    identifier += ":start:right:24"
                else:
                    expect(page.locator("#transition-edit")).to_be_hidden()
                    if not search_bound:
                        expect(page.locator("#hub-key")).to_have_text("未绑定")
                        expect(page.locator("#toast")).to_contain_text("绑定快捷键，否则无法调用")
                    elif action["method"] == "search":
                        expect(page.locator("#hub-key")).to_have_text("搜索")
                        expect(page.locator("#detail")).to_contain_text("手动确认")
                        expect(page.locator("#detail")).not_to_contain_text("自动确认")
                    else:
                        expect(page.locator("#hub-key")).to_have_text(native_labels[action["category"]])
                        expect(page.locator("#detail")).to_contain_text("核对结果和选中状态后")
                        expect(page.locator("#toast")).to_contain_text("自动确认一次，无需按回车")
                        if action["category"] in ("title", "generator"):
                            expect(page.locator("#toast")).to_contain_text("轨道和时长由达芬奇决定")
                expected["layouts"]["edit"][index] = identifier
            with page.expect_response(address + "save") as saved:
                page.locator("#save").click()
            assert saved.value.ok
            page.reload()
            page.locator('[data-page="edit"]').click()
            expect(page.locator("#assigned")).to_have_text(blur["label"])
            expect(page.locator("#hub-key")).to_have_text("OFX")
            for index, action in enumerate(chosen.values(), 1):
                select_slot(index)
                expect(page.locator("#assigned")).to_have_text(action["label"])
                if action["method"].endswith("_transition"):
                    expect(page.locator("#detail")).to_contain_text("片头 · 靠右 · 24 帧")
                elif not search_bound:
                    expect(page.locator("#detail")).to_contain_text("为效果搜索绑定快捷键")
                elif action["method"] == "search":
                    expect(page.locator("#detail")).to_contain_text("手动确认")
                else:
                    expect(page.locator("#transition-edit")).to_be_hidden()
                    expect(page.locator("#detail")).to_contain_text("自动确认一次，无需按回车")
            assert json.loads((directory / "settings.json").read_text(encoding="utf-8")) == expected
            if screenshot:
                select_slot(0)
                page.locator('[data-category="ofx"]').click()
                page.locator('#effect-list .command[aria-pressed="true"]').scroll_into_view_if_needed()
                page.mouse.move(1, 1)
                page.screenshot(path=screenshot)
            assert not errors, errors
            browser.close()
            print("Verified live search, isolated assignment, save and reload:", len(chosen), "templates and", blur["id"])
        finally:
            child.terminate()
            child.wait(timeout=5)


if __name__ == "__main__":
    verify(Path(sys.argv[1]).resolve(), sys.argv[2] if len(sys.argv) > 2 else None)
