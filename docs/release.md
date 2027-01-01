# 发布

发布由 GitHub Actions 自动完成：

1. 修改 `Cargo.toml` 中的 `version` 并提交；
2. 打标签并推送：`git tag v0.2.0 && git push origin v0.2.0`；
3. [Release 工作流](../.github/workflows/release.yml) 会校验标签与 `Cargo.toml` 版本一致，
   跑测试、构建各平台二进制、生成校验和并创建 GitHub Release。

也可以在 Actions 页面手动触发 `Release` 工作流，填入已存在的标签重新发布（已上传的
同名资产会被覆盖）。
