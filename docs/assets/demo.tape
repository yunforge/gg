# VHS 录制脚本：gg 核心卖点演示
# 运行：GG_NOTES_DIR=... nix run nixpkgs#vhs -- docs/assets/demo.tape
Output docs/assets/demo.gif
Set FontFamily "Noto Sans Mono CJK SC"
Set FontSize 22
Set Width 1100
Set Height 640
Set Padding 24
Set Shell bash
Set Theme "Catppuccin Mocha"

# 查询渲染：核心体验
Type@80ms "gg ls" Enter
Wait@1s

Type@80ms "gg jq" Enter
Wait@1.2s

# 列表与正文搜索
Type@80ms "gg list" Enter
Wait@800ms

Type@80ms "gg search -c 递归" Enter
Wait@1s

# 未命中：相近建议
Type@80ms "gg lss" Enter
Wait@1.6s
