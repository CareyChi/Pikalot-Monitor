# CI 与发版

发版逻辑沿用作者既有项目的“草稿、校验、公开、清理旧预发布”做法，一处改变：**构建结果直接上传到对应的 GitHub Release，不使用 Actions 构建产物**（`upload-artifact` / `download-artifact`），避免占用产物存储配额。

工作流文件为 `.github/workflows/ci.yml`，在有可构建代码时创建（任务 C01）。

## 1. 触发与渠道

| 触发 | 结果 |
| --- | --- |
| Pull Request | 仅检查与构建验证，不创建 Release，不上传任何文件 |
| 推送 `main` | 检查通过后发布开发版**预发布** |
| 手动触发，`channel=stable` | 从 `main` 发布**正式版** |
| 手动触发，`channel=development` | 同推送 `main` |

- 仅修改 `docs/**` 与 Markdown 的推送不触发构建和发版。
- 并发：PR 按分支分组；发版运行串行且不取消进行中的运行，避免旧构建覆盖新预发布。
- 权限默认 `contents: read`，只有创建、上传、发布、清理的任务提升为 `contents: write`。
- 第三方 Action 固定到提交 SHA；工具链版本固定。

## 2. 版本

- 根目录 `VERSION` 文件（`X.Y.Z`）是唯一版本来源。检查任务确认主控、节点端、网页的清单版本与之一致。

| 渠道 | 标签 | 标题 | 属性 |
| --- | --- | --- | --- |
| 开发版 | `vX.Y.(Z+1)+<7 位提交哈希>` | `Dev build <哈希>` | 预发布，不设为 latest |
| 正式版 | `vX.Y.Z` | `Pikalot Monitor vX.Y.Z` | 设为 latest |

开发版用下一补丁号，使其排序高于基础正式版。正式版版本号必须未发布过。目标标签已存在时直接失败，不向已有标签追加文件。

## 3. 流水线

```
check ─▶ draft ─▶ build-master ─┬─▶ publish
                  build-agent  ─┘
          任一步失败 ─▶ cleanup（删除本次草稿）
```

| 任务 | 内容 |
| --- | --- |
| `check` | 版本一致性；Rust `fmt`、`clippy`、测试；crate 依赖方向；网页类型检查、lint、测试；`shellcheck` |
| `draft` | 计算标签，确认标签不存在，创建**草稿** Release（目标为当前提交） |
| `build-master` | 在同一任务内先构建网页，再交叉编译两种架构并嵌入网页；打包后直接 `gh release upload` 到草稿 |
| `build-agent` | 交叉编译两种架构，直接上传到草稿 |
| `publish` | 校验草稿资产，生成并上传 `SHA256SUMS`，公开 Release，开发版再清理旧预发布 |
| `cleanup` | `draft` 之后任一任务失败或取消时，删除本次创建的草稿 |

- 任务之间不传递文件：网页与主控放在同一任务构建。任务间只用 `outputs` 传标签、版本与摘要字符串。
- PR 上 `build-*` 只编译与打包验证。
- 依赖缓存使用 Actions cache（与构建产物配额分开计算），只缓存下载的依赖与编译缓存，不用它在任务间传递发布文件。

## 4. 发布资产

```
pikalot-master-linux-amd64.tar.gz
pikalot-master-linux-arm64.tar.gz
pikalot-agent-linux-amd64.tar.gz
pikalot-agent-linux-arm64.tar.gz
pikalot.sh
SHA256SUMS
```

网页不单独发布。

## 5. 发布校验

1. 每个构建任务在本地算出自己资产的 SHA-256 与大小，经 `outputs` 传给 `publish`。
2. 草稿还没有 Git 标签，通过 Release 列表按“草稿且标签名一致”查找，结果必须恰好一个。
3. 资产名称集合与 §4 完全一致；每个资产状态为 `uploaded`，大小与 GitHub 返回的 `digest` 与第 1 步一致。
4. 由已校验的摘要生成 `SHA256SUMS` 并上传、复核。
5. 全部通过后取消草稿状态。失败时不公开。

## 6. 清理与说明

- 开发版**新资产校验并公开后**才删除旧预发布，只保留最新一个。匹配开发版标签格式的同时删除标签。正式版及其标签永不删除。
- 说明包含：版本、支持平台、提交 SHA、运行链接、各资产 SHA-256、本次实际执行过的验证。未执行的验证不写。

## 7. 约束

- 未经用户要求不手动触发发版。
- 本地验证不创建标签与 Release。
- 工作流中不使用上传构建产物的步骤。

## 8. 任务

| 编号 | 任务名 | 具体实现方式与验收 | 里程碑 | 完成状态 |
| --- | --- | --- | --- | --- |
| C01 | 检查流水线 | `check` 与 PR 构建验证 | P1 | 未开始 |
| C02 | 草稿与直传 | `draft`、`build-*`、`cleanup`；模拟失败后无残留草稿 | P1 | 未开始 |
| C03 | 发布校验与清理 | §5、§6；连续两次开发版后只剩一个预发布 | P1 | 未开始 |
| C04 | 正式版 | 手动渠道、版本重复时失败 | P3 | 未开始 |
