# gg

[简体中文](README.md) | [English](README.en.md)

> 让 man 文档为你而生长

`gg` 是一个像 `man` 一样的个人命令笔记查询工具。

把 Linux 命令笔记按 Markdown 存在本地目录，用 `gg <命令>` 直接在终端渲染；
查不到时可以交给 AI 生成一份并保存。

![gg 演示](docs/assets/demo.gif)

## 功能特点

| 功能 | 说明 |
|---|---|
| **查询** | `gg <命令>` 读取并渲染对应笔记 |
| **列表 / 搜索** | `gg list` 列出全部；`gg search <词>` 按文件名搜，`-c` 按正文搜 |
| **终端渲染** | 内置渲染：标题、列表、表格、代码高亮、中文换行，无需外部程序 |
| **浏览器渲染** | `-b` 打开排版好的页面：终端手册风格、代码高亮、深浅色自适应 |
| **编辑 / 删除** | `-e` 用编辑器打开；`gg rm <命令>` 删除（会先确认） |
| **AI 生成** | 未命中时生成笔记，支持 claude / codex / gemini 或自定义命令，也可关闭 |
| **相近建议** | 未命中时给出拼写相近的命令名 |
| **中英双语** | `--lang zh\|en`，帮助信息与全部提示均本地化 |

更多文档：

- [配置与 AI 回退](docs/configuration.md)
- [命令行参考](docs/cli.md)（选项详情、退出码、注意事项）
- [发布流程](docs/release.md)

## 安装

### 从 crates.io 安装（推荐）

```bash
cargo install gg-note
```

包名为 `gg-note`，安装后的可执行文件为 `gg`。

### 从源码安装

```bash
# 安装到系统（推荐）
cargo install --path . --force

# 或只构建发布二进制
cargo build --release      # target/release/gg
```

## 快速开始

```bash
# 1) 建立笔记目录
mkdir -p ~/.config/gg/notes

# 2) 写一份笔记：文件名即命令名
cat > ~/.config/gg/notes/ls.md <<'EOF'
`ls`：显示目录中的文件及其属性信息。

- `-a`, `--all`：显示所有文件，包括隐藏文件
- `-l`：以长格式显示详细信息
EOF

# 3) 查询
gg ls
```

笔记目录里的 `ls.md` 对应 `gg ls`。

## 常用命令

```bash
gg ls                    # 查询 ls 的笔记
gg list                  # 列出全部笔记（终端下多列显示）
gg search grep           # 按文件名搜索
gg search -c 递归        # 按正文搜索，输出 `文件:行号: 内容`（内容取原文，保留缩进）
gg -b ls                 # 在浏览器中打开
gg -e ls                 # 用编辑器打开
gg rm ls                 # 删除（默认否定，回车 = 不删）
gg rm ls grep            # 一次删多个
gg show rm               # 显式查询（用于被同名子命令占用的命令名）
```

## License

MIT，见 [LICENSE](LICENSE)。
