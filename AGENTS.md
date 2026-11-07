规范版本: 2026-11-07.3

# XArchive 开发协作约定

## 项目简介与技术栈

XArchive 是个人 X 媒体归档桌面工具，支持手动全量归档、增量更新、旧库导入与本地导出。应用使用 Rust、Tauri 2、Svelte 5、TypeScript 和 SQLite，以 Windows 便携 EXE 和独立窗口运行。媒体采用可直接浏览的文件夹结构：A 按账号与月份，C 按账号再分类型，默认 C。

本仓库独立开发，不套用其他项目的目录、编号或流程。使用自然、简洁的中文说明改动与验证结果，只开展当前任务相关工作。

## 目录结构

- `src/`：Svelte 界面、TypeScript 调用接口、浏览器演示与样式。
- `src-tauri/src/`：Rust 应用、归档、存储、登录、导入、导出与平台实现；SQL 随模块保存。
- `src-tauri/tests/`：使用合成数据的本地 HTTP 集成测试。
- `src-tauri/capabilities/`、`src-tauri/icons/`、`src-tauri/licenses/`：Tauri 权限、图标与内嵌许可。
- `checks/`：前端、存储结构及公开源码引用检查。
- `scripts/`：环境检查、许可生成、公开扫描与发布打包。
- `docs/`：公开文档附件。
- `.runtime/`：隔离开发样本与测试临时数据；不提交。
- `.local/notes/`：个人开发记录、计划、验收记录与本地检查日志；不提交。
- `.local/release/`：本地发布产物；不提交。

## 开发、测试与打包

需要 Windows、Rust stable MSVC（1.90+）、Node.js 24+、Microsoft C++ Build Tools、Windows SDK 和 WebView2 Runtime；脚本使用 PowerShell 7。先将 Cargo 的 `bin` 目录加入 `PATH`。PowerShell 下使用 `npm.cmd`。

```powershell
npm.cmd ci
npm.cmd run doctor
npm.cmd run dev
npm.cmd run tauri:dev
```

按改动范围运行必要检查，交付时说明结果与环境限制：

```powershell
npm.cmd run build
npm.cmd run test:ui
npm.cmd run test:storage
node scripts/check-commands.mjs
node scripts/check-public-references.mjs
cargo.exe test --manifest-path src-tauri/Cargo.toml --locked
cargo.exe fmt --manifest-path src-tauri/Cargo.toml -- --check
pwsh -NoProfile -File scripts/scan-public-tree.ps1
git diff --check
```

`build` 包含 Svelte/TypeScript 检查。DPAPI 测试依赖 Windows 当前用户的加密环境；如遇沙箱环境失败，保留凭据保护与测试，记录具体失败，不将其他失败归入例外。

```powershell
npm.cmd run tauri:build -- -- --locked
pwsh -NoProfile -File scripts/package-release.ps1 -SkipBuild -Zip
```

默认构建产物为 `src-tauri/target/release/xarchive.exe`，打包输出到 `.local/release/`。若需要重新生成许可并构建、打包，可直接运行 `scripts/package-release.ps1 -Zip`。

## 数据安全与个人记录

- 开发与验证只使用 `.runtime/` 内的隔离合成样本；不使用用户真实数据目录、数据库或登录状态。端到端测试只请求其本地模拟服务。
- 凭据、Token、Cookie、浏览器资料、配置、数据库、媒体、日志、依赖及构建产物不进入 Git。保留 Windows DPAPI 保护，不在输出中暴露会话信息。
- 个人开发记录放在 `.local/notes/`，由 `.gitignore` 忽略。公开文档不包含本机绝对路径、个人邮箱或私有仓库链接。
- 公开扫描中邮箱只允许扫描策略核验的上游许可原文例外；不要扩大例外来容纳个人信息。
- 提交作者邮箱使用 GitHub noreply 地址（域名 `users.noreply.github.com`）。提交前检查暂存文件与作者身份，避免带入真实数据或个人记录。
- 未经当前任务授权，不提交、推送或发布版本；需要人工验收的窗口外观、前台操作与真实登录由维护者确认。

