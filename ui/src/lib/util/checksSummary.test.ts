import { describe, expect, it } from 'vitest';
import type { PrPolicyCheck } from '$lib/api/prTypes';
import { resumirPoliticas } from './checksSummary';

const pol = (name: string, status: PrPolicyCheck['status'], blocking: boolean | null): PrPolicyCheck => ({
  name,
  status,
  blocking,
  url: null
});

describe('resumirPoliticas', () => {
  it('cuenta total, verde, rojo y en curso, y nombra solo las bloqueantes que no están en verde', () => {
    const res = resumirPoliticas([
      pol('Mínimo de revisores', 'passing', true),
      pol('Build de validación', 'failing', true),
      pol('Comentarios resueltos', 'pending', false),
      pol('Cobertura', 'broken', true),
      pol('Ruta de merge', 'notApplicable', false)
    ]);
    expect(res).toEqual({
      total: 5,
      ok: 2,
      ko: 2,
      enCurso: 1,
      bloqueantes: ['Build de validación', 'Cobertura']
    });
  });

  it('una política bloqueante en verde no se nombra', () => {
    const res = resumirPoliticas([pol('Build', 'passing', true), pol('Análisis', 'notApplicable', true)]);
    expect(res.bloqueantes).toEqual([]);
    expect(res.ok).toBe(2);
  });

  it('con la lista vacía no hay nada que contar', () => {
    expect(resumirPoliticas([])).toEqual({ total: 0, ok: 0, ko: 0, enCurso: 0, bloqueantes: [] });
  });
});
