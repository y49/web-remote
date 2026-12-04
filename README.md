<div align="center">

# web-remote

**打开网页，就能远程控制你的电脑**

用自己的 UU 远程账号，在任意浏览器里连接装了官方被控端的 Mac / Windows<br>
公司电脑、平板、别人的电脑都不用装控制端

[![CI](https://img.shields.io/github/actions/workflow/status/y49/web-remote/ci.yml?branch=main&label=CI&style=flat-square)](https://github.com/y49/web-remote/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-AGPL--3.0-blue?style=flat-square)](LICENSE)
[![Docker](https://img.shields.io/badge/ghcr.io-web--remote-2496ED?style=flat-square&logo=docker&logoColor=white)](https://github.com/y49/web-remote/pkgs/container/web-remote)
[![Cloudflare Workers](https://img.shields.io/badge/Cloudflare-Workers-F38020?style=flat-square&logo=cloudflare&logoColor=white)](#cloudflare-workers)

[功能](#功能) · [部署](#部署) · [架构](#架构) · [开发](#开发) · [协议笔记](docs/protocol.md)

</div>

> [!IMPORTANT]
> **非官方项目**，与网易无关，也没有得到网易的认可或支持。本项目不运营任何公共实例，只提供自托管的代码。权利人如有异议请开 issue，我们会配合处理。

## 亮点

<table>
<tr>
<td width="33%" valign="top">

**浏览器就是控制端**

WebRTC 视频由浏览器硬解（H.264），延迟和官方客户端相当，最高可到被控端的原生分辨率（取决于账号权益）

</td>
<td width="33%" valign="top">

**Rust + WASM 协议核心**

登录、签名、信令、CONTROL 消息都在 WASM 里完成，服务端只是一个**无状态转发层**，不存任何数据

</td>
<td width="33%" valign="top">

**自托管，两种部署**

Docker 镜像（amd64 / arm64，44 MB），部署在中国大陆的 NAS 或服务器上；有国际连接权益的账号也可以用 Cloudflare Workers 一键部署

</td>
</tr>
</table>

## 功能

| 功能 | 状态 | 说明 |
|---|---|---|
| 扫码登录 | 已支持 | UU 手机 App 扫码确认，浏览器注册成一台设备 |
| 设备列表 | 已支持 | 自己的和别人共享的设备，在线状态、画面预览 |
| 键盘鼠标 | 已支持 | Mac 键码、"Ctrl 当 Cmd"、组合键菜单、远端指针形状 |
| 画面 | 已支持 | 多显示器切换、画质和帧率、仅查看模式、连接统计 |
| 稳定性 | 已支持 | 断线自动重连、单标签页连接、卡顿检测 |
| 剪贴板 | 开发中 | Mac 被控端用的协议版本还没做完 |
| 触控 / 平板 | 计划中 | |
| 文件传输 | 暂不支持 | |

**被控端**：主要在官方 Mac 被控端上测试；Windows 被控端能用，但测得少。

**账号权益**：连接时把账号的权益清单原样交给被控端（和官方客户端一样），页面也按清单收窄可选的画质和帧率。**本项目不会绕过付费功能。**

## 部署

> [!CAUTION]
> **relay 必须部署在中国大陆的网络里**（中国大陆的云服务器、家里的 NAS 等）。信令连接由 relay 发起，网易按它的出口 IP 判断：从中国大陆以外的 IP（包括香港、Cloudflare Workers）连接时，没有"国际连接"权益的账号会被拒绝（`international_connect_denied`），表现为页面能登录、能看到设备列表，但一连桌面就失败。画面和键鼠走浏览器和被控端之间的 WebRTC，不受 relay 位置影响。

> [!WARNING]
> - **必须用 HTTPS 访问**（`localhost` 除外）：页面用到的 `crypto.randomUUID`、Web Locks 只在安全上下文里可用。部署在 NAS 上时，请放在带证书的反向代理后面。
> - **登录 token 会经过 relay**：只用自己部署或者信得过的 relay。relay 不存储任何东西，日志里也没有 token 和请求内容。

| 方式 | 适合 | 上手 |
|---|---|---|
| [Docker](#docker) | 中国大陆的服务器、家里或公司的 NAS（推荐） | 一条命令 |
| [Cloudflare Workers](#cloudflare-workers) | 账号有"国际连接"权益，没有中国大陆的服务器 | 点一下按钮 |
| [本地开发](#开发) | 改代码、调协议 | 见下文 |

### Docker

```sh
docker run -d --name web-remote -p 8080:8080 --restart unless-stopped ghcr.io/y49/web-remote
```

也可以用仓库里的 [`compose.yaml`](compose.yaml)：`docker compose up -d`。想自己构建就 `docker build -t web-remote .`。

启动后打开 `http://localhost:8080`，或者通过反向代理用 HTTPS 访问。中国大陆的云服务器用 80/443 端口时，域名需要 ICP 备案；没有备案可以换一个端口，或者放在家里的 NAS 上用内网穿透。反向代理要保留 `Host` 请求头（relay 只接受同源页面），否则把页面地址写进 `RELAY_ALLOW_ORIGINS`。

<details>
<summary><b>环境变量</b></summary>

| 变量 | 默认 | 说明 |
|---|---|---|
| `RELAY_LISTEN` | `127.0.0.1:8080`（镜像里是 `0.0.0.0:8080`） | 监听地址 |
| `RELAY_STATIC_DIR` | `web/dist`（镜像里是 `/app/web`） | 页面文件目录 |
| `RELAY_ALLOW_ORIGINS` | 空 | 额外允许的页面来源，逗号分隔 |
| `RELAY_API_BASE` | `https://api.nrd.nie.163.com` | 只能是 `https://*.nie.163.com` |

</details>

### Cloudflare Workers

> [!IMPORTANT]
> Workers 的出口在中国大陆以外，**只有开通了"国际连接"权益的账号才能连上桌面**；免费账号会在连接时被拒绝（见上文）。

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/y49/web-remote)

1. 点上面的按钮，用 GitHub 授权
2. Cloudflare 把本仓库复制一份到你的 GitHub 账号，然后构建、部署（第一次要装 Rust，需要几分钟）
3. 完成后用 `https://<名字>.<你的子域>.workers.dev` 访问

> [!NOTE]
> - 复制出来的是独立仓库，不会自动跟进本仓库的更新。想更新时把本仓库的改动同步到你的那份，Cloudflare 会自动重新部署。

<details>
<summary><b>手动部署</b></summary>

需要 Node.js 和 pnpm；没有 Rust 和 wasm-pack 时，构建脚本会自动安装。

```sh
pnpm install && pnpm run build              # 页面 → web/dist
pnpm exec wrangler login && pnpm run deploy
```

Worker 同时托管页面和 relay 路由，配置在根目录的 [`wrangler.jsonc`](wrangler.jsonc)。

</details>

## 架构

```mermaid
flowchart LR
    B["浏览器<br/>页面 + WASM 协议核心"]
    R["relay<br/>Docker 或 Cloudflare Worker"]
    N["网易云端<br/>接口 · 信令 · TURN"]
    H["官方被控端<br/>Mac / Windows"]
    B -- "HTTPS /api<br/>WebSocket /sig" --> R
    R --> N
    N <--> H
    B <-. "WebRTC 画面与键鼠" .-> H
```

浏览器不能跨域调用网易的接口，也不能给 WebSocket 加 `X-NRD-AUTH` 请求头，relay 只替它做这两件事；画面和键鼠走 WebRTC，不经过 relay。relay 只允许连 `*.nie.163.com`，不会变成开放代理。连接流程和实测得到的协议细节见 [docs/protocol.md](docs/protocol.md)。

## 开发

```sh
rustup target add wasm32-unknown-unknown && cargo install wasm-pack
cd web && pnpm install && pnpm wasm      # 生成 web/src/core-pkg
cargo run -p remote-relay                # relay：127.0.0.1:8080
cd web && pnpm dev                       # 页面：Vite 开发服务器，/api 和 /sig 转发到 relay
```

| 命令 | 作用 |
|---|---|
| `cargo test` | 协议核心和 relay 的测试 |
| `pnpm install && pnpm check && pnpm test` | Worker 的类型检查和测试（根目录） |
| `?debug=1` | 在控制台打印协议日志；relay 加 `RELAY_DEBUG=1` 时也打印到 relay 输出 |

<details>
<summary><b>冒烟测试</b>（连真实被控端，改动协议行为前先跑一遍）</summary>

无头 Chrome、仅查看模式，不发送键鼠：

```sh
cd tools/smoke && pnpm install
node smoke.mjs <设备 ID> --page http://127.0.0.1:8080
```

需要一份身份文件（`WR_IDENTITY`，默认是 uu-remote-linux 的 `~/.config/uuremote/config.json`）和 Chrome（`CHROME`）。

</details>

<details>
<summary><b>目录结构</b></summary>

```
crates/core/   协议核心（sans-IO），wasm-bindgen 导出给页面
crates/relay/  relay（axum），Docker 镜像用它
worker/        Cloudflare Worker 版 relay（配置在根目录 wrangler.jsonc）
scripts/       构建脚本（Cloudflare 部署用）
web/           页面（TypeScript + Solid + Vite）
tools/smoke/   对真实被控端的冒烟测试
docs/          架构与协议笔记
```

</details>

## 致谢

协议研究来自 [uu-remote-linux](https://github.com/VallierDev/uu-remote-linux)（GPL-3.0-or-later）。本项目的很多协议细节、键码表和报文格式移植自它，对应文件的开头注明了来源。

## 许可证

[AGPL-3.0-only](LICENSE)。移植自 uu-remote-linux 的部分仍按 GPL-3.0-or-later 授权，见 [NOTICE](NOTICE)。
