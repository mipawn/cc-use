import { Link, Outlet, useLocation } from 'react-router-dom'
import { useTranslation } from 'react-i18next'
import { ApiOutlined } from '@ant-design/icons'
import { clientWorkspaces } from './workspaceNavigation'
import styles from './WorkspaceLayout.module.css'

export default function ClientSubNav() {
  const { pathname } = useLocation()
  const { t } = useTranslation()

  const items = [
    ...clientWorkspaces.map((item) => ({
      path: item.path,
      label: item.name,
      icon: item.icon,
    })),
    {
      path: '/gateway',
      label: t('clients.apiGateway'),
      icon: <ApiOutlined style={{ fontSize: 14 }} />,
    },
  ]

  return (
    <div className={styles.subWorkspace}>
      <nav className={styles.subNav} aria-label={t('workspace.clients')}>
        {items.map((item) => {
          const active = pathname === item.path
          return (
            <Link
              key={item.path}
              to={item.path}
              className={styles.subNavItem}
              aria-current={active ? 'page' : undefined}
            >
              <span className={styles.subNavIcon}>{item.icon}</span>
              <span>{item.label}</span>
            </Link>
          )
        })}
      </nav>
      <div className={styles.subWorkspaceBody}>
        <Outlet />
      </div>
    </div>
  )
}
