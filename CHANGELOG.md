# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.1](https://github.com/yunforge/gg/compare/v0.3.0...v0.3.1) - 2027-01-02

### Other

- *(deps)* bump codecov/codecov-action from 5.5.5 to 7.2.0

## [0.3.0](https://github.com/yunforge/gg/compare/v0.2.2...v0.3.0) - 2027-01-01

### Other

- 移除文档中残留的相近命令推荐说明
- *(query)* 简化未命中提示并移除相近命令推荐

## [0.2.2](https://github.com/yunforge/gg/compare/v0.2.1...v0.2.2) - 2027-01-01

### Other

- *(release)* 接入 release-plz 自动化版本发布
- 统一版权人为 yunforge
- *(readme)* 添加终端演示 GIF
- *(readme)* 新增英文版 README 并互链
- *(cross-check)* 平台交叉检查启用 -D warnings
- Merge pull request #1 from yunforge/dependabot/github_actions/EmbarkStudios/cargo-deny-action-bb119f768ea239e765aeaef5769558d4f21213aa
- *(deps)* bump codecov/codecov-action
- *(deps)* bump EmbarkStudios/cargo-deny-action
- *(msrv)* 新增 1.88 工具链 job，防止 MSRV 被悄悄抬高
- *(coverage)* 新增覆盖率 job 并接入 Codecov 作为基线参考
- *(doc)* 新增 doc job，rustdoc -D warnings 与 doctest 进门禁
- CI 基础加固（权限、并发、超时与 SHA 固定）
- *(deps)* 添加 cargo-deny 与 Dependabot 供应链检查
- *(release)* 发布前测试改为三平台矩阵
- *(readme)* 精简 README 并拆分配置、命令行与发布文档
