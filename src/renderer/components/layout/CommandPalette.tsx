import { useEffect, useMemo, useRef, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import {
  ApiOutlined,
  BarChartOutlined,
  ConsoleSqlOutlined,
  HomeOutlined,
  KeyOutlined,
  SearchOutlined,
  SettingOutlined,
} from '@ant-design/icons'
import { useProviderStore } from '../../stores/providerStore'
import ClientIcon from '../common/ClientIcon'
import styles from './CommandPalette.module.css'

interface CommandItem {
  id: string
  title: string
  subtitle: string
  destination: string
  icon: React.ReactNode
}

const MAX_VISIBLE_ITEMS = 12

export default function CommandPalette({
  open,
  onClose,
}: {
  open: boolean
  onClose: () => void
}) {
  const { t } = useTranslation()
  const navigate = useNavigate()
  const providers = useProviderStore((s) => s.providers)
  const fetchProviders = useProviderStore((s) => s.fetchProviders)

  const [query, setQuery] = useState('')
  const [activeIndex, setActiveIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)
  const previousFocusRef = useRef<HTMLElement | null>(null)

  const items = useMemo<CommandItem[]>(() => {
    const baseItems: CommandItem[] = [
      {
        id: 'nav-home',
        title: t('workspace.home'),
        subtitle: t('workspace.overviewSubtitle'),
        destination: '/',
        icon: <HomeOutlined />,
      },
      {
        id: 'nav-claude-code',
        title: t('clients.claudeCode'),
        subtitle: t('workspace.claudeCodeDescription'),
        destination: '/clients/claude-code',
        icon: <ClientIcon kind='claude_code' size={15} />,
      },
      {
        id: 'nav-codex',
        title: t('clients.codexDesktop'),
        subtitle: t('workspace.codexDescription'),
        destination: '/clients/codex',
        icon: <ClientIcon kind='codex' size={15} />,
      },
      {
        id: 'nav-claude-desktop',
        title: t('clients.claudeDesktop'),
        subtitle: t('workspace.desktopDescription'),
        destination: '/clients/claude-desktop',
        icon: <ClientIcon kind='claude_desktop' size={15} />,
      },
      {
        id: 'nav-grok',
        title: t('clients.grokBuild'),
        subtitle: t('workspace.grokDescription'),
        destination: '/clients/grok',
        icon: <ClientIcon kind='grok' size={15} />,
      },
      {
        id: 'nav-gateway',
        title: t('clients.apiGateway'),
        subtitle: t('gateway.subtitle'),
        destination: '/gateway',
        icon: <ApiOutlined />,
      },
      {
        id: 'nav-keys',
        title: t('clients.providersAndKeys'),
        subtitle: t('keysWorkspace.subtitle'),
        destination: '/keys',
        icon: <KeyOutlined />,
      },
      {
        id: 'nav-stats',
        title: t('statistics.title'),
        subtitle: t('statistics.subtitle'),
        destination: '/stats',
        icon: <BarChartOutlined />,
      },
      {
        id: 'nav-console',
        title: t('console.title'),
        subtitle: t('console.subtitle'),
        destination: '/console',
        icon: <ConsoleSqlOutlined />,
      },
      {
        id: 'nav-settings',
        title: t('common.settings'),
        subtitle: t('settings.subtitle'),
        destination: '/settings',
        icon: <SettingOutlined />,
      },
    ]

    const providerItems: CommandItem[] = providers.map((provider) => ({
      id: `provider-${provider.id}`,
      title: provider.name,
      subtitle: `${t('workspace.providersShort')} · ${provider.baseUrl}`,
      destination: `/keys?provider=${encodeURIComponent(provider.id)}`,
      icon: <KeyOutlined />,
    }))

    return [...baseItems, ...providerItems]
  }, [providers, t])

  const visibleItems = useMemo(() => {
    const keyword = query.trim().toLowerCase()
    const filtered = keyword
      ? items.filter(
          (item) =>
            item.title.toLowerCase().includes(keyword) ||
            item.subtitle.toLowerCase().includes(keyword),
        )
      : items
    return filtered.slice(0, MAX_VISIBLE_ITEMS)
  }, [items, query])

  const clampedIndex = visibleItems.length === 0 ? -1 : Math.min(activeIndex, visibleItems.length - 1)

  useEffect(() => {
    if (!open) return
    previousFocusRef.current = document.activeElement as HTMLElement | null
    setQuery('')
    setActiveIndex(0)
    if (useProviderStore.getState().providers.length === 0) {
      void fetchProviders().catch(() => {})
    }
    const timer = window.setTimeout(() => inputRef.current?.focus(), 20)
    return () => {
      window.clearTimeout(timer)
      previousFocusRef.current?.focus()
      previousFocusRef.current = null
    }
  }, [open, fetchProviders])

  useEffect(() => {
    if (!open) return
    const onEscape = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        onClose()
      }
    }
    window.addEventListener('keydown', onEscape)
    return () => window.removeEventListener('keydown', onEscape)
  }, [open, onClose])

  const handleSelect = (item: CommandItem) => {
    navigate(item.destination)
    onClose()
  }

  const handleKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      if (visibleItems.length > 0) {
        setActiveIndex((prev) => (prev + 1) % visibleItems.length)
      }
      return
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault()
      if (visibleItems.length > 0) {
        setActiveIndex((prev) => (prev - 1 + visibleItems.length) % visibleItems.length)
      }
      return
    }
    if (e.key === 'Enter' && !e.nativeEvent.isComposing && clampedIndex >= 0) {
      e.preventDefault()
      handleSelect(visibleItems[clampedIndex])
    }
  }

  if (!open) return null

  return (
    <div className={styles.backdrop} role='presentation' onClick={onClose}>
      <div
        className={styles.dialog}
        role='dialog'
        aria-modal='true'
        aria-label={t('workspace.openCommandPalette')}
        onClick={(e) => e.stopPropagation()}
      >
        <div className={styles.searchRow}>
          <SearchOutlined className={styles.searchIcon} />
          <input
            ref={inputRef}
            type='text'
            className={styles.input}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value)
              setActiveIndex(0)
            }}
            onKeyDown={handleKeyDown}
            placeholder={t('workspace.commandPlaceholder')}
          />
          <button type='button' className={styles.escBadge} onClick={onClose}>
            ESC
          </button>
        </div>

        <div className={styles.list}>
          {visibleItems.length === 0 ? (
            <div className={styles.empty}>{t('workspace.commandEmpty')}</div>
          ) : (
            visibleItems.map((item, idx) => (
              <button
                key={item.id}
                type='button'
                className={`${styles.item} ${idx === clampedIndex ? styles.itemActive : ''}`}
                onMouseEnter={() => setActiveIndex(idx)}
                onClick={() => handleSelect(item)}
              >
                <span className={styles.itemIcon}>{item.icon}</span>
                <span className={styles.itemBody}>
                  <span className={styles.itemTitle}>{item.title}</span>
                  <span className={styles.itemSubtitle}>{item.subtitle}</span>
                </span>
                <span className={styles.enterHint}>↵</span>
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  )
}
