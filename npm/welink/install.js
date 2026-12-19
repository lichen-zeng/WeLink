#!/usr/bin/env node
'use strict';

const fs = require('fs');

const PLATFORM_PACKAGES = {
  'darwin-arm64': '@lichen-zeng/welink-darwin-arm64',
  'darwin-x64':   '@lichen-zeng/welink-darwin-x64',
  'linux-x64':    '@lichen-zeng/welink-linux-x64',
  'linux-arm64':  '@lichen-zeng/welink-linux-arm64',
  'win32-x64':    '@lichen-zeng/welink-win32-x64',
};

const platformKey = `${process.platform}-${process.arch}`;
const pkg = PLATFORM_PACKAGES[platformKey];

if (!pkg) {
  console.log(`welink: no binary for ${platformKey}, skipping`);
  process.exit(0);
}

const ext = process.platform === 'win32' ? '.exe' : '';

try {
  const binaryPath = require.resolve(`${pkg}/bin/welink${ext}`);
  if (process.platform !== 'win32') {
    fs.chmodSync(binaryPath, 0o755);
  }
} catch {
  console.log(`welink: platform package ${pkg} not installed`);
}
