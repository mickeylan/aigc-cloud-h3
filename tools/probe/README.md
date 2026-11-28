# 栖枢云端视频实测脚本（第 0 步）

对应 `docs/2026-11-17-云算力版本方案.md` 第 9 节的 T1–T11，代码见 `docs/2026-11-17-栖枢云端视频接入方案.md` 第 4 节。

## 用法

1. 准备密钥（**不要**提交到仓库）：

   ```
   J:\mickeylan\ai\aigc-cloud-h3\.local\keys.env
   ```
   内容一行一个 `KEY=VALUE`：
   ```
   QISHU_API_KEY=xxxxxxxx
   ```
   `.local/` 已在 `.gitignore` 里。

2. 生成素材（本地合成，不含任何项目数据）：

   ```
   python tools/probe/make_fixtures.py
   ```

3. 看计划与预估花费（不花钱）：

   ```
   python tools/probe/qishu_probe.py --list all
   ```

4. 跑探测项：

   ```
   python tools/probe/qishu_probe.py auth t1 t3
   python tools/probe/qishu_probe.py all
   ```

## 探测项

| 项 | 内容 | 花钱 |
|---|---|---|
| auth | 鉴权、最小任务、Job 对象结构、下载 | 是 |
| t1 | **决策门**：`<Picture N>` / `[Shot N]` 是否被云端理解，references 顺序 | 是 |
| t2 | 首帧 + 参考图同时提交，首帧是否占参考图名额 | 是 |
| t3 | 错误请求的响应结构（错误码、错误体） | 否 |
| t4 | `data_uri` 传 1 / 3 / 5 MB 的大小上限 | 可能 |
| t5 | 同一 `Idempotency-Key` 提交两次是否复用 | 是（一次） |
| t6 | 取消进行中的任务 | 可能 |
| t7 | 签名 URL 有效期与重复下载 | 否（复用） |
| t8 | `generate_audio` true / false 的差别 | 是 |
| t9 | 不传 model / `rsclaw-video-v3` / `MiniMax-Hailuo-H3` | 可能 |
| t10 | 时长越界、2K 档位的错误信息 | 可能 |
| t11 | 排队 + 生成耗时汇总 | 否 |

## 结果

结果写到 `.local/probe-results/`：`results.jsonl`（每次追加）和 `<步骤>.json`（覆盖）。
视频文件也在该目录，可以用 ffprobe / ffmpeg 手工看。

落盘前会对 Key 做脱敏；脚本任何输出都不会包含完整 Key。

## 花钱前先自检

脚本每次启动会先做一次**预检**（`GET /v1/jobs?limit=1`）。返回 401/403 就直接中止，
不创建任何任务、不扣费。

想彻底验证脚本本身（不连栖枢、不花钱），起一个本地 mock：

```
python tools/probe/mock_qishu.py
# 另一个终端
QISHU_BASE_URL=http://127.0.0.1:8899 QISHU_API_KEY=mock python tools/probe/qishu_probe.py auth t1 t3
```

mock 会校验 duration / aspect_ratio / reference role，并返回一段 5 秒 480p 测试视频，
用来验证「提交 → 轮询 → 下载 → ffprobe → 抽帧判主色 → 记录错误体」整条链路。

## 出网

本机出网需要走本地代理（环境变量 `ALL_PROXY=http://127.0.0.1:7897`）。脚本会自动读取
`HTTPS_PROXY` / `ALL_PROXY`，直连会被对方重置连接。代理本身不稳（偶发连接重置），
脚本对传输层错误自动重试 3 次。

