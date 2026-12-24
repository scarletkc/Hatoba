# Japanese labels: the AI panel, its tools and conversations

The labels that these files name in English, as the interface shows them in Japanese (ja). Quote them exactly; the same English label can read differently in another file or section. A word in braces, such as {host}, stands for the value the interface fills in.

## `references/ai-panel.md`

### Opening the panel

| en | ja |
|---|---|
| AI Assistant | AI アシスタント |
| Show AI Panel | AI パネルを表示 |
| Hide AI Panel | AI パネルを隠す |
| Close AI Panel | AI パネルを閉じる |
| Open Settings → AI | 設定 → AI を開く |
| Ask AI | AI に質問 |
| More Actions | その他の操作 |
| Right-Click in Terminal | ターミナルでの右クリック |
| Show context menu | コンテキストメニューを表示 |

### One conversation per session

| en | ja |
|---|---|
| New Conversation | 新しい会話 |
| History | 履歴 |
| Model | モデル |
| Thinking Level | 思考レベル |
| Compact Conversation | 会話を圧縮 |
| Send | 送信 |
| Stop | 停止 |
| Stop and Send the Queued Message | 停止して待機中のメッセージを送信 |
| Queued: sends when the assistant finishes | 待機中：作業が終わったら送信します |
| Edit | 編集 |
| Remove the Queued Message | 待機中のメッセージを削除 |
| Add Files and More | ファイルなどを追加 |
| Slash Commands | スラッシュコマンド |
| Skills | スキル |
| MCP Tools | MCP ツール |
| The assistant is working | アシスタントが作業中です |
| The assistant is waiting for you | アシスタントが確認を待っています |
| Reconnect | 再接続 |
| Continue Here | ここで続ける |
| Connect to {host} | {host} に接続 |
| Moved to {to} (was on {from}) | {to} に移りました（以前は {from}） |
| View Added Context | 追加されたコンテキストを表示 |

### `/` commands and `@` mentions

| en | ja |
|---|---|
| Commands | コマンド |
| Add context | コンテキストを追加 |
| Text Files from This Computer | このコンピューターのテキストファイル |

### MCP servers: **MCP Tools** and `/mcp`

| en | ja |
|---|---|
| MCP servers for this conversation | この会話で使う MCP サーバー |
| Manage in Settings → AI | 設定 → AI で管理 |
| Off for this conversation | この会話ではオフ |
| Starts when needed | 必要なときに起動 |
| Starting… | 起動しています… |
| Failed | エラー |
| Starting MCP servers… | MCP サーバーを起動しています… |
| Listed {n} MCP tools | MCP ツールを {n} 個一覧にしました |
| No MCP tools available | 使える MCP ツールはありません |

## `references/ai-tools.md`

### Tools

| en | ja |
|---|---|
| Read terminal | ターミナルを読み取る |
| Run command | コマンドを実行 |
| Type in terminal | ターミナルに入力 |
| Read file | ファイルを読む |
| Edit file | ファイルを編集 |
| Write file | ファイルに書き込む |
| Search in files | ファイル内を検索 |
| Find files | ファイルを探す |
| Web search | Web 検索 |
| Fetch page | ページを取得 |
| Read skill | スキルを読む |
| Search MCP tools | MCP ツールを検索 |
| Memory | メモリ |

### Permission mode

| en | ja |
|---|---|
| Permission mode | 権限モード |
| Manual approval | 手動承認 |
| Auto | 自動承認 |
| Auto | 自動 |
| Bypass | 承認をバイパス |
| Bypass | バイパス |
| Turn On Bypass | 承認をバイパス |
| Permission mode: Bypass | 権限モード：承認をバイパス |
| Permission mode: Auto | 権限モード：自動承認 |
| Permission mode: Manual approval | 権限モード：手動承認 |
| Needs a judge | 判定モデルが必要 |
| Choose a Judge in Settings → AI | 設定 → AI で判定モデルを選ぶ |
| Checking | 判定中 |
| AI | AI |
| This Device | このデバイス |
| Default Permission Mode | 既定の権限モード |
| Default Model | 既定のモデル |
| Always ask | 常に確認 |
| Auto could not judge this call: no judge is available. Choose one in Settings → AI. | 自動承認モードはこの呼び出しを判定できませんでした：使える判定モデルがありません。設定 → AI で選んでください。 |
| Auto could not judge this call: it is too long for the judge. | 自動承認モードはこの呼び出しを判定できませんでした：呼び出しの内容が長すぎて判定モデルが読み込めません。 |
| Auto could not judge this call: the judge did not answer in time. | 自動承認モードはこの呼び出しを判定できませんでした：判定モデルが時間内に回答しませんでした。 |
| Auto could not judge this call: the judge could not be reached. | 自動承認モードはこの呼び出しを判定できませんでした：判定モデルに接続できませんでした。 |
| Auto could not judge this call: the judge refused the request. | 自動承認モードはこの呼び出しを判定できませんでした：判定モデルがリクエストを拒否しました。 |
| Auto could not judge this call: the judge’s answer could not be read. | 自動承認モードはこの呼び出しを判定できませんでした：判定モデルの回答を読み取れませんでした。 |

### Approval cards

| en | ja |
|---|---|
| Needs approval | 承認待ち |
| Folder | フォルダー |
| Home folder | ホームフォルダー |
| Run | 実行 |
| Edit | 編集 |
| Reject | 拒否 |
| Allow for This Conversation | この会話では許可 |
| Always Allow | 常に許可 |
| Always Allow on This Host | このホストでは常に許可 |
| Reason (optional, sent to the model) | 理由（任意、モデルに伝えられます） |
| Hidden characters shown as escapes | 見えない文字をエスケープで表示 |
| Always Allow “{prefix}” on This Host | このホストでは「{prefix}」を常に許可 |
| Stopped | 停止しました |
| Previous reply cut off | 前の返信は途中で切れました |

