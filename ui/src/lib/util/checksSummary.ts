import type { PrPolicyCheck } from '$lib/api/prTypes';

/** Resumen compacto de las políticas de Azure DevOps de un informe de revisión IA. */
export interface ResumenPoliticas {
  total: number;
  /** En verde: `passing` (y `notApplicable`, que tampoco estorba el merge). */
  ok: number;
  /** En rojo: `failing` o `broken`. */
  ko: number;
  /** En curso: `pending`. */
  enCurso: number;
  /** Nombres de las políticas bloqueantes que no están en verde. */
  bloqueantes: string[];
}

/**
 * Resume las políticas de Azure DevOps sin listarlas una a una: la pestaña «Resumen» de la PR
 * ya pinta la lista completa, así que la revisión IA solo cuenta y nombra las bloqueantes
 * pendientes de resolver.
 */
export function resumirPoliticas(azure: readonly PrPolicyCheck[]): ResumenPoliticas {
  const res: ResumenPoliticas = { total: azure.length, ok: 0, ko: 0, enCurso: 0, bloqueantes: [] };
  for (const p of azure) {
    const verde = p.status === 'passing' || p.status === 'notApplicable';
    if (verde) res.ok += 1;
    else if (p.status === 'pending') res.enCurso += 1;
    else res.ko += 1; // failing | broken
    if (p.blocking === true && !verde) res.bloqueantes.push(p.name);
  }
  return res;
}
