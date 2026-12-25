import { useTranslation } from 'react-i18next';
import { ArrowDown } from 'lucide-react';
import {
  useConversationAtBottom,
  useConversationScroll,
} from '@/contexts/ConversationScrollContext';

/**
 * Floats over the bottom corner of the conversation while its newest entry is
 * out of view. On a phone it replaces the header's scroll-to-bottom icon,
 * which has no room there.
 *
 * Must be placed in a positioned container.
 */
export function ScrollToBottomButton() {
  const { t } = useTranslation('tasks');
  const scrollToBottom = useConversationScroll()?.scrollToBottom;

  const atBottom = useConversationAtBottom();

  if (!scrollToBottom || atBottom) return null;

  return (
    <button
      type="button"
      aria-label={t('attemptHeaderActions.scrollToBottom')}
      onClick={scrollToBottom}
      className="absolute bottom-3 right-3 z-10 flex h-10 w-10 items-center justify-center rounded-full border bg-background/90 text-muted-foreground shadow-xs active:bg-accent"
    >
      <ArrowDown className="h-5 w-5" />
    </button>
  );
}
