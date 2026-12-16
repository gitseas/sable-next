/** Incremented after an explicit purge so open redacted rows drop their retained content. */
export const messageArchive = $state({ revision: 0 });

export function invalidateMessageArchive(): void {
  messageArchive.revision += 1;
}
