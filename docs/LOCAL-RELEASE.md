# 本地日常版本

开发与个人使用数据隔离，日常使用始终启动 `release/current/XArchive.exe`，开发版不得读取真实 `data/`。

```text
项目根/
  repo/                 源码仓库
  release/current/      XArchive.exe、VERSION.txt、location.json、archive-options.json、使用说明.md
  release/previous/     上一版 XArchive.exe（首次提升时创建）
  data/                 archive.sqlite3、media/、reports/、temporary/ 等
  backups/              升级前数据库及 WAL/SHM 备份
```

在 `repo/` 中使用 PowerShell 7，先退出 XArchive。首次使用须自行准备 current EXE 与 data 目录；脚本不负责初始化或发布构建。

```powershell
# 默认项目根为脚本所在 repo 的上一级；worktree 请显式指定目标项目根
./scripts/promote-release.ps1 -ProjectRoot ../ -Exe ./新发布.exe -WhatIf
./scripts/promote-release.ps1 -ProjectRoot ../ -Exe ./新发布.exe -Sha256 <64位哈希> -Keep 3
# 省略 -Exe 时，使用 cargo metadata 的 target_directory/release/xarchive.exe
./scripts/promote-release.ps1 -ProjectRoot ../
./scripts/promote-release.ps1 -ProjectRoot ../ -Rollback
./scripts/promote-release.ps1 -ProjectRoot ../ -Rollback -RestoreData
```

提升按顺序校验、备份数据库并比对摘要、轮转备份、保存上一版 EXE、复制新 EXE 并校验、写入 VERSION.txt。版本号取执行脚本所在仓库的 Cargo.toml；无法提取时使用时间戳。`-Keep` 为正整数，仅轮转 `archive-pre-*.sqlite3` 及对应侧文件，不备份媒体，不改动 current 内的配置和使用说明。`-WhatIf` 只检查并打印步骤。

普通回退交换 current 与 previous 的 EXE，不改变数据库。数据库迁移后旧版未必能读新库，此时应使用 `-Rollback -RestoreData`：先另存现有数据库及侧文件，再恢复最新升级前备份及其侧文件。恢复会丢弃该备份之后的数据变化；恢复前另存的备份不参与自动轮转。只有一份 previous，重复回退会再次交换版本。回退的 VERSION.txt 记录 EXE 哈希与回退时间。

任何错误都会立即停止并保留现场；若新 EXE 复制或 VERSION.txt 写入失败，按提示执行 `-Rollback`。current 缺失时也可从 previous 恢复。不要在脚本运行期间启动程序；该脚本不提供并发锁或跨文件事务。只验证 MZ、文件大小与可选摘要，不验证发布者签名。

隔离验证：`pwsh -NoProfile -File scripts/tests/promote-release.tests.ps1`，只使用 worktree 内 `.tmp-promote-test/` 的合成文件，结束后删除该目录。

## 编译缓存放在仓库之外（可选）

可在项目根（repo 的上一级目录）放置 `.cargo/config.toml`，在 `[build]` 节设置 `target-dir = "<缓存目录>"`，将编译缓存移到仓库之外。
`scripts/package-release.ps1` 根据 `cargo metadata` 返回的 `target_directory` 定位构建产物，因此在这种配置下仍可打包。
发布输出仍须位于当前 worktree 内。
直接设置环境变量 `CARGO_TARGET_DIR` 仍会被脚本拒绝。
