import { getApi } from '../api'
/**
 * Settings - 简化的设置页面
 * 只保留：语言、主题、代理端口、默认终端、代理状态（只读+重启）
 */
import { useCallback, useEffect, useState } from 'react'
import {
  Typography,
  Select,
  Space,
  theme,
  InputNumber,
  Input,
  Divider,
  Switch,
  Tag,
  Modal,
  Button,
  Progress,
  message,
  Checkbox,
  Alert,
  Tooltip,
} from 'antd'
import { useTranslation } from 'react-i18next'
import SimpleBar from 'simplebar-react'
import { useSettingsStore, ThemeMode } from '../stores/settingsStore'
import { useServiceStatus } from '../hooks/useServiceStatus'
import { usePageRefresh } from '../hooks/usePageRefresh'
import { reloadMigratedStores } from '../stores/reloadStores'
import ReactMarkdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type { Components } from 'react-markdown'
import type { CliToolStatus } from '@shared/types'
import {
  GlobalOutlined,
  BgColorsOutlined,
  CodeOutlined,
  CloudServerOutlined,
  InfoCircleOutlined,
  SyncOutlined,
  MinusCircleOutlined,
  DownloadOutlined,
  UploadOutlined,
  PoweroffOutlined,
  ThunderboltOutlined,
} from '@ant-design/icons'
import styles from './Settings.module.css'

const { Text } = Typography

