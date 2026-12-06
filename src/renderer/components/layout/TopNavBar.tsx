import { Link, useLocation } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import ServiceStatusPill from './ServiceStatusPill'
import appLogo from '../../assets/icon.svg'
import styles from './WorkspaceLayout.module.css'

interface TopNavBarProps {
  onOpenCommandPalette: () => void
}

function isNavActive(itemId: string, pathname: string): boolean {
  if (itemId === 'home') return pathname === '/'
  if (itemId === 'clients') {
    return pathname.startsWith('/clients/') || pathname === '/gateway'
  }
  if (itemId === 'keys') return pathname === '/keys'
  if (itemId === 'activity') return pathname === '/stats' || pathname === '/console'
  if (itemId === 'settings') return pathname === '/settings'
  return false
}

export default function TopNavBar({ onOpenCommandPalette }: TopNavBarProps) {
  const { t } = useTranslation()
  const { pathname } = useLocation()

  const navItems = [
    { id: 'home', path: '/', label: t('workspace.home') },
    { id: 'clients', path: '/clients/claude-code', label: t('workspace.clients') },
    { id: 'keys', path: '/keys', label: t('workspace.providersShort') },
    { id: 'activity', path: '/stats', label: t('workspace.activityTitle') },
    { id: 'settings', path: '/settings', label: t('common.settings') },
  ]

  return (
    <header className={styles.topBar} data-tauri-drag-region>
      <div className={styles.topBarLeft} data-tauri-drag-region>
        <Link
          to='/'
          className={styles.brandLink}
          data-tauri-drag-region='false'
          aria-label='cc-use'
        >
          <img className={styles.brandMark} src={appLogo} alt='' />
          <span className={styles.brandName}>cc-use</span>
        </Link>
      </div>

      <nav className={styles.topNav} aria-label={t('workspace.navigation')}>
        {navItems.map((item) => {
          const active = isNavActive(item.id, pathname)
          return (
            <Link
              key={item.id}
              to={item.path}
              className={styles.topNavItem}
              data-tauri-drag-region='false'
              aria-current={active ? 'page' : undefined}
            >
              {item.label}
            </Link>
          )
        })}
      </nav>

      <div className={styles.topBarRight}>
        <button
          type='button'
          className={styles.cmdButton}
          onClick={onOpenCommandPalette}
          title={t('workspace.openCommandPalette')}
          aria-label={t('workspace.openCommandPalette')}
          data-tauri-drag-region='false'
        >
          <span className={styles.cmdShortcut}>⌘K</span>
        </button>
        <ServiceStatusPill />
      </div>
    </header>
  )
}
