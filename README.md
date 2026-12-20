# XArchive

[![CI](https://github.com/BErrybearl/XArchive/actions/workflows/ci.yml/badge.svg)](https://github.com/BErrybearl/XArchive/actions/workflows/ci.yml)

[English](README.en.md)

XArchive 是个人 X 媒体归档工具。纯 Rust 的 Windows 便携程序把本地 WebUI 内置在单个 `XArchive.exe` 中，直接用默认浏览器操作，无需 WebView2 或 Node.js。当前界面为简体中文。

## 功能

- 按账号执行全量归档或增量更新，支持多账号任务队列和一键全库增量。可按内容、质量与 UTC 日期筛选，并查看进度和重试失败项。
- SQLite 数据库 v7 新增索引，画廊、失败项与运行历史均由服务端分页，减少大账号和长任务的界面开销。画廊可浏览图片、视频、GIF 和推文，支持灯箱查看原图与流式播放视频。
- 运行历史和主题、每页条数、最近选中账号等界面偏好保存在本机数据目录。清除浏览器缓存后仍可恢复。
- 登录时手动粘贴 `auth_token` 和 `ct0`，由 Windows DPAPI 加密保存。移除自动启动登录浏览器并读取 Cookie 的流程，以减少杀毒软件误报。
- 支持旧库导入、完整性校验、账号数据管理及全量或增量导出。媒体可按账号与月份或按账号与类型整理，并直接从文件夹浏览。

## 安装与使用

在 Windows 10/11 上，将 `XArchive.exe` 放到可写目录，或先解压发布 ZIP，再双击 EXE。也可从命令行启动。

```text
XArchive.exe serve [--port 8765] [--no-open] [--data <目录>]
```

服务只监听本机 `127.0.0.1`，默认从端口 `8765` 开始选用，并打开系统默认浏览器。再次启动时自动复用同一数据目录的运行实例。开源许可可在界面“关于”中查看。

初始化数据目录、登录并添加账号后，首次使用全量归档。操作、导出、更新与备份见 [使用说明](使用说明.md)，版本变化见 [更新日志](CHANGELOG.md)。更新时替换 EXE。

## 从源码构建

在 Windows 上使用 Rust stable MSVC 工具链（1.90+），并将 Cargo 加入 `PATH`。Cargo 会直接嵌入 WebUI，无需另行构建前端。

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --locked
```

默认产物为 `src-tauri/target/release/xarchive.exe`。检查与打包命令见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 数据与隐私

归档、设置和加密登录状态只保存在本机。执行归档时，程序向 X 发送认证请求，并从来源服务器下载媒体。请妥善保管数据目录与备份。换机或换 Windows 用户后通常需要重新登录。

## 免责声明

XArchive 是非官方项目，与 X Corp. 无隶属、背书或赞助关系。程序使用 X 网页内部接口，接口可能随时变化。使用本工具可能违反 X 服务条款，并导致账号被限制或封禁；风险由使用者承担。

本项目仅供个人备份与归档。请尊重内容版权与访问权限，不得用于再分发或大规模抓取。无法保证归档已删除或无权访问的内容。软件不提供担保，详见许可证。

## 致谢与许可

感谢 MIT 许可的 [CandyACE/x-downloader](https://github.com/CandyACE/x-downloader)，其原始下载器为旧版实现提供了基础。上游 MIT 声明及依赖许可保留在 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

Copyright (c) 2026 BErrybearl。XArchive 自身代码采用 [MITNC-1.0 许可证](LICENSE)，第三方组件保留各自许可。
