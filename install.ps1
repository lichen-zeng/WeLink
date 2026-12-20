# 微令 · WeLink Windows 安装脚本
#
# 仓库为私有时，需要以下任一凭据：
#   - 已登录且有仓库读权限的 GitHub CLI（gh auth login）
#   - 环境变量 GH_TOKEN / GITHUB_TOKEN（需 Contents 只读权限）
#
# 私有仓库：gh api -H "Accept: application/vnd.github.raw" repos/lichen-zeng/welink/contents/install.ps1 | Out-String | iex
# 公开仓库：irm https://raw.githubusercontent.com/lichen-zeng/welink/main/install.ps1 | iex

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # 关闭进度条，Invoke-WebRequest 会快很多

$Repo       = "lichen-zeng/welink"
$BinName    = "welink.exe"
$Asset      = "welink-windows-x86_64.exe"
$InstallDir = if ($env:WELINK_INSTALL_DIR) { $env:WELINK_INSTALL_DIR } else { "$env:LOCALAPPDATA\welink" }
$Token      = if ($env:GH_TOKEN) { $env:GH_TOKEN } elseif ($env:GITHUB_TOKEN) { $env:GITHUB_TOKEN } else { "" }
$TmpFile    = Join-Path $env:TEMP "welink-download-$PID.exe"

[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

Write-Host "正在下载最新正式版（$Asset）..."

$UseGh = $false
if (-not $Token -and (Get-Command gh -ErrorAction SilentlyContinue)) {
    gh auth status *> $null
    if ($LASTEXITCODE -eq 0) { $UseGh = $true }
}

if ($UseGh) {
    gh release download --repo $Repo --pattern $Asset --output $TmpFile --clobber
    if ($LASTEXITCODE -ne 0) { throw "GitHub CLI 下载失败" }
} else {
    $Headers = @{ "Accept" = "application/vnd.github+json"; "User-Agent" = "welink-installer" }
    if ($Token) { $Headers["Authorization"] = "Bearer $Token" }
    try {
        $Release = Invoke-RestMethod -Headers $Headers "https://api.github.com/repos/$Repo/releases/latest"
    } catch {
        Write-Host ""
        Write-Host "无法读取 $Repo 的发布信息。仓库为私有时，请先完成以下任一操作后重试："
        Write-Host "  1) 安装 GitHub CLI（winget install GitHub.cli）并运行 gh auth login"
        Write-Host '  2) $env:GH_TOKEN = "<有 Contents 只读权限的 token>"'
        exit 1
    }
    $Item = $Release.assets | Where-Object { $_.name -eq $Asset } | Select-Object -First 1
    if (-not $Item) { throw "最新正式版 $($Release.tag_name) 中没有 $Asset" }
    $Headers["Accept"] = "application/octet-stream"
    Invoke-WebRequest -Headers $Headers -Uri $Item.url -OutFile $TmpFile -UseBasicParsing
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
