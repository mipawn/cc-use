import { useCallback, useEffect, useRef, useState } from 'react'
import { Popover, Tooltip, theme } from 'antd'
import { Link, useNavigate } from 'react-router-dom'
import { ArrowRightOutlined, LeftOutlined, RightOutlined } from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import SimpleBar from 'simplebar-react'
import { getApi } from '../api'
import UsageHeatmap from '../components/dashboard/UsageHeatmap'
import ClientIcon from '../components/common/ClientIcon'
import { usePageRefresh } from '../hooks/usePageRefresh'
import type {
  ClientKind,
  ClientProfile,
  DesktopConnectionState,
  ManagedInstance,
  Provider,
  UsageOverview,
} from '@shared/types'
import { formatExactTokenCount, formatTokenCount } from '../utils/formatTokens'
import { buildStatisticsUrl } from '../utils/observationContext'
import styles from './Dashboard.module.css'

interface WorkspaceSummary {
  profiles: ClientProfile[]
  instances: ManagedInstance[]
  codexState: DesktopConnectionState | null
  claudeDesktopState: DesktopConnectionState | null
  providers: Provider[]
}

const EMPTY_SUMMARY: WorkspaceSummary = {
  profiles: [],
  instances: [],
  codexState: null,
  claudeDesktopState: null,
  providers: [],
}