export default function Settings() {
  const { t } = useTranslation()
  const { token } = theme.useToken()

  const markdownComponents: Components = {
    h1: ({ children }) => (
      <Text strong style={{ display: 'block', fontSize: 14, marginBottom: 8 }}>
        {children}
      </Text>
    ),
    h2: ({ children }) => (
      <Text strong style={{ display: 'block', fontSize: 14, marginBottom: 8 }}>
        {children}
      </Text>
    ),
    h3: ({ children }) => (
      <Text strong style={{ display: 'block', fontSize: 13, marginTop: 8, marginBottom: 6 }}>
        {children}
      </Text>
    ),
    h4: ({ children }) => (
      <Text strong style={{ display: 'block', fontSize: 13, marginTop: 8, marginBottom: 6 }}>
        {children}
      </Text>
    ),
    p: ({ children }) => (
      <Text style={{ display: 'block', marginBottom: 6, lineHeight: 1.6 }}>{children}</Text>
    ),
    ul: ({ children }) => (
      <ul style={{ paddingInlineStart: 18, margin: '4px 0 8px 0' }}>{children}</ul>
    ),
    ol: ({ children }) => (
      <ol style={{ paddingInlineStart: 18, margin: '4px 0 8px 0' }}>{children}</ol>
    ),
    li: ({ children }) => <li style={{ marginBottom: 4, lineHeight: 1.6 }}>{children}</li>,
    strong: ({ children }) => <Text strong>{children}</Text>,
    em: ({ children }) => <Text italic>{children}</Text>,
    code: ({ children }) => <Text code>{children}</Text>,
    pre: ({ children }) => (
      <pre
        style={{
          margin: '8px 0',
          padding: '8px 10px',
          background: token.colorFillTertiary,
          borderRadius: 6,
          overflow: 'auto',
          fontSize: 12,
          lineHeight: 1.6,
        }}
      >
        {children}
      </pre>
    ),
    a: ({ href, children }) => (
      <a
        href={href}
        style={{ color: token.colorLink }}
        onClick={(e) => {
          e.preventDefault()
          if (href) getApi().system.openExternal(href)
        }}
      >
        {children}
      </a>
    ),
  }
  const {
    language,
    themeMode,
    globalSettings,
    setLanguage,
    setThemeMode,
    fetchGlobalSettings,
    updateGlobalSettings,
  } = useSettingsStore()

  // Service status (shared hook)
  const { status: proxyStatus, loading: proxyLoading, restart: restartService } = useServiceStatus()

  // Version & update
  const [appVersion, setAppVersion] = useState('')
  const [checkingUpdate, setCheckingUpdate] = useState(false)
  const [updateResult, setUpdateResult] = useState<{
    available: boolean
    version?: string
    body?: string
  } | null>(null)
  const [updateDownloading, setUpdateDownloading] = useState(false)
  const [downloadProgress, setDownloadProgress] = useState(0)
  const [updateInstalled, setUpdateInstalled] = useState(false)

  // Import/Export
  const [exportingData, setExportingData] = useState(false)
  const [importingData, setImportingData] = useState(false)
  const [overwriteOnImport, setOverwriteOnImport] = useState(true)
  const [exportSelections, setExportSelections] = useState<string[]>([
    'providers',
    'usageLogs',
    'requestLogs',
  ])
  const [backupModalOpen, setBackupModalOpen] = useState(false)

  // System integration: launch-at-login + global shortcut
  const [launchAtLogin, setLaunchAtLogin] = useState(false)
  const [launchAtLoginLoading, setLaunchAtLoginLoading] = useState(false)
  const [shortcutCombo, setShortcutCombo] = useState('')
  const [recording, setRecording] = useState(false)

  // CLI tool install (v3.7.0)
  const [cliToolStatus, setCliToolStatus] = useState<CliToolStatus | null>(null)
  const [cliToolInstalling, setCliToolInstalling] = useState(false)

  const handleCliToolInstall = async () => {
    setCliToolInstalling(true)
    try {
      const status = await getApi().cliTool.install()
      setCliToolStatus(status)
      if (status.installed && status.current) {
        message.success(t('settings.cliToolInstallSuccess'))
      }
    } catch (error) {
      message.error(String(error))
    } finally {
      setCliToolInstalling(false)
    }
  }

  const handleCliToolUninstall = () => {
    Modal.confirm({
      title: t('settings.cliToolUninstallTitle'),
      content: t('settings.cliToolUninstallConfirm'),
      okText: t('settings.cliToolUninstall'),
      cancelText: t('common.cancel'),
      okButtonProps: { danger: true },
      onOk: async () => {
        setCliToolInstalling(true)
        try {
          const status = await getApi().cliTool.uninstall()
          setCliToolStatus(status)
          if (!status.installed) message.success(t('settings.cliToolUninstallSuccess'))
        } catch (error) {
          message.error(String(error))
        } finally {
          setCliToolInstalling(false)
        }
      },
    })
  }

  // Read-only settings and daemon/version status. Refreshing this never saves
  // and never restarts anything, so an unsaved edit stays in the draft.
  const loadSettings = useCallback(async () => {
    await fetchGlobalSettings()
    getApi().app.getVersion().then(setAppVersion)
    // Load launch-at-login + show-window-shortcut state in parallel with the
    // other settings so the toggles are populated by the time the page renders.
    Promise.all([
      getApi()
        .systemExt.autoLaunchIsEnabled()
        .catch(() => false),
      getApi()
        .systemExt.showWindowGetShortcut()
        .catch(() => ''),
    ]).then(([enabled, combo]) => {
      setLaunchAtLogin(enabled)
      setShortcutCombo(combo || '')
    })
    getApi()
      .cliTool.status()
      .then(setCliToolStatus)
      .catch(() => setCliToolStatus(null))
  }, [fetchGlobalSettings])

  useEffect(() => {
    void loadSettings()
  }, [loadSettings])

  usePageRefresh(loadSettings)

  const handleToggleLaunchAtLogin = async (checked: boolean) => {
    setLaunchAtLoginLoading(true)
    try {
      await getApi().systemExt.autoLaunchSetEnabled(checked)
      setLaunchAtLogin(checked)
    } catch {
      message.error(t('settings.launchAtLoginToggleFailed'))
      // Revert optimistic state on failure so the switch reflects reality.
      setLaunchAtLogin(!checked)
    } finally {
      setLaunchAtLoginLoading(false)
    }
  }

  // Normalize a DOM KeyboardEvent into the Tauri/accelerator combo string the
  // global-shortcut plugin expects, e.g. "Alt+Space", "CommandOrControl+Shift+P".
  // Returns null when the key press isn't a valid binding (no modifier, or a
  // bare modifier press).
  const formatCombo = (e: KeyboardEvent): string | null => {
    const mods: string[] = []
    if (e.metaKey) mods.push('Super')
    if (e.ctrlKey) mods.push('Control')
    if (e.altKey) mods.push('Alt')
    if (e.shiftKey) mods.push('Shift')
    if (mods.length === 0) return null

    // Ignore lone modifier presses — require a real key.
    if (['Meta', 'Control', 'Alt', 'Shift'].includes(e.key)) return null

    let keyName = e.key
    if (keyName === ' ') keyName = 'Space'
    else if (keyName.length === 1) keyName = keyName.toUpperCase()
    // Normalize macOS Cmd to the cross-platform alias so combos work on Win/Linux too.
    const normalizedMods = mods.map((m) => (m === 'Super' ? 'CommandOrControl' : m))
    // Deduplicate CommandOrControl if both Super+Control were somehow held.
    const uniqueMods = Array.from(new Set(normalizedMods))
    return [...uniqueMods, keyName].join('+')
  }

  const startRecording = () => {
    setRecording(true)
    // The capture happens via a window keydown listener installed below while
    // `recording` is true. ESC aborts without changing anything.
  }

  const commitCombo = async (combo: string) => {
    try {
      await getApi().systemExt.showWindowSetShortcut(combo)
      setShortcutCombo(combo)
    } catch {
      message.error(t('settings.shortcutUpdateFailed'))
    } finally {
      setRecording(false)
    }
  }

  // While recording, intercept every keypress at the window level so we can
  // capture combos the OS would otherwise swallow (e.g. Space).
  useEffect(() => {
    if (!recording) return
    const handler = (e: KeyboardEvent) => {
      e.preventDefault()
      e.stopPropagation()
      if (e.key === 'Escape') {
        setRecording(false)
        return
      }
      const combo = formatCombo(e)
      if (combo) {
        void commitCombo(combo)
      }
    }
    window.addEventListener('keydown', handler, true)
    return () => window.removeEventListener('keydown', handler, true)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recording])

  const languageOptions = [
    { value: 'en', label: 'English' },
    { value: 'zh', label: '中文' },
  ]

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true)
    setUpdateResult(null)
    setUpdateDownloading(false)
    setUpdateInstalled(false)
    setDownloadProgress(0)
    try {
      const result = await getApi().app.checkUpdate()
      if (result.available) {
        setUpdateResult(result)
      } else {
        message.success(t('settings.latestVersion'))
      }
    } catch {
      message.error(t('settings.checkFailed'))
    } finally {
      setCheckingUpdate(false)
    }
  }

  const handleDownloadAndInstall = async () => {
    setUpdateDownloading(true)
    setDownloadProgress(0)
    try {
      await getApi().app.downloadAndInstall((progress) => {
        if (progress.total > 0) {
          setDownloadProgress(Math.round((progress.downloaded / progress.total) * 100))
        }
      })
      setUpdateDownloading(false)
      setUpdateInstalled(true)
    } catch {
      setUpdateDownloading(false)
      message.error(t('settings.downloadFailed'))
    }
  }

  const handleRelaunch = async () => {
    await getApi().app.relaunch()
  }

  const handleExportData = async () => {
    if (exportingData) return
    if (exportSelections.length === 0) {
      message.warning(t('settings.exportSelectAtLeastOne') || '请至少选择一项导出内容')
      return
    }

    setExportingData(true)
    try {
      const { save } = await import('@tauri-apps/plugin-dialog')
      const today = new Date().toISOString().slice(0, 10)
      const path = (await save({
        defaultPath: `cc-use-backup-${today}.json`,
        filters: [{ name: 'JSON', extensions: ['json'] }],
      })) as string | null
      if (!path) return

      await getApi().importExport.exportToFile(path, {
        includeProviders: exportSelections.includes('providers'),
        includeApiKeys: exportSelections.includes('apiKeys'),
        includeUsageLogs: exportSelections.includes('usageLogs'),
        includeRequestLogs: exportSelections.includes('requestLogs'),
      })
      message.success(t('settings.exportSuccess') || '导出成功')
      setBackupModalOpen(false)
    } catch (e) {
      console.error('Export failed:', e)
      message.error(t('settings.exportFailed') || '导出失败')
    } finally {
      setExportingData(false)
    }
  }

  const handleImportData = async () => {
    if (importingData) return
    setImportingData(true)
    try {
      const { open } = await import('@tauri-apps/plugin-dialog')
      const selected = await open({
        multiple: false,
        directory: false,
        filters: [{ name: 'JSON', extensions: ['json'] }],
      })
      const path = (Array.isArray(selected) ? selected[0] : selected) as string | null
      if (!path) return

      const result = await getApi().importExport.importFromFile(path, {
        overwrite: overwriteOnImport,
      })

      message.success(
        `${t('settings.importSuccess') || '导入成功'}: ${t('providers.importedCount', { count: result.imported })}`,
      )

      if (result.errors?.length) {
        Modal.error({
          title: t('settings.importErrors') || '导入有部分失败',
          content: (
            <div style={{ maxHeight: 240, overflow: 'auto' }}>
              {result.errors.map((err, idx) => (
                <div key={idx} style={{ marginBottom: 6 }}>
                  <Text type='secondary'>{err}</Text>
                </div>
              ))}
            </div>
          ),
        })
      }

      // Reflect the imported data by re-reading the affected stores. This used
      // to reload the whole WebView, which discarded console history and any
      // in-progress edits on other pages.
      await reloadMigratedStores()
    } catch (e) {
      console.error('Import failed:', e)
      message.error(t('settings.importFailed') || '导入失败')
    } finally {
      setImportingData(false)
    }
  }

  const openBackupModal = () => {
    setBackupModalOpen(true)
  }

  const themeOptions = [
    { value: 'system', label: t('settings.themeSystem') },
    { value: 'light', label: t('settings.themeLight') },
    { value: 'dark', label: t('settings.themeDark') },
  ]

  const terminalOptions = [
    { value: 'iterm2', label: 'iTerm2' },
    { value: 'terminal', label: 'Terminal (macOS)' },
  ]

  return (
    <div className={styles.container}>
      {/* Header - Fixed */}
      <header className={styles.header}>
        <h2>{t('settings.title')}</h2>
        <p>{t('settings.subtitle')}</p>
      </header>

      {/* Content - Scrollable */}
      <div className={styles.content}>
        <SimpleBar className={styles.scrollContent} style={{ maxHeight: '100%' }}>
          <div className={styles.settingsSpace}>
            {/* Appearance & Language */}
            <section className={styles.section}>
              <div className={styles.settingGroup}>
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <GlobalOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.language')}</span>
                        <span className={styles.settingDesc}>{t('settings.languageDesc')}</span>
                      </div>
                    </div>
                    <Select
                      value={language}
                      onChange={setLanguage}
                      options={languageOptions}
                      style={{ width: 148 }}
                    />
                  </div>
                </div>

                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <BgColorsOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.theme')}</span>
                        <span className={styles.settingDesc}>{t('settings.themeDesc')}</span>
                      </div>
                    </div>
                    <Select
                      value={themeMode}
                      onChange={(value) => setThemeMode(value as ThemeMode)}
                      options={themeOptions}
                      style={{ width: 148 }}
                    />
                  </div>
                </div>
              </div>
            </section>

            {/* Global Config */}
            <section className={styles.section}>
              <span className={styles.sectionLabel}>{t('settings.globalConfig')}</span>
              <div className={styles.settingGroup}>
                {/* Local Proxy Service — merged status + port + restart in one row */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <CloudServerOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.proxyStatus')}</span>
                        <span className={styles.settingDesc}>{t('settings.proxyStatusDesc')}</span>
                      </div>
                    </div>
                    <Space size={10} wrap>
                      <Space size={6}>
                        <Text style={{ fontSize: 12 }}>{t('settings.daemonEnabled')}</Text>
                        <Tooltip title={t('settings.daemonEnabledDesc')}>
                          <InfoCircleOutlined style={{ color: token.colorTextTertiary }} />
                        </Tooltip>
                        <Switch
                          checked={globalSettings.daemonEnabled}
                          onChange={(checked) => updateGlobalSettings({ daemonEnabled: checked })}
                          size='small'
                        />
                      </Space>
                      <Tag color={proxyStatus.isRunning ? 'success' : 'default'}>
                        {proxyStatus.isRunning
                          ? t('dashboard.proxyRunning') || '运行中'
                          : t('dashboard.proxyStopped') || '已停止'}
                      </Tag>
                      <InputNumber
                        value={globalSettings.proxyPort}
                        onChange={(value) => value && updateGlobalSettings({ proxyPort: value })}
                        min={1024}
                        max={65535}
                        prefix=':'
                        style={{ width: 104 }}
                      />
                      <Button
                        size='small'
                        icon={<SyncOutlined />}
                        onClick={restartService}
                        loading={proxyLoading}
                      >
                        {t('settings.proxyRestart')}
                      </Button>
                    </Space>
                  </div>
                </div>

                {/* Close to Tray */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <MinusCircleOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.closeToTray')}</span>
                        <span className={styles.settingDesc}>{t('settings.closeToTrayDesc')}</span>
                      </div>
                    </div>
                    <Switch size='small' checked disabled />
                  </div>
                </div>

                {/* Launch at login */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <PoweroffOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.launchAtLogin')}</span>
                        <span className={styles.settingDesc}>{t('settings.launchAtLoginDesc')}</span>
                      </div>
                    </div>
                    <Switch
                      size='small'
                      checked={launchAtLogin}
                      loading={launchAtLoginLoading}
                      onChange={handleToggleLaunchAtLogin}
                    />
                  </div>
                </div>

                {/* Show-window global shortcut */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <ThunderboltOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>
                          {t('settings.showWindowShortcut')}
                        </span>
                        <span className={styles.settingDesc}>
                          {t('settings.showWindowShortcutDesc')}
                        </span>
                      </div>
                    </div>
                    <Space size={6}>
                      <Input
                        readOnly
                        value={recording ? t('settings.recording') : shortcutCombo}
                        placeholder={t('settings.showWindowShortcutPlaceholder')}
                        style={{ width: 168 }}
                      />
                      {shortcutCombo && !recording && (
                        <Button size='small' onClick={() => void commitCombo('')}>
                          {t('settings.shortcutClear')}
                        </Button>
                      )}
                      <Button
                        size='small'
                        type={recording ? 'default' : 'primary'}
                        danger={recording}
                        onClick={() => (recording ? setRecording(false) : startRecording())}
                      >
                        {recording ? t('settings.recordCancel') : t('settings.recordShortcut')}
                      </Button>
                    </Space>
                  </div>
                  {recording && (
                    <div className={styles.settingSubNote}>
                      <Text type='secondary' style={{ fontSize: 12 }}>
                        {t('settings.recordHint')}
                      </Text>
                    </div>
                  )}
                </div>

                {/* Default Terminal */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <CodeOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.defaultTerminal')}</span>
                        <span className={styles.settingDesc}>
                          {t('settings.defaultTerminalDesc')}
                        </span>
                      </div>
                    </div>
                    <Select
                      value={globalSettings.defaultTerminalType}
                      onChange={(value) => updateGlobalSettings({ defaultTerminalType: value })}
                      options={terminalOptions}
                      style={{ width: 148 }}
                    />
                  </div>
                </div>

                {/* CLI tool install (v3.7.0) */}
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <CodeOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>{t('settings.cliTool')}</span>
                        <span className={styles.settingDesc}>{t('settings.cliToolDesc')}</span>
                      </div>
                    </div>
                    <Space size={6}>
                      {cliToolStatus?.installed && cliToolStatus.current && (
                        <Tag color='success'>{t('settings.cliToolInstalled')}</Tag>
                      )}
                      {cliToolStatus?.installed && !cliToolStatus.current && (
                        <Tag color='warning'>{t('settings.cliToolOutdated')}</Tag>
                      )}
                      {(!cliToolStatus?.installed || !cliToolStatus.current) && (
                        <Button
                          size='small'
                          type='primary'
                          loading={cliToolInstalling}
                          disabled={!cliToolStatus?.available}
                          onClick={() => void handleCliToolInstall()}
                        >
                          {cliToolStatus?.installed
                            ? t('settings.cliToolUpdate')
                            : t('settings.cliToolInstall')}
                        </Button>
                      )}
                      {cliToolStatus?.installed && cliToolStatus.managed && (
                        <Button
                          size='small'
                          danger
                          disabled={cliToolInstalling}
                          onClick={handleCliToolUninstall}
                        >
                          {t('settings.cliToolUninstall')}
                        </Button>
                      )}
                    </Space>
                  </div>
                  {cliToolStatus?.installed && cliToolStatus.current && (
                    <div className={styles.settingSubNote}>
                      <Text type='secondary' style={{ fontSize: 12 }}>
                        {t('settings.cliToolHint')}
                      </Text>
                    </div>
                  )}
                </div>
              </div>
            </section>

            {/* Data Backup */}
            <section className={styles.section}>
              <span className={styles.sectionLabel}>
                {t('settings.dataBackup') || '数据导入/导出'}
              </span>
              <div className={styles.settingGroup}>
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <DownloadOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>
                          {t('settings.dataBackup') || '数据导入/导出'}
                        </span>
                        <span className={styles.settingDesc}>
                          {t('settings.dataBackupDesc') ||
                            '导出/导入供应商与使用记录；API Key 默认不导出'}
                        </span>
                      </div>
                    </div>
                    <Button
                      size='small'
                      icon={<DownloadOutlined />}
                      loading={exportingData}
                      onClick={openBackupModal}
                    >
                      {t('settings.dataBackup') || '数据导入/导出'}
                    </Button>
                  </div>
                </div>
              </div>
            </section>

            <Modal
              title={t('settings.dataBackup') || '数据导入/导出'}
              open={backupModalOpen}
              onCancel={() => setBackupModalOpen(false)}
              footer={null}
              destroyOnHidden
            >
              <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
                <div>
                  <Text strong>{t('settings.exportData') || '导出'}</Text>
                  <div style={{ marginTop: 8 }}>
                    <Text type='secondary' style={{ fontSize: 12 }}>
                      {t('settings.exportInclude') || '导出内容'}
                    </Text>
                    <div style={{ marginTop: 6 }}>
                      <Checkbox.Group
                        value={exportSelections}
                        onChange={(values) => {
                          const next = values as string[]
                          setExportSelections(
                            next.includes('providers')
                              ? next
                              : next.filter((value) => value !== 'apiKeys'),
                          )
                        }}
                        options={[
                          {
                            label: t('settings.exportOptionProvidersKeys') || '供应商',
                            value: 'providers',
                          },
                          {
                            label: t('settings.exportOptionApiKeys') || '包含凭据（明文）',
                            value: 'apiKeys',
                            disabled: !exportSelections.includes('providers'),
                          },
                          {
                            label: t('settings.exportOptionUsageLogs') || '使用记录',
                            value: 'usageLogs',
                          },
                          {
                            label: t('settings.exportOptionRequestLogs') || '请求记录',
                            value: 'requestLogs',
                          },
                        ]}
                      />
                    </div>
                    {exportSelections.includes('apiKeys') && (
                      <Alert
                        style={{ marginTop: 10 }}
                        type='warning'
                        showIcon
                        message={
                          t('settings.exportApiKeysWarning') ||
                          '备份文件将包含明文 API Key 与认证请求头，请仅保存到可信位置。'
                        }
                      />
                    )}
                  </div>
                  <div style={{ marginTop: 12, textAlign: 'right' }}>
                    <Button
                      icon={<DownloadOutlined />}
                      loading={exportingData}
                      onClick={handleExportData}
                    >
                      {t('settings.exportData') || '导出'}
                    </Button>
                  </div>
                </div>

                <Divider style={{ margin: '4px 0' }} />

                <div>
                  <Text strong>{t('settings.importData') || '导入'}</Text>
                  <div style={{ marginTop: 10 }}>
                    <Space size={8}>
                      <Text type='secondary' style={{ fontSize: 12 }}>
                        {t('settings.overwriteOnImport') || '导入时覆盖同名供应商'}
                      </Text>
                      <Switch
                        checked={overwriteOnImport}
                        onChange={setOverwriteOnImport}
                        size='small'
                      />
                    </Space>
                    <Text type='secondary' style={{ fontSize: 12, display: 'block', marginTop: 6 }}>
                      {t('settings.overwriteOnImportHelp') ||
                        '关闭后：遇到同名供应商将跳过导入（含其密钥）'}
                    </Text>
                  </div>
                  <div style={{ marginTop: 12, textAlign: 'right' }}>
                    <Button
                      type='default'
                      icon={<UploadOutlined />}
                      loading={importingData}
                      onClick={handleImportData}
                    >
                      {t('settings.importData') || '导入'}
                    </Button>
                  </div>
                </div>
              </div>
            </Modal>

            {/* About / Version */}
            <section className={styles.section}>
              <span className={styles.sectionLabel}>{t('settings.about')}</span>
              <div className={styles.settingGroup}>
                <div className={styles.settingItem}>
                  <div className={styles.settingRow}>
                    <div className={styles.settingMeta}>
                      <div className={styles.iconBox}>
                        <InfoCircleOutlined className={styles.settingIcon} />
                      </div>
                      <div className={styles.settingTexts}>
                        <span className={styles.settingTitle}>
                          CC Use {appVersion ? `v${appVersion}` : ''}
                        </span>
                        <span className={styles.settingDesc}>
                          {t('settings.version')}: {appVersion || '-'}
                        </span>
                      </div>
                    </div>
                    <Button
                      size='small'
                      icon={<SyncOutlined spin={checkingUpdate} />}
                      loading={checkingUpdate}
                      onClick={handleCheckUpdate}
                    >
                      {checkingUpdate ? t('settings.checking') : t('settings.checkUpdate')}
                    </Button>
                  </div>

                  {/* Update available */}
                  {updateResult && (
                    <div
                      style={{
                        marginTop: 12,
                        padding: '12px 14px',
                        background: 'var(--surface-sunken)',
                        border: '1px solid var(--border-subtle)',
                        borderRadius: 8,
                      }}
                    >
                      <Text strong style={{ fontSize: 13 }}>
                        {t('settings.newVersionDesc', { version: updateResult.version })}
                      </Text>

                      {updateResult.body && (
                        <div
                          style={{
                            maxHeight: 150,
                            overflow: 'auto',
                            padding: '8px 12px',
                            marginTop: 8,
                            background: token.colorBgContainer,
                            borderRadius: 6,
                            fontSize: 12.5,
                          }}
                        >
                          <ReactMarkdown
                            remarkPlugins={[remarkGfm]}
                            components={markdownComponents}
                          >
                            {updateResult.body}
                          </ReactMarkdown>
                        </div>
                      )}

                      {/* Download progress */}
                      {updateDownloading && (
                        <div style={{ marginTop: 12 }}>
                          <Progress percent={downloadProgress} size='small' status='active' />
                        </div>
                      )}

                      {/* Action buttons */}
                      <div style={{ marginTop: 12, display: 'flex', gap: 8 }}>
                        {!updateDownloading && !updateInstalled && (
                          <Button
                            size='small'
                            type='primary'
                            icon={<DownloadOutlined />}
                            onClick={handleDownloadAndInstall}
                          >
                            {t('settings.installAndRestart')}
                          </Button>
                        )}

                        {updateInstalled && (
                          <Button size='small' type='primary' onClick={handleRelaunch}>
                            {t('settings.restartToUpdate')}
                          </Button>
                        )}
                      </div>
                    </div>
                  )}
                </div>
              </div>
            </section>
          </div>
        </SimpleBar>
      </div>
    </div>
  )
}
