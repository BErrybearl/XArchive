#requires -Version 7
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$ProjectRoot = (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent),
    [string]$Exe,
    [ValidatePattern('^[0-9a-fA-F]{64}$')][string]$Sha256,
    [ValidateRange(1, 2147483647)][int]$Keep = 3,
    [switch]$Rollback,
    [switch]$RestoreData,
    [ValidateNotNullOrEmpty()][string]$ProcessName = 'XArchive'
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Split-Path $PSScriptRoot -Parent))
$root = [IO.Path]::GetFullPath($ProjectRoot)

function Assert-ManagedPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if (-not $full.StartsWith($root.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "路径必须位于项目根内：$full"
    }
    # 不允许通过链接把写入、轮转或恢复引向其他目录。
    $cursor = $full
    while ($cursor) {
        if ((Test-Path -LiteralPath $cursor) -and ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "拒绝链接或重解析路径：$cursor"
        }
        $cursor = Split-Path $cursor -Parent
    }
    return $full
}
function Get-Hash([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash }
function Copy-Verified([string]$Source, [string]$Destination) {
    $hash = Get-Hash $Source
    Copy-Item -LiteralPath $Source -Destination $Destination -Force
    if ((Get-Hash $Destination) -ne $hash -or (Get-Hash $Source) -ne $hash) { throw "复制后 SHA-256 不一致：$Destination" }
}
function Get-Backups {
    if (Test-Path -LiteralPath $backups) {
        Get-ChildItem -LiteralPath $backups -File -Filter 'archive-pre-*.sqlite3' |
            Sort-Object LastWriteTimeUtc, Name -Descending
    }
}
function Get-DatabaseFiles([string]$Base) {
    foreach ($suffix in @('', '-wal', '-shm')) {
        $path = Assert-ManagedPath ($Base + $suffix)
        if (Test-Path -LiteralPath $path -PathType Leaf) { $path }
        elseif (Test-Path -LiteralPath $path) { throw "数据库路径不是普通文件：$path" }
    }
}

if ($RestoreData -and -not $Rollback) { throw '-RestoreData 只能与 -Rollback 同用。' }
if ($Rollback -and ($Exe -or $Sha256)) { throw '回退时不能指定 -Exe 或 -Sha256。' }
$current = Assert-ManagedPath (Join-Path $root 'release/current/XArchive.exe')
$previous = Assert-ManagedPath (Join-Path $root 'release/previous/XArchive.exe')
$data = Assert-ManagedPath (Join-Path $root 'data')
$database = Assert-ManagedPath (Join-Path $data 'archive.sqlite3')
$backups = Assert-ManagedPath (Join-Path $root 'backups')
$versionFile = Assert-ManagedPath (Join-Path $root 'release/current/VERSION.txt')
if (-not (Test-Path -LiteralPath $data -PathType Container) -or
    -not (Test-Path -LiteralPath (Split-Path $current -Parent) -PathType Container) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'repo') -PathType Container)) { throw '项目结构不正确：需要 repo、release/current 和 data 目录。' }
if (-not $Rollback -and -not (Test-Path -LiteralPath $current -PathType Leaf)) { throw '缺少 release/current/XArchive.exe，停止提升。' }
foreach ($path in @($current, $previous, $versionFile)) {
    if ((Test-Path -LiteralPath $path) -and -not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "文件路径被目录占用：$path" }
}
if ((Test-Path -LiteralPath $backups) -and -not (Test-Path -LiteralPath $backups -PathType Container)) { throw 'backups 必须是目录。' }
# 枚举失败同样停止，不把访问错误当作“没有进程”。
if (@(Get-Process | Where-Object ProcessName -EQ $ProcessName).Count) { throw "检测到 $ProcessName 正在运行，请先退出程序。" }
$oldHash = if (Test-Path -LiteralPath $current -PathType Leaf) { Get-Hash $current } else { '缺失（恢复未完成的提升）' }
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss-fffffff'
$backupFile = $null
$restoreSource = $null
$databaseFiles = @(Get-DatabaseFiles $database)
$existing = @(Get-Backups)
foreach ($item in $existing) { Assert-ManagedPath $item.FullName | Out-Null }

