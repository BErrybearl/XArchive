#requires -Version 7
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$temp = [IO.Path]::GetFullPath((Join-Path $repo '.tmp-promote-test'))
if ((Split-Path $temp -Parent) -ne $repo -or (Test-Path -LiteralPath $temp)) { throw '测试目录必须不存在且位于当前 worktree，拒绝覆盖。' }
$quietProcess = 'promote-test-' + [guid]::NewGuid().ToString('N')
$passed = 0
function Assert([bool]$Condition, [string]$Message) { if (-not $Condition) { throw "断言失败：$Message" } }
function Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash }
function Write-File([string]$Path, [string]$Text) { [IO.File]::WriteAllText($Path, $Text) }
function Fake-Exe([string]$Path) {
    $bytes = [byte[]]::new(1MB + 64)
    [Security.Cryptography.RandomNumberGenerator]::Fill($bytes)
    $bytes[0] = 0x4d; $bytes[1] = 0x5a
    [IO.File]::WriteAllBytes($Path, $bytes)
}
function Fixture([string]$Name) {
    $root = Join-Path $temp $Name
    foreach ($part in @('repo/scripts', 'repo/src-tauri', 'release/current', 'data/media', 'backups')) {
        New-Item -ItemType Directory -Path (Join-Path $root $part) -Force | Out-Null
    }
    Copy-Item -LiteralPath (Join-Path $repo 'scripts/promote-release.ps1') -Destination (Join-Path $root 'repo/scripts/promote-release.ps1')
    Write-File (Join-Path $root 'repo/src-tauri/Cargo.toml') "[package]`nname = `"xarchive`"`nversion = `"1.2.3`"`n"
    Fake-Exe (Join-Path $root 'release/current/XArchive.exe')
    Fake-Exe (Join-Path $root 'new.exe')
    foreach ($part in @('data/archive.sqlite3', 'data/archive.sqlite3-wal', 'data/archive.sqlite3-shm', 'data/media/keep.bin', 'release/current/location.json', 'release/current/archive-options.json', 'release/current/使用说明.md')) {
        Write-File (Join-Path $root $part) "原始-$part"
    }
    return $root
}
function Run([string]$Root, [hashtable]$Options = @{}) {
    & (Join-Path $Root 'repo/scripts/promote-release.ps1') -ProcessName $quietProcess @Options
}
function Snapshot([string]$Root) {
    (@(Get-ChildItem -LiteralPath $Root -Recurse -Force | Sort-Object FullName | ForEach-Object {
        if ($_.PSIsContainer) { "$($_.FullName)|目录" }
        else { "$($_.FullName)|$(Hash $_.FullName)|$($_.LastWriteTimeUtc.Ticks)" }
    }) -join "`n")
}
function Must-Fail([scriptblock]$Action, [string]$Message) {
    $failed = $false
    try { & $Action } catch { $failed = $true; Assert ($_.Exception.Message -like "*$Message*") "预期错误 $Message，实际 $_" }
    Assert $failed "应拒绝操作：$Message"
}
function Pass([string]$Name) { $script:passed++; Write-Host "PASS $Name" }
try {
    New-Item -ItemType Directory -Path $temp | Out-Null
    $root = Fixture 'main'
    $options = @{ Exe = (Join-Path $root 'new.exe'); Sha256 = (Hash (Join-Path $root 'new.exe')) }
    $before = Snapshot $root
    Run $root ($options + @{ WhatIf = $true })
    $after = Snapshot $root
    if ($after -cne $before) { Compare-Object ($before -split "`n") ($after -split "`n") | Out-Host }
    Assert ($after -ceq $before) 'WhatIf 不改动文件内容、文件修改时间或目录列表'
    Pass 'WhatIf 完全只读（同时验证默认 ProjectRoot）'

    $oldHash = Hash (Join-Path $root 'release/current/XArchive.exe')
    $untouched = @{}
    foreach ($part in @('data/archive.sqlite3', 'data/archive.sqlite3-wal', 'data/archive.sqlite3-shm', 'data/media/keep.bin', 'release/current/location.json', 'release/current/archive-options.json', 'release/current/使用说明.md')) {
        $untouched[$part] = Hash (Join-Path $root $part)
    }
    Run $root $options
    Assert ((Hash (Join-Path $root 'release/current/XArchive.exe')) -eq $options.Sha256) '新 EXE'
    Assert ((Hash (Join-Path $root 'release/previous/XArchive.exe')) -eq $oldHash) '旧 EXE'
    foreach ($part in $untouched.Keys) { Assert ((Hash (Join-Path $root $part)) -eq $untouched[$part]) "保持不变：$part" }
    $backup = @(Get-ChildItem (Join-Path $root 'backups/archive-pre-*.sqlite3'))
    Assert ($backup.Count -eq 1) '一份升级前数据库备份'
    Assert ($backup[0].Name -like 'archive-pre-1.2.3-*.sqlite3') '版本号来自 Cargo.toml'
    foreach ($suffix in @('', '-wal', '-shm')) { Assert ((Hash ($backup[0].FullName + $suffix)) -eq (Hash (Join-Path $root "data/archive.sqlite3$suffix"))) "数据库备份 $suffix"
    }
    $versionBytes = [IO.File]::ReadAllBytes((Join-Path $root 'release/current/VERSION.txt'))
    Assert (-not ($versionBytes[0] -eq 0xef -and $versionBytes[1] -eq 0xbb)) 'VERSION UTF-8 无 BOM'
    Pass '正常升级、SHA-256、数据库侧文件、配置与媒体保持不变'

    $before = Snapshot $root
    Run $root @{ Rollback = $true; RestoreData = $true; WhatIf = $true }
    Assert ((Snapshot $root) -ceq $before) '回退还原 WhatIf 完全只读'
    Run $root @{ Rollback = $true }
    Assert ((Hash (Join-Path $root 'release/current/XArchive.exe')) -eq $oldHash) '回退 current'
    Assert ((Hash (Join-Path $root 'release/previous/XArchive.exe')) -eq $options.Sha256) '回退 previous'
    Assert ((Hash (Join-Path $root 'data/archive.sqlite3')) -eq $untouched['data/archive.sqlite3']) '普通回退不动数据库'
    Pass 'Rollback 与回退还原 WhatIf'

    Write-File (Join-Path $root 'data/archive.sqlite3') '升级后的数据库'
    Write-File (Join-Path $root 'data/archive.sqlite3-wal') '升级后的 WAL'
    Run $root @{ Rollback = $true; RestoreData = $true }
    Assert ((Hash (Join-Path $root 'data/archive.sqlite3')) -eq $untouched['data/archive.sqlite3']) '还原原始数据库'
    Assert ((Hash (Join-Path $root 'data/archive.sqlite3-wal')) -eq $untouched['data/archive.sqlite3-wal']) '还原原始 WAL'
    $saved = @(Get-ChildItem (Join-Path $root 'backups/archive-before-restore-*.sqlite3'))
    Assert ($saved.Count -eq 1 -and [IO.File]::ReadAllText($saved[0].FullName) -eq '升级后的数据库') '恢复前另存数据库'
    Pass 'Rollback RestoreData 保存现有库并还原数据库及侧文件'

    $rotation = Fixture 'rotation'
    foreach ($i in 1..5) {
        $path = Join-Path $rotation "backups/archive-pre-old-$i.sqlite3"
        foreach ($suffix in @('', '-wal', '-shm')) { Write-File ($path + $suffix) "旧备份 $i $suffix" }
        (Get-Item $path).LastWriteTimeUtc = [DateTime]::UtcNow.AddDays(-10 + $i)
    }
    Write-File (Join-Path $rotation 'backups/unrelated.sqlite3') '不能删除'
    Run $rotation @{ ProjectRoot = $rotation; Exe = (Join-Path $rotation 'new.exe'); Keep = 2 }
    $kept = @(Get-ChildItem (Join-Path $rotation 'backups/archive-pre-*.sqlite3'))
    Assert ($kept.Count -eq 2 -and (Test-Path (Join-Path $rotation 'backups/archive-pre-old-5.sqlite3'))) '轮转保留最新 N 份'
    Assert (-not (Test-Path (Join-Path $rotation 'backups/archive-pre-old-1.sqlite3-wal'))) '旧侧文件一并轮转'
    Assert (Test-Path (Join-Path $rotation 'backups/unrelated.sqlite3')) '不删除非匹配备份'
    Pass '备份轮转只保留 N 份，不触碰其他文件'

    $invalid = Fixture 'invalid'
    $invalidExe = Join-Path $invalid 'new.exe'
    $before = Snapshot $invalid
    Must-Fail { Run $invalid @{ Exe = $invalidExe; Sha256 = ('0' * 64) } } 'SHA-256'
    Must-Fail { Run $invalid @{ RestoreData = $true } } '只能与'
    Must-Fail { Run $invalid @{ Rollback = $true; RestoreData = $true } } '缺少 release/previous'
    $process = (Get-Process -Id $PID).ProcessName
    Must-Fail { & (Join-Path $invalid 'repo/scripts/promote-release.ps1') -Exe $invalidExe -ProcessName $process } '请先退出程序'
    Assert ((Snapshot $invalid) -ceq $before) '输入及进程检查失败无写入'
    Write-File $invalidExe 'MZ'
    Must-Fail { Run $invalid @{ Exe = $invalidExe } } '大于 1 MB'
    Fake-Exe $invalidExe
    $badBytes = [IO.File]::ReadAllBytes($invalidExe)
    $badBytes[0] = 0
    [IO.File]::WriteAllBytes($invalidExe, $badBytes)
    Must-Fail { Run $invalid @{ Exe = $invalidExe } } 'MZ'
    Remove-Item -LiteralPath (Join-Path $invalid 'release/current/XArchive.exe')
    Must-Fail { Run $invalid @{ Exe = $invalidExe } } '缺少 release/current'
    Pass '缺少 current、进程运行、哈希错误及参数错误均停止'

    # 未完成的提升可能没有 current，仍须允许使用 previous 恢复。
    Remove-Item -LiteralPath (Join-Path $root 'release/current/XArchive.exe')
    Run $root @{ Rollback = $true }
    Assert ((Hash (Join-Path $root 'release/current/XArchive.exe')) -eq $oldHash) 'current 缺失时恢复 previous'
    Pass 'current 缺失时仍可回退恢复'

    $empty = Fixture 'no-database'
    foreach ($suffix in @('', '-wal', '-shm')) { Remove-Item -LiteralPath (Join-Path $empty "data/archive.sqlite3$suffix") }
    Run $empty @{ Exe = (Join-Path $empty 'new.exe') }
    $before = Snapshot $empty
    Must-Fail { Run $empty @{ Rollback = $true; RestoreData = $true } } '没有 archive-pre-'
    Assert ((Snapshot $empty) -ceq $before) '没有备份时拒绝恢复且不交换 EXE'
    Pass '无数据库时正常提升，无备份时拒绝还原'

    $failure = Fixture 'copy-failure'
    $originalHash = Hash (Join-Path $failure 'release/current/XArchive.exe')
    $versionPath = Join-Path $failure 'release/current/VERSION.txt'
    Write-File $versionPath '旧版本'
    $lock = [IO.File]::Open($versionPath, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    try {
        Must-Fail { Run $failure @{ Exe = (Join-Path $failure 'new.exe') } } '请使用 -Rollback 恢复'
    } finally { $lock.Dispose() }
    Assert ((Hash (Join-Path $failure 'release/previous/XArchive.exe')) -eq $originalHash) '步骤 7 失败后 previous 保留'
    Assert (@(Get-ChildItem (Join-Path $failure 'backups/archive-pre-*.sqlite3')).Count -eq 1) '失败后保留备份'
    Run $failure @{ Rollback = $true }
    Assert ((Hash (Join-Path $failure 'release/current/XArchive.exe')) -eq $originalHash) '步骤 7 失败后可回退'
    # 再次提升，验证已存在的 previous 可以覆盖。
    Run $failure @{ Exe = (Join-Path $failure 'new.exe') }
    Assert ((Hash (Join-Path $failure 'release/previous/XArchive.exe')) -eq $originalHash) '连续提升保留上一个 current'
    Pass '步骤 7 失败保留现场并提示回退、连续提升覆盖 previous'
} finally {
    # 只删除本次创建、已校验位于 worktree 内的固定测试目录。
    if ((Split-Path $temp -Parent) -ne $repo -or (Split-Path $temp -Leaf) -ne '.tmp-promote-test') { throw '测试清理路径异常。' }
    if (Test-Path -LiteralPath $temp) {
        if (@(Get-Item -LiteralPath $temp; Get-ChildItem -LiteralPath $temp -Recurse -Force | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Where({ $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count) { throw '测试目录含链接，拒绝递归删除。' }
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}
Assert (-not (Test-Path -LiteralPath $temp)) '测试目录已清理'
Write-Host "测试通过：$passed 组；临时目录已删除。"
