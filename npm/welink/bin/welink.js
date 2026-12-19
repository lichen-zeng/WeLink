#!/usr/bin/env node
'use strict';

const { execFileSync } = require('child_process');
const path = require('path');
const fs = require('fs');

const PLATFORM_PACKAGES = {
  'darwin-arm64': '@lichen-zeng/welink-darwin-arm64',
  'darwin-x64':   '@lichen-zeng/welink-darwin-x64',
  'linux-x64':    '@lichen-zeng/welink-linux-x64',
  'linux-arm64':  '@lichen-zeng/welink-linux-arm64',
  'win32-x64':    '@lichen-zeng/welink-win32-x64',
};

const platformKey = `${process.platform}-${process.arch}`;
const ext = process.platform === 'win32' ? '.exe' : '';

function getBinaryPath() {
  if (process.env.WELINK_CLI_BINARY) {
    return process.env.WELINK_CLI_BINARY;
  }

  const pkg = PLATFORM_PACKAGES[platformKey];
  if (!pkg) {
    console.error(`welink: unsupported platform ${platformKey}`);
    process.exit(1);
  }

  try {
    return require.resolve(`${pkg}/bin/welink${ext}`);
  } catch {
    const modPath = path.join(
      path.dirname(require.resolve(`${pkg}/package.json`)),
      `bin/welink${ext}`
    );
    if (fs.existsSync(modPath)) return modPath;
  }

  console.error(`welink: binary not found for ${platformKey}`);
  console.error('Try: npm install -g @lichen-zeng/welink');
  process.exit(1);
}

try {
  execFileSync(getBinaryPath(), process.argv.slice(2), {
    stdio: 'inherit',
    env: { ...process.env },
  });
} catch (e) {
  if (e && e.status != null) process.exit(e.status);
  throw e;
}
