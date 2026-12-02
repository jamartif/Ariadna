import type { DiffHunk, DiffLine, FileDiff, StatusEntry } from '$lib/api/types';

/** Fixtures deterministas y grandes para las comprobaciones estructurales de NF-2, NF-4 y NF-6. */

export function statusEntries(count: number): StatusEntry[] {
  return Array.from({ length: count }, (_, i) => ({
    path: `src/generated/m${String(i % 500).padStart(3, '0')}/archivo-${i}.ts`,
    originalPath: null,
    indexStatus: '.',
    workTreeStatus: 'M',
    isConflicted: false,
    isUntracked: false,
    isIgnored: false,
    isSubmodule: false,
    conflictKind: null
  }));
}

function diffLine(id: string, kind: DiffLine['kind'], text: string): DiffLine {
  return {
    id,
    kind,
    text,
    oldLineNumber: kind === 'addition' ? null : 1,
    newLineNumber: kind === 'deletion' ? null : 1
  };
}

/** Diff sintético de `lines` líneas; `longLineChars` añade una línea desproporcionada. */
export function syntheticDiff(lines: number, longLineChars = 0): FileDiff {
  const items: DiffLine[] = Array.from({ length: lines }, (_, i) =>
    diffLine(`l${i}`, i % 2 === 0 ? 'deletion' : 'addition', `línea sintética ${i}`)
  );
  if (longLineChars > 0) items.unshift(diffLine('long', 'addition', 'x'.repeat(longLineChars)));
  const hunk: DiffHunk = {
    id: 'h0',
    oldStart: 1,
    oldCount: Math.ceil(lines / 2),
    newStart: 1,
    newCount: Math.ceil(lines / 2) + (longLineChars > 0 ? 1 : 0),
    heading: '',
    lines: items
  };
  return {
    path: 'src/generated/diff-gigante.ts',
    oldPath: null,
    isBinary: false,
    isNewFile: false,
    isDeletedFile: false,
    hunks: [hunk]
  };
}
