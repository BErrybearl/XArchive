# 参与贡献 / Contributing

反馈问题时，请说明应用版本、Windows 版本、预期行为及最小复现步骤，使用合成样本并移除个人信息。安全问题按 [SECURITY.md](SECURITY.md) 私下报告。

在 Windows 上使用 Rust stable MSVC（1.90+）构建。WebUI 原样嵌入 EXE。下列检查使用 Cargo、PowerShell 7 和用于 JavaScript 语法检查的 Node.js。

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo test --manifest-path src-tauri/Cargo.toml --locked
node --check src-tauri/webui/app.js
pwsh -NoProfile -File scripts/check.ps1
```

Rust 测试使用隔离的合成数据。DPAPI 测试依赖 Windows 当前用户的加密环境，遇到环境故障请记录具体错误。

打包前更新并核对 `THIRD_PARTY_NOTICES.md`。运行 `pwsh -NoProfile -File scripts/package-release.ps1 -Zip`，脚本用 Cargo 构建，在 `.local/release/` 生成便携 EXE、ZIP 和 SHA-256 清单。若当前 worktree 已用同一份许可清单构建 release EXE，可加 `-SkipBuild`。

请保持改动聚焦，并说明相关验证。不提交真实归档、登录状态或凭据；不接受用于大规模抓取、绕过访问限制或再分发归档内容的功能。本贡献政策不改变 MITNC-1.0 许可证。

For bug reports, provide versions, expected behavior and a minimal synthetic reproduction. Use the commands above to build and test on Windows. Keep changes focused and report relevant checks. Do not submit real archives, login state or credentials. DPAPI environment failures should be reported without disabling protection. We do not accept features for large-scale scraping, bypassing access restrictions or redistribution. See SECURITY.md for private vulnerability reports. This contribution policy does not alter the MITNC-1.0 License.
