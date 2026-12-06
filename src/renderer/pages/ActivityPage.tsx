import { Link, Outlet, useLocation } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import styles from './ActivityPage.module.css'

export default function ActivityPage() {
  const { t } = useTranslation()
  const { pathname } = useLocation()
  const title = pathname === '/console' ? 'console.title' : 'statistics.title'
  const subtitle = pathname === '/console' ? 'console.subtitle' : 'statistics.subtitle'

  return (
    <div className={styles.container}>
      <header className={styles.header}>
        <div className={styles.identity}>
          <h2>{t(title)}</h2>
          <p>{t(subtitle)}</p>
        </div>

        <nav className={styles.viewSwitch} aria-label={t('workspace.activityTitle')}>
          <Link
            to='/stats'
            className={styles.viewTab}
            aria-current={pathname === '/stats' ? 'page' : undefined}
          >
            {t('statistics.title')}
          </Link>
          <Link
            to='/console'
            className={styles.viewTab}
            aria-current={pathname === '/console' ? 'page' : undefined}
          >
            {t('workspace.liveConsole')}
          </Link>
        </nav>
      </header>
      <div className={styles.content}>
        <Outlet />
      </div>
    </div>
  )
}
