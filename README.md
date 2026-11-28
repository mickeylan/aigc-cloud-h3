# 漫剧工作台（Manju Workbench）

Tauri v2 桌面客户端 + **栖枢云端视频**。做「分镜 → 栖枢视频 → 成片」的最小闭环。

- 后端：Rust（workspace，5 个 crate）
- 前端：React 18 + Vite 6 + TypeScript + Tailwind 3
- 视频算力：栖枢云 API（`https://art.qishu.chenganhd.cn/api/gen`）

方案与实测记录见 [`docs/2026-11-23-Tauri漫剧客户端方案.md`](docs/2026-11-23-Tauri漫剧客户端方案.md)。

---

## 目录

```
crates/
  api_clients/qishu_client/   栖枢 provider：提交 / 轮询 / 取消 / 下载
  schema/                     SQLite 实体与迁移
  core/  (manju_core)         漫剧规则：参考图编号、提示词拼装、ffmpeg 合成
  service/ (manju_service)    生成服务层（不依赖 Tauri，可独立测）
  desktop/app/ (manju_desktop) Tauri v2 壳
frontend/                     React 前端
package.json                  根目录脚本（tauri:dev / tauri:build）
tools/probe/                  栖枢实测脚本（历史产物，参考用）
```

---

## 前置依赖

| 依赖 | 版本 | 用途 |
|---|---|---|
| Rust | stable（edition 2021） | 后端 |
| Node.js | 18+ | 前端 |
| ffmpeg / ffprobe | 任意近期版本 | 探测时长音轨、合并成片 |
| Tauri 系统依赖 | 见 [tauri.app](https://tauri.app/start/prerequisites/) | Windows 需 WebView2 + MSVC build tools |

---

## 装依赖

```bash
# Rust 依赖（首次）
cargo fetch

# 前端依赖
npm install                    # 根目录：Tauri CLI
npm --prefix frontend install  # 前端
```

---

## 配 Key

栖枢 Key 放在**仓库根目录**的 `.local/keys.env`（该目录已在 `.gitignore` 里，不会入库）：

```
QISHU_API_KEY=sk-rsclaw-xxxxxxxx-xxxxxxxxxxxxxxxxxxxxxxxx
```

也可以用环境变量 `QISHU_API_KEY`。App 内「设置」页填的 Key 会存进 SQLite 的 `settings` 表。

> 出网需要代理时，先设 `ALL_PROXY` / `HTTPS_PROXY`（如 `http://127.0.0.1:7897`）。

---

## 跑起来

### 开发模式（推荐）

一条命令，自动起 vite dev server + cargo watch：

```bash
npm run tauri:dev
```

### 手工分两个终端

```bash
# 终端 1：前端 dev server（debug 构建的 Tauri 会指向 http://localhost:5173）
npm --prefix frontend run dev

# 终端 2：桌面壳
cargo run -p manju_desktop
```

### 打包

```bash
npm run tauri:build:nsis   # 只出 Windows 安装包（推荐）
npm run tauri:build         # nsis + msi
```

产物在 `target/release/bundle/`：

- `nsis/漫剧工作台_0.1.0_x64-setup.exe` —— Windows 安装包，约 4.3 MiB（已验证）
- `msi/` —— MSI 安装包（首次会下载 ~50 MiB 的 WiX 工具链，国内网络经常卡住；
  没耐心等就用 `--bundles nsis`）

只要 exe 的话：

```bash
cargo build --release -p manju_desktop --features custom-protocol
```

> `--features custom-protocol` 不能省。Tauri v2 靠这个 feature 决定用内嵌的前端资源还是去连
> `devUrl`；不开的话，即使 `--release`，窗口也还是会去连 localhost:5173。

---

## 测试

```bash
# 全量（42 个，含 mock 端到端）——不花钱、不联网
cargo test --workspace

# 真实栖枢端到端——会花钱（约 ¥0.25/条）并等 5–10 分钟
cargo test -p manju_service --test live_e2e -- --ignored --nocapture
```

`live_e2e` 会：

1. 建一个项目 + 一个分镜，挂上 `tools/probe/fixtures/ref_1.png`（红色编号卡）
2. 提交一条 5 秒 480p、无音轨的视频
3. 轮询到完成，下载落盘
4. 断言首帧**偏红**（证明参考图真的进了模型）
5. ffmpeg 合并成片

---

## 数据目录

默认 `%APPDATA%\com.mickeylan.manju\`（`manju.db` + 各项目资产），可用环境变量 `AIGC_CLOUD_CONFIG` 覆盖。

---

## 本轮范围

**做**：项目 → 分镜 → 参考图编号（`<Picture N>`）→ 提示词拼装 → 栖枢视频 → 多候选 → 选定 → 合并成片。

**不做**（后续阶段）：创作方案 / 剧本 / 角色标准像 / 分镜画面生图 / 配音 / 字幕 / 一键全片。
栖枢只公开视频接口，生图和 TTS 要等接上别的提供方。

---

## 已知限制

- 栖枢单条视频 5–10 分钟，界面会显示「生成中」，别以为卡死了
- 首帧（`frames.start`）**不保证**约束第一帧，只当尽力而为
- 栖枢提交阶段不校验全部字段，个别错误要等几分钟生成时才发现
