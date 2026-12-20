# 微令 · WeLink Windows 安装脚本
#
#   irm https://raw.githubusercontent.com/lichen-zeng/welink/main/install.ps1 | iex
#
# 默认安装到 %LOCALAPPDATA%\welink 并加入用户 PATH；自定义目录：$env:WELINK_INSTALL_DIR

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # 关闭进度条，Invoke-WebRequest 会快很多

$Repo       = "lichen-zeng/welink"
$BinName    = "welink.exe"
$Asset      = "welink-windows-x86_64.exe"
$InstallDir = if ($env:WELINK_INSTALL_DIR) { $env:WELINK_INSTALL_DIR } else { "$env:LOCALAPPDATA\welink" }
$TmpFile    = Join-Path $env:TEMP "welink-download-$PID.exe"

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Url = "https://github.com/$Repo/releases/latest/download/$Asset"
Write-Host "正在下载最新正式版: $Url"
try {
    Invoke-WebRequest -Uri $Url -OutFile $TmpFile -UseBasicParsing
} catch {
    Write-Host ""
    Write-Host "下载失败：$($_.Exception.Message)"
    Write-Host "请检查网络或代理设置，或访问 https://github.com/$Repo/releases 手动下载"
    exit 1
}

$Version = & $TmpFile --version
if ($LASTEXITCODE -ne 0 -or -not ("$Version" -like "welink *")) {
    Remove-Item -Force $TmpFile -ErrorAction SilentlyContinue
    throw "下载的文件无法运行，请重试或手动下载"
}

# ── 安装 ────────────────────────────────────────────────────
if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir | Out-Null
}
$Target = Join-Path $InstallDir $BinName
# 正在运行的 welink.exe（如 daemon）不能被覆盖，但可以先改名
if (Test-Path $Target) {
    & $Target daemon stop *> $null
    Move-Item -Force $Target "$Target.old"
}
Move-Item -Force $TmpFile $Target
Remove-Item -Force "$Target.old" -ErrorAction SilentlyContinue

# ── 加入 PATH（当前用户） ────────────────────────────────────
$UserPath = [Environment]::GetEnvironmentVariable("PATH", "User")
if (-not $UserPath) { $UserPath = "" }
if (($UserPath -split ";") -notcontains $InstallDir) {
    [Environment]::SetEnvironmentVariable("PATH", "$UserPath;$InstallDir".TrimStart(";"), "User")
    Write-Host "已将 $InstallDir 加入用户 PATH（重新打开终端生效）"
}
if (($env:PATH -split ";") -notcontains $InstallDir) { $env:PATH = "$env:PATH;$InstallDir" }

Write-Host ""
Write-Host "✓ $Version 已安装到 $Target"
Write-Host ""
Write-Host "下一步（微信 4.x 须已登录并保持运行）："
Write-Host "  welink init       # 首次初始化：请在「以管理员身份运行」的 PowerShell 中执行"
Write-Host "  welink doctor     # 环境 / 密钥健康检查"
Write-Host "  welink sessions   # 查看最近会话"
Write-Host "  welink update     # 以后一行命令升级到最新版"
