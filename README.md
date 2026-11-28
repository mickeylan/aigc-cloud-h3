# 漫剧工作台（Manju Workbench）

Tauri v2 桌面客户端 + **栖枢云端视频 / 文生图**。做「分镜 → 分镜画面 → 栖枢视频 → 成片」的最小闭环。

- 后端：Rust（workspace，5 个 crate）
- 前端：React 18 + Vite 6 + TypeScript + Tailwind 3
- 视频算力：栖枢云 API（`https://art.qishu.chenganhd.cn/api/gen`）
- 生图算力：同一个栖枢接口（`rsclaw-image-v3`），不用另外找提供方

方案与实测记录见 [`docs/2026-11-23-Tauri漫剧客户端方案.md`](docs/2026-11-23-Tauri漫剧客户端方案.md)。

---

## 目录

```
crates/
  api_clients/qishu_client/   栖枢 provider：视频 / 生图，各自提交 / 轮询 / 取消 / 下载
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
# 全量（96 个，含 mock 端到端）——不花钱、不联网
cargo test --workspace

# 真实栖枢视频端到端——会花钱（约 ¥0.25/条）并等 5–10 分钟
cargo test -p manju_service --test live_e2e -- --ignored --nocapture

# 真实栖枢生图端到端——便宜一些，也要等 2–3 分钟
cargo test -p manju_service --test live_image_e2e -- --ignored --nocapture

# 真实文本模型（MiniMax）剧本链路——按 token 计费，不调栖枢
# Key 读 MINIMAX_API_KEY（环境变量或 .local/keys.env）
cargo test -p manju_service --test live_drama_e2e -- --ignored --nocapture

# 真实栖枢角色标准像——不调文本模型，约 3 分钟
cargo test -p manju_service --test live_portrait_e2e -- --ignored --nocapture
```

`live_drama_e2e` 实测 1 集 30 秒：方案约 110 秒、剧本约 130 秒、档案约 90 秒，全程约 5.5 分钟。
`live_portrait_e2e` 实测 164 秒出一张 768x1344 标准像，图存到 `.local/live_portrait.png`。

`live_e2e` 会：

1. 建一个项目 + 一个分镜，挂上 `tools/probe/fixtures/ref_1.png`（红色编号卡）
2. 提交一条 5 秒 480p、无音轨的视频
3. 轮询到完成，下载落盘
4. 断言首帧**偏红**（证明参考图真的进了模型）
5. ffmpeg 合并成片

`live_image_e2e` 会建一个分镜、用中文提示词提交一条 1024×1024 low 的文生图，
等它出图、下载落盘，然后断言画面**偏红**（提示词要的是「红卡 + 白色数字 1」）。
实测 150.52 秒、735 KB、主色 rgb (179, 13, 15)。

---

## 怎么用

1. **设置页**填栖枢 API Key（只存本机 SQLite，不写日志），Base URL 保持
   `https://art.qishu.chenganhd.cn/api/gen`。想生图再挑一个「生图画质」（默认 medium）。
2. **项目页**建项目、选画幅。
3. 进项目 → 建分镜：
   - 「中文提示词」是给人看的兜底稿；
   - 「英文执行稿」是**逐字**发给模型的稿子。留空就用中文；写了「参考图2」「图 2」
     这类会自动转成 `<Picture 2>`。
   - 时长是 4–15 的整数（**2K 只收 5/10/15**）。
4. **参考图**：按 `+ 角色 / + 场景 / + 画风 / + 首帧` 加，顺序就是 `<Picture N>` 的编号，角色图排最前。
5. **分镜画面**（可选）：点「生成分镜画面」，栖枢约 2–3 分钟出图。出图后
   - 「选它」＝把这张标为该分镜的选定画面；
   - 「作参考图」＝把它加成 `scene` 角色的参考图，喂给后面的视频生成。
6. **生成视频**：5–10 分钟。完成后可以「选定」某条候选。
7. 每镜都选定后，回到项目页「合并成片」。

**用剧本链路自动出分镜**（可选，需要在设置页填文本模型 Key）：

1. 进项目 →「创作 · 角色」标签 → 填故事创意 / 集数（1–20）/ 每集秒数 →「生成创作方案」。
   方案 JSON 可以直接改；方案里的角色会自动建成草稿。
2. 每集点「生成本集剧本」：分镜整集写进「分镜」标签。**重新生成会删掉该集旧分镜及其视频/画面/参考图**，会先弹确认。
3. 角色：「AI 生成档案」→ 人工改 →「保存并审核通过」→「生成标准像」（栖枢，768x1344，计费）→「选定」。
   选定后标准像自动作为「角色」参考图挂到该角色**出镜**的每一镜，排第一位；只发声、被提及的镜不挂。

---

## 数据目录

默认 `%APPDATA%\com.mickeylan.manju\`（`manju.db` + 各项目资产），可用环境变量 `AIGC_CLOUD_CONFIG` 覆盖。

---

## 本轮范围

**做**：项目 → 分镜 → 参考图编号（`<Picture N>`）→ 提示词拼装 → 栖枢视频 → 多候选 → 选定 → 合并成片；
外加**分镜画面（生图）**：中文提示词 → 栖枢文生图 → 缩略图 → 「选它」/「作参考图」喂给视频；
以及**剧本链路 + 角色标准像**（M8）：创作方案 → 分集剧本 → 分镜，角色档案 → 标准像 → 自动挂参考图。
真实 MiniMax 与真实栖枢标准像均已端到端跑通。

**不另做配音**：剧本里的台词按旧仓库 H3 语法逐字拼进视频提示词（`王总 (S1) says: <d>[Chinese] 迟到了！</d>.`，
旁白和内心独白嘴唇不动），并写死「不要字幕」和声音约束，靠栖枢视频自带音轨说出来，所以设置里「成片自带音轨」默认开。
实测用中文写法「王总开口说：“…”」时，模型会把「王总开口说」也念出来，所以改了；正文里「高声下令」「语气认真」「说完」
这类带说话意思的描写也会被念出来，所以照旧仓库换成「唇部自然开合」「眉心与目光的紧张感增强」等看得见的动作。
**已知问题**：「No subtitles」压不住烧字幕（老仓库 3 镜实测 2 镜仍有中文字幕）；音色无法跨镜固定。

**不做**（后续阶段）：字幕 / 一键全片。

---

## 已知限制

- 栖枢单条视频 5–10 分钟，界面会显示「生成中」，别以为卡死了
- 首帧（`frames.start`）：只带首帧时实测能约束第 0 帧；只要再带 1 张参考图就约束不住，
  第 0 帧会跟参考图走，所以只当尽力而为。详见 `docs/2026-11-28-栖枢首帧复测.md`
- 栖枢提交阶段不校验全部字段，个别错误要等几分钟生成时才发现
- 栖枢生图用 `rsclaw-image-v3`，1024×1024 low 实测约 2.5 分钟；画质档位
  `auto/low/medium/high/standard/hd`（standard==medium，hd==high）
