/**
 * Tipos del contrato «Revisar con IA» de pull requests (`docs/plans/ai-pr-review-azure-devops.md`
 * §3.6–§3.9): el informe `ReviewReport`, el evento de progreso `ai-review-progress` y las
 * opciones de `ai_review_pull_request`. Los produce Rust (`pr_review_ops.rs`) y la UI solo los
 * consume; los validadores de abajo comprueban las formas en tiempo de ejecución, igual que
 * `validatePr.ts` hace con las de `prTypes.ts`.
 *
 * La IA solo propone: nada de esto se publica en el proveedor sin una acción explícita.
 */

import type { PrCheckStatus, PrDiffSide, PrPolicyCheck, PrThreadAnchor } from './prTypes';
import type { AiRunSelection, ApiErrorShape } from './types';
import { arr, bool, either, int, nullable, num, obj, oneOf, str, type Errors } from './validate';
import { prPolicyCheck, prThreadAnchor } from './validatePr';

type V = (v: unknown, path: string, errs: Errors) => void;

// ---- Opciones y enums ------------------------------------------------------------------

/** Fase del pipeline de revisión (§3.4). */
export type AiReviewPhase = 'collect' | 'checks' | 'review' | 'synthesis' | 'done';

/** Severidad de un hallazgo. `nit` se oculta salvo `includeNits`. */
export type AiReviewSeverity = 'critical' | 'major' | 'minor' | 'nit';

export type AiReviewCategory =
  | 'bug'
  | 'logic'
  | 'security'
  | 'performance'
  | 'tests'
  | 'style'
  | 'maintainability'
  | 'docs';

/** Tipo de cambio que el modelo asigna a cada fichero del walkthrough. */
export type AiReviewChangeKind = 'feature' | 'fix' | 'refactor' | 'test' | 'docs' | 'config' | 'chore';

export type AiReviewRisk = 'low' | 'medium' | 'high';

/** ¿Cumple la PR lo que prometen su descripción y sus work items? */
export type AiReviewIntentMatch = 'yes' | 'partial' | 'no' | 'unknown';

/** Veredicto global: manda Azure DevOps (autoritativo), la IA solo opina. */
export type AiReviewVerdict = 'pass' | 'fail' | 'pending' | 'unknown';

export type AiReviewLocalStatus = 'pass' | 'fail' | 'pending' | 'unknown';

/**
 * Opciones de `ai_review_pull_request`. `language` = idioma de los comentarios (`null` = el de
 * la UI, decisión 5 del plan §8.4).
 */
export interface AiReviewOptions {
  includeNits: boolean;
  minSeverity: AiReviewSeverity;
  language: string | null;
  selection: AiRunSelection | null;
}

// ---- Informe (§3.6) --------------------------------------------------------------------

export interface AiReviewSuggestion {
  /** Texto que sustituye a las líneas `startLine..=endLine` del lado indicado. */
  replacement: string;
  language: string | null;
}

/** Hallazgo validado: `anchor` es `null` cuando la línea no estaba en el diff (comentario general del fichero). */
export interface AiReviewComment {
  /** Hash de `(path, startLine, category, title)`: idempotencia al publicar. */
  id: string;
  path: string;
  side: PrDiffSide;
  startLine: number | null;
  endLine: number | null;
  anchor: PrThreadAnchor | null;
  /** `true` si el ancla cayó en líneas de contexto (no cambiadas) del hunk. */
  onContext: boolean;
  category: AiReviewCategory;
  severity: AiReviewSeverity;
  title: string;
  /** Markdown: se renderiza desde el AST, **nunca** con `{@html}`. */
  body: string;
  suggestion: AiReviewSuggestion | null;
  /** 0..1. */
  confidence: number;
}

export interface AiReviewFileWalkthrough {
  path: string;
  walkthrough: string;
  changeKind: AiReviewChangeKind | null;
  additions: number | null;
  deletions: number | null;
  /** `failed` = el bloque del LLM no validó; `truncated` = revisión parcial por tamaño. */
  status: 'reviewed' | 'failed' | 'truncated';
}

export interface AiReviewWalkthroughGroup {
  title: string;
  paths: string[];
}

export interface AiReviewMissingTest {
  area: string;
  why: string;
}

export interface AiReviewSynthesis {
  summary: string;
  riskLevel: AiReviewRisk;
  intentMatches: AiReviewIntentMatch;
  intentNotes: string | null;
  walkthroughGroups: AiReviewWalkthroughGroup[];
  missingTests: AiReviewMissingTest[];
  highlights: string[];
}

/** Build de validación de la PR (Azure DevOps). */
export interface AiReviewBuild {
  id: number;
  name: string;
  status: PrCheckStatus;
  url: string | null;
  /** Primera tarea fallida del timeline, si el build falló y Rust la trajo. */
  failedTask: string | null;
}

/** Validación determinista de Ariadna (tamaño, tests, ficheros sensibles…). */
export interface AiReviewLocalCheck {
  id: string;
  name: string;
  status: AiReviewLocalStatus;
  detail: string | null;
}

export interface AiReviewCheckVerdict {
  status: AiReviewVerdict;
  /** Políticas de Azure DevOps tal como llegan del proveedor. */
  azure: PrPolicyCheck[];
  builds: AiReviewBuild[];
  local: AiReviewLocalCheck[];
  /** Hallazgos `critical` + `major` de la IA. */
  aiBlocking: number;
}

export interface AiReviewStats {
  files: number;
  blocks: number;
  inputTokens: number;
  outputTokens: number;
  durationMs: number;
  truncated: boolean;
}

