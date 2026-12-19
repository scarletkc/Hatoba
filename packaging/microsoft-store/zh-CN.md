# Store listing: Simplified Chinese

## Short description

开源 SSH 客户端，每个终端旁都有 AI 助手，还有 SFTP 文件面板、端口转发，以及通过你自己的 Cloudflare 账户或服务器进行的可选端到端加密同步。

## Description

Hatoba 把你的服务器、SSH 密钥和终端会话集中在一个窗口里。通过 SSH、Telnet 或串口连接，在终端旁用 SFTP 管理文件，转发端口，还能查看所有 Linux 服务器的 CPU、内存和磁盘使用情况，服务器上无需安装任何东西。

遇到问题时，在终端旁的面板里向 AI 助手描述。它会读取屏幕、运行命令、读取和编辑主机上的文件，找出原因并修好它。哪些操作无需询问由你决定：可以逐条批准命令、在运行前修改，也可以开启自动批准，让你选择的模型批准其中安全的操作。它改动的每个文件都会显示差异，可以撤销。AI 助手的回复由生成式 AI 模型生成。如需举报不当回复，可在“设置 → 关于”中选择“反馈问题”。

主机和密钥保存在设备上的加密保险库里，用主密码解锁，也可以用 Windows Hello 解锁。同步是可选的：Hatoba 会把 Worker 和 D1 数据库部署到你自己的 Cloudflare 账户，你也可以用 Docker 在自己的机器上运行同一个同步服务器。无论哪种方式，数据离开设备前就已加密，服务器看不到其中的内容。不开启同步，其他功能也都照常可用。

Hatoba 是以 MIT 许可证发布的免费开源软件，界面支持英语、简体中文、繁体中文和日语。

## Product features

1. AI 助手能读取终端屏幕、运行命令、编辑主机上的文件
2. 逐条批准命令、运行前修改，或开启自动批准放行安全的操作
3. 助手改动的每个文件都显示差异，可以撤销
4. 为助手添加技能和 MCP 服务器
5. 支持兼容 OpenAI 或 Anthropic API 的模型（包括本地模型），也可以使用 ChatGPT 套餐
6. SSH、Telnet 和串口主机，支持分组、标签、收藏和模糊搜索
7. 从 ~/.ssh/config 和其他 SSH 客户端导入主机
8. 通过 ProxyJump 跳板机或 SOCKS5、HTTP 代理连接
9. 查看所有 Linux 服务器的 CPU、内存、磁盘和网络，服务器上无需安装任何东西
10. 终端会话列在侧边栏，支持真彩色、中日韩输入法、搜索和可点击的链接
11. PowerShell、命令提示符、Git Bash 和 WSL 本地终端
12. SFTP 文件面板，支持拖放上传，远程文件可以用你自己的编辑器编辑
13. 本地、远程和 SOCKS 端口转发，可以随连接一起启动
14. 支持 Ed25519、ECDSA、RSA 和 ML-DSA 混合密钥、ssh-agent 以及双重验证
15. 导入 OpenSSH、PEM 和 PuTTY 密钥，或生成新密钥
16. 用 AES-256-GCM 加密的保险库，支持恢复码、自动锁定和 Windows Hello 解锁
17. 通过你自己的 Cloudflare 账户或服务器进行可选的端到端加密同步
18. hatoba 命令让编程 agent 和脚本使用你已保存的主机
19. 在 Windows 11 上支持云母（Mica）材质和贴靠布局

## Keywords

1. SSH 客户端
2. SFTP
3. 终端
4. AI 助手
5. 端口转发
6. Telnet
7. 服务器监控

## Applicable license terms

Hatoba 以 MIT 许可证发布。https://github.com/scarletkc/Hatoba/blob/main/LICENSE

## Screenshots

From `apps/site/src/assets/screenshots/zh-CN`.
