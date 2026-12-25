/** Misma regla que el núcleo (`is_valid_model_name`): 1–64, sin espacios ni controles. */
export const MODEL_RE = /^[A-Za-z0-9][A-Za-z0-9._:\/-]{0,63}$/;
