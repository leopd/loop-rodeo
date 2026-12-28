import {
  createContext,
  useContext,
  useState,
  ReactNode,
  useEffect,
  useCallback,
} from 'react';
import type { OpenInEditorPayload } from '@/utils/previewBridge';
import type { Workspace } from 'shared/types';
import { genId } from '@/utils/id';
import {
  type ClickedEntry,
  formatClickedMarkdown,
  makeDedupeKey,
  stripHeavyProps,
} from '@/utils/clickedElements';

export type { ClickedEntry };

interface ClickedElementsContextType {
  elements: ClickedEntry[];
  addElement: (payload: OpenInEditorPayload) => void;
  removeElement: (id: string) => void;
  clearElements: () => void;
  selectComponent: (id: string, depthFromInner: number) => void;
  generateMarkdown: () => string;
  /** Root that source paths are shown relative to (the attempt's worktree). */
  workspaceRoot?: string;
}

const ClickedElementsContext = createContext<ClickedElementsContextType | null>(
  null
);

export function useClickedElements() {
  const context = useContext(ClickedElementsContext);
  if (!context) {
    throw new Error(
      'useClickedElements must be used within a ClickedElementsProvider'
    );
  }
  return context;
}

interface ClickedElementsProviderProps {
  children: ReactNode;
  attempt?: Workspace | null;
}

const MAX_ELEMENTS = 20;

export function ClickedElementsProvider({
  children,
  attempt,
}: ClickedElementsProviderProps) {
  const [elements, setElements] = useState<ClickedEntry[]>([]);
  const workspaceRoot = attempt?.container_ref;

  // Clear elements when attempt changes
  useEffect(() => {
    setElements([]);
  }, [attempt?.id]);

  const addElement = (payload: OpenInEditorPayload) => {
    const sanitized = stripHeavyProps(payload);
    const dedupeKey = makeDedupeKey(sanitized, workspaceRoot || undefined);

    setElements((prev) => {
      const last = prev[prev.length - 1];
      if (last && last.dedupeKey === dedupeKey) {
        return prev; // Skip consecutive duplicate
      }
      const newEntry: ClickedEntry = {
        id: genId(),
        payload: sanitized,
        timestamp: Date.now(),
        dedupeKey,
      };
      const updated = [...prev, newEntry];
      return updated.length > MAX_ELEMENTS
        ? updated.slice(-MAX_ELEMENTS)
        : updated;
    });
  };

  const removeElement = (id: string) => {
    setElements((prev) => prev.filter((e) => e.id !== id));
  };

  const clearElements = () => {
    setElements([]);
  };

  const selectComponent = (id: string, depthFromInner: number) => {
    setElements((prev) =>
      prev.map((e) =>
        e.id === id ? { ...e, selectedDepth: depthFromInner } : e
      )
    );
  };

  const generateMarkdown = useCallback(() => {
    if (elements.length === 0) return '';
    const header = `## Clicked Elements (${elements.length})\n\n`;
    const body = elements
      .map((e) => formatClickedMarkdown(e, workspaceRoot || undefined))
      .join('\n\n');
    return header + body;
  }, [elements, workspaceRoot]);

  return (
    <ClickedElementsContext.Provider
      value={{
        elements,
        addElement,
        removeElement,
        clearElements,
        selectComponent,
        generateMarkdown,
        workspaceRoot: workspaceRoot || undefined,
      }}
    >
      {children}
    </ClickedElementsContext.Provider>
  );
}
