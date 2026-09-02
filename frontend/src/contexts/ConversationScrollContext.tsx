import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  type ReactNode,
} from 'react';

type ScrollToBottomFn = () => void;

interface ConversationScrollContextValue {
  /** Registers the conversation list's scroll-to-bottom handler. */
  registerScrollToBottom: (fn: ScrollToBottomFn | null) => void;
  /** Jumps the conversation list straight to the newest entry. */
  scrollToBottom: ScrollToBottomFn;
}

const ConversationScrollContext =
  createContext<ConversationScrollContextValue | null>(null);

export const ConversationScrollProvider = ({
  children,
}: {
  children: ReactNode;
}) => {
  const handlerRef = useRef<ScrollToBottomFn | null>(null);

  const registerScrollToBottom = useCallback((fn: ScrollToBottomFn | null) => {
    handlerRef.current = fn;
  }, []);

  const scrollToBottom = useCallback(() => {
    handlerRef.current?.();
  }, []);

  const value = useMemo(
    () => ({ registerScrollToBottom, scrollToBottom }),
    [registerScrollToBottom, scrollToBottom]
  );

  return (
    <ConversationScrollContext.Provider value={value}>
      {children}
    </ConversationScrollContext.Provider>
  );
};

export const useConversationScroll = () =>
  useContext(ConversationScrollContext);
