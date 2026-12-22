#!/usr/bin/env node

import {
  appendFileSync,
  copyFileSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  writeFileSync,
} from 'node:fs'
import { randomUUID } from 'node:crypto'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { extractReleaseNotes, normalizeVersion } from './extract-release-notes.mjs'

export const MACOS_QUARANTINE_NOTICE = [
  '## macOS 用户注意',
  '由于本应用未进行 Apple 签名，macOS 可能会提示"文件已损坏"或"无法验证开发者"。',
  '请在终端中执行以下命令后重新打开应用：',
  '```bash',
  'sudo xattr -rd com.apple.quarantine /Applications/CC\\ Use.app',
  '```',
  '如果你的应用不在 `/Applications` 目录，请将路径替换为实际安装路径。',
].join('\n')

export const PLATFORMS = {
  'mac-arm': {
    updaterKeys: ['darwin-aarch64', 'darwin-aarch64-app'],
  },
  'mac-intel': {
    updaterKeys: ['darwin-x86_64', 'darwin-x86_64-app'],
  },
}

const ASSET_SUFFIXES = ['.dmg', '.app.tar.gz', '.app.tar.gz.sig']
const VALID_EVENTS = new Set(['push', 'workflow_dispatch'])

function assertReleaseEvent(event) {
  if (!VALID_EVENTS.has(event)) {
    throw new Error(`Unsupported release event "${event}", expected push|workflow_dispatch`)
  }
}

function assetBaseName(version, archLabel) {
  return `CC.Use-${version}-${archLabel}`
}

function assertNonEmptyFile(filePath, label) {
  let stats
  try {
    stats = statSync(filePath)
  } catch {
    throw new Error(`${label} not found: ${filePath}`)
  }
  if (!stats.isFile() || stats.size === 0) {
    throw new Error(`${label} is empty or not a regular file: ${filePath}`)
  }
}

function findSingleFile(dirPath, predicate, label) {
  const entries = readdirSync(dirPath, { withFileTypes: true })
    .filter((entry) => entry.isFile() && predicate(entry.name))
    .map((entry) => entry.name)
    .sort()

  if (entries.length === 0) {
    throw new Error(`Expected one ${label} in ${dirPath}, found none`)
  }
  if (entries.length > 1) {
    throw new Error(
      `Expected one ${label} in ${dirPath}, found ${entries.length}: ${entries.join(', ')}`,
    )
  }
  return join(dirPath, entries[0])
}

function assertArchLabel(archLabel) {
  if (!Object.hasOwn(PLATFORMS, archLabel)) {
    throw new Error(
      `Unknown arch label "${archLabel}", expected one of: ${Object.keys(PLATFORMS).join(', ')}`,
    )
  }
}

export function readTauriVersion(configPath = 'src-tauri/tauri.conf.json') {
  const config = JSON.parse(readFileSync(configPath, 'utf8'))
  if (typeof config?.version !== 'string') {
    throw new Error(`Missing version string in ${configPath}`)
  }
  return normalizeVersion(config.version)
}

export function validatePreflight({
  event,
  refName,
  configPath = 'src-tauri/tauri.conf.json',
  changelogPath = 'CHANGELOG.md',
}) {
  assertReleaseEvent(event)
  const version = readTauriVersion(configPath)
  if (event === 'push') {
    const expectedRef = `v${version}`
    if (refName !== expectedRef) {
      throw new Error(
        `Release tag "${refName}" does not match ${configPath} version "${expectedRef}"`,
      )
    }
    const changelog = readFileSync(changelogPath, 'utf8')
    extractReleaseNotes(changelog, version)
  }
  return { version }
}

export function stageAssets({ target, archLabel, version, targetDir = 'target', outDir }) {
  assertArchLabel(archLabel)
  const normalizedVersion = normalizeVersion(version)
  const dmgDir = join(targetDir, target, 'release', 'bundle', 'dmg')
  const macosDir = join(targetDir, target, 'release', 'bundle', 'macos')

  const dmgSource = findSingleFile(dmgDir, (name) => name.endsWith('.dmg'), '.dmg bundle')
  const archiveSource = findSingleFile(
    macosDir,
    (name) => name.endsWith('.app.tar.gz'),
    '.app.tar.gz updater bundle',
  )
  const sigSource = `${archiveSource}.sig`

  assertNonEmptyFile(dmgSource, '.dmg bundle')
  assertNonEmptyFile(archiveSource, '.app.tar.gz updater bundle')
  assertNonEmptyFile(sigSource, '.app.tar.gz.sig updater signature')

  mkdirSync(outDir, { recursive: true })
  const baseName = assetBaseName(normalizedVersion, archLabel)
  const files = [
    { source: dmgSource, name: `${baseName}.dmg` },
    { source: archiveSource, name: `${baseName}.app.tar.gz` },
    { source: sigSource, name: `${baseName}.app.tar.gz.sig` },
  ]

  for (const { source, name } of files) {
    copyFileSync(source, join(outDir, name))
  }

  return files.map((file) => file.name)
}

