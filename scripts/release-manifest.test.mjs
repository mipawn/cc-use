import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, it } from 'node:test'
import {
  MACOS_QUARANTINE_NOTICE,
  prepareRelease,
  stageAssets,
  validatePreflight,
} from './release-manifest.mjs'

function withTempDir(fn) {
  const dir = mkdtempSync(join(tmpdir(), 'cc-use-release-manifest-'))
  try {
    return fn(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

function writeFile(filePath, content) {
  mkdirSync(join(filePath, '..'), { recursive: true })
  writeFileSync(filePath, content)
}

function createFixtureConfigAndChangelog(dir, version = '3.31.0') {
  const configPath = join(dir, 'tauri.conf.json')
  const changelogPath = join(dir, 'CHANGELOG.md')
  writeFile(configPath, JSON.stringify({ version }))
  writeFile(
    changelogPath,
    `# Changelog\n\n## [${version}] - 2026-12-22\n\n### Added\n\n- Parallel release build\n`,
  )
  return { configPath, changelogPath }
}

function populateStagedAssets(assetsDir, version = '3.31.0') {
  for (const archLabel of ['mac-arm', 'mac-intel']) {
    const base = `CC.Use-${version}-${archLabel}`
    writeFile(join(assetsDir, `${base}.dmg`), `dmg-${archLabel}`)
    writeFile(join(assetsDir, `${base}.app.tar.gz`), `tar-${archLabel}`)
    writeFile(join(assetsDir, `${base}.app.tar.gz.sig`), `sig-${archLabel}\n`)
  }
}

describe('validatePreflight', () => {
  it('returns the normalized version on a matching push tag', () => {
    withTempDir((dir) => {
      const { configPath, changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      const result = validatePreflight({
        event: 'push',
        refName: 'v3.31.0',
        configPath,
        changelogPath,
      })
      assert.deepEqual(result, { version: '3.31.0' })
    })
  })

  it('skips tag and changelog checks on workflow_dispatch', () => {
    withTempDir((dir) => {
      const configPath = join(dir, 'tauri.conf.json')
      writeFile(configPath, JSON.stringify({ version: '3.31.0' }))
      const result = validatePreflight({
        event: 'workflow_dispatch',
        refName: 'main',
        configPath,
        changelogPath: join(dir, 'missing.md'),
      })
      assert.deepEqual(result, { version: '3.31.0' })
    })
  })

  it('fails on push when tag does not match tauri.conf.json version', () => {
    withTempDir((dir) => {
      const { configPath, changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      assert.throws(
        () =>
          validatePreflight({
            event: 'push',
            refName: 'v3.30.0',
            configPath,
            changelogPath,
          }),
        /does not match/,
      )
    })
  })

  it('fails on push when changelog section is missing', () => {
    withTempDir((dir) => {
      const configPath = join(dir, 'tauri.conf.json')
      const changelogPath = join(dir, 'CHANGELOG.md')
      writeFile(configPath, JSON.stringify({ version: '3.31.0' }))
      writeFile(changelogPath, '# Changelog\n\n## [3.30.0] - 2026-12-14\n\n- Old\n')
      assert.throws(
        () =>
          validatePreflight({
            event: 'push',
            refName: 'v3.31.0',
            configPath,
            changelogPath,
          }),
        /was not found/,
      )
    })
  })
  it('fails on unsupported event names', () => {
    withTempDir((dir) => {
      const { configPath, changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      assert.throws(
        () =>
          validatePreflight({
            event: 'pull_request',
            refName: 'v3.31.0',
            configPath,
            changelogPath,
          }),
        /Unsupported release event/,
      )
    })
  })
})

describe('stageAssets', () => {
  it('stages mac-arm and mac-intel bundles with dot-separated names', () => {
    withTempDir((dir) => {
      const targetDir = join(dir, 'target')
      const cases = [
        { target: 'aarch64-apple-darwin', archLabel: 'mac-arm', dmg: 'CC Use_3.31.0_aarch64.dmg' },
        { target: 'x86_64-apple-darwin', archLabel: 'mac-intel', dmg: 'CC Use_3.31.0_x64.dmg' },
      ]

      for (const { target, archLabel, dmg } of cases) {
        writeFile(join(targetDir, target, 'release', 'bundle', 'dmg', dmg), `dmg-${archLabel}`)
        writeFile(
          join(targetDir, target, 'release', 'bundle', 'macos', 'CC Use.app.tar.gz'),
          `tar-${archLabel}`,
        )
        writeFile(
          join(targetDir, target, 'release', 'bundle', 'macos', 'CC Use.app.tar.gz.sig'),
          `sig-${archLabel}`,
        )
        const outDir = join(dir, 'out', archLabel)
        const staged = stageAssets({ target, archLabel, version: '3.31.0', targetDir, outDir })
        assert.deepEqual(staged, [
          `CC.Use-3.31.0-${archLabel}.dmg`,
          `CC.Use-3.31.0-${archLabel}.app.tar.gz`,
          `CC.Use-3.31.0-${archLabel}.app.tar.gz.sig`,
        ])
        assert.equal(readFileSync(join(outDir, staged[0]), 'utf8'), `dmg-${archLabel}`)
        assert.equal(readFileSync(join(outDir, staged[1]), 'utf8'), `tar-${archLabel}`)
        assert.equal(readFileSync(join(outDir, staged[2]), 'utf8'), `sig-${archLabel}`)
      }
    })
  })

  it('fails when the dmg bundle is missing', () => {
    withTempDir((dir) => {
      const targetDir = join(dir, 'target')
      const base = join(targetDir, 'aarch64-apple-darwin', 'release', 'bundle')
      mkdirSync(join(base, 'dmg'), { recursive: true })
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz'), 'tar')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz.sig'), 'sig')
      assert.throws(
        () =>
          stageAssets({
            target: 'aarch64-apple-darwin',
            archLabel: 'mac-arm',
            version: '3.31.0',
            targetDir,
            outDir: join(dir, 'out'),
          }),
        /Expected one \.dmg bundle/,
      )
    })
  })

  it('fails when multiple dmg bundles exist', () => {
    withTempDir((dir) => {
      const targetDir = join(dir, 'target')
      const base = join(targetDir, 'aarch64-apple-darwin', 'release', 'bundle')
      writeFile(join(base, 'dmg', 'one.dmg'), '1')
      writeFile(join(base, 'dmg', 'two.dmg'), '2')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz'), 'tar')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz.sig'), 'sig')
      assert.throws(
        () =>
          stageAssets({
            target: 'aarch64-apple-darwin',
            archLabel: 'mac-arm',
            version: '3.31.0',
            targetDir,
            outDir: join(dir, 'out'),
          }),
        /found 2/,
      )
    })
  })

  it('fails when the updater signature is missing', () => {
    withTempDir((dir) => {
      const targetDir = join(dir, 'target')
      const base = join(targetDir, 'aarch64-apple-darwin', 'release', 'bundle')
      writeFile(join(base, 'dmg', 'app.dmg'), 'dmg')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz'), 'tar')
      assert.throws(
        () =>
          stageAssets({
            target: 'aarch64-apple-darwin',
            archLabel: 'mac-arm',
            version: '3.31.0',
            targetDir,
            outDir: join(dir, 'out'),
          }),
        /updater signature not found/,
      )
    })
  })

  it('fails when a bundle file is empty', () => {
    withTempDir((dir) => {
      const targetDir = join(dir, 'target')
      const base = join(targetDir, 'aarch64-apple-darwin', 'release', 'bundle')
      writeFile(join(base, 'dmg', 'app.dmg'), '')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz'), 'tar')
      writeFile(join(base, 'macos', 'CC Use.app.tar.gz.sig'), 'sig')
      assert.throws(
        () =>
          stageAssets({
            target: 'aarch64-apple-darwin',
            archLabel: 'mac-arm',
            version: '3.31.0',
            targetDir,
            outDir: join(dir, 'out'),
          }),
        /empty or not a regular file/,
      )
    })
  })
})

describe('prepareRelease', () => {
  it('generates release body and updater latest.json for tag pushes', () => {
    withTempDir((dir) => {
      const { changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      const assetsDir = join(dir, 'assets')
      const bodyFile = join(dir, 'release-body.md')
      populateStagedAssets(assetsDir, '3.31.0')

      const result = prepareRelease({
        event: 'push',
        repo: 'mipawn/cc-use',
        version: 'v3.31.0',
        changelogPath,
        assetsDir,
        bodyFile,
        pubDate: '2026-12-22T03:00:00.000Z',
      })

      assert.equal(result.tagName, 'v3.31.0')
      assert.equal(result.releaseName, 'v3.31.0')
      assert.equal(result.prerelease, false)
      assert.equal(result.manifestPath, join(assetsDir, 'latest.json'))

      const expectedBody = `### Added\n\n- Parallel release build\n\n---\n\n${MACOS_QUARANTINE_NOTICE}`
      assert.equal(readFileSync(bodyFile, 'utf8'), `${expectedBody}\n`)

      const manifest = JSON.parse(readFileSync(result.manifestPath, 'utf8'))
      assert.deepEqual(manifest, {
        version: '3.31.0',
        notes: expectedBody,
        pub_date: '2026-12-22T03:00:00.000Z',
        platforms: {
          'darwin-aarch64': {
            signature: 'sig-mac-arm',
            url: 'https://github.com/mipawn/cc-use/releases/download/v3.31.0/CC.Use-3.31.0-mac-arm.app.tar.gz',
          },
          'darwin-aarch64-app': {
            signature: 'sig-mac-arm',
            url: 'https://github.com/mipawn/cc-use/releases/download/v3.31.0/CC.Use-3.31.0-mac-arm.app.tar.gz',
          },
          'darwin-x86_64': {
            signature: 'sig-mac-intel',
            url: 'https://github.com/mipawn/cc-use/releases/download/v3.31.0/CC.Use-3.31.0-mac-intel.app.tar.gz',
          },
          'darwin-x86_64-app': {
            signature: 'sig-mac-intel',
            url: 'https://github.com/mipawn/cc-use/releases/download/v3.31.0/CC.Use-3.31.0-mac-intel.app.tar.gz',
          },
        },
      })
    })
  })

  it('creates prerelease metadata without latest.json on workflow_dispatch', () => {
    withTempDir((dir) => {
      const assetsDir = join(dir, 'assets')
      const bodyFile = join(dir, 'release-body.md')
      populateStagedAssets(assetsDir, '3.31.0')

      const result = prepareRelease({
        event: 'workflow_dispatch',
        repo: 'mipawn/cc-use',
        version: '3.31.0',
        runId: '123456',
        runNumber: '42',
        changelogPath: join(dir, 'missing.md'),
        assetsDir,
        bodyFile,
      })

      assert.equal(result.tagName, 'test-123456')
      assert.equal(result.releaseName, 'v3.31.0 测试版 #42')
      assert.equal(result.prerelease, true)
      assert.equal(result.manifestPath, null)
      assert.equal(existsSync(join(assetsDir, 'latest.json')), false)
      assert.equal(readFileSync(bodyFile, 'utf8'), `${MACOS_QUARANTINE_NOTICE}\n`)
    })
  })

  it('fails when one architecture is missing', () => {
    withTempDir((dir) => {
      const { changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      const assetsDir = join(dir, 'assets')
      const bodyFile = join(dir, 'release-body.md')
      writeFile(join(assetsDir, 'CC.Use-3.31.0-mac-arm.dmg'), 'dmg')
      writeFile(join(assetsDir, 'CC.Use-3.31.0-mac-arm.app.tar.gz'), 'tar')
      writeFile(join(assetsDir, 'CC.Use-3.31.0-mac-arm.app.tar.gz.sig'), 'sig')

      assert.throws(
        () =>
          prepareRelease({
            event: 'push',
            repo: 'mipawn/cc-use',
            version: '3.31.0',
            changelogPath,
            assetsDir,
            bodyFile,
          }),
        /mac-intel \.dmg not found/,
      )
    })
  })

  it('fails on unsupported event names, blank signatures, and missing required metadata', () => {
    withTempDir((dir) => {
      const { changelogPath } = createFixtureConfigAndChangelog(dir, '3.31.0')
      const assetsDir = join(dir, 'assets')
      const bodyFile = join(dir, 'release-body.md')
      populateStagedAssets(assetsDir, '3.31.0')

      assert.throws(
        () =>
          prepareRelease({
            event: 'schedule',
            repo: 'mipawn/cc-use',
            version: '3.31.0',
            changelogPath,
            assetsDir,
            bodyFile,
          }),
        /Unsupported release event/,
      )
      assert.throws(
        () =>
          prepareRelease({
            event: 'push',
            repo: '   ',
            version: '3.31.0',
            changelogPath,
            assetsDir,
            bodyFile,
          }),
        /push release requires --repo/,
      )
      assert.throws(
        () =>
          prepareRelease({
            event: 'workflow_dispatch',
            repo: 'mipawn/cc-use',
            version: '3.31.0',
            runId: ' ',
            runNumber: '42',
            changelogPath,
            assetsDir,
            bodyFile,
          }),
        /workflow_dispatch requires --run-id and --run-number/,
      )

      writeFile(join(assetsDir, 'CC.Use-3.31.0-mac-arm.app.tar.gz.sig'), '   \n')
      assert.throws(
        () =>
          prepareRelease({
            event: 'push',
            repo: 'mipawn/cc-use',
            version: '3.31.0',
            changelogPath,
            assetsDir,
            bodyFile,
          }),
        /Signature file for mac-arm is blank/,
      )
    })
  })
})
