//! A sign-in in the system browser: the link the WebView offers while it waits, and the page the
//! browser shows when it comes back to Hatoba.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tauri::AppHandle;
use tauri::ipc::Channel;

use crate::dto::{SignInLink, SignInPageInput, SignInPageText};

const ICON: &[u8] = include_bytes!("../icons/128x128.png");

/// The same colors and fonts as the app's tokens in `packages/ui`.
const STYLE: &str = "\
:root{color-scheme:light;--bg:#ececf1;--card:#fff;--fg:#1d1d1f;--fg2:rgba(60,60,67,.75);\
--shadow:0 0 0 .5px rgba(0,0,0,.22),0 1px 2px rgba(0,0,0,.06),0 4px 10px rgba(0,0,0,.07),\
0 14px 36px rgba(0,0,0,.14);\
--font:\"Segoe UI Variable Text\",\"Segoe UI Variable\",\"Segoe UI\",-apple-system,\
BlinkMacSystemFont,\"SF Pro Text\",\"Microsoft YaHei UI\",\"PingFang SC\",\"Hiragino Sans GB\",\
\"Yu Gothic UI\",\"Helvetica Neue\",Helvetica,Arial,sans-serif}\
:root.dark{color-scheme:dark;--bg:#1e1e20;--card:#28282b;--fg:#f5f5f7;\
--fg2:rgba(235,235,245,.64);--shadow:0 0 0 .5px rgba(255,255,255,.14),0 6px 18px rgba(0,0,0,.35)}\
:root:lang(ja){--font:\"Segoe UI Variable Text\",\"Segoe UI Variable\",\"Segoe UI\",-apple-system,\
BlinkMacSystemFont,\"SF Pro Text\",\"Yu Gothic UI\",\"Hiragino Sans\",\"Microsoft YaHei UI\",\
\"Helvetica Neue\",Arial,sans-serif}\
*{margin:0;box-sizing:border-box}\
html,body{height:100%}\
body{display:flex;align-items:center;justify-content:center;padding:24px;background:var(--bg);\
color:var(--fg);font:13px/1.5 var(--font);-webkit-font-smoothing:antialiased}\
main{display:flex;flex-direction:column;align-items:center;gap:8px;width:100%;max-width:360px;\
padding:32px 28px;border-radius:12px;background:var(--card);box-shadow:var(--shadow);\
text-align:center;word-break:keep-all;overflow-wrap:anywhere}\
img{width:64px;height:64px;margin-bottom:8px}\
h1{font-size:17px;font-weight:600;line-height:1.3}\
p{color:var(--fg2)}";

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{200b}' => out.push_str("<wbr>"),
            c => out.push(c),
        }
    }
    out
}

fn document(input: &SignInPageInput, page: &SignInPageText) -> String {
    let icon = STANDARD.encode(ICON);
    let lang = escape(&input.lang);
    let class = if input.dark { " class=\"dark\"" } else { "" };
    let title = escape(&page.title);
    let text = escape(&page.text);
    let plain_title = escape(&page.title.replace('\u{200b}', ""));
    format!(
        "<!doctype html><html lang=\"{lang}\"{class}><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{plain_title}</title><link rel=\"icon\" href=\"data:image/png;base64,{icon}\">\
         <style>{STYLE}</style></head><body><main>\
         <img src=\"data:image/png;base64,{icon}\" alt=\"Hatoba\"><h1>{title}</h1><p>{text}</p>\
         </main></body></html>"
    )
}

pub fn cloudflare_pages(
    input: &SignInPageInput,
) -> hatoba_core::sync::deploy::oauth::CallbackPages {
    hatoba_core::sync::deploy::oauth::CallbackPages {
        finishing: document(input, &input.finishing),
        cancelled: document(input, &input.cancelled),
        out_of_date: document(input, &input.out_of_date),
        failed: document(input, &input.failed),
    }
}

pub fn chatgpt_pages(input: &SignInPageInput) -> hatoba_ai::chatgpt::oauth::CallbackPages {
    hatoba_ai::chatgpt::oauth::CallbackPages {
        finishing: document(input, &input.finishing),
        cancelled: document(input, &input.cancelled),
        out_of_date: document(input, &input.out_of_date),
        failed: document(input, &input.failed),
    }
}

/// Opens the sign-in page in the default browser, and gives the WebView `shareable`, its address
/// without anything stored, either way: the account may live in another browser, or no browser
/// opened.
pub fn open(app: &AppHandle, url: &str, shareable: &str, link: &Channel<SignInLink>) {
    use tauri_plugin_opener::OpenerExt;

    // Neither the address nor the opener's error, which may quote it, is logged.
    let browser_opened = app.opener().open_url(url, None::<&str>).is_ok();
    if !browser_opened {
        tracing::info!("the browser did not open for a sign-in");
    }
    let _ = link.send(SignInLink {
        url: shareable.to_owned(),
        browser_opened,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(title: &str, text: &str) -> SignInPageText {
        SignInPageText {
            title: title.into(),
            text: text.into(),
        }
    }

    fn input(lang: &str, dark: bool) -> SignInPageInput {
        SignInPageInput {
            lang: lang.into(),
            dark,
            finishing: text("Continue in Hatoba", "You can close this tab."),
            cancelled: text("Sign-in cancelled", "You can close this tab."),
            out_of_date: text("This sign-in page is out of date", "Sign in again."),
            failed: text("Sign-in failed", "Try again."),
        }
    }

    #[test]
    fn the_page_takes_the_language_and_the_theme() {
        let light = cloudflare_pages(&input("ja", false)).finishing;
        assert!(light.starts_with("<!doctype html><html lang=\"ja\"><head>"));
        assert!(light.contains("<h1>Continue in Hatoba</h1><p>You can close this tab.</p>"));
        let dark = chatgpt_pages(&input("en", true)).cancelled;
        assert!(dark.contains("<html lang=\"en\" class=\"dark\">"));
        assert!(dark.contains("<h1>Sign-in cancelled</h1>"));
    }

    #[test]
    fn text_is_escaped_and_breaks_only_between_words() {
        let mut given = input("zh-CN\"><script>", false);
        given.failed = text("登录\u{200b}失败", "<b>&</b>");
        let page = cloudflare_pages(&given).failed;
        assert!(page.contains("lang=\"zh-CN&quot;&gt;&lt;script&gt;\""));
        assert!(page.contains("<title>登录失败</title>"));
        assert!(page.contains("<h1>登录<wbr>失败</h1>"));
        assert!(page.contains("<p>&lt;b&gt;&amp;&lt;/b&gt;</p>"));
        assert!(!page.contains("<script>"));
    }
}
