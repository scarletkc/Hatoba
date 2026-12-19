# Store listing: Traditional Chinese

## Short description

開源 SSH 用戶端，每個終端機旁都有 AI 助理，還有 SFTP 檔案面板、連接埠轉送，以及透過你自己的 Cloudflare 帳戶或伺服器進行的選用端對端加密同步。

## Description

Hatoba 把你的伺服器、SSH 金鑰和終端機工作階段集中在一個視窗裡。透過 SSH、Telnet 或序列埠連線，在終端機旁用 SFTP 管理檔案、轉送連接埠，還能查看所有 Linux 伺服器的 CPU、記憶體和磁碟使用量，伺服器上不必安裝任何東西。

遇到問題時，在終端機旁的面板裡向 AI 助理描述。它會讀取螢幕、執行命令、讀取和編輯主機上的檔案，找出原因並修好它。哪些操作不必詢問由你決定：可以逐一核准命令、在執行前修改，也可以開啟自動核准，讓你選擇的模型核准其中安全的操作。它變更的每個檔案都會顯示差異，可以復原。AI 助理的回覆由生成式 AI 模型產生。若要檢舉不當的回覆，可在「設定 → 關於」中選擇「回報問題」。

主機和金鑰存放在裝置上的加密保險庫裡，以主密碼解鎖，也可以用 Windows Hello 解鎖。同步是選用的：Hatoba 會把 Worker 和 D1 資料庫部署到你自己的 Cloudflare 帳戶，你也可以用 Docker 在自己的機器上執行同一個同步伺服器。無論哪種方式，資料離開裝置前就已加密，伺服器看不到其中的內容。不開啟同步，其他功能也都照常可用。

Hatoba 是以 MIT 授權條款發布的免費開源軟體，介面提供英文、簡體中文、繁體中文和日文。

## Product features

1. AI 助理能讀取終端機畫面、執行命令、編輯主機上的檔案
2. 逐一核准命令、執行前修改，或開啟自動核准放行安全的操作
3. 助理變更的每個檔案都會顯示差異，可以復原
4. 為助理新增技能和 MCP 伺服器
5. 支援相容 OpenAI 或 Anthropic API 的模型（包括本機模型），也可以使用 ChatGPT 方案
6. SSH、Telnet 和序列埠主機，支援群組、標籤、我的最愛和模糊搜尋
7. 從 ~/.ssh/config 和其他 SSH 用戶端匯入主機
8. 透過 ProxyJump 跳板機或 SOCKS5、HTTP 代理連線
9. 查看所有 Linux 伺服器的 CPU、記憶體、磁碟和網路，伺服器上不必安裝任何東西
10. 終端機工作階段列在側邊欄，支援真彩色、中日韓輸入法、搜尋和可點擊的連結
11. PowerShell、命令提示字元、Git Bash 和 WSL 本機終端機
12. SFTP 檔案面板，支援拖放上傳，遠端檔案可以用你自己的編輯器編輯
13. 本機、遠端和 SOCKS 連接埠轉送，可以隨連線一起啟動
14. 支援 Ed25519、ECDSA、RSA 和 ML-DSA 混合金鑰、ssh-agent 以及雙重驗證
15. 匯入 OpenSSH、PEM 和 PuTTY 金鑰，或產生新金鑰
16. 以 AES-256-GCM 加密的保險庫，支援復原碼、自動鎖定和 Windows Hello 解鎖
17. 透過你自己的 Cloudflare 帳戶或伺服器進行選用的端對端加密同步
18. hatoba 命令讓程式設計 agent 和指令碼使用你已儲存的主機
19. 在 Windows 11 上支援雲母（Mica）材質和貼齊版面配置

## Keywords

1. SSH 用戶端
2. SFTP
3. 終端機
4. AI 助理
5. 連接埠轉送
6. Telnet
7. 伺服器監控

## Applicable license terms

Hatoba 以 MIT 授權條款發布。https://github.com/scarletkc/Hatoba/blob/main/LICENSE

## Screenshots

From `apps/site/src/assets/screenshots/zh-TW`.