export function prepareRelease({
  event,
  repo,
  version,
  runId,
  runNumber,
  changelogPath = 'CHANGELOG.md',
  assetsDir,
  bodyFile,
  pubDate = new Date().toISOString(),
}) {
  assertReleaseEvent(event)
  const normalizedVersion = normalizeVersion(version)
  const isTest = event === 'workflow_dispatch'
  if (isTest && (!String(runId ?? '').trim() || !String(runNumber ?? '').trim())) {
    throw new Error('workflow_dispatch requires --run-id and --run-number')
  }
  if (!isTest && !String(repo ?? '').trim()) {
    throw new Error('push release requires --repo')
  }

  const signatures = {}
  for (const archLabel of Object.keys(PLATFORMS)) {
    const baseName = assetBaseName(normalizedVersion, archLabel)
    for (const suffix of ASSET_SUFFIXES) {
      assertNonEmptyFile(join(assetsDir, `${baseName}${suffix}`), `${archLabel} ${suffix}`)
    }
    const sigContent = readFileSync(join(assetsDir, `${baseName}.app.tar.gz.sig`), 'utf8').trim()
    if (!sigContent) {
      throw new Error(`Signature file for ${archLabel} is blank`)
    }
    signatures[archLabel] = sigContent
  }

  const tagName = isTest ? `test-${runId}` : `v${normalizedVersion}`
  const releaseName = isTest
    ? `v${normalizedVersion} 测试版 #${runNumber}`
    : `v${normalizedVersion}`
  const prerelease = isTest

  const releaseBody =
    event === 'push'
      ? `${extractReleaseNotes(readFileSync(changelogPath, 'utf8'), normalizedVersion)}\n\n---\n\n${MACOS_QUARANTINE_NOTICE}`
      : MACOS_QUARANTINE_NOTICE

  writeFileSync(bodyFile, `${releaseBody}\n`)

  let manifestPath = null
  if (event === 'push') {
    const platforms = {}
    for (const [archLabel, { updaterKeys }] of Object.entries(PLATFORMS)) {
      const archiveName = `${assetBaseName(normalizedVersion, archLabel)}.app.tar.gz`
      const url = `https://github.com/${repo}/releases/download/${tagName}/${archiveName}`
      const entry = { signature: signatures[archLabel], url }
      for (const key of updaterKeys) {
        platforms[key] = entry
      }
    }

    const manifest = {
      version: normalizedVersion,
      notes: releaseBody,
      pub_date: pubDate,
      platforms,
    }
    manifestPath = join(assetsDir, 'latest.json')
    writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`)
  }

  return { tagName, releaseName, prerelease, manifestPath }
}

function parseArguments(argv) {
  const args = {}
  for (let index = 0; index < argv.length; index += 2) {
    const name = argv[index]
    const value = argv[index + 1]
    if (!name?.startsWith('--') || value === undefined) {
      throw new Error(`Invalid argument near ${name ?? '(end of input)'}`)
    }
    args[name.slice(2)] = value
  }
  return args
}

function writeGitHubOutputs(outputPath, values) {
  const lines = Object.entries(values).map(([key, rawValue]) => {
    const value = String(rawValue)
    if (value.includes('\n') || value.includes('\r')) {
      const delimiter = `CC_USE_OUTPUT_${randomUUID()}`
      return `${key}<<${delimiter}\n${value}\n${delimiter}\n`
    }
    return `${key}=${value}\n`
  })
  appendFileSync(outputPath, lines.join(''))
}

function requireArg(args, name) {
  if (!args[name]) throw new Error(`Missing required --${name} argument`)
  return args[name]
}

export function run(argv) {
  const [command, ...rest] = argv
  const args = parseArguments(rest)

  if (command === 'preflight') {
    const result = validatePreflight({
      event: requireArg(args, 'event'),
      refName: args['ref-name'],
      configPath: args.config,
      changelogPath: args.changelog,
    })
    if (args['github-output']) {
      writeGitHubOutputs(args['github-output'], { version: result.version })
    } else {
      process.stdout.write(`${JSON.stringify(result)}\n`)
    }
    return
  }

  if (command === 'stage') {
    const staged = stageAssets({
      target: requireArg(args, 'target'),
      archLabel: requireArg(args, 'arch-label'),
      version: requireArg(args, 'version'),
      targetDir: args['target-dir'],
      outDir: requireArg(args, 'out-dir'),
    })
    process.stdout.write(`Staged: ${staged.join(', ')}\n`)
    return
  }

  if (command === 'prepare') {
    const result = prepareRelease({
      event: requireArg(args, 'event'),
      repo: args.repo,
      version: requireArg(args, 'version'),
      runId: args['run-id'],
      runNumber: args['run-number'],
      changelogPath: args.changelog,
      assetsDir: requireArg(args, 'assets-dir'),
      bodyFile: requireArg(args, 'body-file'),
      pubDate: args['pub-date'],
    })
    if (args['github-output']) {
      writeGitHubOutputs(args['github-output'], {
        tag_name: result.tagName,
        release_name: result.releaseName,
        prerelease: result.prerelease,
      })
    } else {
      process.stdout.write(`${JSON.stringify(result)}\n`)
    }
    return
  }

  throw new Error(`Unknown command "${command ?? ''}", expected preflight|stage|prepare`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    run(process.argv.slice(2))
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error)
    process.stderr.write(`release-manifest failed: ${message}\n`)
    process.exitCode = 1
  }
}
