import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';

type ScrollToBottomFn = () => void;

interface ConversationScrollContextValue {
  /** Registers the conversation list's scroll-to-bottom handler. */
  registerScrollToBottom: (fn: ScrollToBottomFn | null) => void;
  /** Jumps the conversation list straight to the newest entry. */
  scrollToBottom: ScrollToBottomFn;
  /** The conversation list saying whether its viewport rests at the end. */
  reportAtBottom: (atBottom: boolean) => void;
}

const ConversationScrollContext =
  createContext<ConversationScrollContextValue | null>(null);

/**
 * Kept apart from the context above, whose value never changes: the list
 * itself reads that one, and must not re-render each time the user scrolls
 * away from the end and back.
 */
const ConversationAtBottomContext = createContext(true);

export const ConversationScrollProvider = ({
  children,
}: {
  children: ReactNode;
}) => {
  const handlerRef = useRef<ScrollToBottomFn | null>(null);
  const [atBottom, setAtBottom] = useState(true);

  const registerScrollToBottom = useCallback((fn: ScrollToBottomFn | null) => {
    handlerRef.current = fn;
    // A list that has gone away has nothing to scroll back to.
    if (fn === null) setAtBottom(true);
  }, []);

  const scrollToBottom = useCallback(() => {
    handlerRef.current?.();
  }, []);

  const value = useMemo(
    () => ({
      registerScrollToBottom,
      scrollToBottom,
      reportAtBottom: setAtBottom,
    }),
    [registerScrollToBottom, scrollToBottom]
  );

  return (
    <ConversationScrollContext.Provider value={value}>
      <ConversationAtBottomContext.Provider value={atBottom}>
        {children}
      </ConversationAtBottomContext.Provider>
    </ConversationScrollContext.Provider>
  );
};

export const useConversationScroll = () =>
  useContext(ConversationScrollContext);

/** Whether the conversation is showing its newest entry. True with no conversation. */
export const useConversationAtBottom = () =>
  useContext(ConversationAtBottomContext);
