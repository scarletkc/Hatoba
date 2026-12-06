/** In px. Keep in step with `AI_TEXT_SIZE_*` in hatoba-core's model/settings.rs. */
export const AI_TEXT_SIZE_MIN = 11;
export const AI_TEXT_SIZE_MAX = 24;
export const AI_TEXT_SIZE_DEFAULT = 13;

export function aiTextScale(size: number | undefined): number {
  return (size ?? AI_TEXT_SIZE_DEFAULT) / AI_TEXT_SIZE_DEFAULT;
}