/** Informe final de una revisión (no lo genera el LLM: lo compone Rust). */
export interface AiReviewReport {
  id: string;
  prId: number;
  /** Commit de origen revisado: si la PR avanza, el informe queda obsoleto. */
  sourceCommit: string;
  iterationId: number | null;
  /** Epoch en milisegundos. */
  createdAt: number;
  /** `cli:claude`, `anthropic:claude-sonnet-4-5`, `openai:nan/…`. */
  backend: string;
  /** `true` si se canceló a mitad: se conserva lo revisado hasta entonces (§3.9). */
  partial: boolean;
  checks: AiReviewCheckVerdict;
  synthesis: AiReviewSynthesis;
  /** Incluye los omitidos, con su motivo en `walkthrough`. */
  files: AiReviewFileWalkthrough[];
  comments: AiReviewComment[];
  stats: AiReviewStats;
  /** Sensibles + ignorados: no se enviaron al modelo. */
  excluded: string[];
}

// ---- Evento de progreso (§3.9) ---------------------------------------------------------

/** Evento `ai-review-progress`: una revisión por pestaña; `tabId` filtra el destino. */
export type AiReviewEvent =
  | { kind: 'phase'; tabId: string; reviewId: string; phase: AiReviewPhase }
  | { kind: 'fileStarted' | 'fileDone' | 'fileFailed'; tabId: string; reviewId: string; paths: string[]; done: number; total: number }
  | { kind: 'partialComments'; tabId: string; reviewId: string; comments: AiReviewComment[] }
  | { kind: 'tokens'; tabId: string; reviewId: string; input: number; output: number }
  | { kind: 'finished'; tabId: string; reviewId: string; ok: boolean; error: ApiErrorShape | null };

// ---- Validadores (estilo `validatePr.ts`) ----------------------------------------------

export const aiReviewSuggestion = obj({ replacement: str, language: nullable(str) });

export const aiReviewComment = obj({
  id: str,
  path: str,
  side: oneOf('old', 'new'),
  startLine: nullable(int),
  endLine: nullable(int),
  anchor: nullable(prThreadAnchor),
  onContext: bool,
  category: oneOf('bug', 'logic', 'security', 'performance', 'tests', 'style', 'maintainability', 'docs'),
  severity: oneOf('critical', 'major', 'minor', 'nit'),
  title: str,
  body: str,
  suggestion: nullable(aiReviewSuggestion),
  confidence: num
});

export const aiReviewFileWalkthrough = obj({
  path: str,
  walkthrough: str,
  changeKind: nullable(oneOf('feature', 'fix', 'refactor', 'test', 'docs', 'config', 'chore')),
  additions: nullable(int),
  deletions: nullable(int),
  status: oneOf('reviewed', 'failed', 'truncated')
});

export const aiReviewSynthesis = obj({
  summary: str,
  riskLevel: oneOf('low', 'medium', 'high'),
  intentMatches: oneOf('yes', 'partial', 'no', 'unknown'),
  intentNotes: nullable(str),
  walkthroughGroups: arr(obj({ title: str, paths: arr(str) })),
  missingTests: arr(obj({ area: str, why: str })),
  highlights: arr(str)
});

export const aiReviewBuild = obj({
  id: int,
  name: str,
  status: oneOf('passing', 'failing', 'pending', 'notApplicable', 'broken'),
  url: nullable(str),
  failedTask: nullable(str)
});

export const aiReviewLocalCheck = obj({
  id: str,
  name: str,
  status: oneOf('pass', 'fail', 'pending', 'unknown'),
  detail: nullable(str)
});

export const aiReviewCheckVerdict = obj({
  status: oneOf('pass', 'fail', 'pending', 'unknown'),
  azure: arr(prPolicyCheck),
  builds: arr(aiReviewBuild),
  local: arr(aiReviewLocalCheck),
  aiBlocking: int
});

export const aiReviewStats = obj({
  files: int,
  blocks: int,
  inputTokens: int,
  outputTokens: int,
  durationMs: int,
  truncated: bool
});

export const aiReviewReport = obj({
  id: str,
  prId: int,
  sourceCommit: str,
  iterationId: nullable(int),
  createdAt: int,
  backend: str,
  partial: bool,
  checks: aiReviewCheckVerdict,
  synthesis: aiReviewSynthesis,
  files: arr(aiReviewFileWalkthrough),
  comments: arr(aiReviewComment),
  stats: aiReviewStats,
  excluded: arr(str)
});

export const aiReviewOptions = obj({
  includeNits: bool,
  minSeverity: oneOf('critical', 'major', 'minor', 'nit'),
  language: nullable(str),
  selection: nullable(
    obj({
      provider: nullable(str),
      model: nullable(str),
      effort: nullable(oneOf('low', 'medium', 'high'))
    })
  )
});

const errorShape = obj({ code: str, message: str }, { detail: nullable(str), reason: nullable(str) });

const phaseEvent = obj({
  kind: oneOf('phase'),
  tabId: str,
  reviewId: str,
  phase: oneOf('collect', 'checks', 'review', 'synthesis', 'done')
});

const fileEvent = obj({
  kind: oneOf('fileStarted', 'fileDone', 'fileFailed'),
  tabId: str,
  reviewId: str,
  paths: arr(str),
  done: int,
  total: int
});

const partialCommentsEvent = obj({
  kind: oneOf('partialComments'),
  tabId: str,
  reviewId: str,
  comments: arr(aiReviewComment)
});

const tokensEvent = obj({
  kind: oneOf('tokens'),
  tabId: str,
  reviewId: str,
  input: int,
  output: int
});

const finishedEvent = obj({
  kind: oneOf('finished'),
  tabId: str,
  reviewId: str,
  ok: bool,
  error: nullable(errorShape)
});

export const aiReviewEvent: V = either(phaseEvent, fileEvent, partialCommentsEvent, tokensEvent, finishedEvent);
