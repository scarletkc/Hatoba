"""Capture the website's screenshots from the frontend's mock backend.

usage: python scripts/media/screenshots.py [--locale en|zh-CN|zh-TW|ja] [--out DIR] [--url URL]

Needs `pnpm dev` running; --url defaults to http://localhost:1420. The English screenshots go to
docs/media and the Chinese and Japanese ones to apps/site/src/assets/screenshots/<locale>, where
the website's pages in each language use them. The home page shows only a region of ai-approval and
sync-deploy, AI_PANEL and DEPLOY_DIALOG in apps/site/src/pages/[...lang]/index.astro, in screenshot
pixels: when the layout moves the AI panel or the dialog, measure them again.
"""
import argparse
import re
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
SCALE = 2
PREFS = 'localStorage.setItem("hatoba.mock.prefs", JSON.stringify({ ai_panel_width: 440 }));'

# The browser language that makes the app pick each locale, and the labels the script clicks and
# waits for, as apps/desktop/src/i18n/locales has them. `fixed` starts the last reply of the
# `?ai=showcase` conversation in apps/desktop/src/ipc/mock/ai.ts.
LOCALES = {
    "en": {
        "browser": "en-US",
        "prompt": "Users are getting 502s from nginx on this box. Find out why and fix it.",
        "show_ai": "Show AI Panel",
        "run": "Run",
        "fixed": "Fixed.",
        "cards": "Cards",
        "stats": "Resource Usage",
        "sync": "Cloud Sync",
        "continue": "Continue",
        "sign_in": "Sign In to Cloudflare",
        "deploy": "Deploy",
        "deployed": "Sync Worker Deployed",
    },
    "zh-CN": {
        "browser": "zh-CN",
        "prompt": "这台机器上的 nginx 一直返回 502，找出原因并修好它。",
        "show_ai": "显示 AI 面板",
        "run": "运行",
        "fixed": "修好了。",
        "cards": "卡片",
        "stats": "资源占用",
        "sync": "云同步",
        "continue": "继续",
        "sign_in": "登录 Cloudflare",
        "deploy": "部署",
        "deployed": "同步 Worker 已部署",
    },
    "zh-TW": {
        "browser": "zh-TW",
        "prompt": "這台機器上的 nginx 一直回傳 502，找出原因並修好它。",
        "show_ai": "顯示 AI 面板",
        "run": "執行",
        "fixed": "修好了。",
        "cards": "卡片",
        "stats": "資源使用量",
        "sync": "雲端同步",
        "continue": "繼續",
        "sign_in": "登入 Cloudflare",
        "deploy": "部署",
        "deployed": "同步 Worker 已部署",
    },
    "ja": {
        "browser": "ja-JP",
        "prompt": "nginx が 502 を返しています。原因を調べて直してください。",
        "show_ai": "AI パネルを表示",
        "run": "実行",
        "fixed": "修正しました。",
        "cards": "カード",
        "stats": "リソース使用状況",
        "sync": "クラウド同期",
        "continue": "続ける",
        "sign_in": "Cloudflare にサインイン",
        "deploy": "デプロイ",
        "deployed": "同期 Worker をデプロイしました",
    },
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--locale", choices=LOCALES, default="en")
    ap.add_argument("--out", type=Path)
    ap.add_argument("--url", default="http://localhost:1420")
    args = ap.parse_args()
    label = LOCALES[args.locale]
    out = args.out or (ROOT / "docs" / "media" if args.locale == "en" else ROOT / "apps" / "site" / "src" / "assets" / "screenshots" / args.locale)
    out.mkdir(parents=True, exist_ok=True)

    with sync_playwright() as p:
        # A real device scale factor: under Playwright's DPR emulation xterm's WebGL canvas stays at 1x.
        browser = p.chromium.launch(args=[f"--force-device-scale-factor={SCALE}", "--window-size=1440,900"])

        def page(query=""):
            ctx = browser.new_context(no_viewport=True, locale=label["browser"], color_scheme="dark")
            ctx.add_init_script(PREFS)
            pg = ctx.new_page()
            pg.goto(args.url + "/" + query)
            pg.wait_for_timeout(1200)
            return pg

        def shot(pg, name):
            pg.mouse.move(-10, -10)
            pg.wait_for_timeout(400)
            pg.screenshot(path=out / f"{name}.png")
            print("saved", out / f"{name}.png")

        # AI: the approval card for the fix, then the finished answer
        pg = page("?ai=showcase")
        pg.get_by_text("prod-api-tokyo", exact=True).first.dblclick()
        pg.wait_for_timeout(1500)
        pg.get_by_label(re.compile("^" + re.escape(label["show_ai"]))).click()
        box = pg.locator("textarea").last
        box.fill(label["prompt"])
        box.press("Enter")
        runs = 0
        deadline = time.time() + 60
        while time.time() < deadline and not pg.get_by_text(label["fixed"], exact=True).count():
            run = pg.get_by_role("button", name=re.compile("^" + re.escape(label["run"]) + "$"))
            if run.count() and run.first.is_visible():
                pg.wait_for_timeout(500)
                if runs == 2:  # the sed fix
                    shot(pg, "ai-approval")
                run.first.click()
                runs += 1
            pg.wait_for_timeout(200)
        pg.wait_for_timeout(5000)  # the answer finishes streaming
        shot(pg, "ai-assistant")

        # Resource usage: the hosts page as cards with every host's readings. A CPU reading needs a
        # second sample, which arrives separately for each host, and the bars then glide to it.
        pg = page()
        pg.get_by_role("radio", name=label["cards"]).click()
        pg.get_by_role("switch", name=label["stats"]).click()
        pg.wait_for_function("""() => {
            const cpu = [...document.querySelectorAll('[role="meter"][aria-label="CPU"]')];
            return cpu.length > 0 && cpu.every((m) => m.hasAttribute("aria-valuenow"))
                && !document.getAnimations().some((a) => a instanceof CSSTransition);
        }""")
        shot(pg, "dashboard")

        # Sync: the in-app deployment, finished
        pg = page("?sync=none")
        pg.get_by_text(label["sync"], exact=True).first.click()
        pg.wait_for_timeout(600)
        pg.get_by_role("button", name=label["continue"]).click()
        pg.get_by_role("button", name=label["sign_in"], exact=True).click()
        pg.get_by_role("button", name=label["deploy"], exact=True).click()
        pg.get_by_text(label["deployed"]).wait_for(timeout=30000)
        pg.wait_for_timeout(600)
        shot(pg, "sync-deploy")

        browser.close()


if __name__ == "__main__":
    main()
