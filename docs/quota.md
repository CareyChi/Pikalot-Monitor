# 额度切换与替补链

主智能体在子智能体或外部 CLI 报告额度耗尽，或派发 `frontend-codex` 与前端跨模型审查需要选择执行工具时，派读取子智能体阅读本文件并返回所需内容（见 `workflow.md`「角色」）。额度池与重置时间登记在 `workflow.md`「额度池与自动切换」表中。

额度切换只更换执行工具，与升级规则相互独立：不计入打回次数，不改变升级层级；切换后的任务遇到无法解决的问题，仍按升级规则改派。

## 等待或切换

适用于 agy Gemini、agy Claude、GPT（Codex）三个池。额度耗尽时按该池的周剩余额度决定：

| 周剩余额度 | 处理 |
| --- | --- |
| ≥ 10%（只是 5 小时额度耗尽） | 等待。不使用备用模型，5 小时额度重置后用原工具、原模型继续 |
| < 10% 或周额度耗尽 | 按下文「替补链」使用备用模型 |

- 等待期间，在途任务与尚未派发、首选为该池的任务都等待该池；不依赖这些任务、使用其他池的任务照常进行。
- 恢复后继续：在途 Codex 任务执行 `codex-run.sh resume <任务ID>`，沿用原会话；agy 任务用原模型重派，任务单写明在工作区现有改动上续做。
- 取不到周剩余额度时（如 `QUOTA 5h UNKNOWN UNKNOWN`）重新查询一次；仍取不到则无法确认剩余 ≥ 10%，按替补链切换。
- 等待与切换都不计入打回次数。

## 额度耗尽后的登记

报告额度耗尽时先登记，再按上节处理。登记内容写入 `workflow.md` 额度池表：等待时登记 5 小时重置时间，周额度项填“—”；切换时登记周重置时间。时间统一登记为本地时间（UTC+8）。以下查询与换算由读取子智能体完成，返回周剩余比例与登记值。

- agy Gemini / agy Claude 池：运行 `export PATH="$HOME/AppData/Local/agy/bin:$PATH" && MSYS_NO_PATHCONV=1 agy -p "/usage" --model <报告额度耗尽的模型>`。输出中对应模型池（`Gemini Models` 或对应 Claude 用量行）给出 5 小时与周额度的剩余比例和重置时间（UTC，换算为 UTC+8 后登记）。`agy-impl`、`agy-reviewer` 报告 `QUOTA agy` 时已附上该输出。
- GPT（Codex）池：取 `codex-run.sh` 输出的 `QUOTA` 行。`QUOTA 5h <5h重置时间> <周剩余百分比>` 表示周剩余 ≥ 10%；`QUOTA weekly <周剩余百分比> <周重置时间>` 表示周剩余 < 10%。

登记的重置时间到达之前不再查询该池额度，也不向它派发；到达后该池恢复首选，额度表中对应行改回“—”。

## 替补链

某个池按上节需要切换，或运行失败时，按下列顺序换下一项；额度恢复后回到靠前的项。每项的派发方式见 `workflow.md` 对照表。agy 与 Codex 的项同样按上节判断是等待还是继续换下一项。

- 后端替补链（GPT 的后端任务不可用时）：
  1. agy Gemini Neon medium：`agy-impl`，`执行工具：agy gemini-4-neon-medium medium`
  2. agy Gemini Neon low：`agy-impl`，`执行工具：agy gemini-4-neon-low low`
  3. Claude Opus 5.5 high：`backend-impl`，派发时 model 指定 `opus`，effort 指定 `high`
  4. Qoder CN：`qoder`，模型 `DeepSeek-Flash`，effort `max`
  5. CodeBuddy：`codebuddy`，模型 `deepseek-v4.1-flash`，effort `high`
  6. Command Code：`commandcode`，模型 `deepseek/deepseek-v4.1-flash`，effort `high`
- 后端审查替补链（GPT 审查不可用时）：
  1. agy Gemini Neon low：`agy-reviewer`，`执行工具：agy gemini-4-neon-low low`
  2. Claude Opus 5.5 high：`reviewer`，派发时 model 指定 `opus`，effort 指定 `high`
  3. CodeBuddy：`codebuddy`，模型 `hy4flash-free`，effort `max`；免费额度耗尽改用 `hy4std`
  4. Qoder CN：`qoder`，模型 `Qwen4-Max-Preview`，effort `xhigh`

替补链最后一项也不可用：改用兜底模型；兜底模型也不可用时停止，向用户汇报受影响的任务与各工具的额度状态。

## 前端外部链

`frontend-codex` 与前端跨模型审查共用。首选第 1 项，前一个报告额度耗尽时换下一个，额度恢复后回到靠前的项：

1. `codebuddy`：CodeBuddy，模型 `hy4flash-free`，effort `max`
2. `codebuddy`：CodeBuddy，模型 `hy4std`，effort `max`；`agent-run.sh` 报告 `QUOTA codebuddy` 后使用，直到免费额度重置
3. `qoder`：Qoder CN，模型 `Qwen4-Max-Preview`，effort `xhigh`
4. `pi`：pi，模型 `subapi-opendesign/deepseek-v4.1-flash-eco`，effort `high`；该模型不可用（运行失败或额度耗尽）时改用 `subapi-opendesign/deepseek-v4.1-flash`，effort `high`

前端任务由替补模型（hy4、Qwen、DeepSeek 等）执行时，任务单须比常规更细：逐个文件写明要新增或修改的组件、函数与 props，给出模板结构、状态与事件流、样式变量与类名，列出每个交互与边界情况的期望行为；所有取舍在任务单中定好；一次只派一个组件或一个页面区块，逐条列出验收命令与需要新增的测试用例。

全部耗尽时：`frontend-codex` 的任务改派 `agy-impl`（agy Gemini Neon low）；仍不可用则改用兜底模型，兜底模型也不可用时暂停该任务，并向用户汇报。前端跨模型审查改派 `reviewer`（effort 指定 `medium`），再不可用时改用兜底模型。