export default function Dashboard() {
  const { t, i18n } = useTranslation()
  const { token } = theme.useToken()

  const navigate = useNavigate()
  const revision = useRef(0)
  const mountedRef = useRef(true)
  const today = new Date().toLocaleDateString('sv-SE')
  const todayUsage = buildStatisticsUrl({
    timeRange: `custom:${today}:${today}`,
    filter: { population: 'with_usage' },
    page: 1,
    pageSize: 10,
  })
  const todayFailures = buildStatisticsUrl({
    timeRange: `custom:${today}:${today}`,
    filter: { population: 'all', outcome: 'failed' },
    page: 1,
    pageSize: 10,
  })
  const currentYear = new Date().getFullYear()
  const [overview, setOverview] = useState<UsageOverview | null>(null)
  const [overviewFailed, setOverviewFailed] = useState(false)
  const [summary, setSummary] = useState<WorkspaceSummary>(EMPTY_SUMMARY)
  const [calYear, setCalYear] = useState(() => new Date().getFullYear())
  const [yearPickerOpen, setYearPickerOpen] = useState(false)
  const language = i18n.resolvedLanguage || i18n.language

  const fetchOverview = useCallback(async () => {
    const request = ++revision.current
    try {
      const data = await getApi().requestLog.getOverview()
      if (mountedRef.current && request === revision.current) {
        setOverview(data)
        setOverviewFailed(false)
      }
    } catch (error) {
      if (mountedRef.current && request === revision.current) {
        console.error('Failed to fetch usage overview:', error)
        setOverviewFailed(true)
      }
    }
  }, [])

  const fetchWorkspaceSummary = useCallback(async () => {
    const api = getApi()
    const [profilesRes, instancesRes, codexRes, desktopRes, providersRes] = await Promise.allSettled([
      api.clientProfile?.list ? api.clientProfile.list() : Promise.resolve([]),
      api.managedInstances?.list ? api.managedInstances.list() : Promise.resolve([]),
      api.desktopConnection?.state ? api.desktopConnection.state('codex') : Promise.resolve(null),
      api.desktopConnection?.state
        ? api.desktopConnection.state('claude_desktop')
        : Promise.resolve(null),
      api.provider?.list ? api.provider.list() : Promise.resolve([]),
    ])

    if (!mountedRef.current) return

    setSummary({
      profiles: profilesRes.status === 'fulfilled' && Array.isArray(profilesRes.value) ? profilesRes.value : [],
      instances:
        instancesRes.status === 'fulfilled' && Array.isArray(instancesRes.value)
          ? instancesRes.value
          : [],
      codexState: codexRes.status === 'fulfilled' ? codexRes.value : null,
      claudeDesktopState: desktopRes.status === 'fulfilled' ? desktopRes.value : null,
      providers:
        providersRes.status === 'fulfilled' && Array.isArray(providersRes.value)
          ? providersRes.value
          : [],
    })
  }, [])

  useEffect(() => {
    mountedRef.current = true
    void fetchOverview()
    void fetchWorkspaceSummary()
    return () => {
      mountedRef.current = false
    }
  }, [fetchOverview, fetchWorkspaceSummary])

  // Reconciliation is best-effort catch-up, never a gate on rendering: opening
  // the page asks the backend to scan now, and a missed FSEvent that commits
  // later re-reads the overview through the `usage:antigravityUpdated` event.
  const syncAntigravity = useCallback(async () => {
    try {
      await getApi().requestLog.syncAntigravity()
    } catch {
      // The overview read stays authoritative when catch-up fails.
    }
  }, [])

  useEffect(() => {
    // Subscribe before asking for the catch-up scan: a scan that commits while
    // the request is in flight emits `usage:antigravityUpdated`, and an early
    // emit must not be missed. The scan itself stays strictly non-blocking.
    const dispose = getApi().requestLog.onAntigravityUpdated(() => {
      void fetchOverview()
    })
    void syncAntigravity()
    return dispose
  }, [fetchOverview, syncAntigravity])

  usePageRefresh(async () => {
    await syncAntigravity()
    await Promise.all([fetchOverview(), fetchWorkspaceSummary()])
  })

  const yearList = Array.from({ length: 6 }, (_, i) => currentYear - i)

  const renderTokenValue = (value: number) => (
    <Tooltip title={formatExactTokenCount(value, language)}>
      <span>{formatTokenCount(value, language)}</span>
    </Tooltip>
  )

  const buildCliCardMeta = (kind: 'claude_code' | 'grok') => {
    const kindProfiles = summary.profiles.filter((item) => item.clientKind === kind)
    const defaultProfile = kindProfiles.find((item) => item.isDefault) ?? kindProfiles[0]
    const runningCount = summary.instances.filter(
      (item) => item.cliType === kind && item.status === 'running',
    ).length

    const statusLine =
      runningCount > 0
        ? t('workspace.runningInstancesCount', { count: runningCount })
        : t('workspace.profilesCount', { count: kindProfiles.length })

    const routeLine = defaultProfile
      ? t('workspace.defaultProfileLabel', { name: defaultProfile.name })
      : t('workspace.noDefaultProfile')

    return {
      isActive: runningCount > 0,
      statusLine,
      routeLine,
    }
  }

  const buildDesktopCardMeta = (connState: DesktopConnectionState | null) => {
    const status = connState?.status ?? 'unknown'
    const isActive = status === 'taken_over'
    const route = connState?.route
    const providerName = route
      ? summary.providers.find((item) => item.id === route.providerId)?.name
      : undefined
    const profileName = route?.profileId
      ? summary.profiles.find((item) => item.id === route.profileId)?.name
      : undefined

    const routeLine = route
      ? [profileName, providerName].filter(Boolean).join(' · ') || t('desktopAccess.currentRoute')
      : t(status === 'official' ? 'desktopAccess.officialRoute' : 'desktopAccess.noRoute')

    return {
      isActive,
      statusLine: t(`desktopAccess.status.${status}`),
      routeLine,
    }
  }

  const claudeMeta = buildCliCardMeta('claude_code')
  const grokMeta = buildCliCardMeta('grok')
  const codexMeta = buildDesktopCardMeta(summary.codexState)
  const desktopMeta = buildDesktopCardMeta(summary.claudeDesktopState)

  const workspaceCards: {
    kind: ClientKind
    path: string
    name: string
    badge: string
    isActive: boolean
    statusLine: string
    routeLine: string
  }[] = [
    {
      kind: 'claude_code',
      path: '/clients/claude-code',
      name: t('clients.claudeCode'),
      badge: t('workspace.cliBadge'),
      ...claudeMeta,
    },
    {
      kind: 'grok',
      path: '/clients/grok',
      name: t('clients.grokBuild'),
      badge: t('workspace.cliBadge'),
      ...grokMeta,
    },
    {
      kind: 'codex',
      path: '/clients/codex',
      name: t('clients.codexDesktop'),
      badge: t('workspace.desktopBadge'),
      ...codexMeta,
    },
    {
      kind: 'claude_desktop',
      path: '/clients/claude-desktop',
      name: t('clients.claudeDesktop'),
      badge: t('workspace.desktopBadge'),
      ...desktopMeta,
    },
  ]

  const failureCount = overview?.todayFailedRequests ?? 0

  return (
    <div className={styles.container}>
      <SimpleBar className={styles.scrollContent} style={{ maxHeight: '100%' }}>
        <div className={styles.pageInner}>
          {/* 上半屏唯一视觉主角：一体化今日用量 + 年度活动热力图主卡 */}
          <section className={styles.heroCard} aria-labelledby='today-overview-title'>
            <div className={styles.heroBand}>
              <div className={styles.heroLeft}>
                <div className={styles.heroStatusRow}>
                  <span className={styles.activeBadge}>
                    <span className={styles.activeDot} />
                    {t('workspace.todayActive')}
                  </span>
                  <h2 id='today-overview-title' className={styles.heroTitle}>
                    {t('workspace.todayOverview')}
                  </h2>
                  <span className={styles.heroSubtitle}>{t('workspace.overviewSubtitle')}</span>
                </div>

                {overviewFailed && (
                  <div className={styles.loadError}>
                    {t('workspace.overviewUnavailable')}
                    <button type='button' onClick={() => void fetchOverview()}>
                      {t('common.retry')}
                    </button>
                  </div>
                )}

                <div className={styles.heroMetricsRow}>
                  <Link to={todayUsage} className={styles.primaryMetricLink}>
                    <span className={styles.primaryMetricLabel}>{t('dashboard.todayTokens')}</span>
                    <span className={styles.primaryMetricValue}>
                      {overview && !overviewFailed ? renderTokenValue(overview.todayTokens) : '—'}
                    </span>
                  </Link>

                  <div className={styles.secondaryMetrics}>
                    <Link to={todayUsage} className={styles.metricChip}>
                      <span className={styles.metricChipLabel}>{t('dashboard.todayRequests')}</span>
                      <span className={styles.metricChipValue}>
                        {overviewFailed ? '—' : (overview?.todayRequests ?? '—')}
                      </span>
                    </Link>

                    <Link to={todayFailures} className={styles.metricChip}>
                      <span className={styles.metricChipLabel}>{t('dashboard.todayFailures')}</span>
                      <span
                        className={styles.metricChipValue}
                        style={{
                          color: !overviewFailed && failureCount > 0 ? token.colorError : undefined,
                        }}
                      >
                        {overviewFailed ? '—' : (overview?.todayFailedRequests ?? '—')}
                      </span>
                    </Link>

                    <Link to={todayUsage} className={styles.viewStatsLink}>
                      <span>{t('workspace.viewStatistics')}</span>
                      <ArrowRightOutlined style={{ fontSize: 11 }} />
                    </Link>
                  </div>
                </div>
              </div>

              <div className={styles.heroRight}>
                <div className={styles.calendarNav}>
                  <button
                    type='button'
                    className={styles.calendarNavButton}
                    aria-label={t('workspace.previousYear')}
                    onClick={() => setCalYear((y) => y - 1)}
                  >
                    <LeftOutlined style={{ fontSize: 10 }} />
                  </button>
                  <Popover
                    trigger='click'
                    open={yearPickerOpen}
                    onOpenChange={setYearPickerOpen}
                    content={
                      <div className={styles.pickerContainer}>
                        <div className={styles.pickerGrid}>
                          {yearList.map((y) => (
                            <button
                              type='button'
                              key={y}
                              className={`${styles.pickerButton} ${calYear === y ? styles.pickerButtonActive : ''}`}
                              onClick={() => {
                                setCalYear(y)
                                setYearPickerOpen(false)
                              }}
                            >
                              {y}
                            </button>
                          ))}
                        </div>
                      </div>
                    }
                  >
                    <button type='button' className={styles.calendarLabelButton}>
                      {String(calYear)}
                    </button>
                  </Popover>
                  <button
                    type='button'
                    className={styles.calendarNavButton}
                    aria-label={t('workspace.nextYear')}
                    onClick={() => setCalYear((y) => y + 1)}
                    disabled={calYear >= currentYear}
                  >
                    <RightOutlined style={{ fontSize: 10 }} />
                  </button>
                </div>
              </div>
            </div>

            <div className={styles.heatmapBody}>
              <UsageHeatmap
                year={calYear}
                onDateSelect={(date) =>
                  navigate(
                    buildStatisticsUrl({
                      timeRange: `custom:${date}:${date}`,
                      filter: { population: 'with_usage' },
                      page: 1,
                      pageSize: 10,
                    }),
                  )
                }
              />
            </div>
          </section>

          {/* 下半屏轻量辅助入口：4 列紧凑客户端工作区（真实区分 CLI 与桌面接管） */}
          <section className={styles.workspacesSection} aria-label={t('workspace.clientWorkspaces')}>
            <div className={styles.sectionHeading}>
              <h3>{t('workspace.clientWorkspaces')}</h3>
              <div className={styles.sectionLinks}>
                <Link to='/gateway' className={styles.mutedLink}>
                  {t('clients.apiGateway')} →
                </Link>
                <Link to='/keys' className={styles.accentLink}>
                  {t('clients.providersAndKeys')} →
                </Link>
              </div>
            </div>

            <div className={styles.workspaceGrid}>
              {workspaceCards.map((card) => (
                <Link key={card.kind} to={card.path} className={styles.workspaceCard}>
                  <div className={styles.workspaceCardTop}>
                    <span className={styles.workspaceIcon}>
                      <ClientIcon kind={card.kind} size={18} />
                    </span>
                    <span className={styles.workspaceBadge}>{card.badge}</span>
                  </div>

                  <div className={styles.workspaceCardMid}>
                    <div className={styles.workspaceNameRow}>
                      <span className={styles.workspaceName}>{card.name}</span>
                      <span
                        className={`${styles.workspaceDot} ${card.isActive ? styles.workspaceDotOn : ''}`}
                      />
                    </div>
                    <span className={styles.workspaceStatus}>{card.statusLine}</span>
                  </div>

                  <div className={styles.workspaceCardFoot}>
                    <span className={styles.workspaceRoute}>{card.routeLine}</span>
                    <ArrowRightOutlined className={styles.workspaceArrow} />
                  </div>
                </Link>
              ))}
            </div>
          </section>
        </div>
      </SimpleBar>
    </div>
  )
}
