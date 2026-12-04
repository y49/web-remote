# web-remote

[![CI](https://github.com/y49/web-remote/actions/workflows/ci.yml/badge.svg)](https://github.com/y49/web-remote/actions/workflows/ci.yml)

在浏览器里用自己的 UU 远程账号控制装了**官方被控端**的电脑。不用装控制端，公司电脑、平板、别人的电脑打开网页就能用。

> **非官方项目**，与网易无关，也没有得到网易的认可或支持。本项目不运营任何公共实例，只提供自托管的代码。权利人如有异议请开 issue，我们会配合处理。

- 浏览器直接解码 WebRTC 视频（H.264 硬解），4K 画面、局域网级延迟
- 协议核心用 Rust 写，编译成 WASM 在浏览器里跑；服务端只是一个**无状态转发层**（relay）
- 两种部署：Docker（NAS、自己的服务器）、Cloudflare Workers

## 功能

- 扫码登录（UU 手机 App 扫码确认），浏览器注册成一台设备
- 设备列表：自己的设备、别人共享给我的设备，在线状态和预览
- 远程桌面：键盘鼠标（Mac 键码、"Ctrl 当 Cmd"、组合键菜单）、远端指针形状、多显示器切换、画质和帧率、仅查看模式、断线自动重连、连接统计

**被控端**：主要在官方 Mac 被控端上测试，Windows 被控端能用但测得少。

**还没有**：剪贴板同步（Mac 被控端用的协议版本还没做完）、文件传输、触控和平板适配。

**账号权益**：连接时把账号的权益清单原样交给被控端（和官方客户端一样），页面也按清单收窄可选的画质和帧率。本项目不会绕过付费功能。

## 部署

> **必须用 HTTPS 访问**（`localhost` 除外）：页面用到的 `crypto.randomUUID`、Web Locks 只在安全上下文里可用。部署在 NAS 上时，请放在带证书的反向代理后面。
>
> **登录 token 会经过 relay。** 只用自己部署或者信得过的 relay。relay 不存储任何东西，日志里也没有 token 和请求内容。

### Docker

```sh
docker run -d --name web-remote -p 8080:8080 --restart unless-stopped ghcr.io/y49/web-remote
```

或者用仓库里的 `compose.yaml`：`docker compose up -d`。镜像支持 amd64 和 arm64；想自己构建就 `docker build -t web-remote .`。

打开 `http://localhost:8080`，或者通过反向代理用 HTTPS 访问。反向代理要保留 `Host` 请求头（relay 只接受同源页面），否则把页面地址写进 `RELAY_ALLOW_ORIGINS`。

relay 的环境变量：

| 变量 | 默认 | 说明 |
|---|---|---|
| `RELAY_LISTEN` | `127.0.0.1:8080`（镜像里是 `0.0.0.0:8080`） | 监听地址 |
| `RELAY_STATIC_DIR` | `web/dist`（镜像里是 `/app/web`） | 页面文件目录 |
| `RELAY_ALLOW_ORIGINS` | 空 | 额外允许的页面来源，逗号分隔 |
| `RELAY_API_BASE` | `https://api.nrd.nie.163.com` | 只能是 `https://*.nie.163.com` |

### Cloudflare Workers

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/y49/web-remote)

点按钮后，Cloudflare 会把本仓库复制一份到你的 GitHub 账号，再构建、部署成一个 Worker（免费套餐一般够用），完成后用 `https://<名字>.<你的子域>.workers.dev` 访问。构建要先装 Rust 编译协议核心，第一次需要几分钟。之后想更新，在你的那份仓库里同步本仓库的改动，Cloudflare 会自动重新部署。

手动部署（需要 Node.js 和 pnpm；没有 Rust 和 wasm-pack 时构建脚本会自动安装）：

```sh
pnpm install && pnpm run build     # 页面 → web/dist
pnpm exec wrangler login && pnpm run deploy
```

Worker 同时托管页面和 relay 路由，配置在根目录的 `wrangler.jsonc`。注意 Workers 的出口 IP 在网易看来可能是境外地址，信令和中继的线路可能不如国内服务器。

## 开发

```sh
rustup target add wasm32-unknown-unknown && cargo install wasm-pack
cd web && pnpm install && pnpm wasm      # 生成 web/src/core-pkg
cargo run -p remote-relay                # relay：127.0.0.1:8080
cd web && pnpm dev                       # 页面：Vite 开发服务器，/api 转发到 relay
```

- 测试：`cargo test`；Worker：`pnpm install && pnpm check && pnpm test`（根目录）
- `?debug=1`：在控制台打印协议日志；relay 加 `RELAY_DEBUG=1` 时页面日志也会打印到 relay 输出
- 冒烟测试（无头 Chrome、仅查看，不发送键鼠）：`cd tools/smoke && pnpm install && node smoke.mjs <设备 ID> --page http://127.0.0.1:8080`。需要一份身份文件（`WR_IDENTITY`，默认 uu-remote-linux 的 `~/.config/uuremote/config.json`）和 Chrome（`CHROME`）。改动协议行为前先跑一遍

目录：

```
crates/core/   协议核心（sans-IO），wasm-bindgen 导出给页面
crates/relay/  relay（axum），Docker 镜像用它
worker/        Cloudflare Worker 版 relay（配置在根目录 wrangler.jsonc）
scripts/       构建脚本（Cloudflare 部署用）
web/           页面（TypeScript + Solid + Vite）
tools/smoke/   对真实被控端的冒烟测试
docs/          架构与协议笔记
```

架构、连接流程和实测得到的协议细节见 [docs/protocol.md](docs/protocol.md)。

## 致谢

协议研究来自 [uu-remote-linux](https://github.com/VallierDev/uu-remote-linux)（GPL-3.0-or-later），本项目的很多协议细节、键码表和报文格式移植自它，对应文件的开头注明了来源。

## 许可证

[AGPL-3.0-only](LICENSE)。移植自 uu-remote-linux 的部分仍按 GPL-3.0-or-later 授权，见 [NOTICE](NOTICE)。
