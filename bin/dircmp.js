#!/usr/bin/env node
import { spawn } from 'node:child_process'
import { accessSync, constants } from 'node:fs'
import { constants as system } from 'node:os'
import { fileURLToPath } from 'node:url'

const binaries = {
    'linux x64': 'dircmp-linux-x64',
    'linux arm64': 'dircmp-linux-arm64',
    'darwin x64': 'dircmp-darwin-x64',
    'darwin arm64': 'dircmp-darwin-arm64',
    'win32 x64': 'dircmp-windows-x64.exe',
    // Windows on arm64 runs x64 programs itself.
    'win32 arm64': 'dircmp-windows-x64.exe',
}

function fail(message) {
    console.error(`dircmp: ${message}`)
    process.exit(1)
}

const name = binaries[`${process.platform} ${process.arch}`]
if (!name) {
    fail(
        `no binary for ${process.platform} ${process.arch}. Build it with: cargo install --git https://github.com/ilyasturki/dircmp`,
    )
}
const binary = fileURLToPath(new URL(name, import.meta.url))
const args = process.argv.slice(2)

try {
    accessSync(binary, constants.X_OK)
} catch (error) {
    fail(`cannot run ${binary} (${error.code}). Reinstall @ilyasturki/dircmp.`)
}

// execve leaves no Node process behind; it needs Node 22.15 and does not exist on Windows.
if (process.execve && process.platform !== 'win32') {
    process.execve(binary, [binary, ...args])
}

const child = spawn(binary, args, { stdio: 'inherit' })
const forwarded = ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT']
for (const signal of forwarded) {
    process.on(signal, () => child.kill(signal))
}
child.on('error', (error) => fail(`cannot run ${binary}: ${error.message}`))
child.on('exit', (code, signal) => {
    if (!signal) process.exit(code)
    process.removeAllListeners(signal)
    process.kill(process.pid, signal)
    // Reached only if Node ignores that signal.
    process.exit(128 + system.signals[signal])
})
