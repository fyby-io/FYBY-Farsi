import { PackUiIcon } from '@/components/icons/PersianIcons';
import type { NotificationTone } from '@/stores/notificationStore';

const toneColor = {
  success: 'text-turquoise-bright',
  warning: 'text-gold',
  error: 'text-ruby-bright',
  info: 'text-ink-secondary',
} satisfies Record<NotificationTone, string>;

export function NotificationToneIcon({
  tone,
  surface,
}: {
  tone: NotificationTone;
  surface: 'feed' | 'toast';
}) {
  const feed = surface === 'feed';
  return (
    <span
      aria-hidden="true"
      data-notif-icon={feed ? tone : undefined}
      data-toast-icon={feed ? undefined : tone}
      className={`inline-flex shrink-0 ${toneColor[tone]} ${feed ? 'fyby-notif-icon mt-0.5' : 'fyby-toast-icon'}`}
    >
      <PackUiIcon name={tone} size={16} />
    </span>
  );
}
