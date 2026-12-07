import { Card, Typography, Tag, Button, Space, Tooltip, Popconfirm, theme } from 'antd'
import { useAppMessage } from '../../hooks/useAppMessage'
import {
  EditOutlined,
  DeleteOutlined,
  CheckCircleOutlined,
  CloseCircleOutlined,
  LinkOutlined,
  CopyOutlined,
} from '@ant-design/icons'
import { useTranslation } from 'react-i18next'
import clsx from 'clsx'
import type { Provider } from '@shared/types'
import { getProviderTypeConfig, generateTerminalCommand, TERMINAL_TYPE_LABELS } from '@shared/types'
import { useSettingsStore } from '../../stores/settingsStore'
import ProviderIcon from './ProviderIcon'
import styles from './ProviderCard.module.css'

const { Text, Title } = Typography

interface ProviderCardProps {
  provider: Provider
  onEdit: (provider: Provider) => void
  onDelete: (id: string) => void
  firstApiKey?: string // First available API key value for copy command
}

export default function ProviderCard({
  provider,
  onEdit,
  onDelete,
  firstApiKey,
}: ProviderCardProps) {
  const { t } = useTranslation()
  const { token } = theme.useToken()
  const message = useAppMessage()
  const { globalSettings } = useSettingsStore()
  const terminalType = globalSettings.defaultTerminalType

  const handleCopyCommand = async () => {
    const apiKey = firstApiKey || provider.token || 'YOUR_API_KEY'
    const command = generateTerminalCommand({ type: 'custom', baseUrl: provider.baseUrl }, apiKey)
    try {
      await navigator.clipboard.writeText(command)
      const terminalLabel = TERMINAL_TYPE_LABELS[terminalType]
      message.success(`${t('providers.commandCopied')} (${terminalLabel})`)
    } catch {
      message.error(t('providers.copyFailed'))
    }
  }

  const getTypeLabel = () => {
    const config = getProviderTypeConfig('custom')
    return config.label
  }

  const getTypeColor = () => {
    return 'blue'
  }

  return (
    <Card
      className={styles.card}
      style={{
        border: `1px solid ${provider.isActive ? token.colorPrimaryBorder : token.colorBorderSecondary}`,
      }}
      hoverable
      actions={[
        <Tooltip title={t('providers.copyCommand')} key='copy'>
          <Button type='text' icon={<CopyOutlined />} onClick={handleCopyCommand} />
        </Tooltip>,
        <Tooltip title={t('common.edit')} key='edit'>
          <Button type='text' icon={<EditOutlined />} onClick={() => onEdit(provider)} />
        </Tooltip>,
        <Popconfirm
          key='delete'
          title={t('providers.deleteProvider')}
          description={t('providers.deleteProviderConfirm')}
          onConfirm={() => onDelete(provider.id)}
          okText={t('common.delete')}
          cancelText={t('common.cancel')}
          okButtonProps={{ danger: true }}
        >
          <Tooltip title={t('common.delete')}>
            <Button type='text' danger icon={<DeleteOutlined />} />
          </Tooltip>
        </Popconfirm>,
      ]}
    >
      <Space direction='vertical' className='w-full' size='middle'>
        <Space align='start' className='w-full justify-between'>
          <Space>
            <div
              className={clsx(
                styles.iconBox,
                provider.isActive ? styles.iconBoxActive : styles.iconBoxInactive,
              )}
            >
              <ProviderIcon icon={provider.icon} name={provider.name} />
            </div>
            <div>
              <Title level={5} className='m-0!'>
                {provider.name}
              </Title>
              <Text type='secondary' className='text-xs'>
                {provider.baseUrl}
              </Text>
            </div>
          </Space>
          <Space direction='vertical' size={4} align='end'>
            <Tag
              icon={provider.isActive ? <CheckCircleOutlined /> : <CloseCircleOutlined />}
              color={provider.isActive ? 'processing' : 'default'}
            >
              {provider.isActive ? t('common.active') : t('common.inactive')}
            </Tag>
            <Tag color={getTypeColor()}>{getTypeLabel()}</Tag>
          </Space>
        </Space>

        {provider.website && (
          <div className='flex items-center gap-1'>
            <LinkOutlined style={{ color: token.colorTextQuaternary }} />
            <a
              href={provider.website}
              target='_blank'
              rel='noopener noreferrer'
              className='text-xs truncate'
              style={{ color: token.colorPrimary }}
              onClick={(e) => e.stopPropagation()}
            >
              {provider.website}
            </a>
          </div>
        )}

        {provider.remark && (
          <Text type='secondary' className='text-xs line-clamp-2'>
            {provider.remark}
          </Text>
        )}
      </Space>
    </Card>
  )
}