## `references/ai-history.md`

### History, search, export

| en | ja |
|---|---|
| Quick Model | 高速モデル |
| Default Model | 既定のモデル |
| Generate conversation titles | 会話のタイトルを自動生成 |
| This Device | このデバイス |
| Search conversations | 会話を検索 |
| Open | 開く |
| Fork | 分岐 |
| Rename | 名前を変更 |
| Pin | ピン留め |
| Unpin | ピン留めを外す |
| Export as Markdown | Markdown として書き出す |
| Delete | 削除 |
| More | その他の操作 |

### Edit and Resend

| en | ja |
|---|---|
| Edit and Resend | 編集して再送信 |
| Resend | 再送信 |

### Fork a conversation

| en | ja |
|---|---|
| Fork from Here | ここから分岐 |
| Forked | 分岐しました |
| Forked. The new conversation is in History. | 分岐しました。新しい会話は履歴にあります。 |
| Allow for This Conversation | この会話では許可 |

## `references/ai-models.md`

### The model

| en | ja |
|---|---|
| Model | モデル |
| Default Model | 既定のモデル |
| Model for new conversations | 新しい会話で使うモデル |
| Switched to {to} (was {from}) | {to} に切り替えました（以前は {from}） |

### Thinking level

| en | ja |
|---|---|
| Thinking Level | 思考レベル |
| Default | 既定 |
| Low | 低 |
| Medium | 中 |
| High | 高 |
| Extra High | 超高 |
| Max | 最大 |
| Reasoning | 思考過程 |

### Context and compaction

| en | ja |
|---|---|
| Context usage | コンテキストの使用量 |
| Cache hit rate: {share} | キャッシュヒット率：{share} |
| No cached input reported | キャッシュヒットの報告なし |
| Compact Conversation | 会話を圧縮 |
| Everything above is outside the context | ここより上はコンテキストに含まれません |
| Context | コンテキスト |
| Auto-Compact Limit | 自動圧縮の上限 |
| Stop | 停止 |

## `references/ai-file-changes.md`

| en | ja |
|---|---|
| Revert | 元に戻す |
| Reverted | 元に戻し済み |
| Delete | 削除 |
| Revert and Send | 元に戻して送信 |
| Keep Files and Send | ファイルはそのままで送信 |
| Send Anyway | このまま送信 |
| Restore Anyway | このまま復元 |
| Delete Anyway | このまま削除 |

### Reverting

| en | ja |
|---|---|
| Reverted the change to {path} | {path} への変更を元に戻しました |

## `references/ai-attachments.md`

### Terminal selection

| en | ja |
|---|---|
| Ask AI | AI に質問 |
| Preview the selection | 選択範囲をプレビュー |
| Don’t Attach the Selection | 選択範囲を添付しない |
| truncated | 切り詰め |

### Asking about a failed connection

| en | ja |
|---|---|
| Copy Diagnostics | 診断情報をコピー |
| Edit Host | ホストを編集 |
| Retry | 再試行 |
| Preview the diagnostics that will be sent | 送信する診断情報をプレビュー |
| Sent with your next message: | 次のメッセージと一緒に送信します： |
| Don’t Attach the Diagnostics | 接続の診断を添付しない |
| I can’t connect to this host. Can you help me find out why? | このホストに接続できません。原因を調べてください。 |
| Connection diagnostics · {host} | 接続の診断 · {host} |

### Long pastes

| en | ja |
|---|---|
| Preview the pasted text | 貼り付けたテキストをプレビュー |
| Paste as Text | テキストとして貼り付け |
| Remove the Pasted Text | 貼り付けたテキストを外す |
| Pasted text · {n} lines | 貼り付けたテキスト · {n} 行 |

### Text files

| en | ja |
|---|---|
| Add Files and More | ファイルなどを追加 |
| Add Text Files | テキストファイルを追加 |
| Drop text files to attach them | ドロップしてテキストファイルを添付 |
| Preview the file | ファイルの内容をプレビュー |
| {name} is larger than {size}, so it can’t be attached. | {name} は {size} を超えるため、添付できません。 |
| A message’s attachments can’t exceed {size} in total. | 1 件のメッセージの添付は合計 {size} までです。 |

### The terminal's screen

| en | ja |
|---|---|
| full-screen program | 全画面プログラム |
| Terminal Screen | ターミナル画面 |
| Send Terminal Screen | ターミナル画面を送信 |
| Needs a connected terminal | 接続中のターミナルが必要です |
| Send with Each Message by Default | 既定でメッセージごとに送信 |
| Terminal screen · {n} lines | ターミナル画面 · {n} 行 |

### What Hatoba adds

| en | ja |
|---|---|
| View Added Context | 追加されたコンテキストを表示 |

### Does it fit the model?

| en | ja |
|---|---|
| The message is larger than the model’s context window | メッセージがモデルのコンテキストウィンドウを超えています |
| Context | コンテキスト |

### After sending

| en | ja |
|---|---|
| Edit and Resend | 編集して再送信 |
| Export as Markdown | Markdown として書き出す |

## `references/ai-side-questions.md`

### Asking one

| en | ja |
|---|---|
| Ask a Side Question | ついでに質問 |
| Ask About This | これについて質問 |
| Ask | 質問する |

### The answer

| en | ja |
|---|---|
| Side question | ついでの質問 |
| Not saved | 保存されません |
