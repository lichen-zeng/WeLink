#!/usr/bin/env bash
# 微令 · WeLink 安装脚本（macOS / Linux）
#
# 仓库为私有时，需要以下任一凭据：
#   - 已登录且有仓库读权限的 GitHub CLI（gh auth login）
#   - 环境变量 GH_TOKEN / GITHUB_TOKEN（需 Contents 只读权限）
#
# 私有仓库：gh api -H 'Accept: application/vnd.github.raw' repos/lichen-zeng/welink/contents/install.sh | bash
# 公开仓库：curl -fsSL https://raw.githubusercontent.com/lichen-zeng/welink/main/install.sh | bash
#
# 默认安装到 ~/.local/bin（无需 sudo，之后 `welink update` 也无需 sudo）。
# 自定义目录：WELINK_INSTALL_DIR=/usr/local/bin bash install.sh
set -euo pipefail

REPO="lichen-zeng/welink"
BIN_NAME="welink"
INSTALL_DIR="${WELINK_INSTALL_DIR:-$HOME/.local/bin}"
TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-}}"

# ── 检测平台 ────────────────────────────────────────────────
OS=$(uname -s)
ARCH=$(uname -m)

case "${OS}-${ARCH}" in
  Darwin-arm64)   ASSET="welink-macos-arm64" ;;
  Darwin-x86_64)  ASSET="welink-macos-x86_64" ;;
  Linux-x86_64)   ASSET="welink-linux-x86_64" ;;
  Linux-aarch64|Linux-arm64)  ASSET="welink-linux-arm64" ;;
  *)
    echo "不支持的平台: ${OS}-${ARCH}"
    echo "请从 https://github.com/${REPO}/releases 手动下载，或从源码构建"
    exit 1
    ;;
esac

TMP=$(mktemp)
trap 'rm -f "$TMP"' EXIT

# ── 下载最新正式版 ──────────────────────────────────────────
echo "正在下载最新正式版（${ASSET}）..."
if [ -z "$TOKEN" ] && command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
  # 已登录的 GitHub CLI 直接处理私有仓库凭据
  gh release download --repo "$REPO" --pattern "$ASSET" --output "$TMP" --clobber
else
  AUTH=()
  if [ -n "$TOKEN" ]; then
    AUTH=(-H "Authorization: Bearer ${TOKEN}")
  fi
  API="https://api.github.com/repos/${REPO}/releases/latest"
  if ! JSON=$(curl -fsSL --connect-timeout 15 --retry 3 "${AUTH[@]+"${AUTH[@]}"}" -H "Accept: application/vnd.github+json" "$API"); then
    echo ""
    echo "无法读取 ${REPO} 的发布信息。仓库为私有时，请先完成以下任一操作后重试："
    echo "  1) 安装 GitHub CLI 并运行 gh auth login（账号需有仓库读权限）"
    echo "  2) export GH_TOKEN=<有 Contents 只读权限的 token>"
    exit 1
  fi
  # 在 assets 数组里找到目标资产的 API URL（每个资产的 "url" 字段出现在 "name" 之前）
  ASSET_URL=$(printf '%s' "$JSON" | tr ',' '\n' | awk -v a="\"${ASSET}\"" '
    /"url": *"https:[^"]*\/releases\/assets\/[0-9]+"/ { u = $0 }
    /"name": *"/ && index($0, a) { print u; exit }' \
    | sed 's/.*"\(https[^"]*\)".*/\1/')
  if [ -z "$ASSET_URL" ]; then
    echo "最新正式版中没有找到 ${ASSET}，请访问 https://github.com/${REPO}/releases"
    exit 1
  fi
  curl -fL --connect-timeout 15 --retry 3 --progress-bar "${AUTH[@]+"${AUTH[@]}"}" -H "Accept: application/octet-stream" -o "$TMP" "$ASSET_URL"
fi
chmod 755 "$TMP"

VERSION=$("$TMP" --version 2>/dev/null || true)
case "$VERSION" in
  welink\ *) ;;
  *) echo "下载的文件无法运行，请重试或手动下载"; exit 1 ;;
esac

# ── 安装 ────────────────────────────────────────────────────
mkdir -p "$INSTALL_DIR" 2>/dev/null || true
if [ -w "$INSTALL_DIR" ]; then
  mv -f "$TMP" "${INSTALL_DIR}/${BIN_NAME}"
else
  echo "需要 sudo 权限安装到 ${INSTALL_DIR}"
  sudo mkdir -p "$INSTALL_DIR"
  sudo mv -f "$TMP" "${INSTALL_DIR}/${BIN_NAME}"
fi
trap - EXIT

echo ""
echo "✓ ${VERSION} 已安装到 ${INSTALL_DIR}/${BIN_NAME}"

case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    echo ""
    echo "⚠ ${INSTALL_DIR} 不在 PATH 中。请把下面这行加入 ~/.zshrc 或 ~/.bashrc，然后重新打开终端："
    echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

WELINK="${INSTALL_DIR}/${BIN_NAME}"
echo ""
echo "下一步（微信 4.x 须已登录并保持运行）："
if [ "$OS" = "Darwin" ]; then
  echo "  sudo welink init                              # 首次初始化：请在本机「终端」App 中运行"
  echo "  sudo welink key extract --hook-seconds 90     # 缺分片密钥时补齐"
else
  # Linux 的 sudo 通常会重置 PATH，用绝对路径最稳妥
  echo "  sudo \"${WELINK}\" init                        # 首次初始化"
fi
echo "  welink doctor                                 # 环境 / 密钥健康检查"
echo "  welink sessions                               # 查看最近会话"
echo "  welink update                                 # 以后一行命令升级到最新版"