## 发布流程概要

保持 `package.json`、Cargo 与 Tauri 配置的版本一致；完成相关测试、公开扫描和人工验收，再生成第三方许可、构建 release 并打包。核对便携 EXE、可选 ZIP、许可文件与 SHA-256 清单，确认包内无运行数据。经维护者确认后提交、打标签并上传发布产物；当前未配置自动更新服务。使用说明见 `使用说明.md`，贡献约定见 `CONTRIBUTING.md`，安全问题按 `SECURITY.md` 报告。

以下受管段是跨仓库通用规则（规范版本 2026-11-07.3）。受管段与本文件上文的具体约定冲突时，以上文为准：提交与推送须当次授权，测试只请求本地模拟服务，测试样本放 `.runtime/`，本机状态分 `.runtime/`、`.local/notes/`、`.local/release/` 三处。除此之外受管段全部适用，包括“多 agent 协作”一节。

本仓库提交格式：`type(scope): 中文标题`（如 `fix(scan): …`），按路径提交，不用 `git add -A`、`git add .`、`git commit -a`；受管段中“格式见本文件开头的项目约定”即指此。

<!-- vibe-rules:begin -->
## 开发规则
**做事顺序与验收**
- 小步前进：一次只做一件事，先做出最小可运行版本，确认能跑再加功能。
- 动手前核实相关实现和依赖的实际用法，不凭记忆写；新增依赖先说清必要性、代价和更轻的替代。
- 出错时先说明判断的原因（哪一层出问题），再给最小修改方案，不大范围重写。
- 每批改动后说明：改了哪些文件、各改了什么、怎么运行验证、有没有需要用户手动操作的地方。
**目录与产物**
- 源码、测试、文档分层放置，新文件进对应目录，不在仓库根堆临时脚本。
- 缓存、构建产物、虚拟环境、本机日志不入库，相应地写进 `.gitignore`。
- 每个文件保持短小、职责单一；代码简单直白，写有必要的中文注释，不写“聪明”的写法。
**数据与代码隔离**
- 运行期数据和下载内容只放项目指定的本机状态目录，仓库只存代码、测试与文档。
- 测试一律用临时状态目录，不读写真实状态库和下载目录，不联网。
**隐私与安全**
- 不引入个人绝对路径、账号、token、真实配置或下载内容；路径用标准库接口处理，兼容中文和空格。
- 权限与系统环境能不改就不改；必须改时只改当前用户范围，并先说明原因。
**提交与共享约定**
- 每完成一个可运行的小功能提交一次；格式见本文件开头的项目约定，按路径提交，不用 `git add -A`、`git add .` 或 `git commit -a`。
- 提交前运行 `pwsh -NoProfile -File scripts/check.ps1`，未通过先修再提交。
- `AGENTS.md` 与 `scripts/check.ps1` 是共享约定：修改前先与用户确认，改完同步更新检查项。
**多 agent 协作**
- 主控是用户直接交代工作的那个 agent，负责拆分、派发、验收和合并；执行位不合并、不推送、不碰主分支。
- 任务单写明输入、可写文件（其余只读）、完成标准和返回内容；两个任务不写同一文件，有重叠就串行。
- 每个写入任务用仓库之外的独立 worktree 和分支 `agent/<名>/<任务>`，用完按名称先 `git worktree remove` 再 `git branch -d`，确认目录和分支都不存在，已有的父目录保留。
- 合并只由主控做：核对 diff，逐个合并，每次合并后跑受影响的测试，冲突即中止并报告；用户未要求不推送。
- 演练、审查、试验等一次性任务不合并、不提交，除非用户当次明确要求；本条优先于上面的合并规则。
<!-- vibe-rules:end -->
