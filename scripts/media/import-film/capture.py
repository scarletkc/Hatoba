"""Take the import shots on the empty Windows mock, never on the user's host list."""
import json

DPR = 4
HOST = "web-01"


def capture(browser, url, lang, folder):
    zh = lang == "zh"
    page = browser.new_page(
        viewport={"width": 1000, "height": 700},
        device_scale_factor=DPR, locale="zh-CN" if zh else "en-US", color_scheme="dark",
    )
    page.goto(f"{url}/?state=empty&platform=windows")
    page.add_style_tag(content="*, *::before, *::after { transition: none !important; animation: none !important; }")
    boxes = {"dpr": DPR}
    folder.mkdir(parents=True, exist_ok=True)

    def label(text):
        return page.get_by_text(text, exact=True)

    def button(text):
        return page.get_by_role("button", name=text, exact=True)

    def shot(name, **targets):
        page.mouse.move(1, 1)
        for key, target in targets.items():
            target.wait_for()
            boxes[key] = target.bounding_box()
        page.evaluate("document.fonts.ready")
        page.screenshot(path=folder / f"{name}.png", animations="disabled")

    start = button("导入" if zh else "Import")
    start.wait_for()
    shot("home", start=start, empty=label("还没有主机" if zh else "No hosts yet"))
    start.click()
    source = label("Xshell")
    shot("menu", source=source, menu=page.get_by_role("menu"))
    source.click()
    clear = button("全不选" if zh else "Select None")
    clear.wait_for()
    shot("all", dialog=page.get_by_role("dialog"), clear=clear, host=label(HOST),
         file=button("选择文件" if zh else "Choose File"),
         password=label("不导入已保存的密码。" if zh else "Saved passwords are not imported."))
    clear.click()
    shot("none")
    label(HOST).click()
    submit = button("导入 1 台" if zh else "Import 1 host")
    shot("one", submit=submit)
    submit.click()
    notice = label("已导入 1 台主机" if zh else "Imported 1 host")
    notice.wait_for()
    label("web-02").wait_for(state="detached")
    shot("result", result=label(HOST), folder=label("生产 / Web" if zh else "Production / Web"),
         address=page.get_by_text("root@10.10.1.11:22", exact=True), notice=notice)
    (folder / "boxes.json").write_text(json.dumps(boxes, indent=2) + "\n")
    page.close()