if ($Rollback) {
    if (-not (Test-Path -LiteralPath $previous -PathType Leaf)) { throw '缺少 release/previous/XArchive.exe，无法回退。' }
    $newHash = Get-Hash $previous
    $version = "回退版本（SHA-256 $newHash）"
    if ($RestoreData) {
        if (-not $existing.Count) { throw '没有 archive-pre-*.sqlite3 升级前备份，无法还原。' }
        $restoreSource = $existing[0].FullName
        $restoreFiles = @(Get-DatabaseFiles $restoreSource)
        $backupFile = Assert-ManagedPath (Join-Path $backups "archive-before-restore-$stamp.sqlite3")
    }
    Write-Host '将交换 previous 与 current 的 EXE；current 缺失时直接恢复 previous。'
    if ($RestoreData) { Write-Host "将先保存当前数据库及侧文件，再还原：$restoreSource" }
} else {
    $manifest = Get-Content -LiteralPath (Join-Path $repo 'src-tauri/Cargo.toml') -Raw -Encoding utf8
    $section = [regex]::Match($manifest, '(?ms)^\[package\]\s*\r?\n(.*?)(?=^\[|\z)').Groups[1].Value
    $version = [regex]::Match($section, '(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    if ($version -notmatch '^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$') { $version = $stamp }
    if (-not $Exe) {
        $metaRaw = & cargo.exe metadata --manifest-path (Join-Path $repo 'src-tauri/Cargo.toml') --no-deps --format-version 1 --locked --offline
        if ($LASTEXITCODE -ne 0) { throw '无法读取构建产物目录。' }
        $meta = ($metaRaw -join "`n") | ConvertFrom-Json
        $Exe = Join-Path $meta.target_directory 'release/xarchive.exe'
    }
    $Exe = [IO.Path]::GetFullPath($Exe)
    if ($Exe -in @($current, $previous)) { throw '新 EXE 不能是 current 或 previous 中的 EXE。' }
    if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) { throw "找不到新 EXE：$Exe" }
    $stream = [IO.File]::OpenRead($Exe)
    try {
        if ($stream.Length -le 1MB -or $stream.ReadByte() -ne 0x4d -or $stream.ReadByte() -ne 0x5a) { throw '新 EXE 必须大于 1 MB 且以 MZ 开头。' }
    } finally { $stream.Dispose() }
    $newHash = Get-Hash $Exe
    if ($Sha256 -and $newHash -ne $Sha256) { throw '新 EXE 的 SHA-256 与指定值不一致。' }
    if (Test-Path -LiteralPath $database -PathType Leaf) {
        $backupFile = Assert-ManagedPath (Join-Path $backups "archive-pre-$version-$stamp.sqlite3")
    } elseif ($databaseFiles.Count) { throw '数据库主文件缺失但存在 WAL/SHM，停止提升。' }
    Write-Host "将备份数据库及 WAL/SHM（不备份媒体）：$backupFile"
    Write-Host "将保留最近 $Keep 份升级前备份及其侧文件，再把 current EXE 移至 previous。"
    Write-Host "将复制并校验新 EXE：$Exe；写入 VERSION.txt。"
}
if (-not $PSCmdlet.ShouldProcess($root, $(if ($Rollback) { '回退日常版本' } else { '提升日常版本' }))) { return }

# 出错即停，保留所有未完成操作的产物，不执行失败清理。
New-Item -ItemType Directory -Path $backups -Force | Out-Null
if ($Rollback) {
    if ($RestoreData) {
        foreach ($file in $databaseFiles) { Copy-Verified $file ($backupFile + $file.Substring($database.Length)) }
        # 先保存再移走旧侧文件，避免旧 WAL 被用于已还原的数据库。
        foreach ($file in $databaseFiles | Where-Object { $_ -ne $database }) {
            Move-Item -LiteralPath $file -Destination ($backupFile + '.saved' + $file.Substring($database.Length))
        }
        Copy-Verified $restoreSource $database
        foreach ($file in $restoreFiles | Where-Object { $_ -ne $restoreSource }) {
            Copy-Verified $file ($database + $file.Substring($restoreSource.Length))
        }
    }
    $swap = Assert-ManagedPath (Join-Path (Split-Path $previous -Parent) "XArchive-swap-$stamp.exe")
    if (Test-Path -LiteralPath $current) { Move-Item -LiteralPath $current -Destination $swap }
    Move-Item -LiteralPath $previous -Destination $current
    if (Test-Path -LiteralPath $swap) { Move-Item -LiteralPath $swap -Destination $previous }
    if ((Get-Hash $current) -ne $newHash) { throw '回退后 EXE 摘要不一致，保留现场，请人工检查。' }
} else {
    if ($backupFile) {
        foreach ($file in $databaseFiles) { Copy-Verified $file ($backupFile + $file.Substring($database.Length)) }
        # 用备份时间排序，而非源数据库原有的修改时间。
        (Get-Item -LiteralPath $backupFile).LastWriteTimeUtc = [DateTime]::UtcNow
    }
    $expired = @(Get-Backups | Select-Object -Skip $Keep)
    $deleteFiles = @(foreach ($item in $expired) { Get-DatabaseFiles $item.FullName })
    foreach ($file in $deleteFiles) { Remove-Item -LiteralPath (Assert-ManagedPath $file) }
    New-Item -ItemType Directory -Path (Split-Path $previous -Parent) -Force | Out-Null
    Move-Item -LiteralPath $current -Destination $previous -Force
    try {
        Copy-Verified $Exe $current
        if ((Get-Hash $current) -ne $newHash) { throw '新 EXE 在提升期间发生变化。' }
        [IO.File]::WriteAllText($versionFile, "版本：$version`n提升时间：$([DateTimeOffset]::Now.ToString('o'))`n", [Text.UTF8Encoding]::new($false))
    } catch { throw "提升失败；previous 已就位，请使用 -Rollback 恢复。原始错误：$_" }
}
if ($Rollback) {
    [IO.File]::WriteAllText($versionFile, "版本：$version`n回退时间：$([DateTimeOffset]::Now.ToString('o'))`n", [Text.UTF8Encoding]::new($false))
}
Write-Host "旧版本 EXE SHA-256：$oldHash"
Write-Host "新版本 EXE SHA-256：$newHash"
Write-Host "本次数据库备份：$(if ($backupFile) { Split-Path $backupFile -Leaf } else { '无' })"
Write-Host "保留的升级前备份：$((@(Get-Backups | ForEach-Object Name)) -join '、')"
