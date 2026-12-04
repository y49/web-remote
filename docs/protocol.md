# 架构与协议笔记

协议细节大部分来自 [uu-remote-linux](https://github.com/VallierDev/uu-remote-linux)（GPL-3.0-or-later）对官方客户端的逆向；本项目在官方 Mac 被控端上实测、补充。下面的"实测"都是用 `tools/smoke` 或官方客户端对照得到的，被控端或云端更新后可能失效。

## 架构

```
┌──────────────── 浏览器（= 一台 UU 设备）────────────────┐
│  web 前端（TypeScript + Solid）                           │
│   ├─ 界面：扫码登录、设备列表、远程桌面、控制栏               │
│   ├─ WebRTC：RTCPeerConnection、数据通道、<video> 硬解       │
│   └─ 输入采集：鼠标、键盘、滚轮、指针锁定 / 键盘锁定            │
│  core（Rust → WASM，sans-IO）                             │
│   ├─ 请求签名、扫码登录、设备注册                              │
│   ├─ Engine.IO / Socket.IO 帧、control / soac 消息         │
│   ├─ CONTROL protobuf：握手、RPC、指针、画面设置              │
│   └─ 键码表（KeyboardEvent.code → Mac 键码 / Windows VK）    │
└───────────────┬───────────────────────────────┬──────────┘
                │ HTTPS 接口 + 信令 WebSocket       │ WebRTC 媒体与数据
                ▼                               │（P2P 或网易 TURN）
┌──────── relay（无状态转发层）────────┐          │
│  /api/*  → api.nrd.nie.163.com        │          │
│  /sig    → wss://*.nie.163.com（加 X-NRD-AUTH） │   │
│  可选：托管页面静态文件                 │          │
│  两个实现：crates/relay（Docker）、     │          │
│           worker/（Cloudflare）       │          │
└───────────────┬──────────────────────┘          │
                ▼                                 ▼
        网易云端（接口 / 信令 / TURN）  ◀────▶  官方 UU 被控端
```

**为什么需要 relay**：网易接口不允许浏览器跨域调用（预检请求返回 400，没有 `Access-Control-Allow-Origin`）；信令 WebSocket 要带 `X-NRD-AUTH` 请求头，浏览器设置不了。relay 只做这两件事，不存储任何东西：

1. `/api/*` 原样转发到 `https://api.nrd.nie.163.com`，只放行 `x-param-*`、`content-type`、`accept`、`authorization`、`x-csrf-token`，并把 `X-Relay-UA` / `X-Relay-Cookie` 改名成 `User-Agent` / `Cookie`
2. `/sig`：页面先发一条 `{"url": "wss://….nie.163.com/…", "token": "…"}`，relay 带 `X-NRD-AUTH` 连上游后双向透传。token 放在第一条消息里而不是 URL 里，不会出现在访问日志中

安全约束：目标主机只允许 `https://*.nie.163.com` / `wss://*.nie.163.com`（防止被当成开放代理）；只接受同源页面和 `RELAY_ALLOW_ORIGINS` 里列出的来源；日志只有方法、路径、状态码、耗时和帧数，不记录 token、请求体、二维码链接。

**core 是 sans-IO 的**：只负责生成请求、解析响应和消息，网络由页面的 `fetch` / `WebSocket` / `RTCDataChannel` 完成，所以可以在原生环境下单元测试。

## 流程

**首次打开**：本地生成 client_id / system_id / machine_guid，调设备注册接口（`/api/v1/device/windows/init`，名字是 `浏览器 · 系统`），device_id 存进 localStorage。清掉浏览器数据就是一台新设备（旧的可以在 App 里删掉）。

**扫码登录**：gen → 轮询 status（1 等待 / 2 已扫 / 4 确认）→ by_qrcode；二维码过期（1190）自动刷新。token 默认存 sessionStorage，勾选"记住登录"才存 localStorage。

**连接桌面**：
1. `room/join/by_device` → 信令地址列表、房间 token
2. 通过 relay 连信令 → control（ConnectOptions 作为二进制附件）→ ack 里拿到 iceServers、force_relay、ice_id、client_id
3. RTCPeerConnection：1 路视频 + 1 路音频（recvonly）、5 条数据通道；视频只协商 H.264（带 RTX）
4. offer 补 `a=x-uuremote-quic` → soac；交换 candidate；answer 可能是 gzip_sdp
5. CONTROL 打开 → echo 请求 + RPC 15（请求视频轨）；回复被控端的 echo
6. 收到 echo 回应 → 可以操作

## 实测得到的协议事实（官方 Mac 被控端）

- **最低控制端版本**：云端只比较 `x-param-vn` 的主次版本号，现在最低 4.48（4.47 返回 2007）。可以用 `localStorage["wr.version"]` 覆盖
- **多显示器**：被控端在 CONTROL 上发 Message 7 ScreenSources（屏幕列表和当前屏）。用 CaptureSettingRequest 字段 4 = 屏幕编号切换
- **画面设置要整套发送**：缺画质字段（2）时被控端按"自动"处理（≤ 1080p）；缺字段 4 时会回到之前请求过的那块屏。所以每条请求都带画质、帧率和屏幕编号
- **画质决定分辨率**：原画 = 原生，超清 ≤ 1440p，自动 ≤ 1080p，高清更低
- **CaptureSettingRequest 字段 5/6/16/17（窗口尺寸）会新建一块虚拟屏**并切过去，断开后恢复。不要用来降分辨率
- **按键长按**：被控端不会自己连发，要转发浏览器的重复按键
- **官方 Windows 控制端的输入节奏**：`kbd_heartbeat` 只在有键按着时发（约 15 ms 一次），空闲和只拖动鼠标时不发（每秒都发会让 Mac 被控端在拖动途中松开鼠标）；按住键时约 40 ms 重发一次 `kbd_press`；按下、松开前后没有人为延迟；鼠标移动约 25 ms 一条；滚轮每格 ±120
- **同一浏览器身份的两个会话会互相挤掉**：页面用 Web Locks 保证只有一个标签页连接
- **实验（`?lab=1`）**：请求 1 号视频轨后，被控端会把另一块屏推到第二路视频上，但会停掉第一路

## 账号权益

官方控制端连接时，把 `GET /api/v1/member/entitlements` 返回的 `{"features": …}` 原样放进 ConnectOptions 字段 13，字段 14 放当前时间。本项目也这样做：**原样转交，不修改、不伪造**。

清单的形状：`features.<名称>.periods = [{start_time, end_time, grant_type, limit}]`，限时授予（grant_type 2）排在前面，默认的一段没有起止时间。2026-12-01 起免费账号的限制包括：`screen_quality` 只有 `general`、`screen_refresh_rate` 只有 30、`multi_window` / `screen_super` / `second_screen` / `screen_wall` 关闭。

**`international_connect`（国际连接）按 relay 的出口 IP 执行**（2026-12-04 实测）：relay 部署在香港时，登录、设备列表、`room/join`、权益接口都正常，但信令上的 `control` 被拒绝，ack 是 `["fail", {"code": 900006, "msg": "international_connect_denied"}]`；同一个镜像从中国大陆的出口连接则正常。所以没有这项权益的账号，relay 必须部署在中国大陆的网络里（Cloudflare Workers 的出口也在中国大陆以外）。页面把这个错误显示为"服务器响应格式不对：control refused"。

页面按清单收窄选项（`web/src/entitlements.ts`）：
- **帧率**：只开放清单里的帧率，默认取最高一档。Mac 被控端也会执行这一限制
- **画质**：`general` 对应哪个预设还不知道，所以清单限制画质时只开放"自动"（≤ 1080p）

## 剪贴板（暂停）

剪贴板协议有多个版本，官方程序按对方平台和版本选用：Mac 被控端用 `remote_clipboard_v4`，Windows 被控端用 v5。`crates/core/src/clipboard.rs` 是从上游移植的 v5，Mac 不理会，所以页面只在 `?lab=1` 下启用。`text_input`（输入一段文字）在 Mac 被控端可用。
