import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it } from "vitest";
import { EmptyState, WordBreaks, wordRuns } from "./layout";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let unmount: (() => void) | null = null;
afterEach(() => {
  act(() => unmount?.());
  unmount = null;
});

describe("wordRuns", () => {
  it("leaves text without CJK in one run", () => {
    expect(wordRuns("Add your first server, or import from ~/.ssh/config.", "en")).toEqual([
      "Add your first server, or import from ~/.ssh/config.",
    ]);
  });

  it("breaks Chinese between words, never inside one", () => {
    const runs = wordRuns("添加第一台服务器，或从 ~/.ssh/config 或其他 SSH 客户端导入。", "zh-CN");
    expect(runs.join("")).toBe("添加第一台服务器，或从 ~/.ssh/config 或其他 SSH 客户端导入。");
    for (const word of ["服务器", "客户端", "导入"]) expect(runs.some((r) => r.includes(word))).toBe(true);
    expect(runs.length).toBeGreaterThan(1);
  });

  it("keeps Japanese particles, endings and katakana words with the word before them", () => {
    const runs = wordRuns("新しい鍵を生成するか、既存の鍵をインポートします。", "ja");
    expect(runs.join("")).toBe("新しい鍵を生成するか、既存の鍵をインポートします。");
    expect(runs.length).toBeGreaterThan(1);
    expect(runs.some((r) => r.includes("インポートします"))).toBe(true);
    expect(runs.every((r) => !/^[\p{Script=Hiragana}]/u.test(r))).toBe(true);
  });

  it.each([
    [
      "貼り付け",
      "ja",
      "12 行のテキストを貼り付けようとしています。改行を含む内容は、貼り付けた直後にコマンドとして実行される場合があります。",
    ],
    [
      "切り替わります",
      "ja",
      "次の 2 台のホストがこの鍵を使っています。削除すると、これらは「毎回入力」認証に切り替わります。",
    ],
    ["再入力", "ja", "マスターパスワードを再入力してください"],
    ["再インストール", "ja", "Hatoba を再インストールしてから、もう一度オンにしてください。"],
    ["お試し", "ja", "リカバリーコードが正しくありません。確認してもう一度お試しください。"],
    ["接続を通して", "ja", "ホストの SSH 接続を通してポートを転送します。"],
    ["上傳", "zh-TW", "最近一次儲存還沒有上傳到 web-1。"],
    ["上傳", "zh-TW", "放開以上傳到 /srv/www"],
    ["工作階段", "zh-TW", "目前開啟的 2 個 SSH 工作階段會中斷連線。"],
    ["不完整", "zh-CN", "正在进行的 2 个文件传输会中止，留下不完整的文件。"],
    ["主密码", "zh-CN", "请输入主密码。旧的恢复码会失效。"],
    ["用户名", "zh-CN", "代理要求用户名和密码，或者不接受已保存的用户名和密码。"],
    ["云同步", "zh-CN", "这台设备已经开启了云同步。要加入其他云端保险库，请先断开云同步。"],
    ["云端", "zh-CN", "这台设备已经开启了云同步。要加入其他云端保险库，请先断开云同步。"],
    ["阿里云", "zh-CN", "删除主机“阿里云”？"],
    ["阿里雲", "zh-TW", "刪除主機「阿里雲」？"],
  ])("keeps %s whole in %s", (word, locale, text) => {
    const runs = wordRuns(text, locale);
    expect(runs.join("")).toBe(text);
    expect(runs.length).toBeGreaterThan(1);
    let end = 0;
    const ends = runs.slice(0, -1).map((run) => (end += run.length));
    for (let at = text.indexOf(word); at !== -1; at = text.indexOf(word, at + 1)) {
      expect(ends.filter((e) => e > at && e < at + word.length)).toEqual([]);
    }
  });
});

describe("WordBreaks", () => {
  it.each([
    ["ローカル（ssh -L）、リモート（ssh -R）を使えます。", ["-L", "-R"]],
    ["Run git push --no-verify over Wi-Fi.", ["--no-verify"]],
  ])("keeps the options in %s whole", (text, options) => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<WordBreaks>{text}</WordBreaks>));
    unmount = () => {
      root.unmount();
      host.remove();
    };
    expect(host.textContent).toBe(text);
    expect([...host.querySelectorAll("span")].map((span) => span.textContent)).toEqual(options);
  });
});

describe("EmptyState", () => {
  it("offers a line break only between CJK words, and keeps the text whole", () => {
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    act(() => root.render(<EmptyState icon="key" title="还没有密钥" body="生成一把新密钥，或导入已有的密钥。" />));
    unmount = () => {
      root.unmount();
      host.remove();
    };
    expect(host.textContent).toBe("还没有密钥生成一把新密钥，或导入已有的密钥。");
    expect(host.querySelectorAll("wbr").length).toBeGreaterThan(0);
  });
});
