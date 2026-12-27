import type { Messages } from "./en";

export const ja: Messages = {
  meta: {
    description:
      "AI アシスタントを搭載し、自分の Cloudflare アカウントまたはサーバーを通じてエンドツーエンド暗号化で同期できる、オープンソースのデスクトップ SSH クライアント",
    tagline: "AI と暗号化同期を備えたオープンソース SSH クライアント",
    downloadTitle: "Hatoba をダウンロード",
    downloadLead: (version) => `Windows、Linux、macOS 向けの Hatoba ${version} をダウンロードできます。`,
  },
  nav: {
    home: "Hatoba ホーム",
    features: "機能",
    download: "ダウンロード",
    docs: "ドキュメント",
    github: "GitHub",
    language: "言語",
    skip: "本文へスキップ",
  },
  platforms: { windows: "Windows", linux: "Linux", macos: "macOS" },
  hero: {
    downloadFor: (platform) => `${platform} 版をダウンロード`,
    allDownloads: "すべてのダウンロード",
    github: "GitHub で見る",
    available: (version) => `バージョン ${version}（Windows、Linux、macOS）`,
    alt: "Hatoba の AI アシスタントがターミナルの横で nginx の 502 エラーの原因を見つけて修正したところ",
  },
  demo: {
    try: "ブラウザで試す",
    title: "Hatoba デモ",
    note: "サンプルデータのデモです。どこにも接続せず、アシスタントの返答もあらかじめ用意したものです。",
    restart: "最初からやり直す",
    newTab: "新しいタブで開く",
    close: "デモを閉じる",
  },
  ai: {
    title: "すべてのターミナルの横に AI アシスタント",
    body: "ターミナルの横のパネルで問題を伝えると、AI アシスタントが画面を読み、コマンドを実行し、ホスト上のファイルを読んで編集して、原因を突き止めて修正します。",
    points: [
      "コマンドはどれもあなたの承認を待ち、実行前に編集することもできます。自動承認では、あなたが選んだモデルが安全なものを承認します。",
      "変更したファイルにはすべて差分が表示され、元に戻せます。",
      "/ でコマンドやスキルを呼び出し、@ でホスト上のファイルを添付できます。独自のスキルや MCP サーバーも追加できます。",
      "OpenAI 互換または Anthropic の API に対応したモデルなら、ローカルモデルも含めて使えます。",
    ],
    alt: "アシスタントが実行しようとしているコマンドの承認カード",
  },
  sync: {
    title: "自分の Cloudflare アカウントまたはサーバーで同期",
    body: "Hatoba が Worker と D1 データベースをあなたの Cloudflare アカウントにデプロイし、ホスト、鍵、AI との会話をデバイス間で同期します。個人での利用なら、たいてい無料プランの範囲に収まります。Docker で同じ同期サーバーを自分のマシンで動かすこともできます。",
    points: [
      "エンドツーエンド暗号化：データはデバイスを離れる前に暗号化されるため、同期サーバーとそのデータベースにあるのは暗号文だけです。",
      "Hatoba のサーバーはありません：同期はすべてあなたの Cloudflare アカウントの中か、あなた自身のサーバー上で動きます。",
      "同期は任意：使わなくても、すべての機能がオフラインで動きます。",
    ],
    alt: "同期 Worker を Cloudflare アカウントにデプロイし、すべての手順が完了したところ",
  },
  essentials: {
    title: "SSH クライアントに必要なものはすべて",
    items: [
      {
        term: "ホスト",
        text: "グループ、タグ、お気に入り、あいまい検索。~/.ssh/config を読み込めるほか、ProxyJump や SOCKS5、HTTP プロキシ経由で接続でき、ssh user@host と入力すればホストを保存せずに接続できます。",
      },
      {
        term: "リソース使用状況",
        text: "保存したすべてのホストの状態、CPU、メモリ、ディスク、ネットワークをホストページでそのまま確認できます。SSH 経由で読み取るので、サーバーには何もインストールしません。",
      },
      {
        term: "ターミナル",
        text: "サイドバーのセッション一覧、トゥルーカラー、日本語などの入力メソッド、検索、クリックできるリンクに対応。複数行を貼り付ける前には確認します。",
      },
      {
        term: "SFTP",
        text: "ターミナルの横のファイルパネル。ドラッグ＆ドロップでアップロードでき、ダウンロードはいつでもキャンセルできます。リモートのファイルは手元のエディターで編集でき、保存するたびにアップロードされます。",
      },
      {
        term: "ポート転送",
        text: "ローカル、リモート、SOCKS のフォワーディングを、接続と同時に、またはターミナルを開かずに開始できます。",
      },
      {
        term: "鍵",
        text: "パスワード、Ed25519・ECDSA・RSA 鍵、ssh-agent、キーボードインタラクティブ認証（2 要素認証）に対応。OpenSSH、PEM、PuTTY の鍵を読み込むことも、新しく生成することもできます。",
      },
    ],
    alt: "各ホストの CPU、メモリ、ディスクの使用状況を表示したカード表示のホストページ",
  },
  security: {
    title: "データはデバイス上で暗号化",
    body: "保管庫はマスターパスワードで開きます。鍵はマスターパスワードから Argon2id で導出され、すべての項目は保存や同期の前に AES-256-GCM で暗号化されます。マスターパスワードを忘れ、リカバリーコードもなくした場合、データは復元できません。",
    openSource: "Hatoba は MIT ライセンスのオープンソースなので、データの扱い方を自分で確かめられます。",
    link: "セキュリティモデルを読む（英語）",
  },
  cta: {
    title: "Hatoba を使ってみる",
    body: "無料のオープンソース。Windows 10・11、x86_64 の Linux、Apple シリコン搭載の Mac に対応しています。",
  },
  footer: {
    releases: "リリース",
    report: "問題を報告",
    security: "セキュリティポリシー",
    privacy: "プライバシーポリシー",
    contributing: "コントリビュート",
    sponsor: "スポンサー",
    license: "Hatoba は MIT ライセンスで公開しています。",
  },
  download: {
    official:
      "Hatoba は無料のオープンソースです。公式のダウンロード先は、このページに載せているものと GitHub Releases だけです。",
    released: (version, date) => `バージョン ${version}（${date} リリース）`,
    notes: "リリースノート",
    preview: (version) => `バージョン ${version} のプレビュー版も公開しています。`,
    previewLink: "プレビュー版を見る",
    thisDevice: "このデバイス向け",
    requirements: {
      windows: "Windows 10 または 11（x64）。",
      linux:
        "x86_64。同期は認証情報を Secret Service に保存するため、GNOME Keyring、KWallet などの Secret Service プロバイダーが必要です。",
      macos: "Apple シリコン、macOS 13 以降。",
    },
    files: {
      nsis: "インストーラー（.exe）",
      deb: "Debian・Ubuntu（.deb）",
      appimage: "その他のディストリビューション（AppImage）",
      dmg: "ディスクイメージ（.dmg）",
    },
    size: (megabytes) => `${megabytes} MB`,
    install: "インストール方法",
    store: "Microsoft Store",
    storeBody:
      "Microsoft Store からもインストールできます。その後はインストーラーの場合と同じく、Hatoba が自分で更新します。",
    storeBadge: "Microsoft Store からダウンロード",
    packageManager: "パッケージマネージャー",
    packages: {
      winget:
        "[winget](https://learn.microsoft.com/windows/package-manager/winget/) で Hatoba をインストールできます。",
      scoop:
        "[Scoop](https://scoop.sh) の Extras バケットからもインストールできます。その後は `scoop update hatoba` で更新します。",
      aur: "Arch Linux とその派生ディストリビューションでは、yay などの AUR ヘルパーで AUR から [`hatoba-bin`](https://aur.archlinux.org/packages/hatoba-bin) をインストールできます。その後はシステムと一緒に更新されます。",
    },
    sha256: "SHA-256",
    copy: "コピー",
    copied: "コピーしました",
    checksums: "に、このリリースのすべてのファイルのチェックサムがあります。",
    allReleases: "すべてのリリース",
    source: "ソースからビルド",
    problem: "うまく動きませんか？",
    issue: "Issue を作成",
  },
  notFound: {
    title: "ページが見つかりません",
    body: "このアドレスにはページがありません。",
    home: "ホームに戻る",
  },
};
