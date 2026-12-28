// Pure pieces of `FileTagTypeaheadPlugin`: detecting the `@query` trigger and
// merging tag, workspace-diff and server file results into one menu.
import type { SearchResultItem } from '@/lib/searchTagsAndFiles';

export const MAX_FILE_RESULTS = 10;

export interface DiffFileResult {
  path: string;
  name: string;
  is_file: boolean;
  match_type: 'FileName' | 'DirectoryName' | 'FullPath';
  score: bigint;
}

export interface FileTagTrigger {
  leadOffset: number;
  matchingString: string;
  replaceableString: string;
}

/**
 * Match an `@` at the start of the text or after whitespace, followed by any
 * non-whitespace up to the end of `text` (the text before the cursor).
 */
export function matchFileTagTrigger(text: string): FileTagTrigger | null {
  const match = /(?:^|\s)@([^\s@]*)$/.exec(text);
  if (!match) return null;
  const offset = match.index + match[0].indexOf('@');
  return {
    leadOffset: offset,
    matchingString: match[1],
    replaceableString: match[0].slice(match[0].indexOf('@')),
  };
}

/** Files changed in the current workspace whose name or path contains `query`. */
export function getMatchingDiffFiles(
  query: string,
  diffPaths: Set<string>
): DiffFileResult[] {
  if (!query) return [];
  const lowerQuery = query.toLowerCase();
  return Array.from(diffPaths)
    .filter((path) => {
      const name = path.split('/').pop() || path;
      return (
        name.toLowerCase().includes(lowerQuery) ||
        path.toLowerCase().includes(lowerQuery)
      );
    })
    .map((path) => {
      const name = path.split('/').pop() || path;
      const nameMatches = name.toLowerCase().includes(lowerQuery);
      return {
        path,
        name,
        is_file: true,
        match_type: nameMatches ? ('FileName' as const) : ('FullPath' as const),
        // High score to rank diff files above server results
        score: BigInt(Number.MAX_SAFE_INTEGER),
      };
    });
}

/**
 * Tags first, then workspace-diff files, then server files not already
 * listed, with at most `MAX_FILE_RESULTS` files in total.
 */
export function mergeFileTagResults(
  serverResults: SearchResultItem[],
  localFiles: DiffFileResult[]
): SearchResultItem[] {
  const localFilePaths = new Set(localFiles.map((f) => f.path));

  // Separate tags and files from server results
  const tagResults = serverResults.filter((r) => r.type === 'tag');
  const serverFileResults = serverResults
    .filter((r) => r.type === 'file')
    .filter((r) => !localFilePaths.has(r.file!.path)); // Dedupe

  // Limit total file results: prioritize local diff files
  const limitedLocalFiles = localFiles.slice(0, MAX_FILE_RESULTS);
  const remainingSlots = MAX_FILE_RESULTS - limitedLocalFiles.length;
  const limitedServerFiles = serverFileResults.slice(0, remainingSlots);

  return [
    ...tagResults,
    ...limitedLocalFiles.map((file) => ({ type: 'file' as const, file })),
    ...limitedServerFiles,
  ];
}
