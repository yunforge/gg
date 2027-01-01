# 配置与 AI 回退

## 笔记目录

优先级：`--notes-dir` > `GG_NOTES_DIR` > 配置文件 `notes_dir` > 系统配置目录下 `gg/notes`。

配置里的 `notes_dir` 可以是绝对路径，也可以是相对路径；相对路径按配置文件所在目录解析，整个配置目录可直接搬迁。

| 平台 | 默认位置 |
|---|---|
| Linux | `~/.config/gg/notes` |
| macOS | `~/Library/Application Support/gg/notes` |
| Windows | `%APPDATA%\gg\notes` |

## 配置文件

配置文件：Linux 为 `~/.config/gg/config.toml`，macOS 为
`~/Library/Application Support/gg/config.toml`，Windows 为 `%APPDATA%\gg\config.toml`。

```toml
language = "zh"           # 显示语言（也接受 zh-cn、en-us 等别名）
editor = "hx"             # 默认编辑器，支持带参数，如 "code -w"
# notes_dir = "notes"     # 笔记目录；相对路径按配置文件所在目录解析

ask_before_ai = true      # 调用 AI 前询问
auto_save_ai = true       # AI 生成后落盘
ask_before_save = false   # 落盘前再问一次
ai_provider = "claude"    # claude / codex / gemini / none
# ai_command = "llm -m gpt-4o"   # 自定义 AI 命令行，优先级高于 ai_provider
ai_note_language = "zh-CN"
ai_timeout_seconds = 180  # AI 最长等待秒数，0 表示不限制
```

取值写错会在启动时直接报错并指出问题所在，不会静默降级。通过 `--lang` /
`--set-editor` 写回配置只更新对应字段，手写注释与字段顺序会保留。

## 环境变量

| 变量 | 说明 |
|---|---|
| `GG_NOTES_DIR` | 笔记目录 |
| `GG_CONFIG_DIR` | 配置根目录（显式覆盖平台默认位置，便于可移植部署） |
| `GG_AI_BIN` | 替换 AI 可执行文件（保留预设参数）；旧名 `GG_CLAUDE_BIN` 仍兼容 |
| `GG_EDITOR` / `VISUAL` / `EDITOR` | 编辑器，优先级依次降低 |
| `COLUMNS` | 覆盖终端宽度（`gg list` 的列宽与终端渲染的换行宽度；默认按终端实际宽度，拿不到时按 80 列） |
| `NO_COLOR` | 设置后禁用终端渲染的 ANSI 样式（非终端输出默认也不带样式） |
| `GG_DEBUG=1` | 输出调试日志，排查外部命令调用问题 |

## AI 回退

未命中时不直接调用 AI，而是**先检查后端是否可用，再询问**：

```bash
$ gg rsyns
未找到命令 `rsyns`，推荐:
rsync
$ gg rsync
⠹ 正在生成 `rsync` 的笔记 [3s]
已保存笔记: ~/.config/gg/notes/rsync.md
用 `gg rsync` 查看
```

| `ai_provider` | 实际执行 |
|---|---|
| `claude`（默认） | `claude -p --output-format text <提示词>` |
| `codex` | `codex exec <提示词>` |
| `gemini` | `gemini -p <提示词>` |
| `none` | 关闭 AI 回退 |

需要别的形态就用 `ai_command`，提示词默认追加为最后一个参数：

```toml
ai_command = "llm -m gpt-4o"
ai_command = "my-tool --flag {prompt}"    # 或用 {prompt} 指定位置（可多次出现、可嵌入参数）

# Windows 路径含反斜杠，用 TOML 字面量字符串（单引号）免转义：
# ai_command = 'C:\Tools\my-tool.exe --flag'
```

### 自定义提示词

提示词内置在程序里；在配置目录放一份 `AGENTS.md` 即可整体替换（文件不存在或内容只有空白时用内置默认）：

| 平台 | 位置 |
|---|---|
| Linux | `~/.config/gg/AGENTS.md` |
| macOS | `~/Library/Application Support/gg/AGENTS.md` |
| Windows | `%APPDATA%\gg\AGENTS.md` |

文件里可用 `{{command}}`（命令名）与 `{{language}}`（输出语言）两个占位符：

```markdown
为命令 `{{command}}` 输出一份简易的 Markdown 速查笔记。
先给一个可运行的示例代码块，再列 2~4 个最高频选项。输出语言 {{language}}。
```

**非交互终端不会静默调用 AI**：`gg foo | less` 或 `gg foo > out.md` 这类场景
没有用户可确认，会跳过 AI 并返回退出码 3。脚本里需要自动化就显式加 `-y`，
或把 `ask_before_ai` 设为 `false`。
