#requires -Version 7
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$temp = [IO.Path]::GetFullPath((Join-Path $repo '.tmp-pkg-test'))
if ((Split-Path $temp -Parent) -ne $repo -or (Test-Path -LiteralPath $temp)) { throw '测试目录必须不存在且位于当前 worktree，拒绝覆盖。' }
$passed = 0
function Assert([bool]$Condition, [string]$Message) { if (-not $Condition) { throw "断言失败：$Message" } }
function Must-Fail([scriptblock]$Action, [string]$Message) {
    $failed = $false
    try { & $Action } catch { $failed = $true; Assert ($_.Exception.Message -like "*$Message*") "预期错误 $Message，实际 $_" }
    Assert $failed "应拒绝操作：$Message"
}
function Pass([string]$Name) { $script:passed++; Write-Host "PASS $Name" }
function Fake-Exe([string]$Path, [int]$Size = (1MB + 64)) {
    $bytes = [byte[]]::new($Size)
    $bytes[0] = 0x4d; $bytes[1] = 0x5a
    [IO.File]::WriteAllBytes($Path, $bytes)
}
# Load only the production function AST; never execute the packaging script's top-level code.
$tokens = $null
$parseErrors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile((Join-Path $repo 'scripts/package-release.ps1'), [ref]$tokens, [ref]$parseErrors)
Assert ($parseErrors.Count -eq 0) '打包脚本语法无错误'
$functions = @($ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -eq 'Assert-BuildArtifact' }, $false))
Assert ($functions.Count -eq 1) '唯一的产物校验函数'
. ([scriptblock]::Create($functions[0].Extent.Text))
try {
    New-Item -ItemType Directory -Path $temp | Out-Null
    $target = Join-Path $temp 'target'
    $release = Join-Path $target 'release'
    New-Item -ItemType Directory -Path $release | Out-Null
    $exe = Join-Path $release 'xarchive.exe'
    Fake-Exe $exe
    Assert ((Assert-BuildArtifact $exe $target 'xarchive') -eq $exe) '返回规范化的 EXE 路径'
    Pass '正常路径通过（MZ、大于 1 MB）'

    # A sibling with the same prefix must not pass the target containment check.
    $outside = Join-Path $temp 'target-other'
    New-Item -ItemType Directory -Path $outside | Out-Null
    $outsideExe = Join-Path $outside 'xarchive.exe'
    Fake-Exe $outsideExe
    Must-Fail { Assert-BuildArtifact $outsideExe $target 'xarchive' } '必须位于'
    Pass 'target 之外的路径被拒绝'

    $wrongName = Join-Path $release 'other.exe'
    Fake-Exe $wrongName
    Must-Fail { Assert-BuildArtifact $wrongName $target 'xarchive' } '文件名'
    Pass '文件名不符被拒绝'

    Must-Fail { Assert-BuildArtifact (Join-Path $target 'missing/xarchive.exe') $target 'xarchive' } '找不到'
    Pass '不存在的 EXE 被拒绝'

    Fake-Exe $exe 64
    Must-Fail { Assert-BuildArtifact $exe $target 'xarchive' } '大于 1 MB'
    Fake-Exe $exe 1MB
    Must-Fail { Assert-BuildArtifact $exe $target 'xarchive' } '大于 1 MB'
    Pass '小于或等于 1 MB 被拒绝'

    Fake-Exe $exe
    Must-Fail { Assert-BuildArtifact (Join-Path $release '../release/xarchive.exe') $target 'xarchive' } '.. 穿越'
    Must-Fail { Assert-BuildArtifact (Join-Path $target '../target-other/xarchive.exe') $target 'xarchive' } '.. 穿越'
    Pass '含 .. 的内部及外部穿越均被拒绝'
} finally {
    if ((Split-Path $temp -Parent) -ne $repo -or (Split-Path $temp -Leaf) -ne '.tmp-pkg-test') { throw '测试清理路径异常。' }
    if (Test-Path -LiteralPath $temp) {
        $items = @(Get-Item -LiteralPath $temp -Force; Get-ChildItem -LiteralPath $temp -Recurse -Force)
        if (@($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count) { throw '测试目录含链接，拒绝递归删除。' }
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}
Assert (-not (Test-Path -LiteralPath $temp)) '测试目录已清理'
Write-Host "测试通过：$passed 组；临时目录已删除。"
